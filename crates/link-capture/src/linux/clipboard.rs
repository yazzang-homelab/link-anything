//! Linux clipboard bridge (`wl-copy`/`wl-paste` -> `xclip` -> `xsel` -> memory).

use std::io::Write;
use std::process::{Command, Stdio};

use crate::headless::MemoryClipboard;
use crate::{command_exists, CaptureError, ClipboardProvider};

pub struct LinuxClipboard {
    mode: ClipboardMode,
    fallback: MemoryClipboard,
}

#[derive(Clone, Copy)]
enum ClipboardMode {
    Wayland,
    Xclip,
    Xsel,
    Memory,
}

impl LinuxClipboard {
    pub fn detect() -> Self {
        let mode = if std::env::var("WAYLAND_DISPLAY").is_ok()
            && command_exists("wl-copy")
            && command_exists("wl-paste")
        {
            ClipboardMode::Wayland
        } else if std::env::var("DISPLAY").is_ok() && command_exists("xclip") {
            ClipboardMode::Xclip
        } else if std::env::var("DISPLAY").is_ok() && command_exists("xsel") {
            ClipboardMode::Xsel
        } else {
            ClipboardMode::Memory
        };

        Self {
            mode,
            fallback: MemoryClipboard::default(),
        }
    }
}

impl ClipboardProvider for LinuxClipboard {
    fn get_text(&self) -> Result<String, CaptureError> {
        let out = match self.mode {
            ClipboardMode::Wayland => Command::new("wl-paste").arg("--no-newline").output(),
            ClipboardMode::Xclip => Command::new("xclip")
                .args(["-o", "-selection", "clipboard"])
                .output(),
            ClipboardMode::Xsel => Command::new("xsel")
                .args(["--clipboard", "--output"])
                .output(),
            ClipboardMode::Memory => return self.fallback.get_text(),
        };

        match out {
            Ok(res) if res.status.success() => {
                Ok(String::from_utf8_lossy(&res.stdout).into_owned())
            }
            _ => self.fallback.get_text(),
        }
    }

    fn set_text(&self, text: &str) -> Result<(), CaptureError> {
        let _ = self.fallback.set_text(text);
        let child = match self.mode {
            ClipboardMode::Wayland => Command::new("wl-copy").stdin(Stdio::piped()).spawn(),
            ClipboardMode::Xclip => Command::new("xclip")
                .args(["-i", "-selection", "clipboard"])
                .stdin(Stdio::piped())
                .spawn(),
            ClipboardMode::Xsel => Command::new("xsel")
                .args(["--clipboard", "--input"])
                .stdin(Stdio::piped())
                .spawn(),
            ClipboardMode::Memory => return Ok(()),
        };

        if let Ok(mut proc) = child {
            if let Some(mut stdin) = proc.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            let _ = proc.wait();
        }
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        match self.mode {
            ClipboardMode::Wayland => "wl-clipboard",
            ClipboardMode::Xclip => "xclip",
            ClipboardMode::Xsel => "xsel",
            ClipboardMode::Memory => "memory",
        }
    }
}
