//! Windows GDI screen capture, Win32 `SendInput` injection, and Win32 Clipboard provider.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{copy_nonoverlapping, null_mut};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use link_protocol::{DisplayInfo, InputEvent, MouseBtn, OsKind};
use windows_sys::Win32::Foundation::{BOOL, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    EnumDisplayMonitors, GetDC, GetDIBits, GetMonitorInfoW, ReleaseDC, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, HMONITOR, MONITORINFOEXW, SRCCOPY,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    MOUSEINPUT, VK_HANGUL,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};

use crate::encoder::probe_ffmpeg_and_hw_encoders;
use crate::{
    CaptureError, ClipboardProvider, DoctorReport, InputInjector, PixelFormat, RawFrame,
    ScreenCapturer,
};

pub struct WindowsCapturer {
    displays: Vec<DisplayInfo>,
}

impl WindowsCapturer {
    pub fn connect() -> Result<Self, CaptureError> {
        let displays = enumerate_monitors();
        Ok(Self { displays })
    }
}

unsafe extern "system" fn enum_monitor_cb(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _lprect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam as *mut Vec<DisplayInfo>);
    let mut info: MONITORINFOEXW = std::mem::zeroed();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmonitor, &mut info as *mut MONITORINFOEXW as *mut _) != 0 {
        let rc = info.monitorInfo.rcMonitor;
        let w = (rc.right - rc.left).max(1) as u32;
        let h = (rc.bottom - rc.top).max(1) as u32;
        let primary = (info.monitorInfo.dwFlags & 1) != 0;
        let idx = list.len();
        let name_len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let name = String::from_utf16_lossy(&info.szDevice[..name_len]);
        list.push(DisplayInfo {
            id: format!("win-{idx}"),
            name: if name.is_empty() {
                format!("Display {}", idx + 1)
            } else {
                name
            },
            width: w,
            height: h,
            x: rc.left,
            y: rc.top,
            scale: 1.0,
            primary,
        });
    }
    1
}

fn enumerate_monitors() -> Vec<DisplayInfo> {
    let mut list = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            std::ptr::null(),
            Some(enum_monitor_cb),
            (&mut list as *mut Vec<DisplayInfo>) as LPARAM,
        );
    }
    if list.is_empty() {
        let w = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1280) as u32;
        let h = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(720) as u32;
        list.push(DisplayInfo {
            id: "win-0".into(),
            name: "Primary Monitor".into(),
            width: w,
            height: h,
            x: 0,
            y: 0,
            scale: 1.0,
            primary: true,
        });
    }
    list
}

impl ScreenCapturer for WindowsCapturer {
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
            None => self
                .displays
                .iter()
                .find(|d| d.primary)
                .unwrap_or(&self.displays[0]),
        };

        let w = disp.width as i32;
        let h = disp.height as i32;
        let mut buf = vec![0u8; (disp.width * disp.height * 4) as usize];

        unsafe {
            let hdc_screen = GetDC(null_mut());
            if hdc_screen.is_null() {
                return Err(CaptureError::Unavailable("GetDC(0) failed".into()));
            }
            let hdc_mem = CreateCompatibleDC(hdc_screen);
            let hbmp = CreateCompatibleBitmap(hdc_screen, w, h);
            let old = SelectObject(hdc_mem, hbmp);
            let ok = BitBlt(hdc_mem, 0, 0, w, h, hdc_screen, disp.x, disp.y, SRCCOPY);
            if ok != 0 {
                let mut bmi: BITMAPINFO = std::mem::zeroed();
                bmi.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down BGRA
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                };
                GetDIBits(
                    hdc_mem,
                    hbmp,
                    0,
                    disp.height,
                    buf.as_mut_ptr().cast::<c_void>(),
                    &mut bmi,
                    DIB_RGB_COLORS,
                );
            }
            SelectObject(hdc_mem, old);
            DeleteObject(hbmp);
            DeleteDC(hdc_mem);
            ReleaseDC(null_mut(), hdc_screen);
        }

        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        Ok(RawFrame {
            width: disp.width,
            height: disp.height,
            stride: disp.width * 4,
            format: PixelFormat::Bgra,
            data: buf,
            timestamp_ms,
        })
    }

    fn backend_name(&self) -> &'static str {
        "windows-gdi"
    }
}

pub struct WindowsInputInjector {
    displays: Vec<DisplayInfo>,
}

impl WindowsInputInjector {
    pub fn new() -> Self {
        Self {
            displays: enumerate_monitors(),
        }
    }

    fn send(inputs: &[INPUT]) {
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            );
        }
    }
}

impl Default for WindowsInputInjector {
    fn default() -> Self {
        Self::new()
    }
}

impl InputInjector for WindowsInputInjector {
    fn inject(&mut self, event: &InputEvent) -> Result<(), CaptureError> {
        match event {
            InputEvent::MouseMoveAbs { x, y, display_id } => {
                let disp = display_id
                    .as_deref()
                    .and_then(|id| self.displays.iter().find(|d| d.id == id))
                    .or_else(|| self.displays.first());
                let (vx, vy, vw, vh) = unsafe {
                    (
                        GetSystemMetrics(SM_XVIRTUALSCREEN),
                        GetSystemMetrics(SM_YVIRTUALSCREEN),
                        GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1),
                        GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1),
                    )
                };
                let (px, py) = if let Some(d) = disp {
                    (
                        d.x as f64 + x.clamp(0.0, 1.0) * d.width as f64,
                        d.y as f64 + y.clamp(0.0, 1.0) * d.height as f64,
                    )
                } else {
                    (x.clamp(0.0, 1.0) * vw as f64, y.clamp(0.0, 1.0) * vh as f64)
                };
                let norm_x = (((px - vx as f64) * 65535.0) / vw as f64).round() as i32;
                let norm_y = (((py - vy as f64) * 65535.0) / vh as f64).round() as i32;
                let input = INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: norm_x,
                            dy: norm_y,
                            mouseData: 0,
                            dwFlags: MOUSEEVENTF_MOVE
                                | MOUSEEVENTF_ABSOLUTE
                                | MOUSEEVENTF_VIRTUALDESK,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                };
                Self::send(&[input]);
            }
            InputEvent::MouseMoveRel { dx, dy } => {
                let input = INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: dx.round() as i32,
                            dy: dy.round() as i32,
                            mouseData: 0,
                            dwFlags: MOUSEEVENTF_MOVE,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                };
                Self::send(&[input]);
            }
            InputEvent::MouseButton { button, down } => {
                let flag = match (button, *down) {
                    (MouseBtn::Left, true) => MOUSEEVENTF_LEFTDOWN,
                    (MouseBtn::Left, false) => MOUSEEVENTF_LEFTUP,
                    (MouseBtn::Right, true) => MOUSEEVENTF_RIGHTDOWN,
                    (MouseBtn::Right, false) => MOUSEEVENTF_RIGHTUP,
                    (MouseBtn::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
                    (MouseBtn::Middle, false) => MOUSEEVENTF_MIDDLEUP,
                };
                let input = INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: 0,
                            dy: 0,
                            mouseData: 0,
                            dwFlags: flag,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                };
                Self::send(&[input]);
            }
            InputEvent::MouseScroll { dx, dy } => {
                if dy.abs() > 0.1 {
                    let input = INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                dx: 0,
                                dy: 0,
                                mouseData: (-*dy * 3.0).round() as i32 as u32,
                                dwFlags: MOUSEEVENTF_WHEEL,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    };
                    Self::send(&[input]);
                }
                if dx.abs() > 0.1 {
                    let input = INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                dx: 0,
                                dy: 0,
                                mouseData: (*dx * 3.0).round() as i32 as u32,
                                dwFlags: MOUSEEVENTF_HWHEEL,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    };
                    Self::send(&[input]);
                }
            }
            InputEvent::Key { code, down, .. } => {
                if let Some(vk) = web_code_to_win32_vk(code) {
                    let flags = if *down { 0 } else { KEYEVENTF_KEYUP };
                    let input = INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: vk,
                                wScan: 0,
                                dwFlags: flags,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    };
                    Self::send(&[input]);
                }
            }
            InputEvent::Text { text } => {
                let mut inputs = Vec::new();
                for unit in text.encode_utf16() {
                    inputs.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: 0,
                                wScan: unit,
                                dwFlags: KEYEVENTF_UNICODE,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                    inputs.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: 0,
                                wScan: unit,
                                dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                }
                if !inputs.is_empty() {
                    Self::send(&inputs);
                }
            }
            InputEvent::ImeToggle => {
                let inputs = [
                    INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VK_HANGUL,
                                wScan: 0,
                                dwFlags: 0,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    },
                    INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VK_HANGUL,
                                wScan: 0,
                                dwFlags: KEYEVENTF_KEYUP,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    },
                ];
                Self::send(&inputs);
            }
        }
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "windows-sendinput"
    }
}

pub struct WindowsClipboard;

const CF_UNICODETEXT_ID: u32 = 13;

impl ClipboardProvider for WindowsClipboard {
    fn get_text(&self) -> Result<String, CaptureError> {
        unsafe {
            if OpenClipboard(null_mut()) == 0 {
                return Ok(String::new());
            }
            let handle = GetClipboardData(CF_UNICODETEXT_ID);
            let mut result = String::new();
            if !handle.is_null() {
                let ptr = GlobalLock(handle) as *const u16;
                if !ptr.is_null() {
                    let mut len = 0usize;
                    while *ptr.add(len) != 0 && len < 1_048_576 {
                        len += 1;
                    }
                    result = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
                    GlobalUnlock(handle);
                }
            }
            CloseClipboard();
            Ok(result)
        }
    }

    fn set_text(&self, text: &str) -> Result<(), CaptureError> {
        let mut utf16: Vec<u16> = text.encode_utf16().collect();
        utf16.push(0);
        let bytes_len = utf16.len() * 2;
        unsafe {
            if OpenClipboard(null_mut()) == 0 {
                return Err(CaptureError::Unavailable("OpenClipboard failed".into()));
            }
            EmptyClipboard();
            let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes_len);
            if !hmem.is_null() {
                let ptr = GlobalLock(hmem);
                if !ptr.is_null() {
                    copy_nonoverlapping(utf16.as_ptr().cast::<u8>(), ptr.cast::<u8>(), bytes_len);
                    GlobalUnlock(hmem);
                    SetClipboardData(CF_UNICODETEXT_ID, hmem);
                }
            }
            CloseClipboard();
        }
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "windows-clipboard"
    }
}

pub fn create_capturer() -> Result<Box<dyn ScreenCapturer>, CaptureError> {
    Ok(Box::new(WindowsCapturer::connect()?))
}

pub fn create_input_injector() -> Box<dyn InputInjector> {
    Box::new(WindowsInputInjector::new())
}

pub fn create_clipboard() -> Arc<dyn ClipboardProvider> {
    Arc::new(WindowsClipboard)
}

pub fn diagnose_system() -> DoctorReport {
    let mut pt = POINT { x: 0, y: 0 };
    let cursor_ok = unsafe { GetCursorPos(&mut pt) } != 0;
    let (ffmpeg_available, hw_encoders) = probe_ffmpeg_and_hw_encoders();
    DoctorReport {
        os: OsKind::Windows,
        session_type: "Win32 Desktop".into(),
        capture_backend: "windows-gdi".into(),
        input_backend: "windows-sendinput".into(),
        audio_backend: "none".into(),
        clipboard_backend: "windows-clipboard".into(),
        ffmpeg_available,
        hw_encoders,
        checks: vec![(
            "Win32 Desktop Session".into(),
            cursor_ok,
            "GetCursorPos".into(),
        )],
        hints: vec![
            "Allow link-anything through Windows Defender Firewall for private/LAN networks."
                .into(),
        ],
    }
}

fn web_code_to_win32_vk(code: &str) -> Option<u16> {
    Some(match code {
        "Backspace" => 0x08,
        "Tab" => 0x09,
        "Enter" | "NumpadEnter" => 0x0D,
        "ShiftLeft" | "ShiftRight" => 0x10,
        "ControlLeft" | "ControlRight" => 0x11,
        "AltLeft" => 0x12,
        "AltRight" | "HangulMode" => VK_HANGUL,
        "CapsLock" => 0x14,
        "Escape" => 0x1B,
        "Space" => 0x20,
        "PageUp" => 0x21,
        "PageDown" => 0x22,
        "End" => 0x23,
        "Home" => 0x24,
        "ArrowLeft" => 0x25,
        "ArrowUp" => 0x26,
        "ArrowRight" => 0x27,
        "ArrowDown" => 0x28,
        "Insert" => 0x2D,
        "Delete" => 0x2E,
        "Digit0" => 0x30,
        "Digit1" => 0x31,
        "Digit2" => 0x32,
        "Digit3" => 0x33,
        "Digit4" => 0x34,
        "Digit5" => 0x35,
        "Digit6" => 0x36,
        "Digit7" => 0x37,
        "Digit8" => 0x38,
        "Digit9" => 0x39,
        "KeyA" => 0x41,
        "KeyB" => 0x42,
        "KeyC" => 0x43,
        "KeyD" => 0x44,
        "KeyE" => 0x45,
        "KeyF" => 0x46,
        "KeyG" => 0x47,
        "KeyH" => 0x48,
        "KeyI" => 0x49,
        "KeyJ" => 0x4A,
        "KeyK" => 0x4B,
        "KeyL" => 0x4C,
        "KeyM" => 0x4D,
        "KeyN" => 0x4E,
        "KeyO" => 0x4F,
        "KeyP" => 0x50,
        "KeyQ" => 0x51,
        "KeyR" => 0x52,
        "KeyS" => 0x53,
        "KeyT" => 0x54,
        "KeyU" => 0x55,
        "KeyV" => 0x56,
        "KeyW" => 0x57,
        "KeyX" => 0x58,
        "KeyY" => 0x59,
        "KeyZ" => 0x5A,
        "MetaLeft" => 0x5B,
        "MetaRight" => 0x5C,
        "F1" => 0x70,
        "F2" => 0x71,
        "F3" => 0x72,
        "F4" => 0x73,
        "F5" => 0x74,
        "F6" => 0x75,
        "F7" => 0x76,
        "F8" => 0x77,
        "F9" => 0x78,
        "F10" => 0x79,
        "F11" => 0x7A,
        "F12" => 0x7B,
        "Semicolon" => 0xBA,
        "Equal" => 0xBB,
        "Comma" => 0xBC,
        "Minus" => 0xBD,
        "Period" => 0xBE,
        "Slash" => 0xBF,
        "Backquote" => 0xC0,
        "BracketLeft" => 0xDB,
        "Backslash" => 0xDC,
        "BracketRight" => 0xDD,
        "Quote" => 0xDE,
        _ => return None,
    })
}
