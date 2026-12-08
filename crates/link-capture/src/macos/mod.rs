//! macOS CoreGraphics screen capture, CGEvent input injection, and pbcopy/pbpaste clipboard.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use core_graphics::display::{CGDisplay, CGPoint};
use core_graphics::event::{
    CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGKeyCode, CGMouseButton,
    ScrollEventUnit,
};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use link_protocol::{DisplayInfo, InputEvent, MouseBtn, OsKind};

use crate::displays::select_display;
use crate::encoder::probe_ffmpeg_and_hw_encoders;
use crate::{
    command_exists, fast_frame_hash, CaptureError, CaptureStatus, ClipboardProvider, DirtyRect,
    DoctorReport, InputInjector, PixelFormat, RawFrame, ScreenCapturer,
};

pub struct MacOsCapturer {
    displays: Vec<DisplayInfo>,
    last_display_id: Option<String>,
    last_hash: Option<u64>,
    frame_seq: u64,
}

impl MacOsCapturer {
    pub fn connect() -> Result<Self, CaptureError> {
        let displays = enumerate_displays()?;
        Ok(Self {
            displays,
            last_display_id: None,
            last_hash: None,
            frame_seq: 0,
        })
    }
}

fn enumerate_displays() -> Result<Vec<DisplayInfo>, CaptureError> {
    let ids = CGDisplay::active_displays().map_err(|e| {
        CaptureError::Unavailable(format!("CGDisplay::active_displays failed: {e}"))
    })?;
    let mut out = Vec::with_capacity(ids.len());
    for (idx, id) in ids.into_iter().enumerate() {
        let disp = CGDisplay::new(id);
        let bounds = disp.bounds();
        let scale = disp
            .display_mode()
            .map(|mode| {
                let logical_w = mode.width().max(1);
                (mode.pixel_width() as f32 / logical_w as f32).max(1.0)
            })
            .unwrap_or(1.0);
        out.push(DisplayInfo {
            id: id.to_string(),
            name: if disp.is_main() {
                format!(
                    "Main Display ({}x{})",
                    bounds.size.width as u32, bounds.size.height as u32
                )
            } else {
                format!(
                    "Display {} ({}x{})",
                    idx + 1,
                    bounds.size.width as u32,
                    bounds.size.height as u32
                )
            },
            width: bounds.size.width.max(1.0) as u32,
            height: bounds.size.height.max(1.0) as u32,
            x: bounds.origin.x as i32,
            y: bounds.origin.y as i32,
            scale,
            primary: disp.is_main(),
        });
    }
    if out.is_empty() {
        return Err(CaptureError::Unavailable(
            "no active macOS displays found".into(),
        ));
    }
    if !out.iter().any(|d| d.primary) {
        out[0].primary = true;
    }
    Ok(out)
}

impl ScreenCapturer for MacOsCapturer {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.displays.clone()
    }

    fn refresh_displays(&mut self) -> Vec<DisplayInfo> {
        if let Ok(ds) = enumerate_displays() {
            self.displays = ds;
        }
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
        let disp_info = match display_id {
            Some(id) => self
                .displays
                .iter()
                .find(|d| d.id == id)
                .cloned()
                .ok_or_else(|| CaptureError::InvalidDisplay(id.to_string()))?,
            None => select_display(&self.displays, None)
                .cloned()
                .ok_or_else(|| CaptureError::Unavailable("no macOS displays found".into()))?,
        };

        let cg_id: u32 = disp_info
            .id
            .parse()
            .map_err(|_| CaptureError::InvalidDisplay(disp_info.id.clone()))?;
        let image = CGDisplay::new(cg_id).image().ok_or_else(|| {
            CaptureError::PermissionDenied(
                "CGDisplayCreateImage returned null (grant Screen Recording permission in System Settings)"
                    .into(),
            )
        })?;

        let width = image.width() as u32;
        let height = image.height() as u32;
        let stride = image.bytes_per_row() as u32;
        let data_ref = image.data();
        let bytes = data_ref.bytes();

        let prev_ready = !out.data.is_empty()
            && out.width == width
            && out.height == height
            && out.stride == stride
            && self.last_display_id.as_deref() == Some(disp_info.id.as_str());

        out.data.resize(bytes.len(), 0);
        out.data.copy_from_slice(bytes);

        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        out.width = width;
        out.height = height;
        out.stride = stride;
        out.format = PixelFormat::Bgra;
        out.timestamp_ms = timestamp_ms;

        let new_hash = fast_frame_hash(out);
        if prev_ready && self.last_hash == Some(new_hash) {
            return Ok(CaptureStatus::Unchanged);
        }

        self.last_display_id = Some(disp_info.id);
        self.last_hash = Some(new_hash);
        self.frame_seq = self.frame_seq.wrapping_add(1).max(1);

        Ok(CaptureStatus::Captured {
            dirty_rects: vec![DirtyRect {
                x: 0,
                y: 0,
                width,
                height,
            }],
            frame_seq: self.frame_seq,
        })
    }

    fn backend_name(&self) -> &'static str {
        "macos-coregraphics"
    }
}

pub struct MacOsInputInjector {
    displays: Vec<DisplayInfo>,
    last_point: CGPoint,
}

impl MacOsInputInjector {
    pub fn new() -> Self {
        let displays = enumerate_displays().unwrap_or_default();
        let last_point = CGPoint::new(100.0, 100.0);
        Self {
            displays,
            last_point,
        }
    }

    fn event_source() -> Result<CGEventSource, CaptureError> {
        CGEventSource::new(CGEventSourceStateID::HIDSystemState)
            .map_err(|_| CaptureError::Unavailable("CGEventSourceCreate failed".into()))
    }
}

impl Default for MacOsInputInjector {
    fn default() -> Self {
        Self::new()
    }
}

impl InputInjector for MacOsInputInjector {
    fn update_displays(&mut self, displays: &[DisplayInfo]) {
        if !displays.is_empty() {
            self.displays = displays.to_vec();
        }
    }

    fn inject(&mut self, event: &InputEvent) -> Result<(), CaptureError> {
        let src = Self::event_source()?;
        match event {
            InputEvent::MouseMoveAbs { x, y, display_id } => {
                if let Some(id) = display_id.as_deref() {
                    if !self.displays.iter().any(|d| d.id == id) {
                        if let Ok(refreshed) = enumerate_displays() {
                            self.displays = refreshed;
                        }
                    }
                }
                let disp = select_display(&self.displays, display_id.as_deref())
                    .or_else(|| select_display(&self.displays, None));
                let cx = if x.is_finite() {
                    x.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let cy = if y.is_finite() {
                    y.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let (gx, gy) = if let Some(d) = disp {
                    (
                        d.x as f64 + cx * d.width.saturating_sub(1) as f64,
                        d.y as f64 + cy * d.height.saturating_sub(1) as f64,
                    )
                } else {
                    (cx * 1919.0, cy * 1079.0)
                };
                self.last_point = CGPoint::new(gx, gy);
                if let Ok(ev) = CGEvent::new_mouse_event(
                    src,
                    CGEventType::MouseMoved,
                    self.last_point,
                    CGMouseButton::Left,
                ) {
                    ev.post(CGEventTapLocation::HID);
                }
            }
            InputEvent::MouseMoveRel { dx, dy } => {
                self.last_point = CGPoint::new(self.last_point.x + dx, self.last_point.y + dy);
                if let Ok(ev) = CGEvent::new_mouse_event(
                    src,
                    CGEventType::MouseMoved,
                    self.last_point,
                    CGMouseButton::Left,
                ) {
                    ev.post(CGEventTapLocation::HID);
                }
            }
            InputEvent::MouseButton { button, down } => {
                let (etype, mbtn) = match (button, *down) {
                    (MouseBtn::Left, true) => (CGEventType::LeftMouseDown, CGMouseButton::Left),
                    (MouseBtn::Left, false) => (CGEventType::LeftMouseUp, CGMouseButton::Left),
                    (MouseBtn::Right, true) => (CGEventType::RightMouseDown, CGMouseButton::Right),
                    (MouseBtn::Right, false) => (CGEventType::RightMouseUp, CGMouseButton::Right),
                    (MouseBtn::Middle, true) => {
                        (CGEventType::OtherMouseDown, CGMouseButton::Center)
                    }
                    (MouseBtn::Middle, false) => (CGEventType::OtherMouseUp, CGMouseButton::Center),
                };
                if let Ok(ev) = CGEvent::new_mouse_event(src, etype, self.last_point, mbtn) {
                    ev.post(CGEventTapLocation::HID);
                }
            }
            InputEvent::MouseScroll { dx, dy } => {
                if let Ok(ev) = CGEvent::new_scroll_event(
                    src,
                    ScrollEventUnit::PIXEL,
                    2,
                    (-*dy).round() as i32,
                    (-*dx).round() as i32,
                    0,
                ) {
                    ev.post(CGEventTapLocation::HID);
                }
            }
            InputEvent::Key {
                code,
                down,
                modifiers,
                ..
            } => {
                if let Some(vk) = web_code_to_macos_vk(code) {
                    if let Ok(ev) = CGEvent::new_keyboard_event(src, vk, *down) {
                        let mut flags = CGEventFlags::empty();
                        if modifiers.shift {
                            flags |= CGEventFlags::CGEventFlagShift;
                        }
                        if modifiers.ctrl {
                            flags |= CGEventFlags::CGEventFlagControl;
                        }
                        if modifiers.alt {
                            flags |= CGEventFlags::CGEventFlagAlternate;
                        }
                        if modifiers.meta {
                            flags |= CGEventFlags::CGEventFlagCommand;
                        }
                        ev.set_flags(flags);
                        ev.post(CGEventTapLocation::HID);
                    }
                }
            }
            InputEvent::ImeToggle => {
                // macOS JIS/Korean toggle: Control + Space (fallback) and keycode 0x68 (Kana/Eisu)
                if let Ok(ev_down) = CGEvent::new_keyboard_event(src.clone(), 0x31, true) {
                    ev_down.set_flags(CGEventFlags::CGEventFlagControl);
                    ev_down.post(CGEventTapLocation::HID);
                }
                if let Ok(ev_up) = CGEvent::new_keyboard_event(src, 0x31, false) {
                    ev_up.post(CGEventTapLocation::HID);
                }
            }
            InputEvent::Text { .. } => {}
        }
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "macos-cgevent"
    }
}

pub struct MacOsClipboard;

impl ClipboardProvider for MacOsClipboard {
    fn get_text(&self) -> Result<String, CaptureError> {
        let out = Command::new("pbpaste").output()?;
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn set_text(&self, text: &str) -> Result<(), CaptureError> {
        let mut child = Command::new("pbcopy").stdin(Stdio::piped()).spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes())?;
        }
        let _ = child.wait();
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "macos-pbcopy"
    }
}

pub fn create_capturer() -> Result<Box<dyn ScreenCapturer>, CaptureError> {
    Ok(Box::new(MacOsCapturer::connect()?))
}

pub fn create_input_injector() -> Box<dyn InputInjector> {
    Box::new(MacOsInputInjector::new())
}

pub fn create_clipboard() -> Arc<dyn ClipboardProvider> {
    Arc::new(MacOsClipboard)
}

pub fn diagnose_system() -> DoctorReport {
    let displays_ok = enumerate_displays().is_ok();
    let pb_ok = command_exists("pbcopy") && command_exists("pbpaste");
    let (ffmpeg_available, hw_encoders) = probe_ffmpeg_and_hw_encoders();
    DoctorReport {
        os: OsKind::MacOs,
        session_type: "Aqua / Quartz".into(),
        capture_backend: "macos-coregraphics".into(),
        input_backend: "macos-cgevent".into(),
        audio_backend: "none (install BlackHole/ffmpeg for loopback)".into(),
        clipboard_backend: if pb_ok { "macos-pbcopy".into() } else { "none".into() },
        ffmpeg_available,
        hw_encoders,
        checks: vec![
            ("CoreGraphics Display Enumeration".into(), displays_ok, "CGDisplay::active_displays".into()),
            ("macOS Clipboard (pbcopy/pbpaste)".into(), pb_ok, "pbcopy / pbpaste".into()),
        ],
        hints: vec![
            "Grant Screen Recording & Accessibility permissions in System Settings -> Privacy & Security."
                .into(),
        ],
    }
}

fn web_code_to_macos_vk(code: &str) -> Option<CGKeyCode> {
    Some(match code {
        "KeyA" => 0x00,
        "KeyS" => 0x01,
        "KeyD" => 0x02,
        "KeyF" => 0x03,
        "KeyH" => 0x04,
        "KeyG" => 0x05,
        "KeyZ" => 0x06,
        "KeyX" => 0x07,
        "KeyC" => 0x08,
        "KeyV" => 0x09,
        "KeyB" => 0x0B,
        "KeyQ" => 0x0C,
        "KeyW" => 0x0D,
        "KeyE" => 0x0E,
        "KeyR" => 0x0F,
        "KeyY" => 0x10,
        "KeyT" => 0x11,
        "Digit1" => 0x12,
        "Digit2" => 0x13,
        "Digit3" => 0x14,
        "Digit4" => 0x15,
        "Digit6" => 0x16,
        "Digit5" => 0x17,
        "Equal" => 0x18,
        "Digit9" => 0x19,
        "Digit7" => 0x1A,
        "Minus" => 0x1B,
        "Digit8" => 0x1C,
        "Digit0" => 0x1D,
        "BracketRight" => 0x1E,
        "KeyO" => 0x1F,
        "KeyU" => 0x20,
        "BracketLeft" => 0x21,
        "KeyI" => 0x22,
        "KeyP" => 0x23,
        "Enter" | "NumpadEnter" => 0x24,
        "KeyL" => 0x25,
        "KeyJ" => 0x26,
        "Quote" => 0x27,
        "KeyK" => 0x28,
        "Semicolon" => 0x29,
        "Backslash" => 0x2A,
        "Comma" => 0x2B,
        "Slash" => 0x2C,
        "KeyN" => 0x2D,
        "KeyM" => 0x2E,
        "Period" => 0x2F,
        "Tab" => 0x30,
        "Space" => 0x31,
        "Backquote" => 0x32,
        "Backspace" => 0x33,
        "Escape" => 0x35,
        "MetaRight" => 0x36,
        "MetaLeft" => 0x37,
        "ShiftLeft" => 0x38,
        "CapsLock" => 0x39,
        "AltLeft" => 0x3A,
        "ControlLeft" => 0x3B,
        "ShiftRight" => 0x3C,
        "AltRight" => 0x3D,
        "ControlRight" => 0x3E,
        "F1" => 0x7A,
        "F2" => 0x78,
        "F3" => 0x63,
        "F4" => 0x76,
        "F5" => 0x60,
        "F6" => 0x61,
        "F7" => 0x62,
        "F8" => 0x64,
        "F9" => 0x65,
        "F10" => 0x6D,
        "F11" => 0x67,
        "F12" => 0x6F,
        "Delete" => 0x75,
        "Home" => 0x73,
        "End" => 0x77,
        "PageUp" => 0x74,
        "PageDown" => 0x79,
        "ArrowLeft" => 0x7B,
        "ArrowRight" => 0x7C,
        "ArrowDown" => 0x7D,
        "ArrowUp" => 0x7E,
        _ => return None,
    })
}
