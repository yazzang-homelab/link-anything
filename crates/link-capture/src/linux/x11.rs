//! Pure-Rust X11 RandR multi-monitor enumeration, MIT-SHM / GetImage screen capture, and XTest input.

use std::collections::HashMap;
use std::ptr::copy_nonoverlapping;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use link_protocol::DisplayInfo;
use x11rb::connection::Connection;
use x11rb::errors::{ConnectionError, ReplyError};
use x11rb::protocol::randr;
use x11rb::protocol::shm;
use x11rb::protocol::xproto::{
    self, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt as _, EventMask,
    ImageFormat,
};
use x11rb::protocol::xtest;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

use super::input::Scroll;
use super::x11_keymap::{symbol_of, Keymap, NoKey, Press};
use crate::displays::{map_normalized_to_desktop_px, select_display};
use crate::motion::Rest;
use crate::{
    fast_frame_hash, CaptureError, CaptureStatus, DirtyRect, PixelFormat, RawFrame, ScreenCapturer,
};

struct ShmSegment {
    seg: u32,
    addr: *mut libc::c_void,
    size: usize,
    width: u32,
    height: u32,
}

unsafe impl Send for ShmSegment {}

impl ShmSegment {
    fn create(conn: &RustConnection, width: u32, height: u32) -> Option<Self> {
        let size = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if size == 0 {
            return None;
        }
        let shmid = unsafe { libc::shmget(libc::IPC_PRIVATE, size, libc::IPC_CREAT | 0o600) };
        if shmid < 0 {
            return None;
        }
        let addr = unsafe { libc::shmat(shmid, std::ptr::null(), 0) };
        // Mark segment for immediate kernel cleanup once all processes detach/exit.
        unsafe {
            libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
        }
        if addr == libc::MAP_FAILED || addr.is_null() {
            return None;
        }

        let mut segment = Self {
            seg: 0,
            addr,
            size,
            width,
            height,
        };

        let seg = conn.generate_id().ok()?;
        let attach_cookie = shm::attach(conn, seg, shmid as u32, false).ok()?;
        attach_cookie.check().ok()?;
        segment.seg = seg;

        Some(segment)
    }
}

impl Drop for ShmSegment {
    fn drop(&mut self) {
        if !self.addr.is_null() && self.addr != libc::MAP_FAILED {
            unsafe {
                libc::shmdt(self.addr);
            }
            self.addr = std::ptr::null_mut();
        }
    }
}

/// Captures X11 or Xwayland monitors via `x11rb` (MIT-SHM with `GetImage` fallback).
pub struct X11Capturer {
    conn: RustConnection,
    root: u32,
    displays: Vec<DisplayInfo>,
    /// Whether to look them up again, even if the server did not announce a change.
    displays_outdated: bool,
    shm_supported: bool,
    shm_buf: Option<ShmSegment>,
    last_display_id: Option<String>,
    last_hash: Option<u64>,
    frame_seq: u64,
}

impl X11Capturer {
    pub fn connect() -> Result<Self, CaptureError> {
        let (conn, screen_num) = RustConnection::connect(None)
            .map_err(|e| CaptureError::Unavailable(format!("X11 connect failed: {e}")))?;
        let screen = conn
            .setup()
            .roots
            .get(screen_num)
            .ok_or_else(|| CaptureError::Unavailable("missing X11 screen".into()))?;
        let root = screen.root;
        watch_displays(&conn, root);
        let displays = enumerate_randr_displays(&conn, root, &[]);

        let mut shm_supported = shm::query_version(&conn)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some();
        let mut shm_buf = None;
        if shm_supported {
            if let Some(first) = displays.first() {
                if let Some(seg) = ShmSegment::create(&conn, first.width, first.height) {
                    shm_buf = Some(seg);
                } else {
                    shm_supported = false;
                }
            }
        }

        Ok(Self {
            conn,
            root,
            displays,
            displays_outdated: false,
            shm_supported,
            shm_buf,
            last_display_id: None,
            last_hash: None,
            frame_seq: 0,
        })
    }

    /// Looks up the displays again if a monitor or its mode has changed.
    fn follow_displays(&mut self) -> Result<(), CaptureError> {
        let mut changed = std::mem::take(&mut self.displays_outdated);
        while let Some(event) = self.conn.poll_for_event().map_err(server_gone)? {
            changed |= matches!(event, Event::RandrScreenChangeNotify(_));
        }
        if changed {
            self.refresh_displays();
        }
        Ok(())
    }

    fn capture_via_shm(
        &mut self,
        disp: &DisplayInfo,
        out: &mut RawFrame,
    ) -> Result<(), CaptureError> {
        let expected = (disp.width as usize) * (disp.height as usize) * 4;
        let need_new = self
            .shm_buf
            .as_ref()
            .map(|s| s.width != disp.width || s.height != disp.height || s.size < expected)
            .unwrap_or(true);

        if need_new {
            if let Some(old) = self.shm_buf.take() {
                let _ = shm::detach(&self.conn, old.seg);
            }
            let new_seg = ShmSegment::create(&self.conn, disp.width, disp.height)
                .ok_or_else(|| CaptureError::Unavailable("MIT-SHM segment create failed".into()))?;
            self.shm_buf = Some(new_seg);
        }

        let seg_ref = self.shm_buf.as_ref().expect("shm_buf initialized");
        let _reply = shm::get_image(
            &self.conn,
            self.root,
            disp.x as i16,
            disp.y as i16,
            disp.width as u16,
            disp.height as u16,
            u32::MAX,
            u8::from(ImageFormat::Z_PIXMAP),
            seg_ref.seg,
            0,
        )
        .map_err(server_gone)?
        .reply()
        .map_err(|e| reply_error("shm_get_image", e))?;

        out.data.resize(expected, 0);
        unsafe {
            copy_nonoverlapping(seg_ref.addr.cast::<u8>(), out.data.as_mut_ptr(), expected);
        }
        Ok(())
    }

    fn capture_via_get_image(
        &self,
        disp: &DisplayInfo,
        out: &mut RawFrame,
    ) -> Result<(), CaptureError> {
        let reply = self
            .conn
            .get_image(
                ImageFormat::Z_PIXMAP,
                self.root,
                disp.x as i16,
                disp.y as i16,
                disp.width as u16,
                disp.height as u16,
                u32::MAX,
            )
            .map_err(server_gone)?
            .reply()
            .map_err(|e| reply_error("get_image", e))?;

        let expected = (disp.width as usize) * (disp.height as usize) * 4;
        if reply.data.len() < expected {
            return Err(CaptureError::Unavailable(format!(
                "short X11 image buffer: {} < {}",
                reply.data.len(),
                expected
            )));
        }
        out.data.resize(expected, 0);
        out.data.copy_from_slice(&reply.data[..expected]);
        Ok(())
    }
}

impl Drop for X11Capturer {
    fn drop(&mut self) {
        if let Some(old) = self.shm_buf.take() {
            let _ = shm::detach(&self.conn, old.seg);
            let _ = self.conn.flush();
        }
    }
}

impl ScreenCapturer for X11Capturer {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.displays.clone()
    }

    fn refresh_displays(&mut self) -> Vec<DisplayInfo> {
        self.displays = enumerate_randr_displays(&self.conn, self.root, &self.displays);
        self.displays.clone()
    }

    fn capture_frame(&mut self, display_id: Option<&str>) -> Result<RawFrame, CaptureError> {
        let mut frame = RawFrame::default();
        self.capture_into(display_id, &mut frame)?;
        Ok(frame)
    }

    fn capture_into(
        &mut self,
        display_id: Option<&str>,
        out: &mut RawFrame,
    ) -> Result<CaptureStatus, CaptureError> {
        self.follow_displays()?;
        let disp = match display_id {
            Some(id) => self
                .displays
                .iter()
                .find(|d| d.id == id)
                .cloned()
                .ok_or_else(|| CaptureError::InvalidDisplay(id.to_string()))?,
            None => select_display(&self.displays, None)
                .cloned()
                .ok_or_else(|| CaptureError::Unavailable("no X11 displays found".into()))?,
        };

        let prev_ready = !out.data.is_empty()
            && out.width == disp.width
            && out.height == disp.height
            && self.last_display_id.as_deref() == Some(disp.id.as_str());

        let via_shm = match self.shm_supported {
            true => self.capture_via_shm(&disp, out),
            false => Err(CaptureError::Unavailable("MIT-SHM is not supported".into())),
        };
        if let Err(shm_error) = via_shm {
            if let Err(e) = self.capture_via_get_image(&disp, out) {
                // Most likely the display has just become smaller.
                self.displays_outdated = true;
                return Err(e);
            }
            if self.shm_supported {
                tracing::warn!("X11 MIT-SHM capture failed ({shm_error}); using GetImage");
                self.shm_supported = false;
                if let Some(old) = self.shm_buf.take() {
                    let _ = shm::detach(&self.conn, old.seg);
                }
            }
        }

        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        out.width = disp.width;
        out.height = disp.height;
        out.stride = disp.width * 4;
        out.format = PixelFormat::Bgra;
        out.timestamp_ms = timestamp_ms;

        let new_hash = fast_frame_hash(out);
        if prev_ready && self.last_hash == Some(new_hash) {
            return Ok(CaptureStatus::Unchanged);
        }

        self.last_display_id = Some(disp.id);
        self.last_hash = Some(new_hash);
        self.frame_seq = self.frame_seq.wrapping_add(1).max(1);

        Ok(CaptureStatus::Captured {
            dirty_rects: vec![DirtyRect {
                x: 0,
                y: 0,
                width: disp.width,
                height: disp.height,
            }],
            frame_seq: self.frame_seq,
        })
    }

    fn backend_name(&self) -> &'static str {
        if self.shm_supported {
            "x11-shm"
        } else {
            "x11"
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct RandrOutputEntry {
    pub output: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
}

pub(crate) fn finalize_randr_displays(
    entries: Vec<RandrOutputEntry>,
    primary_out: u32,
    fallback_w: u32,
    fallback_h: u32,
) -> Vec<DisplayInfo> {
    let mut out = Vec::with_capacity(entries.len());
    let mut seen: HashMap<String, usize> = HashMap::new();

    for (idx, entry) in entries.into_iter().enumerate() {
        let base_name = if entry.name.trim().is_empty() {
            format!("output-{}", entry.output)
        } else {
            entry.name.trim().to_string()
        };
        let base_id = format!("x11-{base_name}");
        let count = seen.entry(base_id.clone()).or_insert(0);
        *count += 1;
        let id = if *count == 1 {
            base_id
        } else {
            format!("{base_id}-{}", *count)
        };

        out.push(DisplayInfo {
            id,
            name: if entry.name.trim().is_empty() {
                format!("Display {}", idx + 1)
            } else {
                entry.name
            },
            width: entry.width.max(1),
            height: entry.height.max(1),
            x: entry.x,
            y: entry.y,
            scale: 1.0,
            primary: entry.output == primary_out,
        });
    }

    if out.is_empty() {
        out.push(DisplayInfo {
            id: "x11-0".into(),
            name: "X11 Screen 0".into(),
            width: fallback_w.max(1),
            height: fallback_h.max(1),
            x: 0,
            y: 0,
            scale: 1.0,
            primary: true,
        });
    } else if !out.iter().any(|d| d.primary) {
        out[0].primary = true;
    }

    out
}

fn server_gone(e: ConnectionError) -> CaptureError {
    CaptureError::Lost(format!("the X server is gone: {e}"))
}

fn reply_error(request: &str, e: ReplyError) -> CaptureError {
    match e {
        ReplyError::ConnectionError(e) => server_gone(e),
        e => CaptureError::Unavailable(format!("X11 {request} failed: {e}")),
    }
}

/// Asks the server to announce when monitors come, go or change their mode.
fn watch_displays(conn: &RustConnection, root: u32) {
    let _ = randr::select_input(conn, root, randr::NotifyMask::SCREEN_CHANGE);
}

/// The monitors that are on. If all are off, the picture is still there and `last` stays valid.
pub fn enumerate_randr_displays(
    conn: &RustConnection,
    root: u32,
    last: &[DisplayInfo],
) -> Vec<DisplayInfo> {
    let mut entries = Vec::new();
    let mut primary_out = 0u32;

    if let Ok(cookie) = randr::get_screen_resources_current(conn, root) {
        if let Ok(res) = cookie.reply() {
            primary_out = randr::get_output_primary(conn, root)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| r.output)
                .unwrap_or(0);

            for &output in &res.outputs {
                let Ok(info) =
                    randr::get_output_info(conn, output, res.config_timestamp).map(|c| c.reply())
                else {
                    continue;
                };
                let Ok(info) = info else { continue };
                if info.crtc == 0 || info.connection != randr::Connection::CONNECTED {
                    continue;
                }
                let Ok(crtc) =
                    randr::get_crtc_info(conn, info.crtc, res.config_timestamp).map(|c| c.reply())
                else {
                    continue;
                };
                let Ok(crtc) = crtc else { continue };
                if crtc.width == 0 || crtc.height == 0 {
                    continue;
                }

                let name = String::from_utf8_lossy(&info.name).to_string();
                entries.push(RandrOutputEntry {
                    output,
                    name,
                    width: crtc.width as u32,
                    height: crtc.height as u32,
                    x: crtc.x as i32,
                    y: crtc.y as i32,
                });
            }
        }
    }

    if entries.is_empty() && !last.is_empty() {
        return last.to_vec();
    }
    let size = conn.get_geometry(root).ok().and_then(|c| c.reply().ok());
    let (width, height) = size.map_or((0, 0), |g| (g.width.into(), g.height.into()));
    finalize_randr_displays(entries, primary_out, width, height)
}

/// How long programs take to notice a change of the keymap.
const KEYMAP_SETTLES: Duration = Duration::from_millis(30);

/// How long programs that cannot be asked get for looking up the keys that were pressed.
const KEYS_ARE_READ: Duration = Duration::from_millis(250);

/// How long to wait for programs that can be asked. Those that hang do not answer.
const LONGEST_LAG: Duration = Duration::from_secs(1);

/// Pure-Rust XTest input injector via `x11rb`.
pub struct X11InputInjector {
    conn: RustConnection,
    root: u32,
    displays: Vec<DisplayInfo>,
    keymap: Keymap,
    /// The atoms `WM_PROTOCOLS` and `_NET_WM_PING`.
    ping_atoms: (u32, u32),
    /// The numbers of the last ping and of the last answer.
    pings: (u32, u32),
    motion: (Rest, Rest),
    pub(super) scroll: Scroll,
}

impl Drop for X11InputInjector {
    fn drop(&mut self) {
        for key in self.keymap.borrowed_keys() {
            let _ = self.conn.change_keyboard_mapping(1, key, 1, &[0]);
        }
        // The server ignores what a client sent just before it left. Without waiting for this reply,
        // the last key could stay down.
        let _ = self.conn.get_input_focus().map(|cookie| cookie.reply());
    }
}

fn x11_error(e: impl std::fmt::Display) -> CaptureError {
    CaptureError::Unavailable(format!("X11: {e}"))
}

fn read_keymap(conn: &RustConnection) -> Result<xproto::GetKeyboardMappingReply, CaptureError> {
    let (first, last) = (conn.setup().min_keycode, conn.setup().max_keycode);
    let count = last.saturating_sub(first).saturating_add(1);
    conn.get_keyboard_mapping(first, count)
        .map_err(x11_error)?
        .reply()
        .map_err(x11_error)
}

impl X11InputInjector {
    pub fn connect() -> Result<Self, CaptureError> {
        let (conn, screen_num) = RustConnection::connect(None)
            .map_err(|e| CaptureError::Unavailable(format!("X11 connect failed: {e}")))?;
        let screen = conn
            .setup()
            .roots
            .get(screen_num)
            .ok_or_else(|| CaptureError::Unavailable("missing X11 screen".into()))?;
        let root = screen.root;
        watch_displays(&conn, root);
        let displays = enumerate_randr_displays(&conn, root, &[]);

        let mapping = read_keymap(&conn)?;
        let keymap = Keymap::new(
            conn.setup().min_keycode,
            mapping.keysyms_per_keycode,
            mapping.keysyms,
        );

        // Verify XTest extension exists
        xtest::get_version(&conn, 2, 1)
            .map_err(|e| CaptureError::Unavailable(e.to_string()))?
            .reply()
            .map_err(|e| CaptureError::Unavailable(format!("XTest unavailable: {e}")))?;

        let atom = |name: &str| -> Result<u32, CaptureError> {
            let cookie = conn.intern_atom(false, name.as_bytes());
            Ok(cookie.map_err(x11_error)?.reply().map_err(x11_error)?.atom)
        };
        let ping_atoms = (atom("WM_PROTOCOLS")?, atom("_NET_WM_PING")?);

        Ok(Self {
            conn,
            root,
            displays,
            keymap,
            ping_atoms,
            pings: (0, 0),
            motion: Default::default(),
            scroll: Scroll::default(),
        })
    }

    pub fn set_displays(&mut self, displays: &[DisplayInfo]) {
        if !displays.is_empty() {
            self.displays = displays.to_vec();
        }
    }

    pub fn move_abs(
        &mut self,
        x: f64,
        y: f64,
        display_id: Option<&str>,
    ) -> Result<(), CaptureError> {
        self.follow_server()?;
        if let Some(id) = display_id {
            if !self.displays.iter().any(|d| d.id == id) {
                self.displays = enumerate_randr_displays(&self.conn, self.root, &self.displays);
            }
        }
        let (px, py) = map_normalized_to_desktop_px(&self.displays, display_id, x, y);
        let _ = xtest::fake_input(
            &self.conn,
            xproto::MOTION_NOTIFY_EVENT,
            0,
            x11rb::CURRENT_TIME,
            self.root,
            px as i16,
            py as i16,
            0,
        );
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn move_rel(&mut self, dx: f64, dy: f64) -> Result<(), CaptureError> {
        let (dx, dy) = (self.motion.0.add(dx), self.motion.1.add(dy));
        let _ = xtest::fake_input(
            &self.conn,
            xproto::MOTION_NOTIFY_EVENT,
            1, // detail = True -> relative
            x11rb::CURRENT_TIME,
            0,
            dx as i16,
            dy as i16,
            0,
        );
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn button(&self, btn_code: u8, down: bool) -> Result<(), CaptureError> {
        let ev = if down {
            xproto::BUTTON_PRESS_EVENT
        } else {
            xproto::BUTTON_RELEASE_EVENT
        };
        let _ = xtest::fake_input(&self.conn, ev, btn_code, x11rb::CURRENT_TIME, 0, 0, 0, 0);
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn key_by_keysym(&self, keysym: u32, down: bool) -> Result<(), CaptureError> {
        if let Some(key) = self.keymap.key_with(keysym) {
            self.key(key, down);
            let _ = self.conn.flush();
        }
        Ok(())
    }

    /// Presses or releases the key that the kernel calls `code`. Returns false if this server uses
    /// other numbers.
    pub(super) fn key_by_position(&self, code: u16, down: bool) -> bool {
        let key = self.keymap.key_at(code);
        if let Some(key) = key {
            self.key(key, down);
            let _ = self.conn.flush();
        }
        key.is_some()
    }

    fn key(&self, key: u8, down: bool) {
        let ev = if down {
            xproto::KEY_PRESS_EVENT
        } else {
            xproto::KEY_RELEASE_EVENT
        };
        let _ = xtest::fake_input(&self.conn, ev, key, x11rb::CURRENT_TIME, 0, 0, 0, 0);
    }

    pub(super) fn right_alt_is_altgr(&mut self) -> bool {
        self.follow_server().is_ok() && self.keymap.right_alt_is_altgr()
    }

    /// Reads the keymap and the displays again if the server announced a change. Returns the displays
    /// if they may be new.
    pub(super) fn follow_server(&mut self) -> Result<Option<&[DisplayInfo]>, CaptureError> {
        let (mut new_keymap, mut new_displays) = (false, false);
        while let Some(event) = self.conn.poll_for_event().map_err(x11_error)? {
            new_keymap |= matches!(event, Event::MappingNotify(_));
            new_displays |= matches!(event, Event::RandrScreenChangeNotify(_));
            if let Event::ClientMessage(message) = event {
                let [protocol, number, ..] = message.data.as_data32();
                if (message.type_, protocol) == self.ping_atoms {
                    self.pings.1 = number;
                }
            }
        }
        if new_keymap {
            let mapping = read_keymap(&self.conn)?;
            self.keymap
                .update(mapping.keysyms_per_keycode, mapping.keysyms);
        }
        if new_displays {
            self.displays = enumerate_randr_displays(&self.conn, self.root, &self.displays);
        }
        Ok(new_displays.then_some(&self.displays[..]))
    }

    /// Types any text. Unused keys stand in for characters that are not on the keyboard.
    pub(super) fn type_text(&mut self, text: &str) -> Result<(), CaptureError> {
        self.follow_server()?;
        // Bit 1 is Caps Lock, bits 13 and 14 are the active layout.
        let pointer = self.conn.query_pointer(self.root).map_err(x11_error)?;
        let state = u16::from(pointer.reply().map_err(x11_error)?.mask);
        let caps_lock = state & 2 != 0;
        let layout = usize::from(state >> 13 & 3);

        let mut presses: Vec<Press> = Vec::new();
        let mut new_keys = false;
        let mut patience = LONGEST_LAG;
        for symbol in text.replace("\r\n", "\n").chars().filter_map(symbol_of) {
            if let Some(press) = self.keymap.press_for(symbol, layout, caps_lock) {
                self.keymap.needed(press.0);
                presses.push(press);
                continue;
            }
            let key = loop {
                match self.keymap.borrow_key(symbol, Instant::now()) {
                    Ok(key) => break key,
                    Err(NoKey::Unread) => self.wait_until_read(&mut patience)?,
                    Err(NoKey::Unpressed) if presses.is_empty() => {
                        return Err(CaptureError::Unavailable("X11: no unused key".into()));
                    }
                    Err(NoKey::Unpressed) => {
                        self.press_all(&presses, new_keys)?;
                        presses.clear();
                        new_keys = false;
                    }
                }
            };
            // The same symbol on both levels, so that neither Shift nor Caps Lock matters.
            self.conn
                .change_keyboard_mapping(1, key, 2, &[symbol, symbol])
                .map_err(x11_error)?;
            presses.push((key, false));
            new_keys = true;
        }
        self.press_all(&presses, new_keys)
    }

    /// Waits until the program in front has looked up what the keys mean that were pressed. A program
    /// that is behind would otherwise see the symbols that they get next.
    fn wait_until_read(&mut self, patience: &mut Duration) -> Result<(), CaptureError> {
        // Input methods may read them too.
        std::thread::sleep(KEYMAP_SETTLES);
        if let Some(window) = self.window_to_ping() {
            // The answer goes to the root window. Programs give it when they get to the ping, which is
            // after everything that was sent before.
            let listen = |mask| ChangeWindowAttributesAux::new().event_mask(mask);
            let number = self.pings.0 % 0xffff + 1;
            self.pings.0 = number;
            let data = [self.ping_atoms.1, number, window, 0, 0];
            let ping = ClientMessageEvent::new(32, window, self.ping_atoms.0, data);
            self.conn
                .change_window_attributes(self.root, &listen(EventMask::SUBSTRUCTURE_NOTIFY))
                .map_err(x11_error)?;
            self.conn
                .send_event(false, window, EventMask::NO_EVENT, ping)
                .map_err(x11_error)?;
            self.conn.flush().map_err(x11_error)?;
            let give_up = Instant::now() + *patience;
            while self.pings.1 != number {
                if Instant::now() >= give_up {
                    *patience = Duration::ZERO;
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
                self.follow_server()?;
            }
            self.conn
                .change_window_attributes(self.root, &listen(EventMask::NO_EVENT))
                .map_err(x11_error)?;
        } else {
            std::thread::sleep(KEYS_ARE_READ);
        }
        self.keymap.read(Instant::now());
        Ok(())
    }

    /// The window that gets the keys, if its program answers pings.
    fn window_to_ping(&self) -> Option<u32> {
        let mut window = self.conn.get_input_focus().ok()?.reply().ok()?.focus;
        // 0 means none, and 1 the one below the pointer.
        while window > 1 && window != self.root {
            let (protocols, ping) = self.ping_atoms;
            let list = self
                .conn
                .get_property(false, window, protocols, AtomEnum::ATOM, 0, 32);
            let list = list.ok()?.reply().ok()?;
            let mut list = list.value32().into_iter().flatten();
            if list.any(|protocol| protocol == ping) {
                return Some(window);
            }
            window = self.conn.query_tree(window).ok()?.reply().ok()?.parent;
        }
        None
    }

    fn press_all(&mut self, presses: &[Press], new_keys: bool) -> Result<(), CaptureError> {
        const SHIFT_L: u32 = 0xffe1;
        if new_keys {
            // The reply shows that the server has the new keymap. Programs get it a bit later.
            let cookie = self.conn.get_input_focus().map_err(x11_error)?;
            cookie.reply().map_err(x11_error)?;
            std::thread::sleep(KEYMAP_SETTLES);
        }
        let shift = self.keymap.key_with(SHIFT_L);
        for &(key, shifted) in presses {
            let shift = shift.filter(|_| shifted);
            if let Some(shift) = shift {
                self.key(shift, true);
            }
            self.key(key, true);
            self.key(key, false);
            if let Some(shift) = shift {
                self.key(shift, false);
            }
        }
        self.keymap.pressed(Instant::now() + LONGEST_LAG);
        self.conn.flush().map_err(x11_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn randr_primary_and_stable_ids_do_not_duplicate_primary() {
        let entries = vec![
            RandrOutputEntry {
                output: 101,
                name: "DP-1".into(),
                width: 1920,
                height: 1080,
                x: 0,
                y: 0,
            },
            RandrOutputEntry {
                output: 102,
                name: "HDMI-1".into(),
                width: 2560,
                height: 1440,
                x: 1920,
                y: 0,
            },
            RandrOutputEntry {
                output: 103,
                name: "HDMI-1".into(),
                width: 1280,
                height: 720,
                x: 4480,
                y: 0,
            },
        ];

        // Output 102 is primary; output 101 must NOT also be marked primary!
        let displays = finalize_randr_displays(entries.clone(), 102, 1280, 720);
        assert_eq!(displays.len(), 3);
        assert_eq!(displays[0].id, "x11-DP-1");
        assert!(!displays[0].primary);
        assert_eq!(displays[1].id, "x11-HDMI-1");
        assert!(displays[1].primary);
        assert_eq!(displays[2].id, "x11-HDMI-1-2");
        assert!(!displays[2].primary);

        // If no output matches primary_out, fallback marks index 0 as primary.
        let fallback_primary = finalize_randr_displays(entries, 999, 1280, 720);
        assert_eq!(fallback_primary.iter().filter(|d| d.primary).count(), 1);
        assert!(fallback_primary[0].primary);
    }
}
