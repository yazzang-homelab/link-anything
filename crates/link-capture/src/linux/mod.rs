pub mod audio;
pub mod clipboard;
mod ime;
pub mod input;
pub mod pipewire_dl;
pub mod wayland_portal;
pub mod x11;

use std::fs::OpenOptions;
use std::path::Path;
use std::sync::Arc;

use link_protocol::OsKind;

use crate::encoder::probe_ffmpeg_and_hw_encoders;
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
    let wayland = std::env::var("WAYLAND_DISPLAY").ok();
    let display = std::env::var("DISPLAY").ok();
    let xdg_session = std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into());
    let portal_ok = wayland_portal::is_screencast_portal_available();
    let pw_lib_ok = unsafe { libloading::Library::new("libpipewire-0.3.so.0").is_ok() };
    let uinput_rw = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/uinput")
        .is_ok();
    let x11_ok = display.is_some() && x11::X11Capturer::connect().is_ok();
    let dri_ok = Path::new("/dev/dri/renderD128").exists();
    let pw_rec = command_exists("pw-record");
    let wl_clip = command_exists("wl-copy") && command_exists("wl-paste");
    let (ffmpeg_available, hw_encoders) = probe_ffmpeg_and_hw_encoders();

    let capture_backend = if wayland.is_some() && portal_ok && pw_lib_ok {
        "wayland-portal-pipewire"
    } else if x11_ok {
        "x11"
    } else {
        "headless"
    };

    let input_backend = if uinput_rw {
        "uinput"
    } else if x11_ok {
        "x11-xtest"
    } else if command_exists("xdotool") {
        "xdotool"
    } else {
        "disabled"
    };

    let audio_backend = if pw_rec {
        "pipewire (pw-record)"
    } else if command_exists("parec") {
        "pulseaudio (parec)"
    } else {
        "none"
    };

    let clip = clipboard::LinuxClipboard::detect();
    let clipboard_backend = clip.backend_name().to_string();

    let mut hints = Vec::new();
    if !uinput_rw {
        hints.push(
            "Grant uinput access for Wayland input injection: sudo usermod -aG input $USER && echo 'KERNEL==\"uinput\", MODE=\"0660\", GROUP=\"input\"' | sudo tee /etc/udev/rules.d/99-link-anything-uinput.rules"
                .into(),
        );
    }
    if wayland.is_some() && !portal_ok {
        hints.push(
            "Install xdg-desktop-portal and compositor portal backend for Wayland ScreenCast."
                .into(),
        );
    }
    if !ffmpeg_available {
        hints.push("Install `ffmpeg` to enable on-the-fly MKV/AVI video transmuxing.".into());
    }

    DoctorReport {
        os: OsKind::Linux,
        session_type: format!(
            "{xdg_session} (WAYLAND_DISPLAY={:?}, DISPLAY={:?})",
            wayland, display
        ),
        capture_backend: capture_backend.into(),
        input_backend: input_backend.into(),
        audio_backend: audio_backend.into(),
        clipboard_backend,
        ffmpeg_available,
        hw_encoders,
        checks: vec![
            (
                "Wayland ScreenCast Portal".into(),
                portal_ok,
                "org.freedesktop.portal.ScreenCast".into(),
            ),
            (
                "PipeWire runtime library".into(),
                pw_lib_ok,
                "libpipewire-0.3.so.0".into(),
            ),
            (
                "X11 / Xwayland screen capture".into(),
                x11_ok,
                format!("DISPLAY={:?}", display),
            ),
            (
                "Kernel /dev/uinput writable".into(),
                uinput_rw,
                "/dev/uinput".into(),
            ),
            (
                "GPU render node".into(),
                dri_ok,
                "/dev/dri/renderD128".into(),
            ),
            ("PipeWire audio recorder".into(), pw_rec, "pw-record".into()),
            (
                "Wayland clipboard tools".into(),
                wl_clip,
                "wl-copy / wl-paste".into(),
            ),
        ],
        hints,
    }
}
