//! PipeWire / PulseAudio system audio loopback capture (`48kHz stereo s16le`).

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use tokio::sync::broadcast;

use crate::{command_exists, AudioCapturer};

const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
// 20ms frame: 48000 * 0.02 * 2ch * 2bytes = 3840 bytes
const CHUNK_BYTES: usize = 3840;

pub struct LinuxAudioCapturer {
    tx: broadcast::Sender<Vec<u8>>,
    backend: &'static str,
    stop: Arc<AtomicBool>,
    child_pid: Arc<std::sync::Mutex<Option<u32>>>,
}

impl LinuxAudioCapturer {
    pub fn try_start() -> Option<Self> {
        let (backend, mut child) = spawn_audio_process()?;
        let stdout = child.stdout.take()?;
        let pid = child.id();

        let (tx, _) = broadcast::channel(64);
        let tx_clone = tx.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop);
        let child_pid = Arc::new(std::sync::Mutex::new(Some(pid)));

        thread::Builder::new()
            .name("link-audio-loopback".into())
            .spawn(move || {
                read_loop(stdout, child, tx_clone, stop_clone);
            })
            .ok()?;

        Some(Self {
            tx,
            backend,
            stop,
            child_pid,
        })
    }
}

impl Drop for LinuxAudioCapturer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.child_pid.lock() {
            if let Some(pid) = guard.take() {
                unsafe {
                    libc::kill(pid as libc::pid_t, libc::SIGTERM);
                }
            }
        }
    }
}

impl AudioCapturer for LinuxAudioCapturer {
    fn subscribe(&self) -> broadcast::Receiver<Vec<u8>> {
        self.tx.subscribe()
    }

    fn sample_rate(&self) -> u32 {
        SAMPLE_RATE
    }

    fn channels(&self) -> u16 {
        CHANNELS
    }

    fn backend_name(&self) -> &'static str {
        self.backend
    }
}

fn spawn_audio_process() -> Option<(&'static str, Child)> {
    if command_exists("pw-record") {
        if let Ok(child) = Command::new("pw-record")
            .args([
                "--raw",
                "--rate",
                "48000",
                "--channels",
                "2",
                "--format",
                "s16",
                "--latency",
                "20ms",
                "-P",
                "{ stream.capture.sink = true }",
                "-",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            return Some(("pipewire", child));
        }
    }

    if command_exists("parec") {
        if let Ok(child) = Command::new("parec")
            .args([
                "--format=s16le",
                "--rate=48000",
                "--channels=2",
                "--latency-msec=20",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            return Some(("pulseaudio", child));
        }
    }

    None
}

fn read_loop(
    mut stdout: std::process::ChildStdout,
    mut child: Child,
    tx: broadcast::Sender<Vec<u8>>,
    stop: Arc<AtomicBool>,
) {
    let mut buf = vec![0u8; CHUNK_BYTES];
    while !stop.load(Ordering::Relaxed) {
        match stdout.read_exact(&mut buf) {
            Ok(()) => {
                if tx.receiver_count() > 0 {
                    let _ = tx.send(buf.clone());
                }
            }
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}
