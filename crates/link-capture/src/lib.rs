//! Cross-platform screen capture, video encoding, audio loopback capture,
//! input injection, and clipboard abstraction for `link-anything`.

pub mod activity;
pub mod displays;
pub mod encoder;
pub mod h264_color;
pub mod headless;
pub mod keep_awake;
#[cfg(any(target_os = "macos", test))]
mod mac_input;
mod motion;
pub mod parallel;
#[cfg(any(target_os = "windows", test))]
mod rotation;
mod scale;
pub mod scroll;
mod tiles;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(unix)]
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use link_protocol::{CaptureState, DisplayInfo, HostCapabilities, InputEvent, OsKind};
use tokio::sync::broadcast;

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("capture backend unavailable: {0}")]
    Unavailable(String),
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("invalid display id: {0}")]
    InvalidDisplay(String),
    /// The running capture ended (sharing was stopped, the compositor restarted, ...). This capturer
    /// will not deliver frames any more; a new one has to be created.
    #[error("screen capture ended: {0}")]
    Lost(String),
    #[error("encoder error: {0}")]
    Encoder(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Other(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PixelFormat {
    #[default]
    Bgra,
    Rgba,
}

/// Raw uncompressed frame captured from a host monitor.
#[derive(Debug, Clone, Default)]
pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: PixelFormat,
    pub data: Vec<u8>,
    pub timestamp_ms: u64,
}

/// Rectangular pixel region that changed between frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirtyRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Outcome of an incremental/zero-copy `ScreenCapturer::capture_into` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureStatus {
    Captured {
        dirty_rects: Vec<DirtyRect>,
        frame_seq: u64,
    },
    Unchanged,
}

/// Outcome of an `Arc`-backed `ScreenCapturer::capture_arc` call.
#[derive(Debug, Clone)]
pub enum CaptureArcStatus {
    Captured {
        frame: Arc<RawFrame>,
        dirty_rects: Vec<DirtyRect>,
        frame_seq: u64,
    },
    Unchanged,
}

/// Clips `incoming` dirty rects to `(frame_w, frame_h)`, appends non-empty rects to `base`,
/// and collapses `base` to a single full-frame rect if `base.len() > 32` or total area >= 65%.
pub fn merge_dirty_rects(
    base: &mut Vec<DirtyRect>,
    incoming: &[DirtyRect],
    frame_w: u32,
    frame_h: u32,
) {
    if frame_w == 0 || frame_h == 0 {
        base.clear();
        return;
    }

    let full = DirtyRect {
        x: 0,
        y: 0,
        width: frame_w,
        height: frame_h,
    };

    if base.len() == 1 && base[0] == full {
        return;
    }

    for &r in incoming {
        let x0 = r.x.min(frame_w);
        let y0 = r.y.min(frame_h);
        let x1 = r.x.saturating_add(r.width).min(frame_w);
        let y1 = r.y.saturating_add(r.height).min(frame_h);
        if x1 > x0 && y1 > y0 {
            base.push(DirtyRect {
                x: x0,
                y: y0,
                width: x1 - x0,
                height: y1 - y0,
            });
        }
    }

    if base.len() > 32 {
        base.clear();
        base.push(full);
        return;
    }

    let screen_area = (frame_w as u64).saturating_mul(frame_h as u64);
    let total_area: u64 = base
        .iter()
        .map(|r| (r.width as u64).saturating_mul(r.height as u64))
        .sum();
    if total_area.saturating_mul(100) >= screen_area.saturating_mul(65) {
        base.clear();
        base.push(full);
    }
}

/// Computes a fast 64-bit content hash over active pixel rows of `frame`.
pub fn fast_frame_hash(frame: &RawFrame) -> u64 {
    const K0: u64 = 0x517c_c1b7_2722_0a95;
    const K1: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut h0 = (frame.width as u64).wrapping_mul(K0)
        ^ ((frame.height as u64) << 32)
        ^ (frame.format as u64);
    let mut h1 = K1 ^ (frame.data.len() as u64);

    let row_bytes = (frame.width as usize).saturating_mul(4);
    let stride = (frame.stride as usize).max(row_bytes);
    if row_bytes == 0 || frame.height == 0 || frame.data.is_empty() {
        return h0 ^ h1;
    }

    for y in 0..frame.height as usize {
        let start = y.saturating_mul(stride);
        let end = start.saturating_add(row_bytes);
        if end > frame.data.len() {
            break;
        }
        let row = &frame.data[start..end];
        let (chunks, rem) = row.as_chunks::<16>();
        for c in chunks {
            let w0 = u64::from_le_bytes(c[0..8].try_into().unwrap());
            let w1 = u64::from_le_bytes(c[8..16].try_into().unwrap());
            h0 = h0.wrapping_add(w0).wrapping_mul(K0);
            h1 = h1.wrapping_add(w1).wrapping_mul(K1);
        }
        for &b in rem {
            h0 = (h0 ^ (b as u64)).wrapping_mul(K0);
        }
    }

    h0 ^ h1.rotate_left(27)
}

/// Requested capture backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaptureBackend {
    #[default]
    Auto,
    Portal,
    X11,
    Headless,
}

impl CaptureBackend {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "portal" | "wayland" => Some(Self::Portal),
            "x11" => Some(Self::X11),
            "headless" | "synthetic" | "mock" => Some(Self::Headless),
            _ => None,
        }
    }
}

/// Captures desktop monitors as raw BGRA/RGBA frames.
pub trait ScreenCapturer: Send {
    fn displays(&self) -> Vec<DisplayInfo>;
    fn refresh_displays(&mut self) -> Vec<DisplayInfo> {
        self.displays()
    }
    fn capture_frame(&mut self, display_id: Option<&str>) -> Result<RawFrame, CaptureError>;
    fn capture_into(
        &mut self,
        display_id: Option<&str>,
        out: &mut RawFrame,
    ) -> Result<CaptureStatus, CaptureError> {
        let prev_ready = !out.data.is_empty();
        let prev_hash = if prev_ready {
            Some(fast_frame_hash(out))
        } else {
            None
        };
        let frame = self.capture_frame(display_id)?;
        let new_hash = fast_frame_hash(&frame);
        let same = prev_ready
            && prev_hash == Some(new_hash)
            && out.width == frame.width
            && out.height == frame.height
            && out.stride == frame.stride
            && out.format == frame.format;
        *out = frame;
        if same {
            Ok(CaptureStatus::Unchanged)
        } else {
            Ok(CaptureStatus::Captured {
                dirty_rects: vec![DirtyRect {
                    x: 0,
                    y: 0,
                    width: out.width,
                    height: out.height,
                }],
                frame_seq: out.timestamp_ms.max(1),
            })
        }
    }
    fn set_frame_wakeup(&mut self, _wakeup: Arc<dyn Fn() + Send + Sync>) {}
    fn capture_arc(
        &mut self,
        display_id: Option<&str>,
        scratch: &mut RawFrame,
    ) -> Result<CaptureArcStatus, CaptureError> {
        match self.capture_into(display_id, scratch)? {
            CaptureStatus::Captured {
                dirty_rects,
                frame_seq,
            } => Ok(CaptureArcStatus::Captured {
                frame: Arc::new(scratch.clone()),
                dirty_rects,
                frame_seq,
            }),
            CaptureStatus::Unchanged => Ok(CaptureArcStatus::Unchanged),
        }
    }
    fn backend_name(&self) -> &'static str;
}

/// Injects mouse, keyboard, and IME events on the host.
pub trait InputInjector: Send {
    fn inject(&mut self, event: &InputEvent) -> Result<(), CaptureError>;
    fn update_displays(&mut self, _displays: &[DisplayInfo]) {}
    fn backend_name(&self) -> &'static str;
}

/// Captures system audio playback into PCM s16le chunks.
pub trait AudioCapturer: Send + Sync {
    fn subscribe(&self) -> broadcast::Receiver<Vec<u8>>;
    fn sample_rate(&self) -> u32;
    fn channels(&self) -> u16;
    fn backend_name(&self) -> &'static str;
}

/// Reads and writes plain-text host clipboard contents.
pub trait ClipboardProvider: Send + Sync {
    fn get_text(&self) -> Result<String, CaptureError>;
    fn set_text(&self, text: &str) -> Result<(), CaptureError>;
    fn backend_name(&self) -> &'static str;
}

/// Diagnostic report printed by `link-anything doctor`.
#[derive(Debug, Clone)]
pub struct DoctorReport {
    pub os: OsKind,
    pub session_type: String,
    pub capture_backend: String,
    pub input_backend: String,
    pub audio_backend: String,
    pub clipboard_backend: String,
    pub ffmpeg_available: bool,
    pub hw_encoders: Vec<String>,
    pub checks: Vec<(String, bool, String)>,
    pub hints: Vec<String>,
}

impl DoctorReport {
    /// Adds the result of a check, and what to do about it if it failed.
    pub(crate) fn check(&mut self, label: &str, ok: bool, detail: &str, hint: &str) {
        self.checks.push((label.into(), ok, detail.into()));
        if !ok && !self.hints.iter().any(|h| h == hint) {
            self.hints.push(hint.into());
        }
    }

    /// The checks of video that are the same on every system. They try out the encoders.
    pub(crate) fn check_video(&mut self) {
        let hw_encoder = encoder::probe_working_hw_encoder();
        self.check(
            VIDEO_FILES,
            self.ffmpeg_available,
            "ffmpeg",
            "Install ffmpeg to play MKV and AVI files on other devices.",
        );
        self.check(
            "Video encoding on the graphics card",
            hw_encoder.is_some(),
            hw_encoder.as_deref().unwrap_or("CPU (OpenH264)"),
            "It works without, but uses more of the processor. It needs ffmpeg and a graphics driver with video support.",
        );
        self.hw_encoders = hw_encoder.into_iter().collect();
    }

    /// Whether `label`, one of the constants below, was checked and does not work.
    pub fn failed(&self, label: &str) -> bool {
        self.checks.iter().any(|(l, ok, _)| l == label && !ok)
    }
}

/// Labels of the checks in a [`DoctorReport`].
pub const SCREEN: &str = "Screen capture";
pub const MOUSE_AND_KEYBOARD: &str = "Mouse and keyboard";
pub const CLIPBOARD: &str = "Clipboard";
pub const SOUND: &str = "Sound";
pub const VIDEO_FILES: &str = "Video files of all kinds";

/// Called while a capturer is being set up and cannot deliver frames yet, with the reason: the
/// computer is locked, or someone has to allow screen sharing. Returning `false` stops the wait.
pub type SetupProgress = Arc<dyn Fn(CaptureState) -> bool + Send + Sync>;

/// How long [`create_capturer`] waits for an unlock or for an answer to the sharing dialog.
const CREATE_CAPTURER_PATIENCE: Duration = Duration::from_secs(30);

/// Automatically creates the best `ScreenCapturer` for the current platform and preference. Gives
/// up after half a minute if someone at the computer would have to do something first.
pub fn create_capturer(backend: CaptureBackend) -> Result<Box<dyn ScreenCapturer>, CaptureError> {
    let started = Instant::now();
    let progress = move |_| started.elapsed() < CREATE_CAPTURER_PATIENCE;
    create_capturer_with_progress(backend, Arc::new(progress))
}

/// Like [`create_capturer`], but waits as long as it takes for the computer to be unlocked and for
/// screen sharing to be allowed. Call it without holding locks that other tasks need.
///
/// `progress` runs on the calling thread, at least once per second and whenever the reason changes.
/// `CaptureState::Unavailable` means that the desktop is just slow to answer.
pub fn create_capturer_with_progress(
    backend: CaptureBackend,
    progress: SetupProgress,
) -> Result<Box<dyn ScreenCapturer>, CaptureError> {
    if backend == CaptureBackend::Headless {
        return Ok(Box::new(headless::HeadlessCapturer::default()));
    }

    #[cfg(target_os = "linux")]
    {
        linux::create_capturer(backend, &progress)
    }

    #[cfg(target_os = "macos")]
    {
        let _ = backend;
        macos::create_capturer(&progress)
    }

    #[cfg(target_os = "windows")]
    {
        let _ = backend;
        windows::create_capturer(&progress)
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = progress;
        Ok(Box::new(headless::HeadlessCapturer::default()))
    }
}

/// Creates the best `InputInjector` for the current platform and capture backend.
pub fn create_input_injector(backend: CaptureBackend) -> Box<dyn InputInjector> {
    if backend == CaptureBackend::Headless {
        return Box::new(headless::MockInputInjector::default());
    }

    #[cfg(target_os = "linux")]
    {
        linux::create_input_injector()
    }

    #[cfg(target_os = "macos")]
    {
        macos::create_input_injector()
    }

    #[cfg(target_os = "windows")]
    {
        windows::create_input_injector()
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        Box::new(headless::MockInputInjector::default())
    }
}

/// Creates an `AudioCapturer` if desktop audio capture is supported on the current host.
pub fn create_audio_capturer(backend: CaptureBackend) -> Option<Arc<dyn AudioCapturer>> {
    if backend == CaptureBackend::Headless {
        return None;
    }

    #[cfg(target_os = "linux")]
    {
        linux::create_audio_capturer()
    }

    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Creates the best `ClipboardProvider` for the current platform.
pub fn create_clipboard(backend: CaptureBackend) -> Arc<dyn ClipboardProvider> {
    if backend == CaptureBackend::Headless {
        return Arc::new(headless::MemoryClipboard::default());
    }

    #[cfg(target_os = "linux")]
    {
        linux::create_clipboard()
    }

    #[cfg(target_os = "macos")]
    {
        macos::create_clipboard()
    }

    #[cfg(target_os = "windows")]
    {
        windows::create_clipboard()
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        Arc::new(headless::MemoryClipboard::default())
    }
}

/// Probes host runtime capabilities for `/api/host` and `link-anything doctor`.
pub fn diagnose_system() -> DoctorReport {
    #[cfg(target_os = "linux")]
    {
        linux::diagnose_system()
    }

    #[cfg(target_os = "macos")]
    {
        macos::diagnose_system()
    }

    #[cfg(target_os = "windows")]
    {
        windows::diagnose_system()
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let (ffmpeg_available, hw_encoders) = encoder::probe_ffmpeg_and_hw_encoders();
        DoctorReport {
            os: OsKind::current_host(),
            session_type: "unknown".into(),
            capture_backend: "headless".into(),
            input_backend: "mock".into(),
            audio_backend: "none".into(),
            clipboard_backend: "memory".into(),
            ffmpeg_available,
            hw_encoders,
            checks: vec![],
            hints: vec![],
        }
    }
}

/// Summarizes host runtime capabilities into `HostCapabilities`.
pub fn detect_capabilities(
    capture_backend: &str,
    input_backend: &str,
    audio_available: bool,
    clipboard_available: bool,
) -> HostCapabilities {
    let (ffmpeg_available, hw_encoders) = encoder::probe_ffmpeg_and_hw_encoders();
    HostCapabilities {
        os: OsKind::current_host(),
        capture_backend: capture_backend.to_string(),
        input_backend: input_backend.to_string(),
        audio_available,
        clipboard_available,
        webrtc_h264: true,
        ffmpeg_available,
        hw_encoders,
    }
}

/// Enables Per-Monitor V2 DPI awareness on Windows (no-op on other platforms).
pub fn enable_per_monitor_dpi_awareness() {
    #[cfg(target_os = "windows")]
    windows::enable_per_monitor_dpi_awareness();
}

#[cfg(unix)]
pub(crate) fn command_exists(name: &str) -> bool {
    Command::new("which")
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}
