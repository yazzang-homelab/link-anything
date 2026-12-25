//! Windows DXGI Desktop Duplication + GDI DIBSection fallback capture,
//! Per-Monitor V2 DPI awareness, Win32 `SendInput` injection, and Clipboard provider.

pub mod dxgi;

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{size_of, size_of_val};
use std::ptr::{copy_nonoverlapping, null_mut};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use link_protocol::{CaptureState, DisplayInfo, InputEvent, MouseBtn, OsKind};
use windows::core::PCSTR;
use windows::Win32::Foundation::BOOL;
use windows::Win32::Graphics::Gdi::HMONITOR as WinHMonitor;
use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::SetProcessDPIAware;
use windows_sys::Win32::Foundation::{
    GetLastError, GlobalFree, BOOL as SYS_BOOL, ERROR_ACCESS_DENIED, LPARAM, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayMonitors,
    GetDC, GetMonitorInfoW, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, HMONITOR, MONITORINFOEXW, SRCCOPY,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop,
    DESKTOP_READOBJECTS, HDESK, UOI_NAME,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::Ime::{
    ImmGetDefaultIMEWnd, IMC_SETCONVERSIONMODE, IME_CMODE_HANGUL,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE,
    KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, VK_HANGUL,
    VK_HANJA, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_SNAPSHOT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetSystemMetrics,
    GetWindowThreadProcessId, SendMessageTimeoutW, GUITHREADINFO, SMTO_ABORTIFHUNG,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WM_IME_CONTROL,
};

use self::dxgi::DxgiCapturer;
use crate::displays::{
    map_normalized_to_desktop_px, map_normalized_to_u16_virtual, select_display,
};
use crate::encoder::probe_ffmpeg_and_hw_encoders;
use crate::motion::Rest;
use crate::{
    fast_frame_hash, CaptureError, CaptureStatus, ClipboardProvider, DirtyRect, DoctorReport,
    InputInjector, PixelFormat, RawFrame, ScreenCapturer, SetupProgress, CLIPBOARD,
    MOUSE_AND_KEYBOARD, SCREEN, SOUND,
};

/// How long to use GDI before setting up DXGI again. That takes a moment, during which the picture
/// stands still, so it is tried less and less often.
const FIRST_DXGI_PAUSE: Duration = Duration::from_secs(1);
const LONGEST_DXGI_PAUSE: Duration = Duration::from_secs(300);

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
    displays_read: Instant,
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
            displays_read: Instant::now(),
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
        self.displays_read = Instant::now();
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
        // Copying from where a monitor used to be works, but gives a black picture.
        if self.displays_read.elapsed() >= Duration::from_millis(500) {
            self.refresh_displays();
        }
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
    /// When to set up DXGI again, and how long to wait after the next failure.
    dxgi_retry: (Instant, Duration),
    /// The monitors when that failed. If they change, there is no need to wait.
    dxgi_failed_with: Vec<DisplayInfo>,
    gdi: WindowsGdiCapturer,
    using_dxgi: bool,
}

impl WindowsCapturer {
    pub fn connect() -> Result<Self, CaptureError> {
        enable_per_monitor_dpi_awareness();
        let gdi = WindowsGdiCapturer::connect()?;
        let mut capturer = Self {
            dxgi: None,
            dxgi_retry: (Instant::now(), FIRST_DXGI_PAUSE),
            dxgi_failed_with: Vec::new(),
            gdi,
            using_dxgi: false,
        };
        capturer.using_dxgi = capturer.dxgi().is_some();
        Ok(capturer)
    }

    /// DXGI, set up again if it was lost.
    fn dxgi(&mut self) -> Option<&mut DxgiCapturer> {
        if self.dxgi.is_some() {
            return self.dxgi.as_mut();
        }
        if self.dxgi_failed_with != self.gdi.displays {
            self.dxgi_failed_with.clone_from(&self.gdi.displays);
            self.dxgi_retry = (Instant::now(), FIRST_DXGI_PAUSE);
        }
        let (not_before, pause) = self.dxgi_retry;
        if Instant::now() >= not_before {
            match DxgiCapturer::connect() {
                Ok(dxgi) => {
                    self.dxgi = Some(dxgi);
                    self.dxgi_retry.1 = FIRST_DXGI_PAUSE;
                }
                Err(e) => {
                    tracing::warn!("DXGI Desktop Duplication unavailable ({e}); using GDI");
                    let next = (pause * 2).min(LONGEST_DXGI_PAUSE);
                    self.dxgi_retry = (Instant::now() + pause, next);
                }
            }
        }
        self.dxgi.as_mut()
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
        let monitors = self.gdi.refresh_displays();
        if self.dxgi.as_ref().is_some_and(|d| !d.matches(&monitors)) {
            // An output cannot be duplicated a second time while the first one exists.
            self.dxgi = None;
            self.dxgi_retry.0 = Instant::now();
        }
        self.dxgi().map_or(monitors, |dxgi| dxgi.displays())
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
        for pause in [Duration::ZERO, FIRST_DXGI_PAUSE] {
            let Some(dxgi) = self.dxgi() else { break };
            match dxgi.capture_into(display_id, out) {
                Ok(status) => {
                    self.using_dxgi = true;
                    return Ok(status);
                }
                Err(err @ CaptureError::InvalidDisplay(_)) => return Err(err),
                Err(CaptureError::Lost(why)) => {
                    tracing::debug!("DXGI has to be set up again: {why}");
                    self.dxgi = None;
                    self.dxgi_retry.0 = Instant::now() + pause;
                }
                Err(e) => {
                    tracing::debug!("DXGI capture fallback to GDI: {e}");
                    break;
                }
            }
        }
        if other_desktop_in_front() {
            return Err(CaptureError::Lost(LOCKED.into()));
        }
        if self.using_dxgi {
            // What GDI saw last is not what the caller has.
            self.gdi.last_hash = None;
            self.using_dxgi = false;
        }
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

const LOCKED: &str = "the lock screen or an administrator prompt is shown";

/// Whether the lock screen, an administrator prompt or the like is shown. Those are on a desktop of
/// their own, which programs of the user cannot capture. GDI gives a black picture meanwhile.
fn other_desktop_in_front() -> bool {
    // SAFETY: the input desktop is closed again, the desktop of the thread must not be closed.
    unsafe {
        let input = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if input.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let name = desktop_name(input);
        CloseDesktop(input);
        let own_name = desktop_name(GetThreadDesktop(GetCurrentThreadId()));
        name.is_some() && own_name.is_some() && name != own_name
    }
}

fn desktop_name(desktop: HDESK) -> Option<Vec<u16>> {
    let mut name = [0u16; 256];
    let mut bytes = 0u32;
    // SAFETY: the buffer is as long as stated.
    let ok = unsafe {
        GetUserObjectInformationW(
            desktop,
            UOI_NAME,
            name.as_mut_ptr().cast::<c_void>(),
            size_of_val(&name) as u32,
            &mut bytes,
        )
    };
    (ok != 0).then(|| name.into_iter().take_while(|&c| c != 0).collect())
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
    displays_read: Instant,
    motion: (Rest, Rest),
    wheel: (Rest, Rest),
    /// What the right Alt key was pressed as.
    right_alt: (u16, bool),
}

impl WindowsInputInjector {
    pub fn new() -> Self {
        enable_per_monitor_dpi_awareness();
        Self {
            displays: enumerate_monitors(),
            displays_read: Instant::now(),
            motion: Default::default(),
            wheel: Default::default(),
            right_alt: (VK_HANGUL, true),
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
            self.displays_read = Instant::now();
        }
    }

    fn inject(&mut self, event: &InputEvent) -> Result<(), CaptureError> {
        match event {
            InputEvent::MouseMoveAbs { x, y, display_id } => {
                // Monitors get moved, turned and unplugged without notice.
                let unknown = display_id
                    .as_deref()
                    .is_some_and(|id| !self.displays.iter().any(|d| d.id == id));
                if unknown || self.displays_read.elapsed() >= Duration::from_secs(1) {
                    self.displays = enumerate_monitors();
                    self.displays_read = Instant::now();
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
                            dx: self.motion.0.add(*dx),
                            dy: self.motion.1.add(*dy),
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
                // A detent of a wheel is 120.
                let up = self.wheel.1.add(-dy * 3.0);
                let right = self.wheel.0.add(dx * 3.0);
                if up != 0 {
                    let input = INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                dx: 0,
                                dy: 0,
                                mouseData: up as u32,
                                dwFlags: MOUSEEVENTF_WHEEL,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    };
                    Self::send(&[input]);
                }
                if right != 0 {
                    let input = INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                dx: 0,
                                dy: 0,
                                mouseData: right as u32,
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
                let key = if code == "AltRight" {
                    if *down {
                        self.right_alt = if hangul_layout_in_front() {
                            (VK_HANGUL, true)
                        } else {
                            (VK_RMENU, true)
                        };
                    }
                    Some(self.right_alt)
                } else {
                    web_code_to_win32_vk(code)
                };
                if let Some((vk, extended)) = key {
                    let scan = match vk {
                        VK_HANGUL => HANGUL_KEY_SCAN,
                        VK_HANJA => HANJA_KEY_SCAN,
                        VK_SNAPSHOT => PRINT_SCREEN_KEY_SCAN,
                        _ => unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) as u16 },
                    };
                    let mut flags = if *down { 0 } else { KEYEVENTF_KEYUP };
                    if extended {
                        flags |= KEYEVENTF_EXTENDEDKEY;
                    }
                    let input = INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: vk,
                                wScan: scan,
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
                if toggle_foreground_ime_conversion() {
                    return Ok(());
                }
                Self::send(&hangul_key_tap());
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
/// Another process (clipboard managers, RDP, Office) often holds the clipboard open for a few
/// milliseconds right after a copy; retry instead of silently dropping the sync.
const OPEN_CLIPBOARD_ATTEMPTS: u32 = 20;
const OPEN_CLIPBOARD_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(10);
/// Same 4 MiB bound the wire protocol enforces, in UTF-16 units.
const MAX_CLIPBOARD_UTF16_UNITS: usize = link_protocol::MAX_CLIPBOARD_BYTES;

/// Owns an open clipboard and closes it on every exit path.
struct OpenClipboardGuard;

impl OpenClipboardGuard {
    fn open() -> Result<Self, CaptureError> {
        for attempt in 0..OPEN_CLIPBOARD_ATTEMPTS {
            // SAFETY: OpenClipboard with a null owner is always valid; success is paired with
            // CloseClipboard in Drop.
            if unsafe { OpenClipboard(null_mut()) } != 0 {
                return Ok(Self);
            }
            if attempt + 1 < OPEN_CLIPBOARD_ATTEMPTS {
                std::thread::sleep(OPEN_CLIPBOARD_RETRY_DELAY);
            }
        }
        Err(CaptureError::Unavailable(format!(
            "OpenClipboard failed after {OPEN_CLIPBOARD_ATTEMPTS} attempts (held by another process)"
        )))
    }
}

impl Drop for OpenClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: only constructed after a successful OpenClipboard on this thread.
        unsafe { CloseClipboard() };
    }
}

impl ClipboardProvider for WindowsClipboard {
    fn get_text(&self) -> Result<String, CaptureError> {
        let _open = OpenClipboardGuard::open()?;
        // SAFETY: the clipboard is open; the handle is only read while locked and the clipboard
        // keeps ownership of it.
        unsafe {
            let handle = GetClipboardData(CF_UNICODETEXT_ID);
            if handle.is_null() {
                // No text on the clipboard (e.g. an image): report an empty string, not stale data.
                return Ok(String::new());
            }
            let ptr = GlobalLock(handle) as *const u16;
            if ptr.is_null() {
                return Ok(String::new());
            }
            let max_units = (GlobalSize(handle) / 2).min(MAX_CLIPBOARD_UTF16_UNITS);
            let mut len = 0usize;
            while len < max_units && *ptr.add(len) != 0 {
                len += 1;
            }
            let result = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            GlobalUnlock(handle);
            Ok(result)
        }
    }

    fn set_text(&self, text: &str) -> Result<(), CaptureError> {
        let mut utf16: Vec<u16> = text.encode_utf16().collect();
        utf16.push(0);
        let bytes_len = utf16.len() * 2;
        let _open = OpenClipboardGuard::open()?;
        // SAFETY: the clipboard is open; the allocation is either handed to the clipboard by a
        // successful SetClipboardData or freed here.
        unsafe {
            if EmptyClipboard() == 0 {
                return Err(CaptureError::Unavailable("EmptyClipboard failed".into()));
            }
            let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes_len);
            if hmem.is_null() {
                return Err(CaptureError::Unavailable("GlobalAlloc failed".into()));
            }
            let ptr = GlobalLock(hmem);
            if ptr.is_null() {
                GlobalFree(hmem);
                return Err(CaptureError::Unavailable("GlobalLock failed".into()));
            }
            copy_nonoverlapping(utf16.as_ptr().cast::<u8>(), ptr.cast::<u8>(), bytes_len);
            GlobalUnlock(hmem);
            if SetClipboardData(CF_UNICODETEXT_ID, hmem).is_null() {
                GlobalFree(hmem);
                return Err(CaptureError::Unavailable("SetClipboardData failed".into()));
            }
        }
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "windows-clipboard"
    }
}

/// `IMC_GETCONVERSIONMODE` (imm.h); not exported by windows-sys 0.59.
const IMC_GETCONVERSIONMODE: WPARAM = 0x0001;
/// Bounds the cross-process IME query so a hung foreground app never stalls input injection.
const IME_CONTROL_TIMEOUT_MS: u32 = 200;
/// Make code of the dedicated 한/영 key (set 1 `E0 F2`); Windows sends it with the extended flag.
const HANGUL_KEY_SCAN: u16 = 0xF2;
/// The same for 한자 (`E0 F1`) and PrintScreen (`E0 37`).
const HANJA_KEY_SCAN: u16 = 0xF1;
const PRINT_SCREEN_KEY_SCAN: u16 = 0x37;

/// Whether the program in front is used with a Korean keyboard layout. The right Alt key is 한/영
/// there, and AltGr or Alt in all others.
fn hangul_layout_in_front() -> bool {
    const LANG_KOREAN: usize = 0x12;
    // SAFETY: plain queries. Thread 0 is the current one.
    let language = |thread| unsafe { GetKeyboardLayout(thread) } as usize & 0xFFFF;
    let in_front = language(unsafe { GetWindowThreadProcessId(GetForegroundWindow(), null_mut()) });
    // Console windows do not tell.
    let language = if in_front == 0 { language(0) } else { in_front };
    language & 0x3FF == LANG_KOREAN
}

/// Flips Hangul/alphanumeric conversion of the foreground window's IME through its default IME
/// window, which works for IMM32 and the TSF Korean IME alike. Returns `false` when the focused
/// window has no IME or does not answer, so the caller can fall back to a key tap.
fn toggle_foreground_ime_conversion() -> bool {
    // SAFETY: plain Win32 queries on window handles; every pointer argument is a local.
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.is_null() {
            return false;
        }
        let thread = GetWindowThreadProcessId(foreground, null_mut());
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..std::mem::zeroed()
        };
        let target = if GetGUIThreadInfo(thread, &mut gui) != 0 && !gui.hwndFocus.is_null() {
            gui.hwndFocus
        } else {
            foreground
        };
        let ime_wnd = ImmGetDefaultIMEWnd(target);
        if ime_wnd.is_null() {
            return false;
        }
        let mut mode: usize = 0;
        if SendMessageTimeoutW(
            ime_wnd,
            WM_IME_CONTROL,
            IMC_GETCONVERSIONMODE,
            0,
            SMTO_ABORTIFHUNG,
            IME_CONTROL_TIMEOUT_MS,
            &mut mode,
        ) == 0
        {
            return false;
        }
        let next = toggled_conversion_mode(mode as u32);
        let mut ignored: usize = 0;
        SendMessageTimeoutW(
            ime_wnd,
            WM_IME_CONTROL,
            IMC_SETCONVERSIONMODE as WPARAM,
            next as LPARAM,
            SMTO_ABORTIFHUNG,
            IME_CONTROL_TIMEOUT_MS,
            &mut ignored,
        ) != 0
    }
}

fn toggled_conversion_mode(mode: u32) -> u32 {
    mode ^ IME_CMODE_HANGUL
}

/// Physical-looking 한/영 tap (`VK_HANGUL` + extended scancode `E0 F2`) for hosts whose focused
/// window exposes no IME window to toggle directly.
fn hangul_key_tap() -> [INPUT; 2] {
    let key = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_HANGUL,
                wScan: HANGUL_KEY_SCAN,
                dwFlags: KEYEVENTF_EXTENDEDKEY | if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    [key(false), key(true)]
}

/// Waits while the computer is locked.
pub fn create_capturer(progress: &SetupProgress) -> Result<Box<dyn ScreenCapturer>, CaptureError> {
    let mut capturer = WindowsCapturer::connect()?;
    if capturer.dxgi.is_none() && other_desktop_in_front() {
        while other_desktop_in_front() {
            if !progress(CaptureState::Locked) {
                return Err(CaptureError::Unavailable(LOCKED.into()));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        capturer = WindowsCapturer::connect()?;
    }
    Ok(Box::new(capturer))
}

pub fn create_input_injector() -> Box<dyn InputInjector> {
    Box::new(WindowsInputInjector::new())
}

pub fn create_clipboard() -> Arc<dyn ClipboardProvider> {
    Arc::new(WindowsClipboard)
}

pub fn diagnose_system() -> DoctorReport {
    const NO_DESKTOP: &str = "Start Link Anything in a desktop session.";
    enable_per_monitor_dpi_awareness();
    let mut pt = POINT { x: 0, y: 0 };
    let desktop_ok = unsafe { GetCursorPos(&mut pt) } != 0;
    let capture_backend = if DxgiCapturer::connect().is_ok() {
        "windows-dxgi"
    } else {
        "windows-gdi"
    };
    let mut report = DoctorReport {
        os: OsKind::Windows,
        session_type: "Windows".into(),
        capture_backend: capture_backend.into(),
        input_backend: "windows-sendinput".into(),
        audio_backend: "none".into(),
        clipboard_backend: "windows-clipboard".into(),
        ffmpeg_available: probe_ffmpeg_and_hw_encoders().0,
        hw_encoders: Vec::new(),
        checks: Vec::new(),
        hints: Vec::new(),
    };
    report.check(SCREEN, desktop_ok, capture_backend, NO_DESKTOP);
    report.check(
        MOUSE_AND_KEYBOARD,
        desktop_ok,
        "windows-sendinput",
        NO_DESKTOP,
    );
    report.check(CLIPBOARD, desktop_ok, "windows-clipboard", NO_DESKTOP);
    report.check(
        SOUND,
        false,
        "none",
        "The sound of this computer cannot be sent yet. That works only on Linux so far.",
    );
    report.check_video();
    report.hints.push(
        "If other devices cannot connect, allow Link Anything in the Windows firewall for private networks."
            .into(),
    );
    report
}

fn web_code_to_win32_vk(code: &str) -> Option<(u16, bool)> {
    Some(match code {
        "Backspace" => (0x08, false),
        "Tab" => (0x09, false),
        "Enter" => (0x0D, false),
        "NumpadEnter" => (0x0D, true),
        "ShiftLeft" => (VK_LSHIFT, false),
        "ShiftRight" => (VK_RSHIFT, false),
        "ControlLeft" => (VK_LCONTROL, false),
        "ControlRight" => (VK_RCONTROL, true),
        "AltLeft" => (VK_LMENU, false),
        // 한/영 on a Korean layout is right Alt reporting VK_HANGUL; the dedicated key is E0 F2.
        "HangulMode" | "Lang1" => (VK_HANGUL, true),
        "HanjaMode" | "Lang2" => (VK_HANJA, true),
        "Pause" => (0x13, false),
        "PrintScreen" => (VK_SNAPSHOT, true),
        "ContextMenu" => (0x5D, true),
        "NumLock" => (0x90, true),
        "ScrollLock" => (0x91, false),
        "IntlBackslash" => (0xE2, false),
        "Numpad0" => (0x60, false),
        "Numpad1" => (0x61, false),
        "Numpad2" => (0x62, false),
        "Numpad3" => (0x63, false),
        "Numpad4" => (0x64, false),
        "Numpad5" => (0x65, false),
        "Numpad6" => (0x66, false),
        "Numpad7" => (0x67, false),
        "Numpad8" => (0x68, false),
        "Numpad9" => (0x69, false),
        "NumpadMultiply" => (0x6A, false),
        "NumpadAdd" => (0x6B, false),
        "NumpadSubtract" => (0x6D, false),
        "NumpadDecimal" => (0x6E, false),
        "NumpadDivide" => (0x6F, true),
        "AudioVolumeMute" => (0xAD, true),
        "AudioVolumeDown" => (0xAE, true),
        "AudioVolumeUp" => (0xAF, true),
        "MediaTrackNext" => (0xB0, true),
        "MediaTrackPrevious" => (0xB1, true),
        "MediaStop" => (0xB2, true),
        "MediaPlayPause" => (0xB3, true),
        "CapsLock" => (0x14, false),
        "Escape" => (0x1B, false),
        "Space" => (0x20, false),
        "PageUp" => (0x21, true),
        "PageDown" => (0x22, true),
        "End" => (0x23, true),
        "Home" => (0x24, true),
        "ArrowLeft" => (0x25, true),
        "ArrowUp" => (0x26, true),
        "ArrowRight" => (0x27, true),
        "ArrowDown" => (0x28, true),
        "Insert" => (0x2D, true),
        "Delete" => (0x2E, true),
        "Digit0" => (0x30, false),
        "Digit1" => (0x31, false),
        "Digit2" => (0x32, false),
        "Digit3" => (0x33, false),
        "Digit4" => (0x34, false),
        "Digit5" => (0x35, false),
        "Digit6" => (0x36, false),
        "Digit7" => (0x37, false),
        "Digit8" => (0x38, false),
        "Digit9" => (0x39, false),
        "KeyA" => (0x41, false),
        "KeyB" => (0x42, false),
        "KeyC" => (0x43, false),
        "KeyD" => (0x44, false),
        "KeyE" => (0x45, false),
        "KeyF" => (0x46, false),
        "KeyG" => (0x47, false),
        "KeyH" => (0x48, false),
        "KeyI" => (0x49, false),
        "KeyJ" => (0x4A, false),
        "KeyK" => (0x4B, false),
        "KeyL" => (0x4C, false),
        "KeyM" => (0x4D, false),
        "KeyN" => (0x4E, false),
        "KeyO" => (0x4F, false),
        "KeyP" => (0x50, false),
        "KeyQ" => (0x51, false),
        "KeyR" => (0x52, false),
        "KeyS" => (0x53, false),
        "KeyT" => (0x54, false),
        "KeyU" => (0x55, false),
        "KeyV" => (0x56, false),
        "KeyW" => (0x57, false),
        "KeyX" => (0x58, false),
        "KeyY" => (0x59, false),
        "KeyZ" => (0x5A, false),
        "MetaLeft" => (0x5B, true),
        "MetaRight" => (0x5C, true),
        "F1" => (0x70, false),
        "F2" => (0x71, false),
        "F3" => (0x72, false),
        "F4" => (0x73, false),
        "F5" => (0x74, false),
        "F6" => (0x75, false),
        "F7" => (0x76, false),
        "F8" => (0x77, false),
        "F9" => (0x78, false),
        "F10" => (0x79, false),
        "F11" => (0x7A, false),
        "F12" => (0x7B, false),
        "Semicolon" => (0xBA, false),
        "Equal" => (0xBB, false),
        "Comma" => (0xBC, false),
        "Minus" => (0xBD, false),
        "Period" => (0xBE, false),
        "Slash" => (0xBF, false),
        "Backquote" => (0xC0, false),
        "BracketLeft" => (0xDB, false),
        "Backslash" => (0xDC, false),
        "BracketRight" => (0xDD, false),
        "Quote" => (0xDE, false),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversion_toggle_flips_only_the_hangul_bit() {
        assert_eq!(toggled_conversion_mode(0), IME_CMODE_HANGUL);
        assert_eq!(toggled_conversion_mode(IME_CMODE_HANGUL), 0);
        // Full-shape (0x8) and other mode bits survive the toggle untouched.
        assert_eq!(toggled_conversion_mode(0x8 | IME_CMODE_HANGUL), 0x8);
        assert_eq!(toggled_conversion_mode(0x8), 0x8 | IME_CMODE_HANGUL);
    }

    #[test]
    fn hangul_key_tap_uses_extended_e0f2_scancode() {
        let [down, up] = hangul_key_tap();
        // SAFETY: both inputs are keyboard inputs built by hangul_key_tap.
        let (down, up) = unsafe { (down.Anonymous.ki, up.Anonymous.ki) };
        assert_eq!(down.wVk, VK_HANGUL);
        assert_eq!(down.wScan, HANGUL_KEY_SCAN);
        assert_eq!(down.dwFlags, KEYEVENTF_EXTENDEDKEY);
        assert_eq!(up.dwFlags, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP);
    }

    #[test]
    fn hangul_web_codes_map_to_extended_vk_hangul() {
        for code in ["HangulMode", "Lang1"] {
            assert_eq!(
                web_code_to_win32_vk(code),
                Some((VK_HANGUL, true)),
                "{code}"
            );
        }
        assert_eq!(web_code_to_win32_vk("AltLeft"), Some((VK_LMENU, false)));
    }

    #[test]
    fn number_pad_and_system_keys_have_virtual_keys() {
        for (code, vk, extended) in [
            ("Numpad0", 0x60, false),
            ("Numpad9", 0x69, false),
            ("NumpadEnter", 0x0D, true),
            ("NumpadDivide", 0x6F, true),
            ("NumLock", 0x90, true),
            ("PrintScreen", VK_SNAPSHOT, true),
            ("ContextMenu", 0x5D, true),
        ] {
            assert_eq!(web_code_to_win32_vk(code), Some((vk, extended)), "{code}");
        }
    }

    #[test]
    fn clipboard_roundtrips_multiline_unicode_text() {
        let clip = WindowsClipboard;
        let text = "한글 clipboard\r\nline 2 ✓";
        clip.set_text(text).expect("set_text");
        assert_eq!(clip.get_text().expect("get_text"), text);
    }
}
