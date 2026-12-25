//! macOS CoreGraphics screen capture, CGEvent input injection, and pbcopy/pbpaste clipboard.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use core_graphics::display::{CGDisplay, CGPoint};
use core_graphics::event::{
    CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGKeyCode, CGMouseButton, EventField,
    KeyCode, ScrollEventUnit,
};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use link_protocol::{CaptureState, DisplayInfo, InputEvent, MouseBtn, OsKind};

use crate::displays::select_display;
use crate::encoder::probe_ffmpeg_and_hw_encoders;
use crate::mac_input::{
    keep_on_displays, split_text, web_code_to_macos_vk, Click, Clicks, Modifiers, Typed,
};
use crate::motion::Rest;
use crate::{
    command_exists, fast_frame_hash, CaptureError, CaptureStatus, ClipboardProvider, DirtyRect,
    DoctorReport, InputInjector, PixelFormat, RawFrame, ScreenCapturer, SetupProgress, CLIPBOARD,
    MOUSE_AND_KEYBOARD, SCREEN, SOUND,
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
                "Main Display".into()
            } else {
                format!("Display {}", idx + 1)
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
            match CGDisplay::active_displays() {
                Ok(ids) if !ids.contains(&cg_id) => CaptureError::InvalidDisplay(disp_info.id.clone()),
                _ => CaptureError::PermissionDenied(
                    "CGDisplayCreateImage returned null (grant Screen Recording permission in System Settings)"
                        .into(),
                ),
            }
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
    displays_read: Instant,
    last_point: CGPoint,
    clicks: Clicks,
    modifiers: Modifiers,
    scroll: (Rest, Rest),
}

impl MacOsInputInjector {
    pub fn new() -> Self {
        // The pointer is where the last user left it.
        let last_point = Self::event_source()
            .ok()
            .and_then(|src| CGEvent::new(src).ok())
            .map_or(CGPoint::new(100.0, 100.0), |ev| ev.location());
        Self {
            displays: enumerate_displays().unwrap_or_default(),
            displays_read: Instant::now(),
            last_point,
            clicks: Clicks::default(),
            modifiers: Modifiers::default(),
            scroll: Default::default(),
        }
    }

    fn event_source() -> Result<CGEventSource, CaptureError> {
        CGEventSource::new(CGEventSourceStateID::HIDSystemState)
            .map_err(|_| CaptureError::Unavailable("CGEventSourceCreate failed".into()))
    }

    /// The modifiers as flags for an event. Without them, macOS adds the flags of an earlier event.
    fn modifier_flags(&self) -> CGEventFlags {
        let now = self.modifiers.now();
        let mut flags = CGEventFlags::empty();
        flags.set(CGEventFlags::CGEventFlagShift, now.shift);
        flags.set(CGEventFlags::CGEventFlagControl, now.ctrl);
        flags.set(CGEventFlags::CGEventFlagAlternate, now.alt);
        flags.set(CGEventFlags::CGEventFlagCommand, now.meta);
        flags
    }

    fn post_mouse(
        &self,
        kind: CGEventType,
        button: CGMouseButton,
        click: Option<Click>,
        moved: Option<(f64, f64)>,
    ) -> Result<(), CaptureError> {
        let src = Self::event_source()?;
        if let Ok(ev) = CGEvent::new_mouse_event(src, kind, self.last_point, button) {
            if let Some(click) = click {
                ev.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, click.count);
                ev.set_integer_value_field(EventField::MOUSE_EVENT_NUMBER, click.number);
            }
            if let Some((dx, dy)) = moved {
                // Programs that hide the pointer look at the distance only.
                ev.set_integer_value_field(EventField::MOUSE_EVENT_DELTA_X, dx.round() as i64);
                ev.set_integer_value_field(EventField::MOUSE_EVENT_DELTA_Y, dy.round() as i64);
            }
            ev.set_flags(self.modifier_flags());
            ev.post(CGEventTapLocation::HID);
        }
        Ok(())
    }

    /// Tells the system that the pointer is at `last_point` now.
    fn post_move(&self, moved: Option<(f64, f64)>) -> Result<(), CaptureError> {
        let drag = self.clicks.dragging();
        let (kind, button) = match drag.map(|click| click.button) {
            None => (CGEventType::MouseMoved, CGMouseButton::Left),
            Some(MouseBtn::Left) => (CGEventType::LeftMouseDragged, CGMouseButton::Left),
            Some(MouseBtn::Right) => (CGEventType::RightMouseDragged, CGMouseButton::Right),
            Some(MouseBtn::Middle) => (CGEventType::OtherMouseDragged, CGMouseButton::Center),
        };
        self.post_mouse(kind, button, drag, moved)
    }

    /// Presses and releases a key that types `text`, or what the key stands for if that is empty.
    fn type_key(&self, key: CGKeyCode, text: &str) -> Result<(), CaptureError> {
        for down in [true, false] {
            if let Ok(ev) = CGEvent::new_keyboard_event(Self::event_source()?, key, down) {
                if !text.is_empty() {
                    ev.set_string(text);
                }
                ev.set_flags(CGEventFlags::empty());
                ev.post(CGEventTapLocation::HID);
            }
        }
        Ok(())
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
        match event {
            InputEvent::MouseMoveAbs { x, y, display_id } => {
                let unknown = display_id
                    .as_deref()
                    .is_some_and(|id| !self.displays.iter().any(|d| d.id == id));
                // Their places may change while a viewer is connected.
                if unknown || self.displays_read.elapsed() >= Duration::from_secs(1) {
                    if let Ok(displays) = enumerate_displays() {
                        self.displays = displays;
                    }
                    self.displays_read = Instant::now();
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
                self.post_move(None)?;
            }
            InputEvent::MouseMoveRel { dx, dy } => {
                if !(dx.is_finite() && dy.is_finite()) {
                    return Ok(());
                }
                let to = (self.last_point.x + dx, self.last_point.y + dy);
                let (x, y) = keep_on_displays(&self.displays, to);
                self.last_point = CGPoint::new(x, y);
                self.post_move(Some((*dx, *dy)))?;
            }
            InputEvent::MouseButton { button, down } => {
                let click = if *down {
                    let at = (self.last_point.x, self.last_point.y);
                    self.clicks.press(*button, at, Instant::now())
                } else {
                    self.clicks.release(*button)
                };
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
                self.post_mouse(etype, mbtn, Some(click), None)?;
            }
            InputEvent::MouseScroll { dx, dy } => {
                let (x, y) = (self.scroll.0.add(-dx), self.scroll.1.add(-dy));
                if (x, y) == (0, 0) {
                    return Ok(());
                }
                let src = Self::event_source()?;
                if let Ok(ev) = CGEvent::new_scroll_event(src, ScrollEventUnit::PIXEL, 2, y, x, 0) {
                    ev.set_flags(self.modifier_flags());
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
                    self.modifiers.on_key(vk, *down, *modifiers);
                    if let Ok(ev) = CGEvent::new_keyboard_event(Self::event_source()?, vk, *down) {
                        // Shortcuts with F keys and arrows need the flags that come with the key.
                        let of_the_key = ev.get_flags()
                            & (CGEventFlags::CGEventFlagSecondaryFn
                                | CGEventFlags::CGEventFlagNumericPad
                                | CGEventFlags::CGEventFlagHelp);
                        ev.set_flags(of_the_key | self.modifier_flags());
                        ev.post(CGEventTapLocation::HID);
                    }
                }
            }
            InputEvent::ImeToggle => {
                // macOS JIS/Korean toggle: Control + Space (fallback) and keycode 0x68 (Kana/Eisu)
                let src = Self::event_source()?;
                if let Ok(ev_down) = CGEvent::new_keyboard_event(src.clone(), 0x31, true) {
                    ev_down.set_flags(CGEventFlags::CGEventFlagControl);
                    ev_down.post(CGEventTapLocation::HID);
                }
                if let Ok(ev_up) = CGEvent::new_keyboard_event(src, 0x31, false) {
                    ev_up.post(CGEventTapLocation::HID);
                }
            }
            InputEvent::Text { text } => {
                for part in split_text(text) {
                    match part {
                        Typed::Return => self.type_key(KeyCode::RETURN, "")?,
                        Typed::Tab => self.type_key(KeyCode::TAB, "")?,
                        // Programs that only look at the key see a space.
                        Typed::Text(text) => self.type_key(KeyCode::SPACE, text)?,
                    }
                }
            }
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

/// What someone has to allow under System Settings > Privacy & Security. macOS asks only once.
mod permissions {
    use std::ffi::{c_char, c_void, CStr};

    use core_foundation::base::{Boolean, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::string::{CFString, CFStringRef};

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        static kAXTrustedCheckOptionPrompt: CFStringRef;
        fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> Boolean;
    }

    extern "C" {
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    /// Whether the pictures of the screen show the windows of other programs. Without permission, they
    /// show only the wallpaper. A program that is running gets it when it starts the next time.
    pub fn can_see_screen() -> bool {
        call(c"CGPreflightScreenCaptureAccess")
    }

    pub fn ask_to_see_screen() {
        call(c"CGRequestScreenCaptureAccess");
    }

    /// Calls a function of macOS 10.15 or newer. Older versions need no permission.
    fn call(function: &CStr) -> bool {
        const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
        // SAFETY: the functions above take nothing and return a `bool`.
        unsafe {
            let function = dlsym(RTLD_DEFAULT, function.as_ptr());
            function.is_null()
                || std::mem::transmute::<*mut c_void, extern "C" fn() -> bool>(function)()
        }
    }

    /// Whether other programs get our clicks and keys. `ask` shows the question of macOS.
    pub fn can_control(ask: bool) -> bool {
        // SAFETY: the key is a constant string, and the options live until the call returns.
        unsafe {
            let key = CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt);
            let options = CFDictionary::from_CFType_pairs(&[(key, CFBoolean::from(ask))]);
            AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef()) != 0
        }
    }
}

/// Waits until this program may see the screen.
pub fn create_capturer(progress: &SetupProgress) -> Result<Box<dyn ScreenCapturer>, CaptureError> {
    if !permissions::can_see_screen() {
        permissions::ask_to_see_screen();
        while !permissions::can_see_screen() {
            if !progress(CaptureState::AwaitingPermission) {
                return Err(CaptureError::PermissionDenied(
                    "macOS does not let this program record the screen".into(),
                ));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    Ok(Box::new(MacOsCapturer::connect()?))
}

pub fn create_input_injector() -> Box<dyn InputInjector> {
    if !permissions::can_control(true) {
        tracing::warn!("macOS does not let this program use the mouse and keyboard yet");
    }
    Box::new(MacOsInputInjector::new())
}

pub fn create_clipboard() -> Arc<dyn ClipboardProvider> {
    Arc::new(MacOsClipboard)
}

pub fn diagnose_system() -> DoctorReport {
    let clipboard_ok = command_exists("pbcopy") && command_exists("pbpaste");
    let clipboard_backend = if clipboard_ok { "macos-pbcopy" } else { "none" };
    let mut report = DoctorReport {
        os: OsKind::MacOs,
        session_type: "Aqua".into(),
        capture_backend: "macos-coregraphics".into(),
        input_backend: "macos-cgevent".into(),
        audio_backend: "none".into(),
        clipboard_backend: clipboard_backend.into(),
        ffmpeg_available: probe_ffmpeg_and_hw_encoders().0,
        hw_encoders: Vec::new(),
        checks: Vec::new(),
        hints: Vec::new(),
    };
    let displays_ok = enumerate_displays().is_ok();
    report.check(
        SCREEN,
        displays_ok && permissions::can_see_screen(),
        "macos-coregraphics",
        if displays_ok {
            "Allow Link Anything under System Settings > Privacy & Security > Screen Recording, then start it again."
        } else {
            "Start Link Anything in a desktop session."
        },
    );
    report.check(
        MOUSE_AND_KEYBOARD,
        permissions::can_control(false),
        "macos-cgevent",
        "Allow Link Anything under System Settings > Privacy & Security > Accessibility.",
    );
    report.check(
        CLIPBOARD,
        clipboard_ok,
        clipboard_backend,
        "Start Link Anything in a desktop session.",
    );
    report.check(
        SOUND,
        false,
        "none",
        "The sound of this computer cannot be sent yet. That works only on Linux so far.",
    );
    report.check_video();
    report
}
