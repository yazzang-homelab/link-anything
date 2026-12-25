pub mod audio;
pub mod clipboard;
mod ime;
pub mod input;
pub mod pipewire_dl;
mod session_lock;
pub mod wayland_portal;
pub mod x11;
mod x11_keymap;

use std::fs::OpenOptions;
use std::sync::Arc;

use link_protocol::OsKind;

use crate::encoder::probe_ffmpeg_and_hw_encoders;
use crate::headless::HeadlessCapturer;
use crate::{
    command_exists, AudioCapturer, CaptureBackend, CaptureError, ClipboardProvider, DoctorReport,
    InputInjector, ScreenCapturer, SetupProgress, CLIPBOARD, MOUSE_AND_KEYBOARD, SCREEN, SOUND,
};
use wayland_portal::{SetupError, WaylandPortalCapturer};

/// Whether this is a Wayland session. A service may have been started without `WAYLAND_DISPLAY`.
pub fn is_wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v == "wayland")
}

pub fn create_capturer(
    backend: CaptureBackend,
    progress: &SetupProgress,
) -> Result<Box<dyn ScreenCapturer>, CaptureError> {
    match backend {
        CaptureBackend::Headless => return Ok(Box::new(HeadlessCapturer::default())),
        CaptureBackend::Portal => return Ok(Box::new(WaylandPortalCapturer::connect(progress)?)),
        CaptureBackend::X11 => return Ok(Box::new(x11::X11Capturer::connect()?)),
        CaptureBackend::Auto => {}
    }
    if is_wayland_session() {
        match WaylandPortalCapturer::connect(progress) {
            Ok(capturer) => return Ok(Box::new(capturer)),
            // It may work the next time, while X11 shows only a black screen here.
            Err(SetupError::Failed(e)) => return Err(e),
            Err(SetupError::NoPortal(e)) => {
                tracing::warn!("Wayland Portal capture unavailable ({e}); trying X11 fallback");
            }
        }
    }
    if std::env::var("DISPLAY").is_ok() {
        match x11::X11Capturer::connect() {
            Ok(capturer) => return Ok(Box::new(capturer)),
            Err(e) => {
                tracing::warn!("X11 capture unavailable ({e}); falling back to headless");
            }
        }
    }
    tracing::warn!("No active Wayland Portal or X11 display; using headless synthetic display");
    Ok(Box::new(HeadlessCapturer::default()))
}

pub fn create_input_injector() -> Box<dyn InputInjector> {
    input::create_linux_input_injector()
}

pub fn create_audio_capturer() -> Option<Arc<dyn AudioCapturer>> {
    audio::LinuxAudioCapturer::try_start().map(|a| Arc::new(a) as Arc<dyn AudioCapturer>)
}

pub fn create_clipboard() -> Arc<dyn ClipboardProvider> {
    Arc::new(clipboard::LinuxClipboard::detect())
}

pub fn diagnose_system() -> DoctorReport {
    let is_set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    let (wayland, display) = (is_set("WAYLAND_DISPLAY"), is_set("DISPLAY"));
    let x11_ok = display && x11::X11Capturer::connect().is_ok();
    let portal_ok = wayland
        && wayland_portal::is_screencast_portal_available()
        && unsafe { libloading::Library::new("libpipewire-0.3.so.0").is_ok() };
    let uinput_ok = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/uinput")
        .is_ok();

    let capture_backend = match (portal_ok, x11_ok) {
        (true, _) => "wayland-portal-pipewire",
        (_, true) => "x11",
        _ => "headless",
    };
    let input_backend = if uinput_ok {
        "uinput"
    } else if x11_ok {
        "x11-xtest"
    } else if command_exists("xdotool") {
        "xdotool"
    } else {
        "disabled"
    };
    let audio_backend = if command_exists("pw-record") {
        "pipewire (pw-record)"
    } else if command_exists("parec") {
        "pulseaudio (parec)"
    } else {
        "none"
    };
    let clipboard_backend = clipboard::LinuxClipboard::detect()
        .backend_name()
        .to_string();

    let mut report = DoctorReport {
        os: OsKind::Linux,
        session_type: std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into()),
        capture_backend: capture_backend.into(),
        input_backend: input_backend.into(),
        audio_backend: audio_backend.into(),
        clipboard_backend: clipboard_backend.clone(),
        ffmpeg_available: probe_ffmpeg_and_hw_encoders().0,
        hw_encoders: Vec::new(),
        checks: Vec::new(),
        hints: Vec::new(),
    };
    report.check(
        SCREEN,
        if wayland { portal_ok } else { x11_ok },
        capture_backend,
        if wayland {
            "Install PipeWire and xdg-desktop-portal with the backend for your desktop."
        } else {
            "Start Link Anything in a desktop session."
        },
    );
    report.check(
        MOUSE_AND_KEYBOARD,
        uinput_ok || (x11_ok && !wayland),
        input_backend,
        "Install the .deb package, or the rule for /dev/uinput from the README, and log in again.",
    );
    report.check(
        CLIPBOARD,
        clipboard_backend != "memory",
        &clipboard_backend,
        if wayland {
            "Install wl-clipboard to share the clipboard."
        } else {
            "Install xclip to share the clipboard."
        },
    );
    report.check(
        SOUND,
        audio_backend != "none",
        audio_backend,
        "Install pipewire-bin or pulseaudio-utils to send the sound.",
    );
    report.check_video();
    report
}
