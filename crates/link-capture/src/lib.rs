//! Cross-platform screen capture, video encoding, audio loopback capture,
//! input injection, and clipboard abstraction for `link-anything`.

pub mod encoder;
pub mod headless;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(unix)]
use std::process::Command;
use std::sync::Arc;

use link_protocol::{DisplayInfo, HostCapabilities, InputEvent, OsKind};
use tokio::sync::broadcast;

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("capture backend unavailable: {0}")]
    Unavailable(String),
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("invalid display id: {0}")]
    InvalidDisplay(String),
    #[error("encoder error: {0}")]
    Encoder(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Other(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Bgra,
    Rgba,
}

/// Raw uncompressed frame captured from a host monitor.
#[derive(Debug, Clone)]
pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: PixelFormat,
    pub data: Vec<u8>,
    pub timestamp_ms: u64,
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
    fn capture_frame(&mut self, display_id: Option<&str>) -> Result<RawFrame, CaptureError>;
    fn backend_name(&self) -> &'static str;
}

/// Injects mouse, keyboard, and IME events on the host.
pub trait InputInjector: Send {
    fn inject(&mut self, event: &InputEvent) -> Result<(), CaptureError>;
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

/// Automatically creates the best `ScreenCapturer` for the current platform and preference.
pub fn create_capturer(backend: CaptureBackend) -> Result<Box<dyn ScreenCapturer>, CaptureError> {
    if backend == CaptureBackend::Headless {
        return Ok(Box::new(headless::HeadlessCapturer::default()));
    }

    #[cfg(target_os = "linux")]
    {
        linux::create_capturer(backend)
    }

    #[cfg(target_os = "macos")]
    {
        let _ = backend;
        macos::create_capturer()
    }

    #[cfg(target_os = "windows")]
    {
        let _ = backend;
        windows::create_capturer()
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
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

#[cfg(unix)]
pub(crate) fn command_exists(name: &str) -> bool {
    Command::new("which")
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}
