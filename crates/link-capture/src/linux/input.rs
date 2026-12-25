//! Tiered Linux input injection:
//! 1. `/dev/uinput` virtual keyboard + absolute/relative pointer (works on Wayland & X11)
//! 2. `x11rb` XTest (X11 & Xwayland)
//! 3. `xdotool` CLI fallback
//! 4. Warning-only fallback when input permissions are missing

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::process::Command;

use link_protocol::{DisplayInfo, InputEvent, MouseBtn};

use super::x11::X11InputInjector;
use crate::displays::map_normalized_to_u16_virtual;
use crate::motion::Rest;
use crate::{command_exists, CaptureError, InputInjector};

const EV_SYN: u16 = 0x00;
const EV_KEY: u16 = 0x01;
const EV_REL: u16 = 0x02;
const EV_ABS: u16 = 0x03;

const SYN_REPORT: u16 = 0x00;
const REL_X: u16 = 0x00;
const REL_Y: u16 = 0x01;
const REL_HWHEEL: u16 = 0x06;
const REL_WHEEL: u16 = 0x08;
const REL_WHEEL_HI_RES: u16 = 0x0b;
const REL_HWHEEL_HI_RES: u16 = 0x0c;
const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;

const BTN_LEFT: u16 = 0x110;
const BTN_RIGHT: u16 = 0x111;
const BTN_MIDDLE: u16 = 0x112;
const BTN_TOUCH: u16 = 0x14a;
const KEY_LEFTSHIFT: u16 = 42;
const KEY_LEFTCTRL: u16 = 29;
const KEY_V: u16 = 47;
const KEY_RIGHTALT: u16 = 100;
const KEY_HANGEUL: u16 = 122;

const UI_SET_EVBIT: libc::c_ulong = 0x4004_5564;
const UI_SET_KEYBIT: libc::c_ulong = 0x4004_5565;
const UI_SET_RELBIT: libc::c_ulong = 0x4004_5566;
const UI_SET_ABSBIT: libc::c_ulong = 0x4004_5567;
const UI_SET_PROPBIT: libc::c_ulong = 0x4004_556e;
const INPUT_PROP_DIRECT: libc::c_int = 0x01;
const UI_DEV_CREATE: libc::c_ulong = 0x5501;
const UI_DEV_SETUP: libc::c_ulong = 0x405c_5503;
const UI_ABS_SETUP: libc::c_ulong = 0x401c_5504;

#[repr(C)]
struct InputEventC {
    tv_sec: libc::time_t,
    tv_usec: libc::suseconds_t,
    type_: u16,
    code: u16,
    value: i32,
}

#[repr(C)]
struct InputId {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
}

#[repr(C)]
struct UinputSetup {
    id: InputId,
    name: [u8; 80],
    ff_effects_max: u32,
}

#[repr(C)]
struct InputAbsinfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

#[repr(C)]
struct UinputAbsSetup {
    code: u16,
    _pad: u16,
    absinfo: InputAbsinfo,
}

/// Virtual keyboard/relative-mouse + dedicated `INPUT_PROP_DIRECT` absolute pointer via `/dev/uinput`.
/// Splitting absolute and relative pointer capabilities onto separate uinput devices ensures Wayland
/// `libinput` maps absolute coordinates 1:1 across the desktop while preserving native mouse/keyboard.
pub struct UInputInjector<D = File> {
    abs_dev: D,
    kbd_rel_dev: D,
    displays: Vec<DisplayInfo>,
    last_pointer_abs: bool,
    /// The buttons held down, and whether the absolute pointer holds them.
    held_buttons: Vec<(u16, bool)>,
    motion: (Rest, Rest),
    scroll: Scroll,
    /// In an X11 session: types any text and knows the keyboard layout.
    x11: Option<X11InputInjector>,
}

/// Turns distances in pixels into turns of a mouse wheel, without losing short ones.
#[derive(Default)]
pub(super) struct Scroll {
    x: ScrollAxis,
    y: ScrollAxis,
}

#[derive(Default)]
struct ScrollAxis {
    rest: Rest,
    /// Less than a whole detent, in 1/120.
    partial: i32,
}

impl ScrollAxis {
    /// Returns the distance in 1/120 detents, and how many whole detents it completes. The kernel
    /// reports wheels with a high resolution in the same way.
    fn add(&mut self, pixels: f64) -> (i32, i32) {
        const PIXELS_PER_DETENT: f64 = 40.0;
        let fine = self.rest.add(pixels * 120.0 / PIXELS_PER_DETENT);
        self.partial += fine;
        let detents = self.partial / 120;
        self.partial %= 120;
        (fine, detents)
    }
}

fn open_uinput_file() -> Result<File, CaptureError> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/uinput")
        .map_err(|e| CaptureError::PermissionDenied(format!("/dev/uinput: {e}")))
}

unsafe fn ioctl_checked(
    fd: libc::c_int,
    req: libc::c_ulong,
    val: libc::c_int,
) -> Result<(), CaptureError> {
    if libc::ioctl(fd, req, val) < 0 {
        Err(CaptureError::Io(std::io::Error::last_os_error()))
    } else {
        Ok(())
    }
}

fn create_uinput_abs_tablet() -> Result<File, CaptureError> {
    let file = open_uinput_file()?;
    let fd = file.as_raw_fd();
    unsafe {
        ioctl_checked(fd, UI_SET_EVBIT, EV_KEY as i32)?;
        ioctl_checked(fd, UI_SET_EVBIT, EV_ABS as i32)?;
        let _ = libc::ioctl(fd, UI_SET_PROPBIT, INPUT_PROP_DIRECT);

        for abs in [ABS_X, ABS_Y] {
            ioctl_checked(fd, UI_SET_ABSBIT, abs as i32)?;
            let setup = UinputAbsSetup {
                code: abs,
                _pad: 0,
                absinfo: InputAbsinfo {
                    value: 0,
                    minimum: 0,
                    maximum: 65535,
                    fuzz: 0,
                    flat: 0,
                    resolution: 0,
                },
            };
            if libc::ioctl(fd, UI_ABS_SETUP, &setup) < 0 {
                return Err(CaptureError::Io(std::io::Error::last_os_error()));
            }
        }
        for btn in [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE, BTN_TOUCH] {
            ioctl_checked(fd, UI_SET_KEYBIT, btn as i32)?;
        }

        let mut name = [0u8; 80];
        let label = b"link-anything virtual tablet";
        name[..label.len()].copy_from_slice(label);
        let setup = UinputSetup {
            id: InputId {
                bustype: 0x03, // BUS_USB
                vendor: 0x1209,
                product: 0x4C41,
                version: 1,
            },
            name,
            ff_effects_max: 0,
        };
        if libc::ioctl(fd, UI_DEV_SETUP, &setup) < 0 {
            return Err(CaptureError::Io(std::io::Error::last_os_error()));
        }
        if libc::ioctl(fd, UI_DEV_CREATE) < 0 {
            return Err(CaptureError::Io(std::io::Error::last_os_error()));
        }
    }
    Ok(file)
}

fn create_uinput_kbd_rel() -> Result<File, CaptureError> {
    let file = open_uinput_file()?;
    let fd = file.as_raw_fd();
    unsafe {
        ioctl_checked(fd, UI_SET_EVBIT, EV_KEY as i32)?;
        ioctl_checked(fd, UI_SET_EVBIT, EV_REL as i32)?;

        for rel in [
            REL_X,
            REL_Y,
            REL_WHEEL,
            REL_HWHEEL,
            REL_WHEEL_HI_RES,
            REL_HWHEEL_HI_RES,
        ] {
            ioctl_checked(fd, UI_SET_RELBIT, rel as i32)?;
        }
        for btn in [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE] {
            ioctl_checked(fd, UI_SET_KEYBIT, btn as i32)?;
        }
        for kc in 1u16..=248u16 {
            let _ = libc::ioctl(fd, UI_SET_KEYBIT, kc as libc::c_int);
        }

        let mut name = [0u8; 80];
        let label = b"link-anything virtual kbd-mouse";
        name[..label.len()].copy_from_slice(label);
        let setup = UinputSetup {
            id: InputId {
                bustype: 0x03, // BUS_USB
                vendor: 0x1209,
                product: 0x4C42,
                version: 1,
            },
            name,
            ff_effects_max: 0,
        };
        if libc::ioctl(fd, UI_DEV_SETUP, &setup) < 0 {
            return Err(CaptureError::Io(std::io::Error::last_os_error()));
        }
        if libc::ioctl(fd, UI_DEV_CREATE) < 0 {
            return Err(CaptureError::Io(std::io::Error::last_os_error()));
        }
    }
    Ok(file)
}

fn emit_to_file<D: Write>(
    file: &mut D,
    type_: u16,
    code: u16,
    value: i32,
) -> Result<(), CaptureError> {
    let ev = InputEventC {
        tv_sec: 0,
        tv_usec: 0,
        type_,
        code,
        value,
    };
    let bytes = unsafe {
        std::slice::from_raw_parts(
            (&ev as *const InputEventC).cast::<u8>(),
            std::mem::size_of::<InputEventC>(),
        )
    };
    file.write_all(bytes)?;
    Ok(())
}

fn syn_file<D: Write>(file: &mut D) -> Result<(), CaptureError> {
    emit_to_file(file, EV_SYN, SYN_REPORT, 0)
}

impl UInputInjector {
    pub fn open() -> Result<Self, CaptureError> {
        let abs_dev = create_uinput_abs_tablet()?;
        let kbd_rel_dev = create_uinput_kbd_rel()?;
        tracing::info!("Linux uinput virtual tablet + keyboard/mouse active");
        Ok(Self::with_devices(abs_dev, kbd_rel_dev))
    }
}

impl<D: Write> UInputInjector<D> {
    /// Closing a uinput device also removes it.
    fn with_devices(abs_dev: D, kbd_rel_dev: D) -> Self {
        Self {
            abs_dev,
            kbd_rel_dev,
            displays: Vec::new(),
            last_pointer_abs: true,
            held_buttons: Vec::new(),
            motion: Default::default(),
            scroll: Scroll::default(),
            x11: None,
        }
    }

    fn button(&mut self, button: u16, abs: bool, down: bool) -> Result<(), CaptureError> {
        let dev = if abs {
            &mut self.abs_dev
        } else {
            &mut self.kbd_rel_dev
        };
        emit_to_file(dev, EV_KEY, button, i32::from(down))?;
        syn_file(dev)
    }

    fn tap_key(&mut self, kc: u16, shift: bool) -> Result<(), CaptureError> {
        if shift {
            emit_to_file(&mut self.kbd_rel_dev, EV_KEY, KEY_LEFTSHIFT, 1)?;
            syn_file(&mut self.kbd_rel_dev)?;
        }
        emit_to_file(&mut self.kbd_rel_dev, EV_KEY, kc, 1)?;
        syn_file(&mut self.kbd_rel_dev)?;
        emit_to_file(&mut self.kbd_rel_dev, EV_KEY, kc, 0)?;
        syn_file(&mut self.kbd_rel_dev)?;
        if shift {
            emit_to_file(&mut self.kbd_rel_dev, EV_KEY, KEY_LEFTSHIFT, 0)?;
            syn_file(&mut self.kbd_rel_dev)?;
        }
        Ok(())
    }

    fn paste_unicode_via_wayland_clipboard(&mut self, text: &str) -> Result<(), CaptureError> {
        if !command_exists("wl-copy") {
            return Err(CaptureError::Unavailable(
                "wl-copy is required to type non-ASCII text through uinput".into(),
            ));
        }
        // Ctrl+V must only be injected once wl-copy owns the selection and the compositor has
        // returned keyboard focus to the target app; otherwise the paste reads stale contents.
        super::clipboard::wayland_copy_text(text)?;
        emit_to_file(&mut self.kbd_rel_dev, EV_KEY, KEY_LEFTCTRL, 1)?;
        syn_file(&mut self.kbd_rel_dev)?;
        emit_to_file(&mut self.kbd_rel_dev, EV_KEY, KEY_V, 1)?;
        syn_file(&mut self.kbd_rel_dev)?;
        emit_to_file(&mut self.kbd_rel_dev, EV_KEY, KEY_V, 0)?;
        syn_file(&mut self.kbd_rel_dev)?;
        emit_to_file(&mut self.kbd_rel_dev, EV_KEY, KEY_LEFTCTRL, 0)?;
        syn_file(&mut self.kbd_rel_dev)?;
        Ok(())
    }
}

impl<D: Write + Send> InputInjector for UInputInjector<D> {
    fn update_displays(&mut self, displays: &[DisplayInfo]) {
        if !displays.is_empty() {
            // The compositor spreads the tablet over the desktop, whose coordinates are not pixels
            // if a display is scaled.
            self.displays = displays.iter().map(in_desktop_coordinates).collect();
        }
    }

    fn inject(&mut self, event: &InputEvent) -> Result<(), CaptureError> {
        match event {
            InputEvent::MouseMoveAbs { x, y, display_id } => {
                self.last_pointer_abs = true;
                if let Some(Ok(Some(new))) = self.x11.as_mut().map(X11InputInjector::follow_server)
                {
                    self.displays = new.to_vec();
                }
                let (ax, ay) =
                    map_normalized_to_u16_virtual(&self.displays, display_id.as_deref(), *x, *y);
                emit_to_file(&mut self.abs_dev, EV_ABS, ABS_X, ax)?;
                emit_to_file(&mut self.abs_dev, EV_ABS, ABS_Y, ay)?;
                syn_file(&mut self.abs_dev)?;
            }
            InputEvent::MouseMoveRel { dx, dy } => {
                self.last_pointer_abs = false;
                let (rx, ry) = (self.motion.0.add(*dx), self.motion.1.add(*dy));
                if rx != 0 {
                    emit_to_file(&mut self.kbd_rel_dev, EV_REL, REL_X, rx)?;
                }
                if ry != 0 {
                    emit_to_file(&mut self.kbd_rel_dev, EV_REL, REL_Y, ry)?;
                }
                syn_file(&mut self.kbd_rel_dev)?;
            }
            InputEvent::MouseButton { button, down } => {
                let btn = match button {
                    MouseBtn::Left => BTN_LEFT,
                    MouseBtn::Right => BTN_RIGHT,
                    MouseBtn::Middle => BTN_MIDDLE,
                };
                // Only the device that holds a button can release it, even if the other one has
                // moved the pointer since.
                let held = self.held_buttons.iter().position(|&(b, _)| b == btn);
                let holder = held.map(|i| self.held_buttons.swap_remove(i).1);
                let abs = self.last_pointer_abs;
                if *down {
                    if holder.is_some_and(|h| h != abs) {
                        self.button(btn, !abs, false)?;
                    }
                    self.held_buttons.push((btn, abs));
                    self.button(btn, abs, true)?;
                } else {
                    self.button(btn, holder.unwrap_or(abs), false)?;
                }
            }
            InputEvent::MouseScroll { dx, dy } => {
                let (fine_y, detents_y) = self.scroll.y.add(-dy);
                let (fine_x, detents_x) = self.scroll.x.add(*dx);
                let movement = [
                    (REL_WHEEL, detents_y),
                    (REL_WHEEL_HI_RES, fine_y),
                    (REL_HWHEEL, detents_x),
                    (REL_HWHEEL_HI_RES, fine_x),
                ];
                if movement.iter().any(|&(_, value)| value != 0) {
                    for (code, value) in movement.into_iter().filter(|&(_, value)| value != 0) {
                        emit_to_file(&mut self.kbd_rel_dev, EV_REL, code, value)?;
                    }
                    syn_file(&mut self.kbd_rel_dev)?;
                }
            }
            InputEvent::Key { code, down, .. } => {
                let altgr = code == "AltRight"
                    && self
                        .x11
                        .as_mut()
                        .is_some_and(X11InputInjector::right_alt_is_altgr);
                let kc = if altgr {
                    Some(KEY_RIGHTALT)
                } else {
                    web_code_to_evdev(code)
                };
                if let Some(kc) = kc {
                    emit_to_file(&mut self.kbd_rel_dev, EV_KEY, kc, i32::from(*down))?;
                    syn_file(&mut self.kbd_rel_dev)?;
                }
            }
            InputEvent::ImeToggle => {
                if super::ime::toggle_via_fcitx5() {
                    return Ok(());
                }
                emit_to_file(&mut self.kbd_rel_dev, EV_KEY, KEY_HANGEUL, 1)?;
                syn_file(&mut self.kbd_rel_dev)?;
                emit_to_file(&mut self.kbd_rel_dev, EV_KEY, KEY_HANGEUL, 0)?;
                syn_file(&mut self.kbd_rel_dev)?;
            }
            InputEvent::Text { text } => {
                if text.is_empty() {
                    return Ok(());
                }
                if let Some(x11) = &mut self.x11 {
                    return x11.type_text(text);
                }
                let mapped: Option<Vec<(u16, bool)>> =
                    text.chars().map(ascii_char_to_evdev).collect();
                if let Some(keys) = mapped {
                    for (kc, shift) in keys {
                        self.tap_key(kc, shift)?;
                    }
                } else {
                    self.paste_unicode_via_wayland_clipboard(text)?;
                }
            }
        }
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "uinput"
    }
}

/// `width` and `height` in the units of `x` and `y`.
fn in_desktop_coordinates(display: &DisplayInfo) -> DisplayInfo {
    let scale = if display.scale.is_finite() && display.scale > 0.0 {
        display.scale
    } else {
        1.0
    };
    let logical = |pixels: u32| ((pixels as f32 / scale).round() as u32).max(1);
    DisplayInfo {
        width: logical(display.width),
        height: logical(display.height),
        ..display.clone()
    }
}

/// Maps printable US ASCII characters (plus newline/tab) to `(evdev_keycode, needs_shift)`.
pub(crate) fn ascii_char_to_evdev(ch: char) -> Option<(u16, bool)> {
    let pair = match ch {
        'a' => (30, false),
        'b' => (48, false),
        'c' => (46, false),
        'd' => (32, false),
        'e' => (18, false),
        'f' => (33, false),
        'g' => (34, false),
        'h' => (35, false),
        'i' => (23, false),
        'j' => (36, false),
        'k' => (37, false),
        'l' => (38, false),
        'm' => (50, false),
        'n' => (49, false),
        'o' => (24, false),
        'p' => (25, false),
        'q' => (16, false),
        'r' => (19, false),
        's' => (31, false),
        't' => (20, false),
        'u' => (22, false),
        'v' => (47, false),
        'w' => (17, false),
        'x' => (45, false),
        'y' => (21, false),
        'z' => (44, false),
        'A'..='Z' => {
            let (kc, _) = ascii_char_to_evdev(ch.to_ascii_lowercase())?;
            (kc, true)
        }
        '1' => (2, false),
        '2' => (3, false),
        '3' => (4, false),
        '4' => (5, false),
        '5' => (6, false),
        '6' => (7, false),
        '7' => (8, false),
        '8' => (9, false),
        '9' => (10, false),
        '0' => (11, false),
        '!' => (2, true),
        '@' => (3, true),
        '#' => (4, true),
        '$' => (5, true),
        '%' => (6, true),
        '^' => (7, true),
        '&' => (8, true),
        '*' => (9, true),
        '(' => (10, true),
        ')' => (11, true),
        '-' => (12, false),
        '_' => (12, true),
        '=' => (13, false),
        '+' => (13, true),
        '\t' => (15, false),
        '[' => (26, false),
        '{' => (26, true),
        ']' => (27, false),
        '}' => (27, true),
        '\n' | '\r' => (28, false),
        ';' => (39, false),
        ':' => (39, true),
        '\'' => (40, false),
        '"' => (40, true),
        '`' => (41, false),
        '~' => (41, true),
        '\\' => (43, false),
        '|' => (43, true),
        ',' => (51, false),
        '<' => (51, true),
        '.' => (52, false),
        '>' => (52, true),
        '/' => (53, false),
        '?' => (53, true),
        ' ' => (57, false),
        _ => return None,
    };
    Some(pair)
}

impl InputInjector for X11InputInjector {
    fn update_displays(&mut self, displays: &[DisplayInfo]) {
        self.set_displays(displays);
    }

    fn inject(&mut self, event: &InputEvent) -> Result<(), CaptureError> {
        match event {
            InputEvent::MouseMoveAbs { x, y, display_id } => {
                self.move_abs(*x, *y, display_id.as_deref())?;
            }
            InputEvent::MouseMoveRel { dx, dy } => {
                self.move_rel(*dx, *dy)?;
            }
            InputEvent::MouseButton { button, down } => {
                let btn = match button {
                    MouseBtn::Left => 1,
                    MouseBtn::Middle => 2,
                    MouseBtn::Right => 3,
                };
                self.button(btn, *down)?;
            }
            InputEvent::MouseScroll { dx, dy } => {
                // Every detent is a click of button 4 (up), 5 (down), 6 (left) or 7 (right).
                let (_, right) = self.scroll.x.add(*dx);
                let (_, down) = self.scroll.y.add(*dy);
                for (detents, back, forward) in [(down, 4, 5), (right, 6, 7)] {
                    let button = if detents > 0 { forward } else { back };
                    for _ in 0..detents.unsigned_abs() {
                        self.button(button, true)?;
                        self.button(button, false)?;
                    }
                }
            }
            InputEvent::Key {
                code, key, down, ..
            } => {
                // By position, like a real keyboard, so that the layout decides what is typed.
                let position = if code == "AltRight" && self.right_alt_is_altgr() {
                    Some(KEY_RIGHTALT)
                } else {
                    web_code_to_evdev(code)
                };
                if !position.is_some_and(|p| self.key_by_position(p, *down)) {
                    if let Some(ks) = web_key_to_x11_keysym(code, key) {
                        self.key_by_keysym(ks, *down)?;
                    }
                }
            }
            InputEvent::ImeToggle => {
                if super::ime::toggle_via_fcitx5() {
                    return Ok(());
                }
                // XK_Hangul (0xff31)
                self.key_by_keysym(0xff31, true)?;
                self.key_by_keysym(0xff31, false)?;
            }
            InputEvent::Text { text } => self.type_text(text)?,
        }
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "x11-xtest"
    }
}

pub struct XdotoolInjector;

impl InputInjector for XdotoolInjector {
    fn inject(&mut self, event: &InputEvent) -> Result<(), CaptureError> {
        match event {
            InputEvent::MouseMoveRel { dx, dy } => {
                let _ = Command::new("xdotool")
                    .args([
                        "mousemove_relative",
                        "--",
                        &dx.round().to_string(),
                        &dy.round().to_string(),
                    ])
                    .status();
            }
            InputEvent::MouseButton { button, down } => {
                let btn = match button {
                    MouseBtn::Left => "1",
                    MouseBtn::Middle => "2",
                    MouseBtn::Right => "3",
                };
                let cmd = if *down { "mousedown" } else { "mouseup" };
                let _ = Command::new("xdotool").args([cmd, btn]).status();
            }
            InputEvent::Key { key, down, .. } => {
                let cmd = if *down { "keydown" } else { "keyup" };
                let _ = Command::new("xdotool").args([cmd, key]).status();
            }
            InputEvent::ImeToggle if !super::ime::toggle_via_fcitx5() => {
                let _ = Command::new("xdotool").args(["key", "Hangul"]).status();
            }
            _ => {}
        }
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "xdotool"
    }
}

pub struct WarningInputInjector;

impl InputInjector for WarningInputInjector {
    fn inject(&mut self, _event: &InputEvent) -> Result<(), CaptureError> {
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "disabled"
    }
}

pub fn create_linux_input_injector() -> Box<dyn InputInjector> {
    if let Ok(mut uinput) = UInputInjector::open() {
        if !super::is_wayland_session() {
            uinput.x11 = X11InputInjector::connect().ok();
        }
        return Box::new(uinput);
    }
    if std::env::var("DISPLAY").is_ok() {
        if let Ok(x11) = X11InputInjector::connect() {
            return Box::new(x11);
        }
        if command_exists("xdotool") {
            return Box::new(XdotoolInjector);
        }
    }
    tracing::warn!("No writable /dev/uinput or X11 XTest display; remote input injection disabled");
    Box::new(WarningInputInjector)
}

pub fn web_code_to_evdev(code: &str) -> Option<u16> {
    Some(match code {
        "Escape" => 1,
        "Digit1" => 2,
        "Digit2" => 3,
        "Digit3" => 4,
        "Digit4" => 5,
        "Digit5" => 6,
        "Digit6" => 7,
        "Digit7" => 8,
        "Digit8" => 9,
        "Digit9" => 10,
        "Digit0" => 11,
        "Minus" => 12,
        "Equal" => 13,
        "Backspace" => 14,
        "Tab" => 15,
        "KeyQ" => 16,
        "KeyW" => 17,
        "KeyE" => 18,
        "KeyR" => 19,
        "KeyT" => 20,
        "KeyY" => 21,
        "KeyU" => 22,
        "KeyI" => 23,
        "KeyO" => 24,
        "KeyP" => 25,
        "BracketLeft" => 26,
        "BracketRight" => 27,
        "Enter" => 28,
        "ControlLeft" => 29,
        "KeyA" => 30,
        "KeyS" => 31,
        "KeyD" => 32,
        "KeyF" => 33,
        "KeyG" => 34,
        "KeyH" => 35,
        "KeyJ" => 36,
        "KeyK" => 37,
        "KeyL" => 38,
        "Semicolon" => 39,
        "Quote" => 40,
        "Backquote" => 41,
        "ShiftLeft" => 42,
        "Backslash" => 43,
        "KeyZ" => 44,
        "KeyX" => 45,
        "KeyC" => 46,
        "KeyV" => 47,
        "KeyB" => 48,
        "KeyN" => 49,
        "KeyM" => 50,
        "Comma" => 51,
        "Period" => 52,
        "Slash" => 53,
        "ShiftRight" => 54,
        "NumpadMultiply" => 55,
        "AltLeft" => 56,
        "Space" => 57,
        "CapsLock" => 58,
        "F1" => 59,
        "F2" => 60,
        "F3" => 61,
        "F4" => 62,
        "F5" => 63,
        "F6" => 64,
        "F7" => 65,
        "F8" => 66,
        "F9" => 67,
        "F10" => 68,
        "NumLock" => 69,
        "ScrollLock" => 70,
        "Numpad7" => 71,
        "Numpad8" => 72,
        "Numpad9" => 73,
        "NumpadSubtract" => 74,
        "Numpad4" => 75,
        "Numpad5" => 76,
        "Numpad6" => 77,
        "NumpadAdd" => 78,
        "Numpad1" => 79,
        "Numpad2" => 80,
        "Numpad3" => 81,
        "Numpad0" => 82,
        "NumpadDecimal" => 83,
        "IntlBackslash" => 86,
        "F11" => 87,
        "F12" => 88,
        "IntlRo" => 89,
        "Convert" => 92,
        "KanaMode" => 93,
        "NonConvert" => 94,
        "NumpadEnter" => 96,
        "ControlRight" => 97,
        "NumpadDivide" => 98,
        "PrintScreen" => 99,
        "AltRight" | "HangulMode" | "Lang1" => KEY_HANGEUL,
        "Home" => 102,
        "ArrowUp" => 103,
        "PageUp" => 104,
        "ArrowLeft" => 105,
        "ArrowRight" => 106,
        "End" => 107,
        "ArrowDown" => 108,
        "PageDown" => 109,
        "Insert" => 110,
        "Delete" => 111,
        "AudioVolumeMute" => 113,
        "AudioVolumeDown" => 114,
        "AudioVolumeUp" => 115,
        "NumpadEqual" => 117,
        "Pause" => 119,
        "NumpadComma" => 121,
        "HanjaMode" | "Lang2" => 123,
        "IntlYen" => 124,
        "MetaLeft" => 125,
        "MetaRight" => 126,
        "ContextMenu" => 127,
        "MediaTrackNext" => 163,
        "MediaPlayPause" => 164,
        "MediaTrackPrevious" => 165,
        "MediaStop" => 166,
        _ => return None,
    })
}

pub fn web_key_to_x11_keysym(code: &str, key: &str) -> Option<u32> {
    match code {
        "Enter" | "NumpadEnter" => return Some(0xff0d),
        "Backspace" => return Some(0xff08),
        "Tab" => return Some(0xff09),
        "Escape" => return Some(0xff1b),
        "Space" => return Some(0x0020),
        "Insert" => return Some(0xff63),
        "Delete" => return Some(0xffff),
        "CapsLock" => return Some(0xffe5),
        "Home" => return Some(0xff50),
        "ArrowLeft" => return Some(0xff51),
        "ArrowUp" => return Some(0xff52),
        "ArrowRight" => return Some(0xff53),
        "ArrowDown" => return Some(0xff54),
        "PageUp" => return Some(0xff55),
        "PageDown" => return Some(0xff56),
        "End" => return Some(0xff57),
        "ShiftLeft" => return Some(0xffe1),
        "ShiftRight" => return Some(0xffe2),
        "ControlLeft" => return Some(0xffe3),
        "ControlRight" => return Some(0xffe4),
        "AltLeft" => return Some(0xffe9),
        "AltRight" | "HangulMode" => return Some(0xff31),
        "MetaLeft" => return Some(0xffeb),
        "MetaRight" => return Some(0xffec),
        "F1" => return Some(0xffbe),
        "F2" => return Some(0xffbf),
        "F3" => return Some(0xffc0),
        "F4" => return Some(0xffc1),
        "F5" => return Some(0xffc2),
        "F6" => return Some(0xffc3),
        "F7" => return Some(0xffc4),
        "F8" => return Some(0xffc5),
        "F9" => return Some(0xffc6),
        "F10" => return Some(0xffc7),
        "F11" => return Some(0xffc8),
        "F12" => return Some(0xffc9),
        "Minus" => return Some(u32::from(b'-')),
        "Equal" => return Some(u32::from(b'=')),
        "BracketLeft" => return Some(u32::from(b'[')),
        "BracketRight" => return Some(u32::from(b']')),
        "Backslash" => return Some(u32::from(b'\\')),
        "Semicolon" => return Some(u32::from(b';')),
        "Quote" => return Some(u32::from(b'\'')),
        "Comma" => return Some(u32::from(b',')),
        "Period" => return Some(u32::from(b'.')),
        "Slash" => return Some(u32::from(b'/')),
        "Backquote" => return Some(u32::from(b'`')),
        _ => {}
    }
    if let Some(letter) = code.strip_prefix("Key") {
        let mut chars = letter.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            if ch.is_ascii_alphabetic() {
                return Some(u32::from(ch.to_ascii_lowercase() as u8));
            }
        }
    }
    if let Some(digit) = code.strip_prefix("Digit") {
        let mut chars = digit.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            if ch.is_ascii_digit() {
                return Some(u32::from(ch as u8));
            }
        }
    }
    let mut chars = key.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        if ch.is_ascii() {
            return Some(ch as u32);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn injector() -> UInputInjector<Vec<u8>> {
        UInputInjector::with_devices(Vec::new(), Vec::new())
    }

    /// The events written to a device since the last call: type, code and value, without SYN.
    fn events(device: &mut Vec<u8>) -> Vec<(u16, u16, i32)> {
        let written = std::mem::take(device);
        let size = std::mem::size_of::<InputEventC>();
        assert_eq!(written.len() % size, 0);
        let all: Vec<_> = written
            .chunks(size)
            .map(|event| {
                let half = |i: usize| u16::from_ne_bytes([event[i], event[i + 1]]);
                let value = event[size - 4..].try_into().unwrap();
                (half(size - 8), half(size - 6), i32::from_ne_bytes(value))
            })
            .collect();
        assert!(all.is_empty() || all.last() == Some(&(EV_SYN, SYN_REPORT, 0)));
        all.into_iter().filter(|e| e.0 != EV_SYN).collect()
    }

    fn scroll(dx: f64, dy: f64) -> InputEvent {
        InputEvent::MouseScroll { dx, dy }
    }

    fn button(button: MouseBtn, down: bool) -> InputEvent {
        InputEvent::MouseButton { button, down }
    }

    fn move_abs(x: f64, y: f64, display_id: Option<&str>) -> InputEvent {
        InputEvent::MouseMoveAbs {
            x,
            y,
            display_id: display_id.map(str::to_string),
        }
    }

    #[test]
    fn short_scroll_steps_add_up_instead_of_getting_lost_or_enlarged() {
        // Two fingers move by 200 pixels, 2.5 at a time: five detents.
        let mut inj = injector();
        let mut sum = std::collections::HashMap::new();
        for _ in 0..80 {
            inj.inject(&scroll(0.0, 2.5)).unwrap();
            for (_, code, value) in events(&mut inj.kbd_rel_dev) {
                *sum.entry(code).or_insert(0) += value;
            }
        }
        assert_eq!(sum[&REL_WHEEL], -5);
        assert_eq!(sum[&REL_WHEEL_HI_RES], -600);
        assert_eq!(sum.len(), 2, "{sum:?}");

        // One notch of a mouse wheel in Chrome. Half a detent is left for the next one.
        inj.inject(&scroll(0.0, -100.0)).unwrap();
        assert_eq!(
            events(&mut inj.kbd_rel_dev),
            [(EV_REL, REL_WHEEL, 2), (EV_REL, REL_WHEEL_HI_RES, 300)]
        );
        inj.inject(&scroll(0.0, -100.0)).unwrap();
        assert_eq!(events(&mut inj.kbd_rel_dev)[0], (EV_REL, REL_WHEEL, 3));

        // Fractions below the resolution of the wheel are kept too, and directions are separate.
        for _ in 0..3 {
            inj.inject(&scroll(0.12, 0.0)).unwrap();
        }
        assert_eq!(
            events(&mut inj.kbd_rel_dev),
            [(EV_REL, REL_HWHEEL_HI_RES, 1)]
        );

        for wrong in [f64::NAN, f64::INFINITY] {
            inj.inject(&scroll(wrong, wrong)).unwrap();
        }
        inj.inject(&scroll(1e300, 0.0)).unwrap();
        assert_eq!(events(&mut inj.kbd_rel_dev)[0], (EV_REL, REL_HWHEEL, 250));
    }

    #[test]
    fn a_button_is_released_by_the_device_that_pressed_it() {
        let mut inj = injector();
        inj.inject(&button(MouseBtn::Left, true)).unwrap();
        // The viewer switches to the trackpad while the button is down.
        inj.inject(&InputEvent::MouseMoveRel { dx: 5.0, dy: 0.0 })
            .unwrap();
        inj.inject(&button(MouseBtn::Right, true)).unwrap();
        inj.inject(&button(MouseBtn::Left, false)).unwrap();
        inj.inject(&move_abs(0.5, 0.5, None)).unwrap();
        inj.inject(&button(MouseBtn::Right, false)).unwrap();
        let buttons = |device: &mut Vec<u8>| {
            let mut all = events(device);
            all.retain(|e| e.0 == EV_KEY);
            all
        };
        assert_eq!(
            buttons(&mut inj.abs_dev),
            [(EV_KEY, BTN_LEFT, 1), (EV_KEY, BTN_LEFT, 0)]
        );
        assert_eq!(
            buttons(&mut inj.kbd_rel_dev),
            [(EV_KEY, BTN_RIGHT, 1), (EV_KEY, BTN_RIGHT, 0)]
        );

        // If a release got lost, the next press must not leave the button down on both.
        inj.inject(&button(MouseBtn::Left, true)).unwrap();
        inj.inject(&InputEvent::MouseMoveRel { dx: 5.0, dy: 0.0 })
            .unwrap();
        inj.inject(&button(MouseBtn::Left, true)).unwrap();
        inj.inject(&button(MouseBtn::Left, false)).unwrap();
        assert_eq!(
            buttons(&mut inj.abs_dev),
            [(EV_KEY, BTN_LEFT, 1), (EV_KEY, BTN_LEFT, 0)]
        );
        assert_eq!(buttons(&mut inj.kbd_rel_dev).last().unwrap().2, 0);
        assert!(inj.held_buttons.is_empty());
    }

    #[test]
    fn the_pointer_hits_the_same_spot_on_scaled_displays() {
        let display = |id: &str, pixels: (u32, u32), x: i32, scale: f32| DisplayInfo {
            id: id.into(),
            name: id.into(),
            width: pixels.0,
            height: pixels.1,
            x,
            y: 0,
            scale,
            primary: x == 0,
        };
        // 4K at 200 % next to Full HD: a desktop of 1920 + 1920 units.
        let displays = [
            display("4k", (3840, 2160), 0, 2.0),
            display("hd", (1920, 1080), 1920, 1.0),
        ];
        let mut inj = injector();
        inj.update_displays(&displays);
        let mut spot = |x: f64, id: &str| {
            inj.inject(&move_abs(x, 0.5, Some(id))).unwrap();
            let at = events(&mut inj.abs_dev);
            assert_eq!((at[0].1, at[1].1), (ABS_X, ABS_Y));
            (at[0].2 as f64 / 65535.0, at[1].2 as f64 / 65535.0)
        };
        let near = |(x, y): (f64, f64), expected: f64| {
            assert!((x - expected).abs() < 0.001, "{x} instead of {expected}");
            assert!((y - 0.5).abs() < 0.001, "{y}");
        };
        near(spot(0.5, "4k"), 0.25);
        near(spot(1.0, "4k"), 0.5);
        near(spot(0.0, "hd"), 0.5);
        near(spot(0.5, "hd"), 0.75);
        // A value that makes no sense counts as 100 %.
        let unknown = in_desktop_coordinates(&display("x", (800, 600), 0, 0.0));
        assert_eq!((unknown.width, unknown.height), (800, 600));
    }

    #[test]
    fn number_pad_and_system_keys_have_kernel_codes() {
        // include/uapi/linux/input-event-codes.h
        for (code, expected) in [
            ("Numpad0", 82),
            ("Numpad5", 76),
            ("Numpad9", 73),
            ("NumpadAdd", 78),
            ("NumpadSubtract", 74),
            ("NumpadMultiply", 55),
            ("NumpadDivide", 98),
            ("NumpadDecimal", 83),
            ("NumpadEnter", 96),
            ("NumLock", 69),
            ("ScrollLock", 70),
            ("PrintScreen", 99),
            ("Pause", 119),
            ("ContextMenu", 127),
            ("IntlBackslash", 86),
            ("Lang1", 122),
            ("Lang2", 123),
        ] {
            assert_eq!(web_code_to_evdev(code), Some(expected), "{code}");
        }
        let mut inj = injector();
        let key = |down: bool| InputEvent::Key {
            code: "PrintScreen".into(),
            key: "PrintScreen".into(),
            down,
            modifiers: Default::default(),
        };
        inj.inject(&key(true)).unwrap();
        inj.inject(&key(false)).unwrap();
        assert_eq!(
            events(&mut inj.kbd_rel_dev),
            [(EV_KEY, 99, 1), (EV_KEY, 99, 0)]
        );
    }

    #[test]
    fn x11_keysym_resolves_binary_control_wire_key_codes() {
        assert_eq!(
            web_key_to_x11_keysym("ControlLeft", "ControlLeft"),
            Some(0xffe3)
        );
        assert_eq!(web_key_to_x11_keysym("KeyC", "KeyC"), Some(u32::from(b'c')));
        assert_eq!(web_key_to_x11_keysym("KeyV", "KeyV"), Some(u32::from(b'v')));
        assert_eq!(web_key_to_x11_keysym("KeyA", "KeyA"), Some(u32::from(b'a')));
        assert_eq!(
            web_key_to_x11_keysym("Digit0", "Digit0"),
            Some(u32::from(b'0'))
        );
        assert_eq!(
            web_key_to_x11_keysym("Period", "Period"),
            Some(u32::from(b'.'))
        );
        assert_eq!(web_code_to_evdev("ControlLeft"), Some(29));
        assert_eq!(web_code_to_evdev("KeyC"), Some(46));
        assert_eq!(web_code_to_evdev("KeyV"), Some(47));
    }

    #[test]
    fn ascii_char_to_evdev_maps_printable_and_rejects_unicode() {
        assert_eq!(ascii_char_to_evdev('a'), Some((30, false)));
        assert_eq!(ascii_char_to_evdev('A'), Some((30, true)));
        assert_eq!(ascii_char_to_evdev('0'), Some((11, false)));
        assert_eq!(ascii_char_to_evdev('!'), Some((2, true)));
        assert_eq!(ascii_char_to_evdev('.'), Some((52, false)));
        assert_eq!(ascii_char_to_evdev('\n'), Some((28, false)));
        assert_eq!(ascii_char_to_evdev('\t'), Some((15, false)));
        assert_eq!(ascii_char_to_evdev(' '), Some((57, false)));
        assert_eq!(ascii_char_to_evdev('한'), None);
    }
}
