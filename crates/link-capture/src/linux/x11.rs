//! Pure-Rust X11 RandR multi-monitor enumeration, GetImage screen capture, and XTest input.

use std::time::{SystemTime, UNIX_EPOCH};

use link_protocol::DisplayInfo;
use x11rb::connection::Connection;
use x11rb::protocol::randr;
use x11rb::protocol::xproto::{self, ConnectionExt as _, ImageFormat};
use x11rb::protocol::xtest;
use x11rb::rust_connection::RustConnection;

use crate::{CaptureError, PixelFormat, RawFrame, ScreenCapturer};

/// Captures X11 or Xwayland monitors via `x11rb`.
pub struct X11Capturer {
    conn: RustConnection,
    root: u32,
    displays: Vec<DisplayInfo>,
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
        Ok(Self {
            conn,
            root,
            displays,
        })
    }
}

impl ScreenCapturer for X11Capturer {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.displays.clone()
    }

    fn capture_frame(&mut self, display_id: Option<&str>) -> Result<RawFrame, CaptureError> {
        let disp = match display_id {
            Some(id) => self
                .displays
                .iter()
                .find(|d| d.id == id)
                .ok_or_else(|| CaptureError::InvalidDisplay(id.to_string()))?,
            None => &self.displays[0],
        };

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

        let mut data = reply.data;
        let expected = (disp.width * disp.height * 4) as usize;
        if data.len() < expected {
            return Err(CaptureError::Unavailable(format!(
                "short X11 image buffer: {} < {}",
                data.len(),
                expected
            )));
        }
        data.truncate(expected);

        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        Ok(RawFrame {
            width: disp.width,
            height: disp.height,
            stride: disp.width * 4,
            format: PixelFormat::Bgra,
            data,
            timestamp_ms,
        })
    }

    fn backend_name(&self) -> &'static str {
        "x11"
    }
}

pub fn enumerate_randr_displays(
    conn: &RustConnection,
    root: u32,
    fallback_w: u32,
    fallback_h: u32,
) -> Vec<DisplayInfo> {
    let mut out = Vec::new();
    if let Ok(cookie) = randr::get_screen_resources_current(conn, root) {
        if let Ok(res) = cookie.reply() {
            let primary_out = randr::get_output_primary(conn, root)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| r.output)
                .unwrap_or(0);

            for (idx, &output) in res.outputs.iter().enumerate() {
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
                out.push(DisplayInfo {
                    id: format!("x11-{idx}"),
                    name: if name.is_empty() {
                        format!("Display {}", idx + 1)
                    } else {
                        name
                    },
                    width: crtc.width as u32,
                    height: crtc.height as u32,
                    x: crtc.x as i32,
                    y: crtc.y as i32,
                    scale: 1.0,
                    primary: output == primary_out || out.is_empty(),
                });
            }
        }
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
    }
    out
}

/// Pure-Rust XTest input injector via `x11rb`.
pub struct X11InputInjector {
    conn: RustConnection,
    root: u32,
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
        let displays = enumerate_randr_displays(
            &conn,
            root,
            screen.width_in_pixels as u32,
            screen.height_in_pixels as u32,
        );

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
            displays,
            min_keycode: min_kc,
            keysyms_per_keycode: mapping.keysyms_per_keycode,
            keysyms: mapping.keysyms,
        })
    }

    pub fn move_abs(&self, x: f64, y: f64, display_id: Option<&str>) -> Result<(), CaptureError> {
        let disp = display_id
            .and_then(|id| self.displays.iter().find(|d| d.id == id))
            .unwrap_or(&self.displays[0]);
        let px = disp.x + ((x.clamp(0.0, 1.0) * disp.width as f64).round() as i32);
        let py = disp.y + ((y.clamp(0.0, 1.0) * disp.height as f64).round() as i32);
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
