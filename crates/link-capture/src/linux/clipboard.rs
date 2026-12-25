//! Linux clipboard bridge (`wl-copy`/`wl-paste` -> `xclip` -> `xsel` -> memory).
//!
//! Every helper invocation is bounded: a locked session or a compositor without a
//! data-control protocol can leave `wl-copy`/`wl-paste` blocked forever, so helpers are
//! killed and reaped after [`HELPER_TIMEOUT`] instead of wedging the input executor.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::headless::MemoryClipboard;
use crate::{command_exists, CaptureError, ClipboardProvider};

/// Upper bound for one clipboard helper process.
const HELPER_TIMEOUT: Duration = Duration::from_millis(2000);

/// Wayland compositors without `*-data-control` make `wl-copy`/`wl-paste` map a tiny surface
/// to obtain a keyboard-focus serial, which briefly steals focus from the focused app. Input
/// injected inside that window is delivered to the helper surface (a paste then reads the
/// previous selection), so give the compositor time to hand focus back.
const WAYLAND_FOCUS_SETTLE: Duration = Duration::from_millis(50);

pub struct LinuxClipboard {
    mode: ClipboardMode,
    fallback: MemoryClipboard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
        let cmd = match self.mode {
            // `--type text` selects an offered text MIME type; without it wl-paste picks the
            // first offer, which may be `image/png` or a compositor-private type.
            ClipboardMode::Wayland => helper("wl-paste", &["--no-newline", "--type", "text"]),
            ClipboardMode::Xclip => helper("xclip", &["-o", "-selection", "clipboard"]),
            ClipboardMode::Xsel => helper("xsel", &["--clipboard", "--output"]),
            ClipboardMode::Memory => return self.fallback.get_text(),
        };
        let (status, stdout) = run_helper(cmd, None, true, HELPER_TIMEOUT)?;
        if self.mode == ClipboardMode::Wayland {
            std::thread::sleep(WAYLAND_FOCUS_SETTLE);
        }
        Ok(clipboard_text_from_helper(status.success(), &stdout))
    }

    fn set_text(&self, text: &str) -> Result<(), CaptureError> {
        match self.mode {
            ClipboardMode::Wayland => wayland_copy_text(text),
            ClipboardMode::Xclip => run_setter(
                helper("xclip", &["-i", "-selection", "clipboard"]),
                text,
                "xclip",
            ),
            ClipboardMode::Xsel => {
                run_setter(helper("xsel", &["--clipboard", "--input"]), text, "xsel")
            }
            ClipboardMode::Memory => self.fallback.set_text(text),
        }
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

/// Publishes `text` as the Wayland clipboard selection and returns once the selection is owned
/// and keyboard focus is back on the previously focused surface, so a following synthetic
/// paste shortcut reads `text` rather than the previous selection.
pub(crate) fn wayland_copy_text(text: &str) -> Result<(), CaptureError> {
    run_setter(helper("wl-copy", &[]), text, "wl-copy")?;
    std::thread::sleep(WAYLAND_FOCUS_SETTLE);
    Ok(())
}

fn helper(program: &str, args: &[&str]) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args);
    cmd
}

/// `wl-copy`, `xclip -i` and `xsel --input` fork a background owner that serves the selection.
/// It is moved into its own process group so terminal signals aimed at the host daemon do not
/// tear down the clipboard contents.
fn run_setter(mut cmd: Command, text: &str, name: &str) -> Result<(), CaptureError> {
    cmd.process_group(0);
    let (status, _) = run_helper(cmd, Some(text.as_bytes().to_vec()), false, HELPER_TIMEOUT)?;
    if status.success() {
        Ok(())
    } else {
        Err(CaptureError::Unavailable(format!(
            "{name} exited with {status}"
        )))
    }
}

/// Runs a clipboard helper with an optional stdin payload and a hard deadline. A helper that
/// outlives `timeout` is killed and reaped (no zombies, no leaked blocking reads).
fn run_helper(
    mut cmd: Command,
    stdin: Option<Vec<u8>>,
    capture_stdout: bool,
    timeout: Duration,
) -> Result<(ExitStatus, Vec<u8>), CaptureError> {
    let program = cmd.get_program().to_string_lossy().into_owned();
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(if capture_stdout {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stderr(Stdio::null());
    let mut child = cmd.spawn()?;

    // Feed stdin and drain stdout on helper threads so a helper that never reads (or writes
    // more than a pipe buffer) cannot block the deadline loop below.
    let writer = match (stdin, child.stdin.take()) {
        (Some(data), Some(mut pipe)) => Some(std::thread::spawn(move || {
            let _ = pipe.write_all(&data);
        })),
        _ => None,
    };
    let reader = child.stdout.take().map(|mut out| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out.read_to_end(&mut buf);
            buf
        })
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CaptureError::Unavailable(format!(
                "{program} did not finish within {} ms",
                timeout.as_millis()
            )));
        }
        std::thread::sleep(Duration::from_millis(2));
    };

    if let Some(w) = writer {
        let _ = w.join();
    }
    let stdout = reader
        .map(|r| r.join().unwrap_or_default())
        .unwrap_or_default();
    Ok((status, stdout))
}

/// A helper exit failure means "no text offered" (e.g. an image-only selection or an empty
/// clipboard), which is reported as empty text rather than stale data.
fn clipboard_text_from_helper(success: bool, stdout: &[u8]) -> String {
    if success {
        String::from_utf8_lossy(stdout).into_owned()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_helper_round_trips_stdin_to_stdout() {
        let payload = "클립보드 sync\n".repeat(10_000).into_bytes();
        let (status, out) = run_helper(
            helper("cat", &[]),
            Some(payload.clone()),
            true,
            Duration::from_secs(5),
        )
        .expect("cat runs");
        assert!(status.success());
        assert_eq!(out, payload);
    }

    #[test]
    fn run_helper_kills_and_reaps_hung_helper_at_deadline() {
        let started = Instant::now();
        let err = run_helper(
            helper("sleep", &["30"]),
            None,
            false,
            Duration::from_millis(150),
        )
        .expect_err("hung helper must time out");
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(err.to_string().contains("sleep"), "{err}");
    }

    #[test]
    fn run_helper_does_not_block_when_helper_never_reads_stdin() {
        let started = Instant::now();
        let res = run_helper(
            helper("sleep", &["30"]),
            Some(vec![b'x'; 1 << 20]),
            false,
            Duration::from_millis(150),
        );
        assert!(res.is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn setter_reports_non_zero_exit() {
        let err = run_setter(helper("false", &[]), "x", "false").expect_err("false fails");
        assert!(err.to_string().contains("false"), "{err}");
    }

    #[test]
    fn failed_helper_yields_empty_text_not_stale_data() {
        assert_eq!(clipboard_text_from_helper(false, b"image-bytes"), "");
        assert_eq!(clipboard_text_from_helper(true, "한글".as_bytes()), "한글");
    }
}
