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
const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;

const BTN_LEFT: u16 = 0x110;
const BTN_RIGHT: u16 = 0x111;
const BTN_MIDDLE: u16 = 0x112;
const BTN_TOUCH: u16 = 0x14a;
const KEY_LEFTSHIFT: u16 = 42;
const KEY_LEFTCTRL: u16 = 29;
const KEY_V: u16 = 47;
const KEY_HANGEUL: u16 = 122;

const UI_SET_EVBIT: libc::c_ulong = 0x4004_5564;
const UI_SET_KEYBIT: libc::c_ulong = 0x4004_5565;
const UI_SET_RELBIT: libc::c_ulong = 0x4004_5566;
const UI_SET_ABSBIT: libc::c_ulong = 0x4004_5567;
const UI_SET_PROPBIT: libc::c_ulong = 0x4004_556e;
const INPUT_PROP_DIRECT: libc::c_int = 0x01;
const UI_DEV_CREATE: libc::c_ulong = 0x5501;
const UI_DEV_DESTROY: libc::c_ulong = 0x5502;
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
pub struct UInputInjector {
    abs_dev: File,
    kbd_rel_dev: File,
    displays: Vec<DisplayInfo>,
    last_pointer_abs: bool,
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

        for rel in [REL_X, REL_Y, REL_WHEEL, REL_HWHEEL] {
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

fn emit_to_file(file: &mut File, type_: u16, code: u16, value: i32) -> Result<(), CaptureError> {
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

fn syn_file(file: &mut File) -> Result<(), CaptureError> {
    emit_to_file(file, EV_SYN, SYN_REPORT, 0)
}

impl UInputInjector {
    pub fn open() -> Result<Self, CaptureError> {
        let abs_dev = create_uinput_abs_tablet()?;
        let kbd_rel_dev = create_uinput_kbd_rel()?;
        tracing::info!("Linux uinput virtual tablet + keyboard/mouse active");
        Ok(Self {
            abs_dev,
            kbd_rel_dev,
            displays: Vec::new(),
            last_pointer_abs: true,
        })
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

impl Drop for UInputInjector {
    fn drop(&mut self) {
        unsafe {
            let _ = libc::ioctl(self.abs_dev.as_raw_fd(), UI_DEV_DESTROY);
            let _ = libc::ioctl(self.kbd_rel_dev.as_raw_fd(), UI_DEV_DESTROY);
        }
    }
}

impl InputInjector for UInputInjector {
    fn update_displays(&mut self, displays: &[DisplayInfo]) {
        if !displays.is_empty() {
            self.displays = displays.to_vec();
        }
    }

    fn inject(&mut self, event: &InputEvent) -> Result<(), CaptureError> {
        match event {
            InputEvent::MouseMoveAbs { x, y, display_id } => {
                self.last_pointer_abs = true;
                let (ax, ay) =
                    map_normalized_to_u16_virtual(&self.displays, display_id.as_deref(), *x, *y);
                emit_to_file(&mut self.abs_dev, EV_ABS, ABS_X, ax)?;
                emit_to_file(&mut self.abs_dev, EV_ABS, ABS_Y, ay)?;
                syn_file(&mut self.abs_dev)?;
            }
            InputEvent::MouseMoveRel { dx, dy } => {
                self.last_pointer_abs = false;
                let rx = dx.round() as i32;
                let ry = dy.round() as i32;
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
                let dev = if self.last_pointer_abs {
                    &mut self.abs_dev
                } else {
                    &mut self.kbd_rel_dev
                };
                emit_to_file(dev, EV_KEY, btn, i32::from(*down))?;
                syn_file(dev)?;
            }
            InputEvent::MouseScroll { dx, dy } => {
                let mut vy = (-dy / 40.0).round() as i32;
                let mut vx = (dx / 40.0).round() as i32;
                if vy == 0 && dy.abs() >= 4.0 {
                    vy = if *dy > 0.0 { -1 } else { 1 };
                }
                if vx == 0 && dx.abs() >= 4.0 {
                    vx = if *dx > 0.0 { 1 } else { -1 };
                }
                if vy != 0 {
                    emit_to_file(&mut self.kbd_rel_dev, EV_REL, REL_WHEEL, vy)?;
                }
                if vx != 0 {
                    emit_to_file(&mut self.kbd_rel_dev, EV_REL, REL_HWHEEL, vx)?;
                }
                if vy != 0 || vx != 0 {
                    syn_file(&mut self.kbd_rel_dev)?;
                }
            }
            InputEvent::Key { code, down, .. } => {
                if let Some(kc) = web_code_to_evdev(code) {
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
            InputEvent::MouseScroll { dy, .. } => {
                let steps = ((*dy).abs() / 40.0).ceil().clamp(1.0, 6.0) as usize;
                let btn = if *dy > 0.0 { 5 } else { 4 };
                for _ in 0..steps {
                    self.button(btn, true)?;
                    self.button(btn, false)?;
                }
            }
            InputEvent::Key {
                code, key, down, ..
            } => {
                if let Some(ks) = web_key_to_x11_keysym(code, key) {
                    self.key_by_keysym(ks, *down)?;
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
            InputEvent::Text { .. } => {}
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
    if let Ok(uinput) = UInputInjector::open() {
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
        "Enter" | "NumpadEnter" => 28,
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
        "F11" => 87,
        "F12" => 88,
        "ControlRight" => 97,
        "AltRight" | "HangulMode" => KEY_HANGEUL,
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
        "MetaLeft" => 125,
        "MetaRight" => 126,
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
    use super::{ascii_char_to_evdev, web_code_to_evdev, web_key_to_x11_keysym};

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
