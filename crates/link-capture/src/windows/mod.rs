//! Windows DXGI Desktop Duplication + GDI DIBSection fallback capture,
//! Per-Monitor V2 DPI awareness, Win32 `SendInput` injection, and Clipboard provider.

pub mod dxgi;

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{copy_nonoverlapping, null_mut};
use std::sync::{Arc, Once};
use std::time::{SystemTime, UNIX_EPOCH};

use link_protocol::{DisplayInfo, InputEvent, MouseBtn, OsKind};
use windows::core::PCSTR;
use windows::Win32::Foundation::BOOL;
use windows::Win32::Graphics::Gdi::HMONITOR as WinHMonitor;
use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::SetProcessDPIAware;
use windows_sys::Win32::Foundation::{BOOL as SYS_BOOL, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayMonitors,
    GetDC, GetMonitorInfoW, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, HMONITOR, MONITORINFOEXW, SRCCOPY,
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

use self::dxgi::DxgiCapturer;
use crate::displays::{
    map_normalized_to_desktop_px, map_normalized_to_u16_virtual, select_display,
};
use crate::encoder::probe_ffmpeg_and_hw_encoders;
use crate::{
    fast_frame_hash, CaptureError, CaptureStatus, ClipboardProvider, DirtyRect, DoctorReport,
    InputInjector, PixelFormat, RawFrame, ScreenCapturer,
};

static DPI_INIT: Once = Once::new();

/// Enables Per-Monitor V2 DPI awareness on Windows (falling back to `SetProcessDPIAware`).
pub fn enable_per_monitor_dpi_awareness() {
    DPI_INIT.call_once(|| unsafe {
        if let Ok(user32) = GetModuleHandleA(PCSTR(c"user32.dll".as_ptr().cast::<u8>())) {
            if let Some(proc_fn) = GetProcAddress(
                user32,
                PCSTR(c"SetProcessDpiAwarenessContext".as_ptr().cast::<u8>()),
            ) {
                type SetDpiCtxFn = unsafe extern "system" fn(DPI_AWARENESS_CONTEXT) -> BOOL;
                let set_ctx = std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    SetDpiCtxFn,
                >(proc_fn);
                if set_ctx(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).as_bool() {
                    return;
                }
            }
        }
        let _ = SetProcessDPIAware();
    });
}

pub(crate) fn canonical_win_display_id(device_name: &str, fallback_idx: usize) -> String {
    let cleaned: String = device_name
        .trim_start_matches(['\\', '.', '/'])
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if cleaned.is_empty() {
        format!("win-{fallback_idx}")
    } else {
        format!("win-{cleaned}")
    }
}

pub(crate) fn disambiguate_display_ids(displays: &mut [DisplayInfo]) {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for d in displays.iter_mut() {
        let count = seen.entry(d.id.clone()).or_insert(0);
        *count += 1;
        if *count > 1 {
            d.id = format!("{}-{}", d.id, *count);
        }
    }
}

pub(crate) fn query_monitor_scale(hmonitor: WinHMonitor) -> f32 {
    let mut dpix = 96u32;
    let mut dpiy = 96u32;
    if unsafe { GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpix, &mut dpiy) }.is_ok()
        && dpix > 0
    {
        (dpix as f32 / 96.0).max(1.0)
    } else {
        1.0
    }
}

/// Reusable Win32 GDI DIBSection capturer used as fallback for DXGI (UAC / secure desktop / RDP).
pub struct WindowsGdiCapturer {
    displays: Vec<DisplayInfo>,
    hdc_screen: HDC,
    hdc_mem: HDC,
    hbmp: HBITMAP,
    old_obj: HGDIOBJ,
    bits_ptr: *mut u8,
    dib_w: i32,
    dib_h: i32,
    last_display_id: Option<String>,
    last_hash: Option<u64>,
    frame_seq: u64,
}

unsafe impl Send for WindowsGdiCapturer {}

impl WindowsGdiCapturer {
    pub fn connect() -> Result<Self, CaptureError> {
        enable_per_monitor_dpi_awareness();
        let displays = enumerate_monitors();
        Ok(Self {
            displays,
            hdc_screen: null_mut(),
            hdc_mem: null_mut(),
            hbmp: null_mut(),
            old_obj: null_mut(),
            bits_ptr: null_mut(),
            dib_w: 0,
            dib_h: 0,
            last_display_id: None,
            last_hash: None,
            frame_seq: 0,
        })
    }

    fn release_dib(&mut self) {
        unsafe {
            if !self.hdc_mem.is_null() && !self.old_obj.is_null() {
                SelectObject(self.hdc_mem, self.old_obj);
                self.old_obj = null_mut();
            }
            if !self.hbmp.is_null() {
                DeleteObject(self.hbmp);
                self.hbmp = null_mut();
            }
            if !self.hdc_mem.is_null() {
                DeleteDC(self.hdc_mem);
                self.hdc_mem = null_mut();
            }
            if !self.hdc_screen.is_null() {
                ReleaseDC(null_mut(), self.hdc_screen);
                self.hdc_screen = null_mut();
            }
        }
        self.bits_ptr = null_mut();
        self.dib_w = 0;
        self.dib_h = 0;
    }

    fn ensure_dib(&mut self, w: i32, h: i32) -> Result<(), CaptureError> {
        if !self.hdc_screen.is_null()
            && !self.hdc_mem.is_null()
            && !self.hbmp.is_null()
            && !self.bits_ptr.is_null()
            && self.dib_w == w
            && self.dib_h == h
        {
            return Ok(());
        }

        self.release_dib();

        unsafe {
            let hdc_screen = GetDC(null_mut());
            if hdc_screen.is_null() {
                return Err(CaptureError::Unavailable("GetDC(0) failed".into()));
            }
            let hdc_mem = CreateCompatibleDC(hdc_screen);
            if hdc_mem.is_null() {
                ReleaseDC(null_mut(), hdc_screen);
                return Err(CaptureError::Unavailable(
                    "CreateCompatibleDC failed".into(),
                ));
            }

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

            let mut bits: *mut c_void = null_mut();
            let hbmp = CreateDIBSection(hdc_screen, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if hbmp.is_null() || bits.is_null() {
                if !hbmp.is_null() {
                    DeleteObject(hbmp);
                }
                DeleteDC(hdc_mem);
                ReleaseDC(null_mut(), hdc_screen);
                return Err(CaptureError::Unavailable("CreateDIBSection failed".into()));
            }
            let old_obj = SelectObject(hdc_mem, hbmp);

            self.hdc_screen = hdc_screen;
            self.hdc_mem = hdc_mem;
            self.hbmp = hbmp;
            self.old_obj = old_obj;
            self.bits_ptr = bits.cast::<u8>();
            self.dib_w = w;
            self.dib_h = h;
        }
        Ok(())
    }
}

impl Drop for WindowsGdiCapturer {
    fn drop(&mut self) {
        self.release_dib();
    }
}

impl ScreenCapturer for WindowsGdiCapturer {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.displays.clone()
    }

    fn refresh_displays(&mut self) -> Vec<DisplayInfo> {
        self.displays = enumerate_monitors();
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
                .ok_or_else(|| CaptureError::Unavailable("no Windows monitors found".into()))?,
        };

        let w = disp.width as i32;
        let h = disp.height as i32;
        self.ensure_dib(w, h)?;

        let total_bytes = (disp.width * disp.height * 4) as usize;
        let prev_ready = !out.data.is_empty()
            && out.width == disp.width
            && out.height == disp.height
            && self.last_display_id.as_deref() == Some(disp.id.as_str());

        let ok = unsafe {
            BitBlt(
                self.hdc_mem,
                0,
                0,
                w,
                h,
                self.hdc_screen,
                disp.x,
                disp.y,
                SRCCOPY,
            )
        };
        if ok == 0 {
            self.release_dib();
            return Err(CaptureError::Unavailable("GDI BitBlt failed".into()));
        }

        out.data.resize(total_bytes, 0);
        unsafe {
            copy_nonoverlapping(self.bits_ptr, out.data.as_mut_ptr(), total_bytes);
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
        "windows-gdi"
    }
}

/// Primary Windows screen capturer: DXGI Desktop Duplication with automatic GDI DIBSection fallback.
pub struct WindowsCapturer {
    dxgi: Option<DxgiCapturer>,
    gdi: WindowsGdiCapturer,
    using_dxgi: bool,
}

impl WindowsCapturer {
    pub fn connect() -> Result<Self, CaptureError> {
        enable_per_monitor_dpi_awareness();
        let gdi = WindowsGdiCapturer::connect()?;
        let dxgi = match DxgiCapturer::connect() {
            Ok(d) => Some(d),
            Err(e) => {
                tracing::warn!("DXGI Desktop Duplication unavailable ({e}); using GDI fallback");
                None
            }
        };
        let using_dxgi = dxgi.is_some();
        Ok(Self {
            dxgi,
            gdi,
            using_dxgi,
        })
    }
}

impl ScreenCapturer for WindowsCapturer {
    fn displays(&self) -> Vec<DisplayInfo> {
        if let Some(dxgi) = &self.dxgi {
            let ds = dxgi.displays();
            if !ds.is_empty() {
                return ds;
            }
        }
        self.gdi.displays()
    }

    fn refresh_displays(&mut self) -> Vec<DisplayInfo> {
        let gdi_displays = self.gdi.refresh_displays();
        if let Some(dxgi) = &mut self.dxgi {
            let ds = dxgi.refresh_displays();
            if !ds.is_empty() {
                return ds;
            }
        }
        gdi_displays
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
        if let Some(dxgi) = &mut self.dxgi {
            match dxgi.capture_into(display_id, out) {
                Ok(status) => {
                    self.using_dxgi = true;
                    return Ok(status);
                }
                Err(err @ CaptureError::InvalidDisplay(_)) => return Err(err),
                Err(e) => {
                    tracing::debug!("DXGI capture fallback to GDI: {e}");
                }
            }
        }
        self.using_dxgi = false;
        self.gdi.capture_into(display_id, out)
    }

    fn backend_name(&self) -> &'static str {
        if self.using_dxgi {
            "windows-dxgi"
        } else {
            "windows-gdi"
        }
    }
}

unsafe extern "system" fn enum_monitor_cb(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _lprect: *mut RECT,
    lparam: LPARAM,
) -> SYS_BOOL {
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
        let id = canonical_win_display_id(&name, idx);
        let scale = query_monitor_scale(WinHMonitor(hmonitor));
        list.push(DisplayInfo {
            id,
            name: if name.is_empty() {
                format!("Display {}", idx + 1)
            } else {
                name
            },
            width: w,
            height: h,
            x: rc.left,
            y: rc.top,
            scale,
            primary,
        });
    }
    1
}

fn enumerate_monitors() -> Vec<DisplayInfo> {
    enable_per_monitor_dpi_awareness();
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
    } else if !list.iter().any(|d| d.primary) {
        list[0].primary = true;
    }
    disambiguate_display_ids(&mut list);
    list
}

pub struct WindowsInputInjector {
    displays: Vec<DisplayInfo>,
}

impl WindowsInputInjector {
    pub fn new() -> Self {
        enable_per_monitor_dpi_awareness();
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
    fn update_displays(&mut self, displays: &[DisplayInfo]) {
        if !displays.is_empty() {
            self.displays = displays.to_vec();
        }
    }

    fn inject(&mut self, event: &InputEvent) -> Result<(), CaptureError> {
        match event {
            InputEvent::MouseMoveAbs { x, y, display_id } => {
                if let Some(id) = display_id.as_deref() {
                    if !self.displays.iter().any(|d| d.id == id) {
                        let refreshed = enumerate_monitors();
                        if !refreshed.is_empty() {
                            self.displays = refreshed;
                        }
                    }
                }

                let (norm_x, norm_y) = if !self.displays.is_empty() {
                    let (vx, vy, vw, vh) = unsafe {
                        (
                            GetSystemMetrics(SM_XVIRTUALSCREEN),
                            GetSystemMetrics(SM_YVIRTUALSCREEN),
                            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1) as u32,
                            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1) as u32,
                        )
                    };
                    let (px, py) =
                        map_normalized_to_desktop_px(&self.displays, display_id.as_deref(), *x, *y);
                    if vw > 1 && vh > 1 {
                        let nx = ((px - vx) as f64 * 65535.0 / (vw - 1) as f64)
                            .round()
                            .clamp(0.0, 65535.0) as i32;
                        let ny = ((py - vy) as f64 * 65535.0 / (vh - 1) as f64)
                            .round()
                            .clamp(0.0, 65535.0) as i32;
                        (nx, ny)
                    } else {
                        map_normalized_to_u16_virtual(&self.displays, display_id.as_deref(), *x, *y)
                    }
                } else {
                    map_normalized_to_u16_virtual(&self.displays, display_id.as_deref(), *x, *y)
                };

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
    enable_per_monitor_dpi_awareness();
    let mut pt = POINT { x: 0, y: 0 };
    let cursor_ok = unsafe { GetCursorPos(&mut pt) } != 0;
    let dxgi_ok = DxgiCapturer::connect().is_ok();
    let (ffmpeg_available, hw_encoders) = probe_ffmpeg_and_hw_encoders();
    DoctorReport {
        os: OsKind::Windows,
        session_type: "Win32 Desktop".into(),
        capture_backend: if dxgi_ok {
            "windows-dxgi".into()
        } else {
            "windows-gdi".into()
        },
        input_backend: "windows-sendinput".into(),
        audio_backend: "none".into(),
        clipboard_backend: "windows-clipboard".into(),
        ffmpeg_available,
        hw_encoders,
        checks: vec![
            (
                "Win32 Desktop Session".into(),
                cursor_ok,
                "GetCursorPos".into(),
            ),
            (
                "DXGI Desktop Duplication".into(),
                dxgi_ok,
                "IDXGIOutputDuplication".into(),
            ),
        ],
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
