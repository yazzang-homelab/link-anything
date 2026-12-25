pub mod audio;
pub mod clipboard;
mod ime;
pub mod input;
pub mod pipewire_dl;
pub mod wayland_portal;
pub mod x11;

use std::fs::OpenOptions;
use std::sync::Arc;

use link_protocol::OsKind;

use crate::encoder::{probe_ffmpeg_and_hw_encoders, probe_working_hw_encoder};
use crate::headless::HeadlessCapturer;
use crate::{
    command_exists, AudioCapturer, CaptureBackend, CaptureError, ClipboardProvider, DoctorReport,
    InputInjector, ScreenCapturer,
};

pub fn create_capturer(backend: CaptureBackend) -> Result<Box<dyn ScreenCapturer>, CaptureError> {
    match backend {
        CaptureBackend::Headless => Ok(Box::new(HeadlessCapturer::default())),
        CaptureBackend::Portal => Ok(Box::new(wayland_portal::WaylandPortalCapturer::connect()?)),
        CaptureBackend::X11 => Ok(Box::new(x11::X11Capturer::connect()?)),
        CaptureBackend::Auto => {
            if std::env::var("WAYLAND_DISPLAY").is_ok() {
                match wayland_portal::WaylandPortalCapturer::connect() {
                    Ok(cap) => return Ok(Box::new(cap)),
                    Err(e) => {
                        tracing::warn!(
                            "Wayland Portal capture unavailable ({e}); trying X11 fallback"
                        );
                    }
                }
            }
            if std::env::var("DISPLAY").is_ok() {
                match x11::X11Capturer::connect() {
                    Ok(cap) => return Ok(Box::new(cap)),
                    Err(e) => {
                        tracing::warn!("X11 capture unavailable ({e}); falling back to headless");
                    }
                }
            }
            tracing::warn!(
                "No active Wayland Portal or X11 display; using headless synthetic display"
            );
            Ok(Box::new(HeadlessCapturer::default()))
        }
    }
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
    let (ffmpeg_available, _) = probe_ffmpeg_and_hw_encoders();
    let hw_encoder = probe_working_hw_encoder();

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

    let mut checks = Vec::new();
    let mut hints = Vec::new();
    let mut check = |label: &str, ok: bool, detail: &str, hint: &str| {
        checks.push((label.to_string(), ok, detail.to_string()));
        if !ok {
            hints.push(hint.to_string());
        }
    };
    check(
        "Screen capture",
        if wayland { portal_ok } else { x11_ok },
        capture_backend,
        if wayland {
            "Install PipeWire and xdg-desktop-portal with the backend for your desktop."
        } else {
            "Start Link Anything in a desktop session."
        },
    );
    check(
        "Mouse and keyboard",
        uinput_ok || (x11_ok && !wayland),
        input_backend,
        "Install the .deb package, or the rule for /dev/uinput from the README, and log in again.",
    );
    check(
        "Clipboard",
        clipboard_backend != "memory",
        &clipboard_backend,
        if wayland {
            "Install wl-clipboard to share the clipboard."
        } else {
            "Install xclip to share the clipboard."
        },
    );
    check(
        "Sound",
        audio_backend != "none",
        audio_backend,
        "Install pipewire-bin or pulseaudio-utils to send the sound.",
    );
    check(
        "Video files of all kinds",
        ffmpeg_available,
        "ffmpeg",
        "Install ffmpeg to play MKV and AVI files on other devices.",
    );
    check(
        "Video encoding on the graphics card",
        hw_encoder.is_some(),
        hw_encoder.as_deref().unwrap_or("CPU (OpenH264)"),
        "It works without, but uses more of the processor. It needs ffmpeg and a graphics driver with video support.",
    );

    DoctorReport {
        os: OsKind::Linux,
        session_type: std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into()),
        capture_backend: capture_backend.into(),
        input_backend: input_backend.into(),
        audio_backend: audio_backend.into(),
        clipboard_backend,
        ffmpeg_available,
        hw_encoders: hw_encoder.into_iter().collect(),
        checks,
        hints,
    }
}
