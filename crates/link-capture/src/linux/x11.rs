//! Pure-Rust X11 RandR multi-monitor enumeration, MIT-SHM / GetImage screen capture, and XTest input.

use std::collections::HashMap;
use std::ptr::copy_nonoverlapping;
use std::time::{SystemTime, UNIX_EPOCH};

use link_protocol::DisplayInfo;
use x11rb::connection::Connection;
use x11rb::protocol::randr;
use x11rb::protocol::shm;
use x11rb::protocol::xproto::{self, ConnectionExt as _, ImageFormat};
use x11rb::protocol::xtest;
use x11rb::rust_connection::RustConnection;

use crate::displays::{map_normalized_to_desktop_px, select_display};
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
    fallback_w: u32,
    fallback_h: u32,
    displays: Vec<DisplayInfo>,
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
        let fallback_w = screen.width_in_pixels as u32;
        let fallback_h = screen.height_in_pixels as u32;

        let displays = enumerate_randr_displays(&conn, root, fallback_w, fallback_h);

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
            fallback_w,
            fallback_h,
            displays,
            shm_supported,
            shm_buf,
            last_display_id: None,
            last_hash: None,
            frame_seq: 0,
        })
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
        .map_err(|e| CaptureError::Unavailable(format!("X11 shm_get_image failed: {e}")))?
        .reply()
        .map_err(|e| CaptureError::Unavailable(format!("X11 shm_get_image reply failed: {e}")))?;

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
            .map_err(|e| CaptureError::Unavailable(format!("X11 get_image failed: {e}")))?
            .reply()
            .map_err(|e| CaptureError::Unavailable(format!("X11 get_image reply failed: {e}")))?;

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
        self.displays =
            enumerate_randr_displays(&self.conn, self.root, self.fallback_w, self.fallback_h);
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

        if self.shm_supported {
            if let Err(e) = self.capture_via_shm(&disp, out) {
                tracing::warn!("X11 MIT-SHM capture failed ({e}); falling back to GetImage");
                self.shm_supported = false;
                if let Some(old) = self.shm_buf.take() {
                    let _ = shm::detach(&self.conn, old.seg);
                }
                self.capture_via_get_image(&disp, out)?;
            }
        } else {
            self.capture_via_get_image(&disp, out)?;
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

pub fn enumerate_randr_displays(
    conn: &RustConnection,
    root: u32,
    fallback_w: u32,
    fallback_h: u32,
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

    finalize_randr_displays(entries, primary_out, fallback_w, fallback_h)
}

/// Pure-Rust XTest input injector via `x11rb`.
pub struct X11InputInjector {
    conn: RustConnection,
    root: u32,
    fallback_w: u32,
    fallback_h: u32,
    displays: Vec<DisplayInfo>,
    min_keycode: u8,
    keysyms_per_keycode: u8,
    keysyms: Vec<u32>,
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
        let fallback_w = screen.width_in_pixels as u32;
        let fallback_h = screen.height_in_pixels as u32;
        let displays = enumerate_randr_displays(&conn, root, fallback_w, fallback_h);

        let min_kc = conn.setup().min_keycode;
        let max_kc = conn.setup().max_keycode;
        let count = max_kc.saturating_sub(min_kc).saturating_add(1);
        let mapping = conn
            .get_keyboard_mapping(min_kc, count)
            .map_err(|e| CaptureError::Unavailable(e.to_string()))?
            .reply()
            .map_err(|e| CaptureError::Unavailable(e.to_string()))?;

        // Verify XTest extension exists
        xtest::get_version(&conn, 2, 1)
            .map_err(|e| CaptureError::Unavailable(e.to_string()))?
            .reply()
            .map_err(|e| CaptureError::Unavailable(format!("XTest unavailable: {e}")))?;

        Ok(Self {
            conn,
            root,
            fallback_w,
            fallback_h,
            displays,
            min_keycode: min_kc,
            keysyms_per_keycode: mapping.keysyms_per_keycode,
            keysyms: mapping.keysyms,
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
        if let Some(id) = display_id {
            if !self.displays.iter().any(|d| d.id == id) {
                self.displays = enumerate_randr_displays(
                    &self.conn,
                    self.root,
                    self.fallback_w,
                    self.fallback_h,
                );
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

    pub fn move_rel(&self, dx: f64, dy: f64) -> Result<(), CaptureError> {
        let _ = xtest::fake_input(
            &self.conn,
            xproto::MOTION_NOTIFY_EVENT,
            1, // detail = True -> relative
            x11rb::CURRENT_TIME,
            0,
            dx.round() as i16,
            dy.round() as i16,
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
        if let Some(kc) = self.lookup_keycode(keysym) {
            let ev = if down {
                xproto::KEY_PRESS_EVENT
            } else {
                xproto::KEY_RELEASE_EVENT
            };
            let _ = xtest::fake_input(&self.conn, ev, kc, x11rb::CURRENT_TIME, 0, 0, 0, 0);
            let _ = self.conn.flush();
        }
        Ok(())
    }

    fn lookup_keycode(&self, target_keysym: u32) -> Option<u8> {
        let per = self.keysyms_per_keycode as usize;
        if per == 0 {
            return None;
        }
        for (i, chunk) in self.keysyms.chunks(per).enumerate() {
            if chunk.iter().take(2).any(|&ks| ks == target_keysym) {
                return Some(self.min_keycode.saturating_add(i as u8));
            }
        }
        None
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
