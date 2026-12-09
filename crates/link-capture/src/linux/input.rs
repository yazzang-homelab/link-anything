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
const KEY_HANGEUL: u16 = 122;

const UI_SET_EVBIT: libc::c_ulong = 0x4004_5564;
const UI_SET_KEYBIT: libc::c_ulong = 0x4004_5565;
const UI_SET_RELBIT: libc::c_ulong = 0x4004_5566;
const UI_SET_ABSBIT: libc::c_ulong = 0x4004_5567;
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

/// Virtual keyboard + pointer created via `/dev/uinput`.
pub struct UInputInjector {
    file: File,
    displays: Vec<DisplayInfo>,
}

impl UInputInjector {
    pub fn open() -> Result<Self, CaptureError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/uinput")
            .map_err(|e| CaptureError::PermissionDenied(format!("/dev/uinput: {e}")))?;

        let fd = file.as_raw_fd();
        unsafe {
            let ioctl_ok = |req: libc::c_ulong, val: libc::c_int| -> Result<(), CaptureError> {
                if libc::ioctl(fd, req, val) < 0 {
                    Err(CaptureError::Io(std::io::Error::last_os_error()))
                } else {
                    Ok(())
                }
            };

            ioctl_ok(UI_SET_EVBIT, EV_KEY as i32)?;
            ioctl_ok(UI_SET_EVBIT, EV_REL as i32)?;
            ioctl_ok(UI_SET_EVBIT, EV_ABS as i32)?;

            for rel in [REL_X, REL_Y, REL_WHEEL, REL_HWHEEL] {
                ioctl_ok(UI_SET_RELBIT, rel as i32)?;
            }
            for abs in [ABS_X, ABS_Y] {
                ioctl_ok(UI_SET_ABSBIT, abs as i32)?;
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
            for btn in [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE] {
                ioctl_ok(UI_SET_KEYBIT, btn as i32)?;
            }
            for kc in 1u16..=248u16 {
                let _ = libc::ioctl(fd, UI_SET_KEYBIT, kc as libc::c_int);
            }

            let mut name = [0u8; 80];
            let label = b"link-anything virtual input";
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

        Ok(Self {
            file,
            displays: Vec::new(),
        })
    }

    fn emit(&mut self, type_: u16, code: u16, value: i32) -> Result<(), CaptureError> {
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
        self.file.write_all(bytes)?;
        Ok(())
    }

    fn syn(&mut self) -> Result<(), CaptureError> {
        self.emit(EV_SYN, SYN_REPORT, 0)
    }
}

impl Drop for UInputInjector {
    fn drop(&mut self) {
        unsafe {
            let _ = libc::ioctl(self.file.as_raw_fd(), UI_DEV_DESTROY);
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
                let (ax, ay) =
                    map_normalized_to_u16_virtual(&self.displays, display_id.as_deref(), *x, *y);
                self.emit(EV_ABS, ABS_X, ax)?;
                self.emit(EV_ABS, ABS_Y, ay)?;
                self.syn()?;
            }
            InputEvent::MouseMoveRel { dx, dy } => {
                let rx = dx.round() as i32;
                let ry = dy.round() as i32;
                if rx != 0 {
                    self.emit(EV_REL, REL_X, rx)?;
                }
                if ry != 0 {
                    self.emit(EV_REL, REL_Y, ry)?;
                }
                self.syn()?;
            }
            InputEvent::MouseButton { button, down } => {
                let btn = match button {
                    MouseBtn::Left => BTN_LEFT,
                    MouseBtn::Right => BTN_RIGHT,
                    MouseBtn::Middle => BTN_MIDDLE,
                };
                self.emit(EV_KEY, btn, i32::from(*down))?;
                self.syn()?;
            }
            InputEvent::MouseScroll { dx, dy } => {
                let vy = (-dy / 40.0).round() as i32;
                let vx = (dx / 40.0).round() as i32;
                if vy != 0 {
                    self.emit(EV_REL, REL_WHEEL, vy)?;
                }
                if vx != 0 {
                    self.emit(EV_REL, REL_HWHEEL, vx)?;
                }
                self.syn()?;
            }
            InputEvent::Key { code, down, .. } => {
                if let Some(kc) = web_code_to_evdev(code) {
                    self.emit(EV_KEY, kc, i32::from(*down))?;
                    self.syn()?;
                }
            }
            InputEvent::ImeToggle => {
                self.emit(EV_KEY, KEY_HANGEUL, 1)?;
                self.syn()?;
                self.emit(EV_KEY, KEY_HANGEUL, 0)?;
                self.syn()?;
            }
            InputEvent::Text { .. } => {}
        }
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "uinput"
    }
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
            InputEvent::ImeToggle => {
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
    use super::{web_code_to_evdev, web_key_to_x11_keysym};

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
}
