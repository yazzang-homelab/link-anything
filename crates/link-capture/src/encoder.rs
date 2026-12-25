use std::borrow::Cow;
use std::collections::VecDeque;
use std::io::{Cursor, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use image::codecs::jpeg::JpegEncoder as ImgJpegEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ColorType, ImageEncoder};
use link_protocol::QualityPreset;
use openh264::encoder::{
    BitRate, Complexity, Encoder, EncoderConfig, FrameRate, FrameType, RateControlMode,
    SpsPpsStrategy, UsageType,
};
use openh264::formats::YUVSource;
use openh264::OpenH264API;

use crate::h264_color::describe_colors;
use crate::{CaptureError, DirtyRect, PixelFormat, RawFrame};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn configure_bg_command(cmd: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd;
}

/// Production-calibrated defaults per `QualityPreset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QualityPresetSpec {
    pub fps: u32,
    pub max_edge: u32,
    pub bitrate_kbps: u32,
    pub jpeg_quality: u8,
}

pub fn quality_preset_spec(preset: QualityPreset) -> QualityPresetSpec {
    match preset {
        QualityPreset::Auto => QualityPresetSpec {
            fps: 60,
            max_edge: 1920,
            bitrate_kbps: 6000,
            jpeg_quality: 78,
        },
        QualityPreset::Crisp => QualityPresetSpec {
            fps: 60,
            max_edge: 3840,
            bitrate_kbps: 14000,
            jpeg_quality: 88,
        },
        QualityPreset::Balanced => QualityPresetSpec {
            fps: 30,
            max_edge: 1600,
            bitrate_kbps: 3500,
            jpeg_quality: 74,
        },
        QualityPreset::Low => QualityPresetSpec {
            fps: 20,
            max_edge: 1024,
            bitrate_kbps: 1000,
            jpeg_quality: 58,
        },
    }
}

/// Output of an H.264 video encoder step.
#[derive(Debug, Clone)]
pub struct EncodedH264Frame {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub is_keyframe: bool,
    pub hw_encoded: bool,
    pub backend: String,
}

/// Unified H.264 encoder interface implemented by OpenH264, FFmpeg HW encoders, and AdaptiveH264Encoder.
pub trait VideoEncoder: Send {
    fn encode_h264(&mut self, frame: &RawFrame) -> Result<EncodedH264Frame, CaptureError>;
    fn encode_h264_with_damage(
        &mut self,
        frame: &RawFrame,
        _dirty_rects: &[DirtyRect],
    ) -> Result<EncodedH264Frame, CaptureError> {
        self.encode_h264(frame)
    }
    fn reconfigure(
        &mut self,
        bitrate_kbps: u32,
        max_fps: u32,
        max_edge: u32,
    ) -> Result<(), CaptureError>;
    fn force_keyframe(&mut self);
    fn backend_name(&self) -> &str;
    fn is_hardware(&self) -> bool;
    /// How many frames the returned packets lag behind the frames handed in. The last picture before
    /// a pause becomes visible only after that many more frames.
    fn frames_behind(&self) -> u32 {
        0
    }
}

struct ReusableI420Buffer {
    w: usize,
    h: usize,
    raw: Vec<u8>,
}

impl ReusableI420Buffer {
    fn new() -> Self {
        Self {
            w: 0,
            h: 0,
            raw: Vec::new(),
        }
    }

    fn ensure_dims(&mut self, w: usize, h: usize) {
        let needed = w * h + (w * h) / 2;
        if self.w != w || self.h != h || self.raw.len() != needed {
            self.w = w;
            self.h = h;
            self.raw.resize(needed, 0);
        }
    }
}

impl YUVSource for ReusableI420Buffer {
    fn dimensions(&self) -> (usize, usize) {
        (self.w, self.h)
    }

    fn strides(&self) -> (usize, usize, usize) {
        (self.w, self.w / 2, self.w / 2)
    }

    fn y(&self) -> &[u8] {
        &self.raw[..self.w * self.h]
    }

    fn u(&self) -> &[u8] {
        let y_len = self.w * self.h;
        let uv_len = y_len / 4;
        &self.raw[y_len..y_len + uv_len]
    }

    fn v(&self) -> &[u8] {
        let y_len = self.w * self.h;
        let uv_len = y_len / 4;
        &self.raw[y_len + uv_len..y_len + uv_len * 2]
    }
}

/// Encodes raw frames into Constrained Baseline H.264 Annex-B NALUs using OpenH264.
pub struct OpenH264Encoder {
    encoder: Encoder,
    bitrate_bps: u32,
    max_fps: f32,
    max_edge: u32,
    yuv_raw_scratch: ReusableI420Buffer,
    yuv_valid_dims: Option<(u32, u32)>,
    yuv_valid_format: Option<PixelFormat>,
    force_next_idr: bool,
    cached_sps: Option<Vec<u8>>,
    cached_pps: Option<Vec<u8>>,
}

impl OpenH264Encoder {
    pub fn new(bitrate_kbps: u32, max_fps: u32, max_edge: u32) -> Result<Self, CaptureError> {
        let bitrate_bps = bitrate_kbps.clamp(250, 25_000) * 1000;
        let clamped_fps = max_fps.clamp(5, 60) as f32;
        let encoder = Self::build_encoder(bitrate_bps, clamped_fps)?;
        Ok(Self {
            encoder,
            bitrate_bps,
            max_fps: clamped_fps,
            max_edge: max_edge.clamp(64, 3840),
            yuv_raw_scratch: ReusableI420Buffer::new(),
            yuv_valid_dims: None,
            yuv_valid_format: None,
            force_next_idr: true,
            cached_sps: None,
            cached_pps: None,
        })
    }

    fn build_encoder(bitrate_bps: u32, max_fps: f32) -> Result<Encoder, CaptureError> {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(2, 4) as u16;
        // The mode for screens takes three times as long, and leaves out faint changes such as a
        // light highlight. So does the search for a background, which is meant for cameras.
        let config = EncoderConfig::new()
            .bitrate(BitRate::from_bps(bitrate_bps))
            .max_frame_rate(FrameRate::from_hz(max_fps))
            .usage_type(UsageType::CameraVideoRealTime)
            .background_detection(false)
            .complexity(Complexity::Low)
            .rate_control_mode(RateControlMode::Bitrate)
            .sps_pps_strategy(SpsPpsStrategy::ConstantId)
            .skip_frames(false)
            .num_threads(threads)
            .debug(false);

        let api = OpenH264API::from_source();
        Encoder::with_api_config(api, config).map_err(|e| CaptureError::Encoder(e.to_string()))
    }

    pub fn reconfigure(
        &mut self,
        bitrate_kbps: u32,
        max_fps: u32,
        max_edge: u32,
    ) -> Result<(), CaptureError> {
        let new_bps = bitrate_kbps.clamp(250, 25_000) * 1000;
        let new_fps = max_fps.clamp(5, 60) as f32;
        let new_max_edge = max_edge.clamp(64, 3840);
        if new_max_edge != self.max_edge {
            self.yuv_valid_dims = None;
        }
        self.max_edge = new_max_edge;
        if new_bps != self.bitrate_bps || (new_fps - self.max_fps).abs() > 0.1 {
            self.bitrate_bps = new_bps;
            self.max_fps = new_fps;
            self.encoder = Self::build_encoder(new_bps, new_fps)?;
            self.cached_sps = None;
            self.cached_pps = None;
            self.yuv_valid_dims = None;
            self.force_next_idr = true;
        }
        Ok(())
    }

    pub fn force_keyframe(&mut self) {
        self.force_next_idr = true;
        // Rebuild the whole I420 plane on the IDR so any damage under-reported by the capture
        // backend cannot persist past a keyframe.
        self.yuv_valid_dims = None;
        self.encoder.force_intra_frame();
    }

    /// Encodes a `RawFrame` into H.264 Annex-B bytes and returns `(h264_bytes, out_width, out_height)`.
    pub fn encode(&mut self, frame: &RawFrame) -> Result<(Vec<u8>, u32, u32), CaptureError> {
        let pkt = self.encode_packet(frame)?;
        Ok((pkt.data, pkt.width, pkt.height))
    }

    /// Encodes a `RawFrame` into `EncodedH264Frame`, guaranteeing SPS+PPS+IDR on keyframes.
    pub fn encode_packet(&mut self, frame: &RawFrame) -> Result<EncodedH264Frame, CaptureError> {
        self.encode_packet_with_damage(frame, &[])
    }

    /// Encodes a `RawFrame` into `EncodedH264Frame` using optional `dirty_rects` for incremental
    /// BGRA/RGBA->I420 conversion when 1:1 dimensions and format match the cached YUV buffer.
    pub fn encode_packet_with_damage(
        &mut self,
        frame: &RawFrame,
        dirty_rects: &[DirtyRect],
    ) -> Result<EncodedH264Frame, CaptureError> {
        if frame.width < 2 || frame.height < 2 {
            return Err(CaptureError::Encoder("frame too small".into()));
        }

        let (target_w, target_h) = scaled_even_dimensions(frame.width, frame.height, self.max_edge);
        self.yuv_raw_scratch
            .ensure_dims(target_w as usize, target_h as usize);

        let is_1to1 = frame.width == target_w && frame.height == target_h;
        let cache_valid = self.yuv_valid_dims == Some((target_w, target_h))
            && self.yuv_valid_format == Some(frame.format);

        let screen_area = (target_w as u64).saturating_mul(target_h as u64);
        let dirty_area: u64 = dirty_rects
            .iter()
            .map(|r| {
                let x0 = r.x.min(target_w);
                let y0 = r.y.min(target_h);
                let x1 = r.x.saturating_add(r.width).min(target_w);
                let y1 = r.y.saturating_add(r.height).min(target_h);
                (x1.saturating_sub(x0) as u64).saturating_mul(y1.saturating_sub(y0) as u64)
            })
            .sum();

        let can_incremental = cache_valid
            && is_1to1
            && !dirty_rects.is_empty()
            && dirty_area.saturating_mul(2) < screen_area;

        if can_incremental {
            for &r in dirty_rects {
                let x0 = (r.x & !1).min(target_w);
                let y0 = (r.y & !1).min(target_h);
                let x1 = (r.x.saturating_add(r.width).saturating_add(1) & !1).min(target_w);
                let y1 = (r.y.saturating_add(r.height).saturating_add(1) & !1).min(target_h);
                if x1 > x0 && y1 > y0 {
                    fill_yuv_rect_1to1(
                        frame,
                        target_w,
                        target_h,
                        x0,
                        y0,
                        x1,
                        y1,
                        &mut self.yuv_raw_scratch,
                    );
                }
            }
        } else {
            fill_yuv_from_frame(frame, target_w, target_h, &mut self.yuv_raw_scratch);
            self.yuv_valid_dims = Some((target_w, target_h));
            self.yuv_valid_format = Some(frame.format);
        }

        if self.force_next_idr {
            self.encoder.force_intra_frame();
            self.force_next_idr = false;
        }

        let bitstream = self
            .encoder
            .encode(&self.yuv_raw_scratch)
            .map_err(|e| CaptureError::Encoder(e.to_string()))?;

        let raw_bytes = bitstream.to_vec();
        let frame_type = bitstream.frame_type();
        let (normalized, has_idr) =
            ensure_sps_pps_before_idr(&raw_bytes, &mut self.cached_sps, &mut self.cached_pps);
        let is_keyframe = has_idr || matches!(frame_type, FrameType::IDR | FrameType::I);

        Ok(EncodedH264Frame {
            data: normalized,
            width: target_w,
            height: target_h,
            is_keyframe,
            hw_encoded: false,
            backend: "openh264".into(),
        })
    }
}

impl VideoEncoder for OpenH264Encoder {
    fn encode_h264(&mut self, frame: &RawFrame) -> Result<EncodedH264Frame, CaptureError> {
        self.encode_packet(frame)
    }

    fn encode_h264_with_damage(
        &mut self,
        frame: &RawFrame,
        dirty_rects: &[DirtyRect],
    ) -> Result<EncodedH264Frame, CaptureError> {
        self.encode_packet_with_damage(frame, dirty_rects)
    }

    fn reconfigure(
        &mut self,
        bitrate_kbps: u32,
        max_fps: u32,
        max_edge: u32,
    ) -> Result<(), CaptureError> {
        OpenH264Encoder::reconfigure(self, bitrate_kbps, max_fps, max_edge)
    }

    fn force_keyframe(&mut self) {
        OpenH264Encoder::force_keyframe(self);
    }

    fn backend_name(&self) -> &str {
        "openh264"
    }

    fn is_hardware(&self) -> bool {
        false
    }
}

/// A hardware encoder of the installed ffmpeg and what it needs to work on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HwEncoder {
    name: String,
    /// Options that depend on the ffmpeg release and on the graphics chip.
    options: Vec<String>,
    /// Render node, for VA-API.
    device: String,
    /// How many frames it holds back before the first one comes out.
    lag: u32,
}

impl HwEncoder {
    fn new(name: &str, options: &[&str]) -> Self {
        Self {
            name: name.into(),
            options: options.iter().map(|o| o.to_string()).collect(),
            device: "/dev/dri/renderD128".into(),
            lag: 0,
        }
    }
}

/// Streaming hardware-accelerated H.264 encoder backed by a persistent `ffmpeg` pipe.
pub struct FfmpegHwEncoder {
    encoder: HwEncoder,
    /// Trying it out: find out quickly whether it fails, and log what it uses.
    probing: bool,
    bitrate_kbps: u32,
    max_fps: u32,
    max_edge: u32,
    process: Option<FfmpegPipeProcess>,
    cached_sps: Option<Vec<u8>>,
    cached_pps: Option<Vec<u8>>,
    force_next_idr: bool,
    frames_since_idr: u32,
}

struct FfmpegPipeProcess {
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    log: Arc<EncoderLog>,
    // Dropped in this order: `ffmpeg` may be a wrapper, such as the shims of Chocolatey. Then ending
    // it does not end the real one, but closing its input does.
    pipe: FramePipe<ChildStdin>,
    _process: RunningProcess,
}

struct RunningProcess {
    child: Child,
    /// They end when the process closes its output.
    readers: Vec<JoinHandle<()>>,
}

impl Drop for RunningProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Completes the log, but must not block forever.
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline && !self.readers.iter().all(JoinHandle::is_finished) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

impl FfmpegPipeProcess {
    fn start(
        mut cmd: Command,
        (src_w, src_h): (u32, u32),
        (out_w, out_h): (u32, u32),
        patience: Duration,
    ) -> Result<Self, CaptureError> {
        let error = |e: std::io::Error| CaptureError::Encoder(format!("ffmpeg start failed: {e}"));
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(error)?;
        let (stdin, stdout, stderr) =
            match (child.stdin.take(), child.stdout.take(), child.stderr.take()) {
                (Some(stdin), Some(stdout), Some(stderr)) => (stdin, stdout, stderr),
                _ => return Err(CaptureError::Encoder("ffmpeg has no pipes".into())),
            };

        let log = Arc::new(EncoderLog::default());
        let log_writer = Arc::clone(&log);
        let read_log = move || {
            let mut reader = std::io::BufReader::new(stderr);
            let mut line = String::new();
            while std::io::BufRead::read_line(&mut reader, &mut line).unwrap_or(0) > 0 {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    log_writer.add(trimmed);
                }
                line.clear();
            }
        };
        let (au_tx, au_rx) = mpsc::channel();
        let read_output = move || annex_b_pipe_reader_loop(stdout, au_tx);

        let mut process = RunningProcess {
            child,
            readers: Vec::new(),
        };
        let thread = |name: &str| std::thread::Builder::new().name(name.into());
        let reader = thread("link-ffmpeg-stderr")
            .spawn(read_log)
            .map_err(error)?;
        process.readers.push(reader);
        let reader = thread("link-ffmpeg-stdout")
            .spawn(read_output)
            .map_err(error)?;
        process.readers.push(reader);
        Ok(Self {
            src_w,
            src_h,
            out_w,
            out_h,
            log,
            pipe: FramePipe::new(stdin, au_rx, patience),
            _process: process,
        })
    }
}

/// What ffmpeg wrote to stderr.
#[derive(Default)]
struct EncoderLog {
    last_lines: Mutex<VecDeque<String>>,
    /// Builds with the old Media SDK fall back to Intel's software encoder.
    runs_in_software: AtomicBool,
}

impl EncoderLog {
    fn add(&self, line: &str) {
        if line.contains("using software implementation") {
            self.runs_in_software.store(true, Ordering::Relaxed);
        }
        if let Ok(mut lines) = self.last_lines.lock() {
            if lines.len() >= 32 {
                lines.pop_front();
            }
            lines.push_back(line.to_string());
        }
    }

    fn summary(&self) -> String {
        self.last_lines
            .lock()
            .map(|l| l.iter().cloned().collect::<Vec<_>>().join(" | "))
            .unwrap_or_default()
    }
}

/// How long to wait for a picture before the encoder gets the same frame once more. Starting the
/// graphics driver takes about 300 ms.
const ENCODER_PATIENCE: Duration = Duration::from_millis(450);
const PROBE_PATIENCE: Duration = Duration::from_millis(100);

/// Frames on their way through an encoder, and the access units that come out of it.
struct FramePipe<W> {
    input: W,
    access_units: Receiver<(Vec<u8>, bool)>,
    patience: Duration,
    /// Frames written minus access units received.
    in_flight: u32,
    /// The latest frame has not been written, because an older one was ready.
    frame_waiting: bool,
}

impl<W: Write> FramePipe<W> {
    fn new(input: W, access_units: Receiver<(Vec<u8>, bool)>, patience: Duration) -> Self {
        Self {
            input,
            access_units,
            patience,
            in_flight: 0,
            frame_waiting: false,
        }
    }

    /// Writes `frame` as often as given and returns the next access unit. If none comes, the encoder
    /// holds frames back and gets the frame again.
    fn encode(
        &mut self,
        frame: &RawFrame,
        copies: u32,
        limit: Duration,
    ) -> Result<Vec<u8>, String> {
        // An access unit that is ready before the frame is written is left over from a frame that was
        // repeated only because the encoder was slow. Not adding another frame makes up for that.
        if let Some(au) = self.finished(Duration::ZERO) {
            self.frame_waiting = true;
            return Ok(au);
        }
        self.frame_waiting = false;
        let deadline = Instant::now() + limit;
        let mut copies = copies.max(1);
        loop {
            for _ in 0..copies {
                write_raw_frame_to_writer(&mut self.input, frame)
                    .map_err(|e| format!("does not take frames: {e}"))?;
                self.in_flight += 1;
            }
            copies = 1;
            let left = deadline.saturating_duration_since(Instant::now());
            match self.access_units.recv_timeout(self.patience.min(left)) {
                Ok((au, _)) => {
                    self.in_flight = self.in_flight.saturating_sub(1);
                    return Ok(au);
                }
                Err(RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
                Err(RecvTimeoutError::Timeout) => return Err("returned nothing in time".into()),
                Err(RecvTimeoutError::Disconnected) => return Err("has ended".into()),
            }
        }
    }

    /// The next access unit, if it comes without writing another frame.
    fn finished(&mut self, wait: Duration) -> Option<Vec<u8>> {
        let (au, _) = self.access_units.recv_timeout(wait).ok()?;
        self.in_flight = self.in_flight.saturating_sub(1);
        Some(au)
    }

    fn frames_behind(&self) -> u32 {
        self.in_flight + u32::from(self.frame_waiting)
    }
}

impl FfmpegHwEncoder {
    fn new(encoder: HwEncoder, bitrate_kbps: u32, max_fps: u32, max_edge: u32) -> Self {
        Self {
            encoder,
            probing: false,
            bitrate_kbps: bitrate_kbps.clamp(250, 25_000),
            max_fps: max_fps.clamp(5, 60),
            max_edge: max_edge.clamp(64, 3840),
            process: None,
            cached_sps: None,
            cached_pps: None,
            force_next_idr: true,
            frames_since_idr: 0,
        }
    }

    fn spawn_process(&mut self, src_w: u32, src_h: u32) -> Result<(), CaptureError> {
        self.process = None;
        self.cached_sps = None;
        self.cached_pps = None;

        let (out_w, out_h) = scaled_even_dimensions(src_w, src_h, self.max_edge);
        let args = build_ffmpeg_hw_args(
            &self.encoder,
            if self.probing { "verbose" } else { "error" },
            src_w,
            src_h,
            out_w,
            out_h,
            self.bitrate_kbps,
            self.max_fps,
            ffmpeg_supports_h264_metadata_aud(),
        );

        let mut cmd = Command::new("ffmpeg");
        configure_bg_command(&mut cmd);
        cmd.args(args);
        let patience = if self.probing {
            PROBE_PATIENCE
        } else {
            ENCODER_PATIENCE
        };
        self.process = Some(FfmpegPipeProcess::start(
            cmd,
            (src_w, src_h),
            (out_w, out_h),
            patience,
        )?);
        self.frames_since_idr = 0;
        self.force_next_idr = false;
        Ok(())
    }

    /// Every GOP starts with a keyframe, so a forced one normally just takes a few frames. Only an
    /// encoder that ignores the GOP length has to be restarted.
    fn keyframe_overdue(&self) -> bool {
        self.force_next_idr && self.frames_since_idr >= 2 * gop_length(self.max_fps)
    }
}

/// Short low-latency GOP (~0.5s) provides organic IDR recovery without killing ffmpeg.
fn gop_length(max_fps: u32) -> u32 {
    (max_fps / 2).clamp(15, 30)
}

#[allow(clippy::too_many_arguments)]
fn build_ffmpeg_hw_args(
    encoder: &HwEncoder,
    log_level: &str,
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    bitrate_kbps: u32,
    max_fps: u32,
    include_aud_bsf: bool,
) -> Vec<String> {
    let encoder_name = encoder.name.as_str();
    let buf_kbps = (bitrate_kbps * 2).max(1000);
    let kbps_str = format!("{bitrate_kbps}k");
    let buf_str = format!("{buf_kbps}k");

    let mut args: Vec<String> = vec![
        "-hide_banner".into(),
        "-nostats".into(),
        "-loglevel".into(),
        log_level.into(),
    ];

    if encoder_name == "h264_vaapi" {
        args.extend(["-vaapi_device".into(), encoder.device.clone()]);
    }

    args.extend([
        "-probesize".into(),
        "32".into(),
        "-analyzeduration".into(),
        "0".into(),
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "bgra".into(),
        "-s".into(),
        format!("{src_w}x{src_h}"),
        "-r".into(),
        max_fps.to_string(),
        "-i".into(),
        "pipe:0".into(),
    ]);

    let upload = if encoder_name == "h264_vaapi" {
        ",hwupload"
    } else {
        ""
    };
    args.extend([
        "-vf".into(),
        // By default, ffmpeg would convert with BT.601.
        format!(
            "scale={out_w}:{out_h}:flags=fast_bilinear:out_color_matrix=bt709:out_range=tv,format=nv12{upload}"
        ),
        "-c:v".into(),
        encoder_name.into(),
        "-bf".into(),
        "0".into(),
        "-g".into(),
        gop_length(max_fps).to_string(),
    ]);

    match encoder_name {
        "h264_nvenc" => {
            args.extend([
                "-profile:v".into(),
                "baseline".into(),
                "-preset".into(),
                "p1".into(),
                "-tune".into(),
                "ull".into(),
                "-zerolatency".into(),
                "1".into(),
                // By default NVENC holds back as many frames as it has buffers.
                "-delay".into(),
                "0".into(),
                "-rc".into(),
                "cbr".into(),
                "-b:v".into(),
                kbps_str.clone(),
                "-maxrate".into(),
                kbps_str,
                "-bufsize".into(),
                buf_str,
            ]);
        }
        "h264_amf" => {
            args.extend([
                "-profile:v".into(),
                "constrained_baseline".into(),
                "-usage".into(),
                "ultralowlatency".into(),
                "-quality".into(),
                "speed".into(),
                "-rc".into(),
                "cbr".into(),
                "-b:v".into(),
                kbps_str.clone(),
                "-maxrate".into(),
                kbps_str,
            ]);
        }
        "h264_qsv" => {
            args.extend([
                "-profile:v".into(),
                "baseline".into(),
                "-preset".into(),
                "veryfast".into(),
                "-look_ahead".into(),
                "0".into(),
                "-b:v".into(),
                kbps_str.clone(),
                "-maxrate".into(),
                kbps_str,
            ]);
        }
        "h264_mf" => {
            args.extend([
                // Without this, Media Foundation uses Microsoft's software encoder.
                "-hw_encoding".into(),
                "1".into(),
                "-rate_control".into(),
                "cbr".into(),
                "-scenario".into(),
                "live_streaming".into(),
                "-b:v".into(),
                kbps_str,
            ]);
        }
        "h264_vaapi" => {
            args.extend([
                // ffmpeg rejects "baseline" here.
                "-profile:v".into(),
                "constrained_baseline".into(),
                "-b:v".into(),
                kbps_str,
            ]);
        }
        "h264_videotoolbox" => {
            args.extend([
                "-profile:v".into(),
                "baseline".into(),
                "-realtime".into(),
                "1".into(),
                "-allow_sw".into(),
                "0".into(),
                "-b:v".into(),
                kbps_str,
            ]);
        }
        _ => {
            args.extend([
                "-profile:v".into(),
                "baseline".into(),
                "-b:v".into(),
                kbps_str,
            ]);
        }
    }

    args.extend(encoder.options.iter().cloned());

    if include_aud_bsf {
        args.extend(["-bsf:v".into(), "h264_metadata=aud=insert".into()]);
    }

    args.extend([
        "-f".into(),
        "h264".into(),
        "-fflags".into(),
        "nobuffer".into(),
        "-flags".into(),
        "low_delay".into(),
        "-flush_packets".into(),
        "1".into(),
        "pipe:1".into(),
    ]);

    args
}

fn write_raw_frame_to_writer<W: Write>(writer: &mut W, frame: &RawFrame) -> std::io::Result<()> {
    let row_bytes = (frame.width * 4) as usize;
    let stride = (frame.stride as usize).max(row_bytes);

    if frame.format == PixelFormat::Bgra {
        if stride == row_bytes && frame.data.len() >= row_bytes * frame.height as usize {
            writer.write_all(&frame.data[..row_bytes * frame.height as usize])?;
        } else {
            for y in 0..frame.height as usize {
                let off = y * stride;
                if off + row_bytes <= frame.data.len() {
                    writer.write_all(&frame.data[off..off + row_bytes])?;
                }
            }
        }
    } else {
        // Convert RGBA -> BGRA row-by-row on the fly
        let mut row_bgra = vec![0u8; row_bytes];
        for y in 0..frame.height as usize {
            let off = y * stride;
            if off + row_bytes <= frame.data.len() {
                let src = &frame.data[off..off + row_bytes];
                for (s, d) in src
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(row_bgra.as_chunks_mut::<4>().0)
                {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = s[3];
                }
                writer.write_all(&row_bgra)?;
            }
        }
    }
    writer.flush()
}

impl VideoEncoder for FfmpegHwEncoder {
    fn encode_h264(&mut self, frame: &RawFrame) -> Result<EncodedH264Frame, CaptureError> {
        if frame.width < 2 || frame.height < 2 {
            return Err(CaptureError::Encoder("frame too small".into()));
        }
        let (target_w, target_h) = scaled_even_dimensions(frame.width, frame.height, self.max_edge);
        let fresh = match &self.process {
            None => true,
            Some(p) => {
                p.src_w != frame.width
                    || p.src_h != frame.height
                    || p.out_w != target_w
                    || p.out_h != target_h
                    || self.keyframe_overdue()
            }
        };
        if fresh {
            self.spawn_process(frame.width, frame.height)?;
        }

        let pipe = &mut self.process.as_mut().expect("ffmpeg process spawned").pipe;
        let result = if fresh {
            pipe.encode(frame, self.encoder.lag + 1, Duration::from_millis(2400))
        } else {
            pipe.encode(frame, 1, Duration::from_millis(1200))
        };
        let au_bytes = match result {
            Ok(au) => au,
            Err(e) => {
                // Ending the process first completes its log.
                let log = self.process.take().map(|p| Arc::clone(&p.log));
                return Err(CaptureError::Encoder(format!(
                    "ffmpeg {} {e} [{}]",
                    self.encoder.name,
                    log.map(|l| l.summary()).unwrap_or_default()
                )));
            }
        };
        if !fresh && !pipe.frame_waiting {
            self.encoder.lag = pipe.in_flight;
        }

        let (normalized, is_idr) =
            ensure_sps_pps_before_idr(&au_bytes, &mut self.cached_sps, &mut self.cached_pps);
        if is_idr {
            self.frames_since_idr = 0;
            self.force_next_idr = false;
        } else {
            self.frames_since_idr = self.frames_since_idr.saturating_add(1);
        }
        Ok(EncodedH264Frame {
            data: normalized,
            width: target_w,
            height: target_h,
            is_keyframe: is_idr,
            hw_encoded: true,
            backend: self.encoder.name.clone(),
        })
    }

    fn reconfigure(
        &mut self,
        bitrate_kbps: u32,
        max_fps: u32,
        max_edge: u32,
    ) -> Result<(), CaptureError> {
        let new_bps = bitrate_kbps.clamp(250, 25_000);
        let new_fps = max_fps.clamp(5, 60);
        let new_edge = max_edge.clamp(64, 3840);
        if new_bps != self.bitrate_kbps || new_fps != self.max_fps || new_edge != self.max_edge {
            self.bitrate_kbps = new_bps;
            self.max_fps = new_fps;
            self.max_edge = new_edge;
            self.process = None;
            self.force_next_idr = true;
        }
        Ok(())
    }

    fn force_keyframe(&mut self) {
        self.force_next_idr = true;
    }

    fn backend_name(&self) -> &str {
        &self.encoder.name
    }

    fn is_hardware(&self) -> bool {
        true
    }

    fn frames_behind(&self) -> u32 {
        self.process.as_ref().map_or(0, |p| p.pipe.frames_behind())
    }
}

#[derive(Debug, Clone)]
struct HwRecoveryState {
    consecutive_failures: u32,
    backoff_secs: u64,
    next_retry_at: Option<Instant>,
}

impl HwRecoveryState {
    fn new() -> Self {
        Self {
            consecutive_failures: 0,
            backoff_secs: 2,
            next_retry_at: None,
        }
    }

    fn on_success(&mut self) {
        self.consecutive_failures = 0;
        self.backoff_secs = 2;
        self.next_retry_at = None;
    }

    fn on_failure(&mut self, now: Instant) -> Duration {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        let delay = Duration::from_secs(self.backoff_secs);
        self.next_retry_at = Some(now + delay);
        self.backoff_secs = (self.backoff_secs * 2).min(30);
        delay
    }

    fn should_retry(&self, now: Instant) -> bool {
        self.next_retry_at.is_some_and(|t| now >= t)
    }
}

/// Automatically uses a verified hardware H.264 encoder when available, with instant transparent
/// fallback to `OpenH264Encoder` on runtime errors AND exponential-backoff HW self-healing.
pub struct AdaptiveH264Encoder {
    hw_encoder: Option<HwEncoder>,
    hw: Option<FfmpegHwEncoder>,
    hw_recovery: HwRecoveryState,
    sw: OpenH264Encoder,
    bitrate_kbps: u32,
    max_fps: u32,
    max_edge: u32,
}

impl AdaptiveH264Encoder {
    pub fn new(bitrate_kbps: u32, max_fps: u32, max_edge: u32) -> Result<Self, CaptureError> {
        let sw = OpenH264Encoder::new(bitrate_kbps, max_fps, max_edge)?;
        let hw_encoder = working_hw_encoder().cloned();
        let hw = hw_encoder
            .clone()
            .map(|e| FfmpegHwEncoder::new(e, bitrate_kbps, max_fps, max_edge));
        Ok(Self {
            hw_encoder,
            hw,
            hw_recovery: HwRecoveryState::new(),
            sw,
            bitrate_kbps,
            max_fps,
            max_edge,
        })
    }

    pub fn software_only(
        bitrate_kbps: u32,
        max_fps: u32,
        max_edge: u32,
    ) -> Result<Self, CaptureError> {
        let sw = OpenH264Encoder::new(bitrate_kbps, max_fps, max_edge)?;
        Ok(Self {
            hw_encoder: None,
            hw: None,
            hw_recovery: HwRecoveryState::new(),
            sw,
            bitrate_kbps,
            max_fps,
            max_edge,
        })
    }
}

impl AdaptiveH264Encoder {
    fn encode_h264_inner(
        &mut self,
        frame: &RawFrame,
        dirty_rects: &[DirtyRect],
    ) -> Result<EncodedH264Frame, CaptureError> {
        // Attempt HW self-healing after cooldown backoff expires.
        if self.hw.is_none() {
            if let Some(encoder) = &self.hw_encoder {
                if self.hw_recovery.should_retry(Instant::now()) {
                    let name = &encoder.name;
                    let mut candidate = FfmpegHwEncoder::new(
                        encoder.clone(),
                        self.bitrate_kbps,
                        self.max_fps,
                        self.max_edge,
                    );
                    match candidate.encode_h264_with_damage(frame, dirty_rects) {
                        Ok(pkt) => {
                            tracing::info!(encoder = %name, "Hardware H.264 encoder recovered");
                            self.hw_recovery.on_success();
                            self.hw = Some(candidate);
                            return Ok(pkt);
                        }
                        Err(e) => {
                            let delay = self.hw_recovery.on_failure(Instant::now());
                            tracing::debug!(
                                encoder = %name,
                                retry_in_secs = delay.as_secs(),
                                "Hardware H.264 recovery retry failed ({e}); staying on OpenH264"
                            );
                        }
                    }
                }
            }
        }

        if let Some(hw) = &mut self.hw {
            match hw.encode_h264_with_damage(frame, dirty_rects) {
                Ok(pkt) => {
                    self.hw_recovery.on_success();
                    return Ok(pkt);
                }
                Err(first_err) => {
                    let name = hw.backend_name().to_string();
                    // Try 1 immediate clean respawn before falling back to software.
                    let mut respawned = FfmpegHwEncoder::new(
                        hw.encoder.clone(),
                        self.bitrate_kbps,
                        self.max_fps,
                        self.max_edge,
                    );
                    match respawned.encode_h264_with_damage(frame, dirty_rects) {
                        Ok(pkt) => {
                            tracing::info!(
                                encoder = %name,
                                "Hardware H.264 encoder recovered via immediate respawn"
                            );
                            self.hw_recovery.on_success();
                            self.hw = Some(respawned);
                            return Ok(pkt);
                        }
                        Err(second_err) => {
                            let delay = self.hw_recovery.on_failure(Instant::now());
                            tracing::warn!(
                                encoder = %name,
                                retry_in_secs = delay.as_secs(),
                                "Hardware H.264 encode failed ({first_err}; retry: {second_err}); temporary OpenH264 fallback"
                            );
                            self.hw = None;
                            self.sw.force_keyframe();
                        }
                    }
                }
            }
        }
        self.sw.encode_packet_with_damage(frame, dirty_rects)
    }
}

impl VideoEncoder for AdaptiveH264Encoder {
    fn encode_h264(&mut self, frame: &RawFrame) -> Result<EncodedH264Frame, CaptureError> {
        self.encode_h264_inner(frame, &[])
    }

    fn encode_h264_with_damage(
        &mut self,
        frame: &RawFrame,
        dirty_rects: &[DirtyRect],
    ) -> Result<EncodedH264Frame, CaptureError> {
        self.encode_h264_inner(frame, dirty_rects)
    }

    fn reconfigure(
        &mut self,
        bitrate_kbps: u32,
        max_fps: u32,
        max_edge: u32,
    ) -> Result<(), CaptureError> {
        self.bitrate_kbps = bitrate_kbps;
        self.max_fps = max_fps;
        self.max_edge = max_edge;
        if let Some(hw) = &mut self.hw {
            let _ = hw.reconfigure(bitrate_kbps, max_fps, max_edge);
        }
        self.sw.reconfigure(bitrate_kbps, max_fps, max_edge)
    }

    fn force_keyframe(&mut self) {
        if let Some(hw) = &mut self.hw {
            hw.force_keyframe();
        }
        self.sw.force_keyframe();
    }

    fn backend_name(&self) -> &str {
        self.hw
            .as_ref()
            .map(|h| h.backend_name())
            .unwrap_or("openh264")
    }

    fn is_hardware(&self) -> bool {
        self.hw.is_some()
    }

    fn frames_behind(&self) -> u32 {
        self.hw.as_ref().map_or(0, |h| h.frames_behind())
    }
}

fn annex_b_pipe_reader_loop(
    mut stdout: std::process::ChildStdout,
    au_tx: mpsc::Sender<(Vec<u8>, bool)>,
) {
    let (chunk_tx, chunk_rx) = mpsc::channel::<Vec<u8>>();
    let io_thread = std::thread::Builder::new()
        .name("link-ffmpeg-read".into())
        .spawn(move || {
            let mut buf = vec![0u8; 65536];
            loop {
                match stdout.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if chunk_tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        })
        .ok();

    parse_annex_b_stream_from_chunks(chunk_rx, au_tx);

    if let Some(h) = io_thread {
        let _ = h.join();
    }
}

fn parse_annex_b_stream_from_chunks(
    chunk_rx: Receiver<Vec<u8>>,
    au_tx: mpsc::Sender<(Vec<u8>, bool)>,
) {
    let mut pending: Vec<u8> = Vec::with_capacity(131_072);
    let mut current_au: Vec<u8> = Vec::with_capacity(131_072);
    let mut current_has_vcl = false;
    let mut current_has_idr = false;
    let mut in_nalu = false;

    let process_chunk = |chunk: Vec<u8>,
                         pending: &mut Vec<u8>,
                         current_au: &mut Vec<u8>,
                         current_has_vcl: &mut bool,
                         current_has_idr: &mut bool,
                         in_nalu: &mut bool| {
        if chunk.is_empty() {
            return;
        }
        pending.extend_from_slice(&chunk);
        let starts = find_start_codes(pending);

        if starts.is_empty() {
            if *in_nalu {
                let trail_zeros = pending
                    .iter()
                    .rev()
                    .take(3)
                    .take_while(|&&b| b == 0)
                    .count();
                let emit_end = pending.len() - trail_zeros;
                if emit_end > 0 {
                    current_au.extend_from_slice(&pending[..emit_end]);
                    pending.drain(..emit_end);
                }
            } else if pending.len() > 3 {
                let drop_len = pending.len() - 3;
                pending.drain(..drop_len);
            }
            return;
        }

        // Bytes before the first start code belong to the currently active NALU.
        if starts[0] > 0 && *in_nalu {
            current_au.extend_from_slice(&pending[..starts[0]]);
        }

        // Process all complete NALUs before the last start code.
        for i in 0..starts.len().saturating_sub(1) {
            let nalu = &pending[starts[i]..starts[i + 1]];
            let sc_len = if nalu.starts_with(&[0, 0, 0, 1]) {
                4
            } else {
                3
            };
            if nalu.len() <= sc_len {
                continue;
            }
            let nal_type = nalu[sc_len] & 0x1F;
            let is_new_au_marker = matches!(nal_type, 7..=9)
                || ((nal_type == 1 || nal_type == 5)
                    && nalu.len() > sc_len + 1
                    && (nalu[sc_len + 1] & 0x80) != 0);

            if *current_has_vcl && is_new_au_marker && !current_au.is_empty() {
                let _ = au_tx.send((std::mem::take(current_au), *current_has_idr));
                *current_has_vcl = false;
                *current_has_idr = false;
            }

            current_au.extend_from_slice(nalu);
            *in_nalu = true;
            if nal_type == 1 || nal_type == 5 {
                *current_has_vcl = true;
                if nal_type == 5 {
                    *current_has_idr = true;
                }
            }
        }

        // Handle the tail starting at the last start code.
        let last_s = starts[starts.len() - 1];
        let tail = &pending[last_s..];
        let sc_len = if tail.starts_with(&[0, 0, 0, 1]) {
            4
        } else {
            3
        };
        // Need at least sc_len + 2 bytes for slice header's first_mb_in_slice check.
        let min_header = sc_len + 2;
        if tail.len() < min_header {
            if last_s > 0 {
                pending.drain(..last_s);
            }
            return;
        }

        let nal_type = tail[sc_len] & 0x1F;
        let is_new_au_marker = matches!(nal_type, 7..=9)
            || ((nal_type == 1 || nal_type == 5) && (tail[sc_len + 1] & 0x80) != 0);

        if *current_has_vcl && is_new_au_marker && !current_au.is_empty() {
            let _ = au_tx.send((std::mem::take(current_au), *current_has_idr));
            *current_has_vcl = false;
            *current_has_idr = false;
        }

        // Emit tail except up to 3 trailing 0x00 bytes that might start the next start code.
        let trail_zeros = tail[sc_len..]
            .iter()
            .rev()
            .take(3)
            .take_while(|&&b| b == 0)
            .count();
        let emit_end = pending.len() - trail_zeros;
        current_au.extend_from_slice(&pending[last_s..emit_end]);
        *in_nalu = true;
        if nal_type == 1 || nal_type == 5 {
            *current_has_vcl = true;
            if nal_type == 5 {
                *current_has_idr = true;
            }
        }
        pending.drain(..emit_end);
    };

    while let Ok(first_chunk) = chunk_rx.recv() {
        process_chunk(
            first_chunk,
            &mut pending,
            &mut current_au,
            &mut current_has_vcl,
            &mut current_has_idr,
            &mut in_nalu,
        );

        loop {
            match chunk_rx.try_recv() {
                Ok(c) => process_chunk(
                    c,
                    &mut pending,
                    &mut current_au,
                    &mut current_has_vcl,
                    &mut current_has_idr,
                    &mut in_nalu,
                ),
                Err(_) if current_has_vcl => {
                    // ffmpeg writes in blocks of 32 KiB, and pipes pass on whole pages. After a whole
                    // number of pages the rest is still to come, which takes longer on a busy computer.
                    let quiet_ms = if (current_au.len() + pending.len()).is_multiple_of(4096) {
                        100
                    } else {
                        2
                    };
                    match chunk_rx.recv_timeout(Duration::from_millis(quiet_ms)) {
                        Ok(c) => process_chunk(
                            c,
                            &mut pending,
                            &mut current_au,
                            &mut current_has_vcl,
                            &mut current_has_idr,
                            &mut in_nalu,
                        ),
                        Err(RecvTimeoutError::Timeout) => {
                            if in_nalu && !pending.is_empty() {
                                current_au.extend_from_slice(&pending);
                                pending.clear();
                            }
                            in_nalu = false;
                            if !current_au.is_empty() {
                                let _ =
                                    au_tx.send((std::mem::take(&mut current_au), current_has_idr));
                            }
                            current_has_vcl = false;
                            current_has_idr = false;
                            break;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                Err(_) => break,
            }
        }
    }

    if in_nalu && !pending.is_empty() {
        current_au.extend_from_slice(&pending);
        pending.clear();
    }
    if !current_au.is_empty() && current_has_vcl {
        let _ = au_tx.send((current_au, current_has_idr));
    }
}

/// Finds byte offsets of Annex-B start codes (`0x00000001` or `0x000001`).
pub fn find_start_codes(data: &[u8]) -> Vec<usize> {
    let mut offsets = Vec::new();
    let mut i = 0usize;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 {
            if i + 4 <= data.len() && data[i + 2] == 0 && data[i + 3] == 1 {
                offsets.push(i);
                i += 4;
                continue;
            }
            if data[i + 2] == 1 {
                offsets.push(i);
                i += 3;
                continue;
            }
        }
        i += 1;
    }
    offsets
}

/// Splits an Annex-B byte buffer into individual NAL units (each including its start code).
pub fn extract_annex_b_nalus(data: &[u8]) -> Vec<&[u8]> {
    let starts = find_start_codes(data);
    let mut nalus = Vec::with_capacity(starts.len());
    for i in 0..starts.len() {
        let s = starts[i];
        let e = if i + 1 < starts.len() {
            starts[i + 1]
        } else {
            data.len()
        };
        if s < e {
            nalus.push(&data[s..e]);
        }
    }
    nalus
}

/// Caches SPS (`nal_type=7`) and PPS (`nal_type=8`) and guarantees every IDR (`nal_type=5`)
/// Access Unit begins with `SPS + PPS + IDR` (preserving any AUD if present, or placing SPS/PPS
/// immediately before the IDR). The SPS says how the colors were converted.
/// Returns `(normalized_bytes, contains_idr)`.
pub fn ensure_sps_pps_before_idr(
    au: &[u8],
    cached_sps: &mut Option<Vec<u8>>,
    cached_pps: &mut Option<Vec<u8>>,
) -> (Vec<u8>, bool) {
    let nal_type = |nalu: &[u8]| {
        let start_code = if nalu.starts_with(&[0, 0, 0, 1]) {
            4
        } else {
            3
        };
        nalu.get(start_code).map_or(0, |header| header & 0x1F)
    };
    let mut nalus: Vec<Cow<[u8]>> = extract_annex_b_nalus(au)
        .into_iter()
        .map(Cow::Borrowed)
        .collect();
    if nalus.is_empty() {
        return (au.to_vec(), false);
    }

    let (mut has_sps, mut has_pps, mut has_idr) = (false, false, false);
    for nalu in &mut nalus {
        match nal_type(nalu) {
            7 => {
                has_sps = true;
                if let Some(described) = describe_colors(nalu) {
                    *nalu = Cow::Owned(described);
                }
                *cached_sps = Some(nalu.to_vec());
            }
            8 => {
                has_pps = true;
                *cached_pps = Some(nalu.to_vec());
            }
            5 => has_idr = true,
            _ => {}
        }
    }

    let mut out = Vec::with_capacity(au.len() + 64);
    let (aud, rest) = nalus.split_at(usize::from(nal_type(&nalus[0]) == 9));
    out.extend(aud.iter().flat_map(|nalu| nalu.iter()));
    if has_idr && !has_sps {
        out.extend(cached_sps.iter().flatten());
    }
    if has_idr && !has_pps {
        out.extend(cached_pps.iter().flatten());
    }
    for nalu in rest {
        out.extend_from_slice(nalu);
    }
    (out, has_idr)
}

/// Wire packet magic for `0x04` Dirty-Tile Delta Frame.
pub const TILE_DELTA_MAGIC: u8 = 0x04;
pub const TILE_FLAG_FULL_FRAME_RESET: u8 = 0x01;
pub const TILE_CODEC_RAW_RGBA: u8 = 0;
pub const TILE_CODEC_PNG: u8 = 1;
pub const TILE_CODEC_JPEG: u8 = 2;
pub const TILE_SIZE: u32 = 64;

/// Result of encoding a frame with `TileDeltaEncoder`.
#[derive(Debug, Clone)]
pub struct EncodedTileFrame {
    pub packet: Vec<u8>,
    pub seq: u32,
    pub base_seq: u32,
    pub width: u32,
    pub height: u32,
    pub tile_count: u16,
    pub full_frame_reset: bool,
}

/// Dirty-tile delta encoder producing `0x04` binary packets (`64x64` tiles, lossless PNG for UI
/// edits, JPEG for full-screen motion, zero bytes on unchanged frames).
pub struct TileDeltaEncoder {
    max_edge: u32,
    jpeg_quality: u8,
    seq: u32,
    prev_w: u32,
    prev_h: u32,
    prev_format: Option<PixelFormat>,
    prev_stride: usize,
    prev_native: Vec<u8>,
    curr_rgba: Vec<u8>,
    tile_rgba_scratch: Vec<u8>,
    tile_payload_scratch: Vec<u8>,
    rgb_scratch: Vec<u8>,
    tile_seen_scratch: Vec<bool>,
    force_reset: bool,
}

impl TileDeltaEncoder {
    pub fn new(jpeg_quality: u8, max_edge: u32) -> Self {
        Self {
            max_edge: max_edge.clamp(240, 3840),
            jpeg_quality: jpeg_quality.clamp(25, 95),
            seq: 0,
            prev_w: 0,
            prev_h: 0,
            prev_format: None,
            prev_stride: 0,
            prev_native: Vec::new(),
            curr_rgba: Vec::new(),
            tile_rgba_scratch: Vec::with_capacity((TILE_SIZE * TILE_SIZE * 4) as usize),
            tile_payload_scratch: Vec::with_capacity(32_768),
            rgb_scratch: Vec::new(),
            tile_seen_scratch: Vec::new(),
            force_reset: true,
        }
    }

    pub fn reconfigure(&mut self, jpeg_quality: u8, max_edge: u32) {
        self.jpeg_quality = jpeg_quality.clamp(25, 95);
        self.max_edge = max_edge.clamp(240, 3840);
    }

    pub fn force_keyframe(&mut self) {
        self.force_reset = true;
    }

    /// Encodes `frame` into a `0x04` wire packet. Returns `Ok(None)` if the frame is pixel-identical
    /// to the previous encoded frame and no full reset was requested.
    pub fn encode(&mut self, frame: &RawFrame) -> Result<Option<EncodedTileFrame>, CaptureError> {
        self.encode_with_damage(frame, &[])
    }

    /// Encodes `frame` into a `0x04` wire packet using optional `dirty_rects` hints (`&[]` = full scan).
    pub fn encode_with_damage(
        &mut self,
        frame: &RawFrame,
        dirty_rects: &[DirtyRect],
    ) -> Result<Option<EncodedTileFrame>, CaptureError> {
        if frame.width == 0 || frame.height == 0 {
            return Err(CaptureError::Encoder("empty frame".into()));
        }

        let (fb_w, fb_h) = scaled_even_dimensions(frame.width, frame.height, self.max_edge);
        let is_1to1 = frame.width == fb_w && frame.height == fb_h;
        let tight_stride = fb_w as usize * 4;
        let expected_len = tight_stride * fb_h as usize;

        let (src_data, src_stride, src_format): (&[u8], usize, PixelFormat) = if is_1to1 {
            let s_stride = (frame.stride as usize).max(tight_stride);
            let req = (fb_h as usize)
                .saturating_sub(1)
                .saturating_mul(s_stride)
                .saturating_add(tight_stride);
            if frame.data.len() < req {
                return Err(CaptureError::Encoder("truncated frame buffer".into()));
            }
            (&frame.data, s_stride, frame.format)
        } else {
            convert_frame_to_rgba(frame, fb_w, fb_h, &mut self.curr_rgba);
            (&self.curr_rgba, tight_stride, PixelFormat::Rgba)
        };

        let dim_changed = fb_w != self.prev_w
            || fb_h != self.prev_h
            || self.prev_format != Some(src_format)
            || self.prev_stride != tight_stride
            || self.prev_native.len() != expected_len;
        let is_reset = self.force_reset || dim_changed || self.seq == 0;

        if !is_reset {
            let cols = fb_w.div_ceil(TILE_SIZE);
            let rows = fb_h.div_ceil(TILE_SIZE);
            let total_tiles = (cols * rows) as usize;
            let mut dirty_tiles: Vec<(u32, u32, u32, u32)> = Vec::new();

            if is_1to1 && !dirty_rects.is_empty() {
                self.tile_seen_scratch.clear();
                self.tile_seen_scratch.resize(total_tiles, false);
                for &r in dirty_rects {
                    let rx0 = r.x.min(fb_w);
                    let ry0 = r.y.min(fb_h);
                    let rx1 = r.x.saturating_add(r.width).min(fb_w);
                    let ry1 = r.y.saturating_add(r.height).min(fb_h);
                    if rx1 <= rx0 || ry1 <= ry0 {
                        continue;
                    }
                    let tx0 = rx0 / TILE_SIZE;
                    let tx1 = (rx1 - 1) / TILE_SIZE;
                    let ty0 = ry0 / TILE_SIZE;
                    let ty1 = (ry1 - 1) / TILE_SIZE;
                    for ty in ty0..=ty1 {
                        let y0 = ty * TILE_SIZE;
                        let th = TILE_SIZE.min(fb_h - y0);
                        for tx in tx0..=tx1 {
                            let idx = (ty * cols + tx) as usize;
                            if self.tile_seen_scratch[idx] {
                                continue;
                            }
                            self.tile_seen_scratch[idx] = true;
                            let x0 = tx * TILE_SIZE;
                            let tw = TILE_SIZE.min(fb_w - x0);
                            if tile_differs_u64_strided(
                                &self.prev_native,
                                tight_stride,
                                src_data,
                                src_stride,
                                x0 as usize,
                                y0 as usize,
                                tw as usize,
                                th as usize,
                            ) {
                                dirty_tiles.push((x0, y0, tw, th));
                            }
                        }
                    }
                }
            } else {
                for ty in 0..rows {
                    let y0 = ty * TILE_SIZE;
                    let th = TILE_SIZE.min(fb_h - y0);
                    for tx in 0..cols {
                        let x0 = tx * TILE_SIZE;
                        let tw = TILE_SIZE.min(fb_w - x0);
                        if tile_differs_u64_strided(
                            &self.prev_native,
                            tight_stride,
                            src_data,
                            src_stride,
                            x0 as usize,
                            y0 as usize,
                            tw as usize,
                            th as usize,
                        ) {
                            dirty_tiles.push((x0, y0, tw, th));
                        }
                    }
                }
            }

            if dirty_tiles.is_empty() {
                return Ok(None);
            }

            // If >60% of tiles changed, emit a single full-frame reset tile for fast motion.
            if dirty_tiles.len() * 100 > total_tiles * 60 {
                copy_native_to_tight(
                    src_data,
                    src_stride,
                    fb_w as usize,
                    fb_h as usize,
                    &mut self.prev_native,
                );
                self.prev_w = fb_w;
                self.prev_h = fb_h;
                self.prev_format = Some(src_format);
                self.prev_stride = tight_stride;

                let base_seq = self.seq;
                self.seq = self.seq.wrapping_add(1).max(1);
                let packet = self.encode_full_frame_packet_native(
                    fb_w,
                    fb_h,
                    frame.timestamp_ms,
                    base_seq,
                    TILE_CODEC_JPEG,
                    src_format,
                )?;
                return Ok(Some(EncodedTileFrame {
                    packet,
                    seq: self.seq,
                    base_seq,
                    width: fb_w,
                    height: fb_h,
                    tile_count: 1,
                    full_frame_reset: true,
                }));
            }

            let base_seq = self.seq;
            self.seq = self.seq.wrapping_add(1).max(1);
            let tile_count = dirty_tiles.len().min(u16::MAX as usize) as u16;
            let active_tiles = &dirty_tiles[..tile_count as usize];

            // Update only dirty tiles in `prev_native`.
            for &(x0, y0, tw, th) in active_tiles {
                copy_native_tile(
                    src_data,
                    src_stride,
                    &mut self.prev_native,
                    tight_stride,
                    x0 as usize,
                    y0 as usize,
                    tw as usize,
                    th as usize,
                );
            }

            let mut packet = Vec::with_capacity(24 + active_tiles.len() * 1024);
            write_tile_header(
                &mut packet,
                0,
                self.seq,
                base_seq,
                fb_w as u16,
                fb_h as u16,
                frame.timestamp_ms,
                tile_count,
            );

            if active_tiles.len() >= 4 {
                let n_threads = 4.min(active_tiles.len());
                let chunk_size = active_tiles.len().div_ceil(n_threads);
                let prev_ref = &self.prev_native;
                let chunk_results: Vec<_> = std::thread::scope(|s| {
                    let handles: Vec<_> = active_tiles
                        .chunks(chunk_size)
                        .map(|chunk| {
                            s.spawn(move || {
                                let mut rgba_scratch =
                                    Vec::with_capacity((TILE_SIZE * TILE_SIZE * 4) as usize);
                                let mut png_scratch = Vec::with_capacity(32_768);
                                let mut out = Vec::with_capacity(chunk.len());
                                for &(x0, y0, tw, th) in chunk {
                                    let codec = encode_single_tile_native(
                                        prev_ref,
                                        tight_stride,
                                        src_format,
                                        x0,
                                        y0,
                                        tw,
                                        th,
                                        &mut rgba_scratch,
                                        &mut png_scratch,
                                    )?;
                                    let payload = if codec == TILE_CODEC_RAW_RGBA {
                                        rgba_scratch.clone()
                                    } else {
                                        png_scratch.clone()
                                    };
                                    out.push((
                                        x0 as u16, y0 as u16, tw as u16, th as u16, codec, payload,
                                    ));
                                }
                                Ok(out)
                            })
                        })
                        .collect();
                    handles
                        .into_iter()
                        .map(|h| {
                            h.join().unwrap_or_else(|_| {
                                Err(CaptureError::Encoder("tile worker panicked".into()))
                            })
                        })
                        .collect()
                });

                for res in chunk_results {
                    for (x, y, w, h, codec, payload) in res? {
                        write_tile_record(&mut packet, x, y, w, h, codec, &payload);
                    }
                }
            } else {
                for &(x0, y0, tw, th) in active_tiles {
                    let codec = encode_single_tile_native(
                        &self.prev_native,
                        tight_stride,
                        src_format,
                        x0,
                        y0,
                        tw,
                        th,
                        &mut self.tile_rgba_scratch,
                        &mut self.tile_payload_scratch,
                    )?;
                    let payload: &[u8] = if codec == TILE_CODEC_RAW_RGBA {
                        &self.tile_rgba_scratch
                    } else {
                        &self.tile_payload_scratch
                    };
                    write_tile_record(
                        &mut packet,
                        x0 as u16,
                        y0 as u16,
                        tw as u16,
                        th as u16,
                        codec,
                        payload,
                    );
                }
            }

            return Ok(Some(EncodedTileFrame {
                packet,
                seq: self.seq,
                base_seq,
                width: fb_w,
                height: fb_h,
                tile_count,
                full_frame_reset: false,
            }));
        }

        // Full-frame reset on initial frame, resolution/format change, or keyframe request.
        copy_native_to_tight(
            src_data,
            src_stride,
            fb_w as usize,
            fb_h as usize,
            &mut self.prev_native,
        );
        self.prev_w = fb_w;
        self.prev_h = fb_h;
        self.prev_format = Some(src_format);
        self.prev_stride = tight_stride;

        let base_seq = self.seq;
        self.seq = self.seq.wrapping_add(1).max(1);
        self.force_reset = false;
        let preferred_codec =
            if estimate_is_photographic(&self.prev_native, fb_w, fb_h, tight_stride) {
                TILE_CODEC_JPEG
            } else {
                TILE_CODEC_PNG
            };
        let packet = self.encode_full_frame_packet_native(
            fb_w,
            fb_h,
            frame.timestamp_ms,
            base_seq,
            preferred_codec,
            src_format,
        )?;

        Ok(Some(EncodedTileFrame {
            packet,
            seq: self.seq,
            base_seq,
            width: fb_w,
            height: fb_h,
            tile_count: 1,
            full_frame_reset: true,
        }))
    }

    fn encode_full_frame_packet_native(
        &mut self,
        fb_w: u32,
        fb_h: u32,
        timestamp_ms: u64,
        base_seq: u32,
        preferred_codec: u8,
        src_format: PixelFormat,
    ) -> Result<Vec<u8>, CaptureError> {
        self.tile_payload_scratch.clear();
        let mut use_jpeg = preferred_codec == TILE_CODEC_JPEG;
        if !use_jpeg {
            if src_format == PixelFormat::Rgba {
                // Ensure alpha=255 in curr_rgba if needed, or swizzle from prev_native.
                swizzle_native_to_rgba(&self.prev_native, src_format, &mut self.curr_rgba);
            } else {
                swizzle_native_to_rgba(&self.prev_native, src_format, &mut self.curr_rgba);
            }
            PngEncoder::new_with_quality(
                &mut self.tile_payload_scratch,
                CompressionType::Fast,
                FilterType::Sub,
            )
            .write_image(&self.curr_rgba, fb_w, fb_h, ColorType::Rgba8.into())
            .map_err(|e| CaptureError::Encoder(e.to_string()))?;
            // Real photographic/video desktops can produce 2-4 MB lossless PNGs that choke
            // Tailscale/Wi-Fi links; fall back to crisp JPEG when full-frame PNG exceeds 1.2 MB.
            if self.tile_payload_scratch.len() > 1_200_000 {
                self.tile_payload_scratch.clear();
                use_jpeg = true;
            }
        }
        let codec = if use_jpeg {
            fill_rgb_from_native(&self.prev_native, src_format, &mut self.rgb_scratch);
            let mut cur = Cursor::new(&mut self.tile_payload_scratch);
            ImgJpegEncoder::new_with_quality(&mut cur, self.jpeg_quality.max(86))
                .write_image(&self.rgb_scratch, fb_w, fb_h, ColorType::Rgb8.into())
                .map_err(|e| CaptureError::Encoder(e.to_string()))?;
            TILE_CODEC_JPEG
        } else {
            TILE_CODEC_PNG
        };

        let mut packet = Vec::with_capacity(24 + 13 + self.tile_payload_scratch.len());
        write_tile_header(
            &mut packet,
            TILE_FLAG_FULL_FRAME_RESET,
            self.seq,
            base_seq,
            fb_w as u16,
            fb_h as u16,
            timestamp_ms,
            1,
        );
        write_tile_record(
            &mut packet,
            0,
            0,
            fb_w as u16,
            fb_h as u16,
            codec,
            &self.tile_payload_scratch,
        );
        Ok(packet)
    }
}

#[allow(clippy::too_many_arguments)]
fn write_tile_header(
    out: &mut Vec<u8>,
    flags: u8,
    seq: u32,
    base_seq: u32,
    fb_w: u16,
    fb_h: u16,
    ts_ms: u64,
    tile_count: u16,
) {
    out.push(TILE_DELTA_MAGIC);
    out.push(flags);
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(&base_seq.to_be_bytes());
    out.extend_from_slice(&fb_w.to_be_bytes());
    out.extend_from_slice(&fb_h.to_be_bytes());
    out.extend_from_slice(&ts_ms.to_be_bytes());
    out.extend_from_slice(&tile_count.to_be_bytes());
}

fn write_tile_record(out: &mut Vec<u8>, x: u16, y: u16, w: u16, h: u16, codec: u8, payload: &[u8]) {
    out.extend_from_slice(&x.to_be_bytes());
    out.extend_from_slice(&y.to_be_bytes());
    out.extend_from_slice(&w.to_be_bytes());
    out.extend_from_slice(&h.to_be_bytes());
    out.push(codec);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn tile_differs_u64_strided(
    prev: &[u8],
    prev_stride: usize,
    curr: &[u8],
    curr_stride: usize,
    x0: usize,
    y0: usize,
    tw: usize,
    th: usize,
) -> bool {
    let row_bytes = tw * 4;
    let x_off = x0 * 4;
    for dy in 0..th {
        let p_off = (y0 + dy) * prev_stride + x_off;
        let c_off = (y0 + dy) * curr_stride + x_off;
        let a = &prev[p_off..p_off + row_bytes];
        let b = &curr[c_off..c_off + row_bytes];
        let (ca, ra) = a.as_chunks::<8>();
        let (cb, rb) = b.as_chunks::<8>();
        for (wa, wb) in ca.iter().zip(cb.iter()) {
            let ua = u64::from_ne_bytes(*wa);
            let ub = u64::from_ne_bytes(*wb);
            if ua != ub {
                return true;
            }
        }
        if ra != rb {
            return true;
        }
    }
    false
}

fn copy_native_to_tight(src: &[u8], src_stride: usize, w: usize, h: usize, dst: &mut Vec<u8>) {
    let row_bytes = w * 4;
    dst.resize(row_bytes * h, 0);
    if src_stride == row_bytes && src.len() >= row_bytes * h {
        dst.copy_from_slice(&src[..row_bytes * h]);
        return;
    }
    for y in 0..h {
        let s_off = y * src_stride;
        let d_off = y * row_bytes;
        dst[d_off..d_off + row_bytes].copy_from_slice(&src[s_off..s_off + row_bytes]);
    }
}

#[allow(clippy::too_many_arguments)]
fn copy_native_tile(
    src: &[u8],
    src_stride: usize,
    dst: &mut [u8],
    dst_stride: usize,
    x0: usize,
    y0: usize,
    tw: usize,
    th: usize,
) {
    let row_bytes = tw * 4;
    let x_off = x0 * 4;
    for dy in 0..th {
        let s_off = (y0 + dy) * src_stride + x_off;
        let d_off = (y0 + dy) * dst_stride + x_off;
        dst[d_off..d_off + row_bytes].copy_from_slice(&src[s_off..s_off + row_bytes]);
    }
}

#[allow(clippy::too_many_arguments)]
fn extract_native_tile_as_rgba(
    native: &[u8],
    native_stride: usize,
    format: PixelFormat,
    x0: usize,
    y0: usize,
    tw: usize,
    th: usize,
    out: &mut Vec<u8>,
) {
    let row_bytes = tw * 4;
    out.resize(row_bytes * th, 0);
    let is_bgra = format == PixelFormat::Bgra;
    let x_off = x0 * 4;
    for dy in 0..th {
        let src_off = (y0 + dy) * native_stride + x_off;
        let dst_off = dy * row_bytes;
        let src_row = &native[src_off..src_off + row_bytes];
        let dst_row = &mut out[dst_off..dst_off + row_bytes];
        if is_bgra {
            for (s, d) in src_row
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst_row.as_chunks_mut::<4>().0)
            {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = 255;
            }
        } else {
            for (s, d) in src_row
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst_row.as_chunks_mut::<4>().0)
            {
                d[0] = s[0];
                d[1] = s[1];
                d[2] = s[2];
                d[3] = 255;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn encode_single_tile_native(
    native: &[u8],
    native_stride: usize,
    format: PixelFormat,
    x0: u32,
    y0: u32,
    tw: u32,
    th: u32,
    rgba_scratch: &mut Vec<u8>,
    png_scratch: &mut Vec<u8>,
) -> Result<u8, CaptureError> {
    extract_native_tile_as_rgba(
        native,
        native_stride,
        format,
        x0 as usize,
        y0 as usize,
        tw as usize,
        th as usize,
        rgba_scratch,
    );
    png_scratch.clear();
    PngEncoder::new_with_quality(&mut *png_scratch, CompressionType::Fast, FilterType::Sub)
        .write_image(rgba_scratch, tw, th, ColorType::Rgba8.into())
        .map_err(|e| CaptureError::Encoder(e.to_string()))?;
    if rgba_scratch.len() <= png_scratch.len() {
        Ok(TILE_CODEC_RAW_RGBA)
    } else {
        Ok(TILE_CODEC_PNG)
    }
}

fn swizzle_native_to_rgba(native: &[u8], format: PixelFormat, out: &mut Vec<u8>) {
    out.resize(native.len(), 0);
    let is_bgra = format == PixelFormat::Bgra;
    if is_bgra {
        for (s, d) in native
            .as_chunks::<4>()
            .0
            .iter()
            .zip(out.as_chunks_mut::<4>().0)
        {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = 255;
        }
    } else {
        for (s, d) in native
            .as_chunks::<4>()
            .0
            .iter()
            .zip(out.as_chunks_mut::<4>().0)
        {
            d[0] = s[0];
            d[1] = s[1];
            d[2] = s[2];
            d[3] = 255;
        }
    }
}

fn fill_rgb_from_native(native: &[u8], format: PixelFormat, rgb: &mut Vec<u8>) {
    let px_count = native.len() / 4;
    rgb.clear();
    rgb.reserve(px_count * 3);
    if format == PixelFormat::Bgra {
        for px in native.as_chunks::<4>().0 {
            rgb.push(px[2]);
            rgb.push(px[1]);
            rgb.push(px[0]);
        }
    } else {
        for px in native.as_chunks::<4>().0 {
            rgb.push(px[0]);
            rgb.push(px[1]);
            rgb.push(px[2]);
        }
    }
}

/// Samples ~2048 horizontal adjacent pixel pairs to classify photographic/noisy screens
/// (`flat_ratio < 0.30`) vs clean UI screens (`flat_ratio >= 0.30`).
fn estimate_is_photographic(data: &[u8], w: u32, h: u32, stride: usize) -> bool {
    if w < 2 || h == 0 {
        return false;
    }
    const TARGET_SAMPLES: usize = 2048;
    let rows_to_sample = (h as usize).min(64);
    let cols_per_row = (TARGET_SAMPLES / rows_to_sample)
        .max(1)
        .min((w - 1) as usize);
    let step_y = ((h as usize) / rows_to_sample).max(1);
    let step_x = (((w - 1) as usize) / cols_per_row).max(1);

    let mut flat = 0usize;
    let mut total = 0usize;
    let mut y = 0usize;
    while y < h as usize {
        let row_off = y * stride;
        let mut x = 0usize;
        while x + 1 < w as usize {
            let p0 = row_off + x * 4;
            let p1 = p0 + 4;
            if p1 + 3 < data.len() {
                if data[p0] == data[p1]
                    && data[p0 + 1] == data[p1 + 1]
                    && data[p0 + 2] == data[p1 + 2]
                {
                    flat += 1;
                }
                total += 1;
            }
            x += step_x;
        }
        y += step_y;
    }
    if total == 0 {
        return false;
    }
    (flat as f32 / total as f32) < 0.30
}

fn convert_frame_to_rgba(frame: &RawFrame, dst_w: u32, dst_h: u32, out: &mut Vec<u8>) {
    let w = dst_w as usize;
    let h = dst_h as usize;
    let src_w = frame.width as usize;
    let src_h = frame.height as usize;
    let stride = (frame.stride as usize).max(src_w * 4);
    let is_bgra = frame.format == PixelFormat::Bgra;
    out.resize(w * h * 4, 0);

    if src_w == w && src_h == h {
        let row_bytes = w * 4;
        for y in 0..h {
            let src_off = y * stride;
            let dst_off = y * row_bytes;
            if src_off + row_bytes > frame.data.len() {
                break;
            }
            let src_row = &frame.data[src_off..src_off + row_bytes];
            let dst_row = &mut out[dst_off..dst_off + row_bytes];
            if is_bgra {
                for (s, d) in src_row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst_row.as_chunks_mut::<4>().0)
                {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = 255;
                }
            } else {
                for (s, d) in src_row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst_row.as_chunks_mut::<4>().0)
                {
                    d[0] = s[0];
                    d[1] = s[1];
                    d[2] = s[2];
                    d[3] = 255;
                }
            }
        }
        return;
    }

    let step_x = (src_w << 16) / w.max(1);
    let step_y = (src_h << 16) / h.max(1);
    let mut sy_fp = 0usize;
    for dy in 0..h {
        let sy = (sy_fp >> 16).min(src_h.saturating_sub(1));
        sy_fp += step_y;
        let row_off = sy * stride;
        let dst_row = &mut out[dy * w * 4..(dy + 1) * w * 4];
        let mut sx_fp = 0usize;
        for dpx in dst_row.as_chunks_mut::<4>().0 {
            let sx = (sx_fp >> 16).min(src_w.saturating_sub(1));
            sx_fp += step_x;
            let p = row_off + sx * 4;
            if p + 3 < frame.data.len() {
                if is_bgra {
                    dpx[0] = frame.data[p + 2];
                    dpx[1] = frame.data[p + 1];
                    dpx[2] = frame.data[p];
                    dpx[3] = 255;
                } else {
                    dpx[0] = frame.data[p];
                    dpx[1] = frame.data[p + 1];
                    dpx[2] = frame.data[p + 2];
                    dpx[3] = 255;
                }
            }
        }
    }
}

/// Adaptive JPEG encoder used for WebSocket fallback streaming and thumbnails.
pub struct JpegEncoder {
    quality: u8,
    max_edge: u32,
    rgb_scratch: Vec<u8>,
    jpeg_scratch: Vec<u8>,
}

impl JpegEncoder {
    pub fn new(quality: u8, max_edge: u32) -> Self {
        Self {
            quality: quality.clamp(25, 95),
            max_edge: max_edge.clamp(240, 3840),
            rgb_scratch: Vec::new(),
            jpeg_scratch: Vec::new(),
        }
    }

    pub fn set_quality(&mut self, quality: u8, max_edge: u32) {
        self.quality = quality.clamp(25, 95);
        self.max_edge = max_edge.clamp(240, 3840);
    }

    /// Encodes a `RawFrame` to JPEG bytes and returns `(jpeg_bytes, out_width, out_height)`.
    pub fn encode(&mut self, frame: &RawFrame) -> Result<(Vec<u8>, u32, u32), CaptureError> {
        if frame.width == 0 || frame.height == 0 {
            return Err(CaptureError::Encoder("empty frame".into()));
        }
        let (target_w, target_h) = scaled_even_dimensions(frame.width, frame.height, self.max_edge);
        let w = target_w as usize;
        let h = target_h as usize;
        let needed = w * h * 3;
        self.rgb_scratch.resize(needed, 0);

        let src_w = frame.width as usize;
        let src_h = frame.height as usize;
        let stride = (frame.stride as usize).max(src_w * 4);
        let is_bgra = frame.format == PixelFormat::Bgra;

        if src_w == w && src_h == h {
            let row_bytes = src_w * 4;
            for y in 0..h {
                let row_off = y * stride;
                if row_off + row_bytes > frame.data.len() {
                    break;
                }
                let src_row = &frame.data[row_off..row_off + row_bytes];
                let dst_row = &mut self.rgb_scratch[y * w * 3..(y + 1) * w * 3];
                if is_bgra {
                    for (s, d) in src_row
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(dst_row.as_chunks_mut::<3>().0)
                    {
                        d[0] = s[2];
                        d[1] = s[1];
                        d[2] = s[0];
                    }
                } else {
                    for (s, d) in src_row
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(dst_row.as_chunks_mut::<3>().0)
                    {
                        d[0] = s[0];
                        d[1] = s[1];
                        d[2] = s[2];
                    }
                }
            }
        } else {
            let step_x = (src_w << 16) / w.max(1);
            let step_y = (src_h << 16) / h.max(1);
            let mut sy_fp = 0usize;
            for dy in 0..h {
                let sy = (sy_fp >> 16).min(src_h.saturating_sub(1));
                sy_fp += step_y;
                let row_off = sy * stride;
                let dst_row = &mut self.rgb_scratch[dy * w * 3..(dy + 1) * w * 3];
                let mut sx_fp = 0usize;
                for d in dst_row.as_chunks_mut::<3>().0 {
                    let sx = (sx_fp >> 16).min(src_w.saturating_sub(1));
                    sx_fp += step_x;
                    let p = row_off + sx * 4;
                    if p + 3 < frame.data.len() {
                        if is_bgra {
                            d[0] = frame.data[p + 2];
                            d[1] = frame.data[p + 1];
                            d[2] = frame.data[p];
                        } else {
                            d[0] = frame.data[p];
                            d[1] = frame.data[p + 1];
                            d[2] = frame.data[p + 2];
                        }
                    }
                }
            }
        }

        self.jpeg_scratch.clear();
        let mut cursor = Cursor::new(&mut self.jpeg_scratch);
        ImgJpegEncoder::new_with_quality(&mut cursor, self.quality)
            .write_image(
                &self.rgb_scratch,
                target_w,
                target_h,
                ColorType::Rgb8.into(),
            )
            .map_err(|e| CaptureError::Encoder(e.to_string()))?;

        Ok((self.jpeg_scratch.clone(), target_w, target_h))
    }
}

/// Computes `(w, h)` scaled so `max(w, h) <= max_edge`, clamped to even integers >= 2.
pub fn scaled_even_dimensions(src_w: u32, src_h: u32, max_edge: u32) -> (u32, u32) {
    let long = src_w.max(src_h);
    let (w, h) = if long > max_edge && max_edge >= 64 {
        let scale = max_edge as f64 / long as f64;
        (
            ((src_w as f64 * scale).round() as u32).max(2),
            ((src_h as f64 * scale).round() as u32).max(2),
        )
    } else {
        (src_w, src_h)
    };
    ((w & !1).max(2), (h & !1).max(2))
}

/// BT.709 with the limited range, in 1/65536. This is what players expect of HD video if they do not
/// read the description in the stream (see [`crate::h264_color`]).
#[inline(always)]
fn rgb_to_y(r: i32, g: i32, b: i32) -> u8 {
    (((11966 * r + 40254 * g + 4064 * b + 32768) >> 16) + 16).clamp(0, 255) as u8
}

#[inline(always)]
fn rgb_to_uv(r: i32, g: i32, b: i32) -> (u8, u8) {
    let u = (((-6596 * r - 22188 * g + 28784 * b + 32768) >> 16) + 128).clamp(0, 255) as u8;
    let v = (((28784 * r - 26145 * g - 2639 * b + 32768) >> 16) + 128).clamp(0, 255) as u8;
    (u, v)
}

#[allow(clippy::too_many_arguments)]
fn fill_yuv_1to1_band(
    frame_data: &[u8],
    stride: usize,
    is_bgra: bool,
    w: usize,
    py_start: usize,
    py_end: usize,
    px_start: usize,
    px_end: usize,
    y_band: &mut [u8],
    u_band: &mut [u8],
    v_band: &mut [u8],
) {
    let half_w = w / 2;
    for (local_py, py) in (py_start..py_end).enumerate() {
        let dy0 = py * 2;
        let dy1 = dy0 + 1;
        let srow0 = &frame_data[dy0 * stride..dy0 * stride + w * 4];
        let srow1 = &frame_data[dy1 * stride..dy1 * stride + w * 4];
        let (yrow0, yrow1) = y_band[local_py * 2 * w..(local_py * 2 + 2) * w].split_at_mut(w);
        let urow = &mut u_band[local_py * half_w..(local_py + 1) * half_w];
        let vrow = &mut v_band[local_py * half_w..(local_py + 1) * half_w];

        for px in px_start..px_end {
            let s_off = px * 8;
            let x0 = px * 2;
            let (r00, g00, b00, r01, g01, b01, r10, g10, b10, r11, g11, b11) = if is_bgra {
                (
                    srow0[s_off + 2] as i32,
                    srow0[s_off + 1] as i32,
                    srow0[s_off] as i32,
                    srow0[s_off + 6] as i32,
                    srow0[s_off + 5] as i32,
                    srow0[s_off + 4] as i32,
                    srow1[s_off + 2] as i32,
                    srow1[s_off + 1] as i32,
                    srow1[s_off] as i32,
                    srow1[s_off + 6] as i32,
                    srow1[s_off + 5] as i32,
                    srow1[s_off + 4] as i32,
                )
            } else {
                (
                    srow0[s_off] as i32,
                    srow0[s_off + 1] as i32,
                    srow0[s_off + 2] as i32,
                    srow0[s_off + 4] as i32,
                    srow0[s_off + 5] as i32,
                    srow0[s_off + 6] as i32,
                    srow1[s_off] as i32,
                    srow1[s_off + 1] as i32,
                    srow1[s_off + 2] as i32,
                    srow1[s_off + 4] as i32,
                    srow1[s_off + 5] as i32,
                    srow1[s_off + 6] as i32,
                )
            };

            yrow0[x0] = rgb_to_y(r00, g00, b00);
            yrow0[x0 + 1] = rgb_to_y(r01, g01, b01);
            yrow1[x0] = rgb_to_y(r10, g10, b10);
            yrow1[x0 + 1] = rgb_to_y(r11, g11, b11);

            let (u, v) = rgb_to_uv(
                (r00 + r01 + r10 + r11) >> 2,
                (g00 + g01 + g10 + g11) >> 2,
                (b00 + b01 + b10 + b11) >> 2,
            );
            urow[px] = u;
            vrow[px] = v;
        }
    }
}

/// Updates only an even-aligned `(x0..x1, y0..y1)` 1:1 rectangle in `yuv`.
#[allow(clippy::too_many_arguments)]
fn fill_yuv_rect_1to1(
    frame: &RawFrame,
    dst_w: u32,
    dst_h: u32,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    yuv: &mut ReusableI420Buffer,
) {
    let w = dst_w as usize;
    let h = dst_h as usize;
    let stride = (frame.stride as usize).max(w * 4);
    if frame.data.len() < (h.saturating_sub(1)) * stride + w * 4 {
        return;
    }
    let is_bgra = frame.format == PixelFormat::Bgra;
    let y_len = w * h;
    let uv_len = y_len / 4;
    let (y_plane, uv_planes) = yuv.raw.split_at_mut(y_len);
    let (u_plane, v_plane) = uv_planes.split_at_mut(uv_len);

    let py_start = (y0 as usize) / 2;
    let py_end = (y1 as usize) / 2;
    let px_start = (x0 as usize) / 2;
    let px_end = (x1 as usize) / 2;
    let half_w = w / 2;

    fill_yuv_1to1_band(
        &frame.data,
        stride,
        is_bgra,
        w,
        py_start,
        py_end,
        px_start,
        px_end,
        &mut y_plane[py_start * 2 * w..py_end * 2 * w],
        &mut u_plane[py_start * half_w..py_end * half_w],
        &mut v_plane[py_start * half_w..py_end * half_w],
    );
}

/// Converts BGRA/RGBA frame directly into a pre-sized `ReusableI420Buffer` with zero allocation.
fn fill_yuv_from_frame(frame: &RawFrame, dst_w: u32, dst_h: u32, yuv: &mut ReusableI420Buffer) {
    let w = dst_w as usize;
    let h = dst_h as usize;
    let stride = (frame.stride as usize).max((frame.width as usize) * 4);
    let is_bgra = frame.format == PixelFormat::Bgra;
    let src_w = frame.width as usize;
    let src_h = frame.height as usize;

    let y_len = w * h;
    let uv_len = y_len / 4;
    let (y_plane, uv_planes) = yuv.raw.split_at_mut(y_len);
    let (u_plane, v_plane) = uv_planes.split_at_mut(uv_len);

    if src_w == w && src_h == h && frame.data.len() >= (h.saturating_sub(1)) * stride + w * 4 {
        let half_w = w / 2;
        let total_py = h / 2;
        if h >= 540 && total_py >= 4 {
            let n_bands = 4;
            let band_py = total_py.div_ceil(n_bands);
            let mut y_rem = y_plane;
            let mut u_rem = u_plane;
            let mut v_rem = v_plane;
            let frame_data = &frame.data;
            std::thread::scope(|s| {
                for b in 0..n_bands {
                    let py_start = b * band_py;
                    if py_start >= total_py {
                        break;
                    }
                    let py_end = ((b + 1) * band_py).min(total_py);
                    let rows_py = py_end - py_start;
                    let (y_band, y_rest) = y_rem.split_at_mut(rows_py * 2 * w);
                    let (u_band, u_rest) = u_rem.split_at_mut(rows_py * half_w);
                    let (v_band, v_rest) = v_rem.split_at_mut(rows_py * half_w);
                    y_rem = y_rest;
                    u_rem = u_rest;
                    v_rem = v_rest;
                    s.spawn(move || {
                        fill_yuv_1to1_band(
                            frame_data, stride, is_bgra, w, py_start, py_end, 0, half_w, y_band,
                            u_band, v_band,
                        );
                    });
                }
            });
        } else {
            fill_yuv_1to1_band(
                &frame.data,
                stride,
                is_bgra,
                w,
                0,
                total_py,
                0,
                half_w,
                y_plane,
                u_plane,
                v_plane,
            );
        }
        return;
    }

    // 16.16 fixed-point scaling path
    let step_x = (src_w << 16) / w.max(1);
    let step_y = (src_h << 16) / h.max(1);
    let half_w = w / 2;
    let mut sy_fp = 0usize;

    for dy in 0..h {
        let sy = (sy_fp >> 16).min(src_h.saturating_sub(1));
        sy_fp += step_y;
        let row_off = sy * stride;
        let y_row = &mut y_plane[dy * w..(dy + 1) * w];
        let mut sx_fp = 0usize;

        if (dy & 1) == 0 {
            let py = dy / 2;
            let u_row = &mut u_plane[py * half_w..(py + 1) * half_w];
            let v_row = &mut v_plane[py * half_w..(py + 1) * half_w];
            for dx in 0..w {
                let sx = (sx_fp >> 16).min(src_w.saturating_sub(1));
                sx_fp += step_x;
                let p = row_off + sx * 4;
                if p + 3 >= frame.data.len() {
                    continue;
                }
                let (r, g, b) = if is_bgra {
                    (
                        frame.data[p + 2] as i32,
                        frame.data[p + 1] as i32,
                        frame.data[p] as i32,
                    )
                } else {
                    (
                        frame.data[p] as i32,
                        frame.data[p + 1] as i32,
                        frame.data[p + 2] as i32,
                    )
                };
                y_row[dx] = rgb_to_y(r, g, b);
                if (dx & 1) == 0 {
                    let (u, v) = rgb_to_uv(r, g, b);
                    u_row[dx / 2] = u;
                    v_row[dx / 2] = v;
                }
            }
        } else {
            for y_out in y_row.iter_mut() {
                let sx = (sx_fp >> 16).min(src_w.saturating_sub(1));
                sx_fp += step_x;
                let p = row_off + sx * 4;
                if p + 3 >= frame.data.len() {
                    continue;
                }
                let (r, g, b) = if is_bgra {
                    (
                        frame.data[p + 2] as i32,
                        frame.data[p + 1] as i32,
                        frame.data[p] as i32,
                    )
                } else {
                    (
                        frame.data[p] as i32,
                        frame.data[p + 1] as i32,
                        frame.data[p + 2] as i32,
                    )
                };
                *y_out = rgb_to_y(r, g, b);
            }
        }
    }
}

static FFMPEG_AUD_BSF_OK: OnceLock<bool> = OnceLock::new();

fn ffmpeg_supports_h264_metadata_aud() -> bool {
    *FFMPEG_AUD_BSF_OK.get_or_init(|| {
        let mut cmd = Command::new("ffmpeg");
        configure_bg_command(&mut cmd);
        cmd.args(["-hide_banner", "-bsfs"])
            .output()
            .map(|o| {
                o.status.success() && String::from_utf8_lossy(&o.stdout).contains("h264_metadata")
            })
            .unwrap_or(false)
    })
}

/// Probes `ffmpeg` availability and hardware video encoders supported on this host.
pub fn probe_ffmpeg_and_hw_encoders() -> (bool, Vec<String>) {
    let mut cmd = Command::new("ffmpeg");
    configure_bg_command(&mut cmd);
    let Some(out) = cmd
        .args(["-hide_banner", "-encoders"])
        .output()
        .ok()
        .filter(|o| o.status.success())
    else {
        return (false, Vec::new());
    };

    let text = String::from_utf8_lossy(&out.stdout);
    let hw = [
        "h264_nvenc",
        "h264_amf",
        "h264_qsv",
        "h264_mf",
        "h264_vaapi",
        "h264_videotoolbox",
        "hevc_vaapi",
        "hevc_nvenc",
        "hevc_videotoolbox",
    ]
    .into_iter()
    .filter(|name| text.contains(name))
    .map(str::to_string)
    .collect();
    (true, hw)
}

static WORKING_HW_ENCODER: OnceLock<Option<HwEncoder>> = OnceLock::new();

/// Name of the hardware H.264 encoder that works on this computer. The first call tries them out.
pub fn probe_working_hw_encoder() -> Option<String> {
    working_hw_encoder().map(|e| e.name.clone())
}

fn working_hw_encoder() -> Option<&'static HwEncoder> {
    WORKING_HW_ENCODER
        .get_or_init(|| {
            let (_, listed) = probe_ffmpeg_and_hw_encoders();
            let candidates = hw_encoder_candidates(&listed, &render_nodes());
            candidates.into_iter().find_map(|encoder| {
                let label = format!("{} {}", encoder.name, encoder.options.join(" "));
                match check_hw_encoder(encoder) {
                    Ok(encoder) => {
                        tracing::info!(encoder = %label, lag = encoder.lag, "Hardware H.264 encoder active");
                        Some(encoder)
                    }
                    Err(e) => {
                        tracing::debug!(encoder = %label, "Hardware H.264 encoder does not work: {e}");
                        None
                    }
                }
            })
        })
        .as_ref()
}

/// The GPUs of a Linux computer that can encode without a display.
fn render_nodes() -> Vec<String> {
    let mut nodes: Vec<String> = std::fs::read_dir("/dev/dri")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.path().to_str().map(str::to_string))
        .filter(|path| path.starts_with("/dev/dri/renderD"))
        .collect();
    nodes.sort();
    nodes
}

/// The hardware encoders among those `listed` by ffmpeg, in the order in which to try them.
fn hw_encoder_candidates(listed: &[String], render_nodes: &[String]) -> Vec<HwEncoder> {
    let mut candidates = Vec::new();
    for name in [
        "h264_nvenc",
        "h264_amf",
        "h264_qsv",
        "h264_mf",
        "h264_vaapi",
        "h264_videotoolbox",
    ] {
        if !listed.iter().any(|e| e == name) {
            continue;
        }
        match name {
            // Recent Intel chips have only the low power encoder, old ones only the other one.
            "h264_qsv" => candidates.extend([
                HwEncoder::new(name, &["-async_depth", "1"]),
                HwEncoder::new(name, &["-async_depth", "1", "-low_power", "1"]),
            ]),
            // FFmpeg before 5.1 does not know the option. It always finishes one frame at a time.
            "h264_vaapi" => candidates.extend(render_nodes.iter().flat_map(|node| {
                [&["-async_depth", "1"][..], &[]].map(|options| HwEncoder {
                    device: node.clone(),
                    ..HwEncoder::new(name, options)
                })
            })),
            _ => candidates.push(HwEncoder::new(name, &[])),
        }
    }
    candidates
}

/// Encodes a test picture and decodes it again. Returns the encoder with its measured lag.
fn check_hw_encoder(encoder: HwEncoder) -> Result<HwEncoder, String> {
    // AMD AMF (h264_amf) and NVENC reject less than 128x128.
    let test_frame = RawFrame {
        width: 256,
        height: 256,
        stride: 256 * 4,
        format: PixelFormat::Bgra,
        data: vec![0x80u8; 256 * 256 * 4],
        timestamp_ms: 1,
    };
    let mut enc = FfmpegHwEncoder::new(encoder, 1500, 30, 256);
    enc.probing = true;
    let pkt = enc.encode_h264(&test_frame).map_err(|e| e.to_string())?;
    let mut decoder = openh264::decoder::Decoder::new().map_err(|e| e.to_string())?;
    match decoder.decode(&pkt.data) {
        Ok(Some(yuv)) if yuv.dimensions() == (256, 256) => {}
        Ok(_) => return Err("its output does not show the test picture".into()),
        Err(e) => return Err(format!("its output cannot be decoded: {e}")),
    }

    let process = enc.process.as_mut().ok_or("has ended")?;
    if process.log.runs_in_software.load(Ordering::Relaxed) {
        return Err("runs in software".into());
    }
    // Whatever does not come out by itself is held back until the next frame.
    while process.pipe.finished(PROBE_PATIENCE).is_some() {}
    enc.encoder.lag = process.pipe.in_flight;
    Ok(enc.encoder.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headless::HeadlessCapturer;
    use crate::ScreenCapturer;

    #[test]
    fn openh264_encodes_and_decodes_with_sps_pps_idr_and_reuses_buffer() {
        let mut cap = HeadlessCapturer::default();
        let frame1 = cap.capture_frame(None).expect("headless capture 1");
        let frame2 = cap.capture_frame(None).expect("headless capture 2");

        let mut enc = OpenH264Encoder::new(6000, 60, 1920).expect("create encoder");
        let pkt1 = enc.encode_packet(&frame1).expect("encode frame 1");
        assert_eq!((pkt1.width, pkt1.height), (1280, 720));
        assert!(pkt1.is_keyframe);
        assert!(!pkt1.hw_encoded);

        let nalus = extract_annex_b_nalus(&pkt1.data);
        let nal_types: Vec<u8> = nalus
            .iter()
            .filter_map(|n| {
                let sc = if n.starts_with(&[0, 0, 0, 1]) { 4 } else { 3 };
                n.get(sc).map(|b| b & 0x1F)
            })
            .collect();
        assert!(nal_types.contains(&7), "expected SPS (7) in {nal_types:?}");
        assert!(nal_types.contains(&8), "expected PPS (8) in {nal_types:?}");
        assert!(nal_types.contains(&5), "expected IDR (5) in {nal_types:?}");

        let pkt2 = enc.encode_packet(&frame2).expect("encode frame 2");
        assert!(!pkt2.data.is_empty());

        let mut dec = openh264::decoder::Decoder::new().expect("create decoder");
        let yuv1 = dec
            .decode(&pkt1.data)
            .expect("decode pkt1")
            .expect("frame 1 decoded");
        assert_eq!(yuv1.dimensions(), (1280, 720));
        let yuv2 = dec
            .decode(&pkt2.data)
            .expect("decode pkt2")
            .expect("frame 2 decoded");
        assert_eq!(yuv2.dimensions(), (1280, 720));
    }

    #[test]
    fn openh264_shows_a_faint_highlight() {
        let (width, height) = (640u32, 480u32);
        let mut frame = RawFrame {
            width,
            height,
            stride: width * 4,
            format: PixelFormat::Bgra,
            data: vec![255u8; (width * height * 4) as usize],
            timestamp_ms: 0,
        };
        let mut enc = OpenH264Encoder::new(6000, 60, 1920).expect("create encoder");
        let mut dec = openh264::decoder::Decoder::new().expect("create decoder");
        for _ in 0..3 {
            let packet = enc.encode_packet(&frame).expect("encode the page");
            dec.decode(&packet.data).expect("decode the page");
        }

        for y in 100..140 {
            for x in 100..400 {
                let p = ((y * width + x) * 4) as usize;
                frame.data[p..p + 3].fill(252);
            }
        }
        let mut shown = 0.0;
        for _ in 0..3 {
            let packet = enc.encode_packet(&frame).expect("encode the highlight");
            let yuv = dec.decode(&packet.data).expect("decode").expect("picture");
            let (stride, luma) = (yuv.strides().0, yuv.y());
            let row = |y: usize| &luma[y * stride + 100..y * stride + 400];
            let sum: u32 = (100..140).flat_map(row).map(|&v| u32::from(v)).sum();
            shown = f64::from(sum) / (40.0 * 300.0);
        }
        // White is 235, and 252 of 255 is between 232 and 233.
        assert!((231.5..233.5).contains(&shown), "luma {shown}");
    }

    #[test]
    fn jpeg_encoder_produces_valid_jpeg_with_scaling_and_1_to_1() {
        let mut cap = HeadlessCapturer::default();
        let frame = cap.capture_frame(None).expect("headless capture");
        let mut enc = JpegEncoder::new(78, 640);
        let (bytes, w, h) = enc.encode(&frame).expect("encode scaled jpeg");
        assert_eq!((w, h), (640, 360));
        assert!(bytes.starts_with(&[0xFF, 0xD8]));
        assert!(bytes.ends_with(&[0xFF, 0xD9]));

        enc.set_quality(88, 1920);
        let (bytes2, w2, h2) = enc.encode(&frame).expect("encode 1:1 jpeg");
        assert_eq!((w2, h2), (1280, 720));
        assert!(bytes2.starts_with(&[0xFF, 0xD8]));
        assert!(bytes2.ends_with(&[0xFF, 0xD9]));
    }

    #[test]
    fn tile_delta_encoder_idle_skip_partial_update_and_full_reset() {
        let mut enc = TileDeltaEncoder::new(88, 1920);
        let mut frame = RawFrame {
            width: 256,
            height: 256,
            stride: 256 * 4,
            format: PixelFormat::Bgra,
            data: vec![40u8; 256 * 256 * 4],
            timestamp_ms: 100,
        };

        // 1. Initial frame -> full_frame_reset
        let f1 = enc.encode(&frame).unwrap().expect("initial frame");
        assert!(f1.full_frame_reset);
        assert_eq!(f1.seq, 1);
        assert_eq!(f1.packet[0], TILE_DELTA_MAGIC);
        assert_eq!(
            f1.packet[1] & TILE_FLAG_FULL_FRAME_RESET,
            TILE_FLAG_FULL_FRAME_RESET
        );
        assert_eq!(u32::from_be_bytes(f1.packet[2..6].try_into().unwrap()), 1);
        assert_eq!(
            u16::from_be_bytes(f1.packet[10..12].try_into().unwrap()),
            256
        );
        assert_eq!(
            u16::from_be_bytes(f1.packet[12..14].try_into().unwrap()),
            256
        );

        // 2. Identical frame -> None (idle skip)
        frame.timestamp_ms = 116;
        assert!(enc.encode(&frame).unwrap().is_none());

        // 3. Single 64x64 tile edit -> incremental delta referencing base_seq == 1
        for y in 0..32usize {
            for x in 0..32usize {
                let off = (y * 256 + x) * 4;
                frame.data[off] = 200;
                frame.data[off + 1] = 100;
                frame.data[off + 2] = 50;
                frame.data[off + 3] = 255;
            }
        }
        frame.timestamp_ms = 132;
        let f2 = enc.encode(&frame).unwrap().expect("partial tile update");
        assert!(!f2.full_frame_reset);
        assert_eq!(f2.base_seq, 1);
        assert_eq!(f2.seq, 2);
        assert_eq!(f2.tile_count, 1);
        assert_eq!(f2.packet[1], 0);
        assert_eq!(u32::from_be_bytes(f2.packet[2..6].try_into().unwrap()), 2);
        assert_eq!(u32::from_be_bytes(f2.packet[6..10].try_into().unwrap()), 1);

        // 4. >65% change -> triggers full_frame_reset
        for px in frame.data.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[10, 220, 90, 255]);
        }
        frame.timestamp_ms = 148;
        let f3 = enc.encode(&frame).unwrap().expect("full reset on >65%");
        assert!(f3.full_frame_reset);

        // 5. Noisy/photographic 1920x1080 full-frame reset caps oversized PNG via JPEG fallback
        let mut big_enc = TileDeltaEncoder::new(86, 1920);
        let mut noisy = vec![0u8; 1920 * 1080 * 4];
        let mut rng: u32 = 0x1234_5678;
        for px in noisy.as_chunks_mut::<4>().0 {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            px[0] = (rng >> 24) as u8;
            px[1] = (rng >> 16) as u8;
            px[2] = (rng >> 8) as u8;
            px[3] = 255;
        }
        let noisy_frame = RawFrame {
            width: 1920,
            height: 1080,
            stride: 1920 * 4,
            format: PixelFormat::Bgra,
            data: noisy,
            timestamp_ms: 200,
        };
        let big_pkt = big_enc
            .encode(&noisy_frame)
            .unwrap()
            .expect("noisy 1080p full reset");
        assert!(big_pkt.full_frame_reset);
        // Tile record codec byte is at offset 24 (header) + 8 (x,y,w,h) = 32
        assert_eq!(big_pkt.packet[32], TILE_CODEC_JPEG);
    }

    #[test]
    fn ensure_sps_pps_before_idr_prepends_cached_headers() {
        let sps = [0u8, 0, 0, 1, 0x67, 0x42, 0xE0, 0x1F];
        let pps = [0u8, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80];
        let idr = [0u8, 0, 0, 1, 0x65, 0x88, 0x84, 0x21];
        let p_frame = [0u8, 0, 0, 1, 0x41, 0x9A, 0x24];

        let mut cached_sps = None;
        let mut cached_pps = None;

        let mut first_au = Vec::new();
        first_au.extend_from_slice(&sps);
        first_au.extend_from_slice(&pps);
        first_au.extend_from_slice(&idr);

        let (out1, is_idr1) =
            ensure_sps_pps_before_idr(&first_au, &mut cached_sps, &mut cached_pps);
        assert!(is_idr1);
        assert_eq!(out1, first_au);

        // P-frame should NOT have SPS/PPS prepended
        let (out2, is_idr2) = ensure_sps_pps_before_idr(&p_frame, &mut cached_sps, &mut cached_pps);
        assert!(!is_idr2);
        assert_eq!(out2, p_frame);

        // Bare IDR missing SPS/PPS -> prepended automatically
        let (out3, is_idr3) = ensure_sps_pps_before_idr(&idr, &mut cached_sps, &mut cached_pps);
        assert!(is_idr3);
        assert_eq!(out3, first_au);
    }

    #[test]
    fn quality_preset_specs_match_production_targets() {
        let auto = quality_preset_spec(QualityPreset::Auto);
        assert_eq!(
            (
                auto.fps,
                auto.max_edge,
                auto.bitrate_kbps,
                auto.jpeg_quality
            ),
            (60, 1920, 6000, 78)
        );
        let crisp = quality_preset_spec(QualityPreset::Crisp);
        assert_eq!(
            (
                crisp.fps,
                crisp.max_edge,
                crisp.bitrate_kbps,
                crisp.jpeg_quality
            ),
            (60, 3840, 14000, 88)
        );
        let bal = quality_preset_spec(QualityPreset::Balanced);
        assert_eq!(
            (bal.fps, bal.max_edge, bal.bitrate_kbps, bal.jpeg_quality),
            (30, 1600, 3500, 74)
        );
        let low = quality_preset_spec(QualityPreset::Low);
        assert_eq!(
            (low.fps, low.max_edge, low.bitrate_kbps, low.jpeg_quality),
            (20, 1024, 1000, 58)
        );
    }

    #[test]
    fn ensure_sps_pps_before_idr_preserves_leading_aud() {
        let aud = [0u8, 0, 0, 1, 0x09, 0x10];
        let sps = [0u8, 0, 0, 1, 0x67, 0x42, 0xE0, 0x1F];
        let pps = [0u8, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80];
        let idr = [0u8, 0, 0, 1, 0x65, 0x88, 0x84, 0x21];

        let mut cached_sps = Some(sps.to_vec());
        let mut cached_pps = Some(pps.to_vec());

        let mut aud_idr = Vec::new();
        aud_idr.extend_from_slice(&aud);
        aud_idr.extend_from_slice(&idr);

        let (out, is_idr) = ensure_sps_pps_before_idr(&aud_idr, &mut cached_sps, &mut cached_pps);
        assert!(is_idr);

        let mut expected = Vec::new();
        expected.extend_from_slice(&aud);
        expected.extend_from_slice(&sps);
        expected.extend_from_slice(&pps);
        expected.extend_from_slice(&idr);
        assert_eq!(out, expected);
    }

    #[test]
    fn convert_frame_to_rgba_forces_alpha_255_on_rgba_input() {
        // 1:1 path with RGBX (alpha byte = 0x00)
        let frame_1to1 = RawFrame {
            width: 4,
            height: 2,
            stride: 16,
            format: PixelFormat::Rgba,
            data: [10, 20, 30, 0].repeat(8),
            timestamp_ms: 1,
        };
        let mut out = Vec::new();
        convert_frame_to_rgba(&frame_1to1, 4, 2, &mut out);
        assert_eq!(out.len(), 32);
        for px in out.as_chunks::<4>().0 {
            assert_eq!(px, &[10, 20, 30, 255]);
        }

        // Scaled path with RGBX (alpha byte = 0x00)
        convert_frame_to_rgba(&frame_1to1, 2, 2, &mut out);
        assert_eq!(out.len(), 16);
        for px in out.as_chunks::<4>().0 {
            assert_eq!(px, &[10, 20, 30, 255]);
        }
    }

    #[test]
    fn annex_b_stream_reassembles_4kb_chunks_and_split_start_codes() {
        let aud1 = [0u8, 0, 0, 1, 0x09, 0x10];
        let sps = [0u8, 0, 0, 1, 0x67, 0x42, 0xE0, 0x1F];
        let pps = [0u8, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80];
        let mut idr = vec![0u8, 0, 0, 1, 0x65, 0x88];
        // 25 KB IDR body with embedded 0x00 pairs that are not start codes
        for i in 0..25_000usize {
            idr.push(if i % 17 == 0 {
                0x00
            } else {
                ((i % 250) + 2) as u8
            });
        }

        let mut frame1 = Vec::new();
        frame1.extend_from_slice(&aud1);
        frame1.extend_from_slice(&sps);
        frame1.extend_from_slice(&pps);
        frame1.extend_from_slice(&idr);

        let aud2 = [0u8, 0, 0, 1, 0x09, 0x30];
        let p_slice = [0u8, 0, 0, 1, 0x41, 0x9A, 0x11, 0x22, 0x33];
        let mut frame2 = Vec::new();
        frame2.extend_from_slice(&aud2);
        frame2.extend_from_slice(&p_slice);

        // Split frame1 right before aud2's split start code [0, 0 | 0, 1, 0x09, 0x30]
        let mut combined = Vec::new();
        combined.extend_from_slice(&frame1);
        combined.extend_from_slice(&frame2);

        let (chunk_tx, chunk_rx) = mpsc::channel();
        let (au_tx, au_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            parse_annex_b_stream_from_chunks(chunk_rx, au_tx);
        });

        let split_at = frame1.len() + 2; // cuts inside aud2 start code: [0, 0] | [0, 1, ...]
        for piece in combined[..split_at].chunks(4096) {
            chunk_tx.send(piece.to_vec()).unwrap();
        }
        for piece in combined[split_at..].chunks(4096) {
            chunk_tx.send(piece.to_vec()).unwrap();
        }
        drop(chunk_tx);
        handle.join().unwrap();

        let aus: Vec<(Vec<u8>, bool)> = au_rx.iter().collect();
        assert_eq!(aus.len(), 2, "expected 2 complete Access Units");
        assert!(aus[0].1, "frame 1 should be marked IDR");
        assert_eq!(aus[0].0, frame1);
        assert!(!aus[1].1, "frame 2 should be marked non-IDR");
        assert_eq!(aus[1].0, frame2);
    }

    #[test]
    fn a_pause_in_the_middle_of_an_access_unit_does_not_split_it() {
        // The way ffmpeg writes a large picture: whole blocks, then the rest.
        let mut picture = vec![0u8, 0, 0, 1, 0x65, 0x88];
        picture.resize(32768 + 777, 0x55);
        let next = [0u8, 0, 0, 1, 0x41, 0x9A, 0x11];

        let (chunk_tx, chunk_rx) = mpsc::channel();
        let (au_tx, au_rx) = mpsc::channel();
        let parser = std::thread::spawn(move || parse_annex_b_stream_from_chunks(chunk_rx, au_tx));
        chunk_tx.send(picture[..32768].to_vec()).unwrap();
        std::thread::sleep(Duration::from_millis(25));
        chunk_tx.send(picture[32768..].to_vec()).unwrap();
        // The end of a picture is recognized without waiting for the next one.
        let (first, _) = au_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(first == picture, "{} of {}", first.len(), picture.len());
        chunk_tx.send(next.to_vec()).unwrap();
        assert_eq!(
            au_rx.recv_timeout(Duration::from_secs(5)).unwrap().0,
            next.to_vec()
        );
        drop(chunk_tx);
        parser.join().unwrap();
    }

    fn hw_args(encoder: &HwEncoder, include_aud_bsf: bool) -> Vec<String> {
        build_ffmpeg_hw_args(
            encoder,
            "error",
            1920,
            1080,
            1920,
            1080,
            6000,
            60,
            include_aud_bsf,
        )
    }

    fn has(args: &[String], option: &str, value: &str) -> bool {
        args.windows(2).any(|w| w == [option, value])
    }

    #[test]
    fn ffmpeg_hw_args_include_low_probe_and_amf_constrained_baseline() {
        let amf = hw_args(&HwEncoder::new("h264_amf", &[]), true);
        let probe_pos = amf
            .iter()
            .position(|a| a == "-probesize")
            .expect("probesize");
        let raw_pos = amf.iter().position(|a| a == "rawvideo").expect("rawvideo");
        assert!(probe_pos < raw_pos, "probesize must precede rawvideo");
        assert_eq!(amf[probe_pos + 1], "32");
        assert!(has(&amf, "-analyzeduration", "0"));
        assert!(has(&amf, "-profile:v", "constrained_baseline"));
        assert!(!has(&amf, "-profile:v", "baseline"));

        let mf = hw_args(&HwEncoder::new("h264_mf", &[]), false);
        assert!(!mf.iter().any(|a| a == "-profile:v"));
        assert!(has(&mf, "-scenario", "live_streaming"));
        assert!(has(&mf, "-hw_encoding", "1"));
        assert!(!mf.iter().any(|a| a == "-bsf:v"));
    }

    #[test]
    fn ffmpeg_hw_args_ask_for_the_picture_without_delay() {
        let nvenc = hw_args(&HwEncoder::new("h264_nvenc", &[]), true);
        assert!(has(&nvenc, "-delay", "0"));

        let nodes = [
            "/dev/dri/renderD128".to_string(),
            "/dev/dri/renderD129".into(),
        ];
        let listed = [
            "h264_vaapi".to_string(),
            "h264_qsv".into(),
            "hevc_vaapi".into(),
        ];
        let found = hw_encoder_candidates(&listed, &nodes);
        let names: Vec<_> = found.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names[..2], ["h264_qsv"; 2]);
        assert_eq!(names[2..], ["h264_vaapi"; 4]);
        let args: Vec<_> = found.iter().map(|e| hw_args(e, true)).collect();
        let one_frame: Vec<_> = args.iter().map(|a| has(a, "-async_depth", "1")).collect();
        assert_eq!(one_frame, [true, true, true, false, true, false]);
        let low_power: Vec<_> = args.iter().map(|a| has(a, "-low_power", "1")).collect();
        assert_eq!(low_power, [false, true, false, false, false, false]);
        for (args, node) in args[2..].chunks(2).zip(&nodes) {
            assert!(args.iter().all(|a| has(a, "-vaapi_device", node)));
            assert!(args
                .iter()
                .all(|a| has(a, "-profile:v", "constrained_baseline")));
        }
        // Options of the encoder have to come before the output file.
        assert!(args.iter().all(|a| a.last().unwrap() == "pipe:1"));
        assert!(hw_encoder_candidates(&listed[..1], &[]).is_empty());
    }

    #[test]
    fn a_software_encoder_is_recognized_by_its_log() {
        let log = EncoderLog::default();
        log.add(
            "[h264_qsv @ 0x1] Initialized an internal MFX session using hardware accelerated implementation",
        );
        assert!(!log.runs_in_software.load(Ordering::Relaxed));
        log.add(
            "[h264_qsv @ 0x1] Initialized an internal MFX session using software implementation",
        );
        assert!(log.runs_in_software.load(Ordering::Relaxed));
        for i in 0..40 {
            log.add(&format!("line {i}"));
        }
        assert!(log.summary().starts_with("line 8 | line 9 |"));
    }

    /// Stands in for ffmpeg. Returns the number of the frame, `lag` frames late.
    struct FakeEncoder {
        frames: u8,
        lag: u8,
        /// Returns nothing before this many frames, like an encoder that is still starting.
        ready_after: u8,
        returned: u8,
        out: Option<mpsc::Sender<(Vec<u8>, bool)>>,
    }

    impl Write for FakeEncoder {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.frames += 1;
            while self.frames >= self.ready_after && self.returned + self.lag < self.frames {
                self.returned += 1;
                if let Some(out) = &self.out {
                    let _ = out.send((vec![self.returned], false));
                }
            }
            Ok(())
        }
    }

    fn fake_pipe(lag: u8, ready_after: u8) -> FramePipe<FakeEncoder> {
        let (tx, rx) = mpsc::channel();
        let encoder = FakeEncoder {
            frames: 0,
            lag,
            ready_after,
            returned: 0,
            out: Some(tx),
        };
        FramePipe::new(encoder, rx, Duration::from_millis(50))
    }

    fn any_frame() -> RawFrame {
        RawFrame {
            width: 2,
            height: 2,
            stride: 8,
            format: PixelFormat::Bgra,
            data: vec![0; 16],
            timestamp_ms: 0,
        }
    }

    #[test]
    fn frame_pipe_reports_how_far_the_encoder_is_behind() {
        let (frame, limit) = (any_frame(), Duration::from_secs(5));
        let mut prompt = fake_pipe(0, 0);
        for i in 1..5u8 {
            assert_eq!(prompt.encode(&frame, 1, limit), Ok(vec![i]));
            assert_eq!(prompt.frames_behind(), 0);
        }

        // With a known lag, the first picture comes at once.
        let mut late = fake_pipe(2, 0);
        let start = Instant::now();
        for i in 1..5u8 {
            let copies = if i == 1 { 3 } else { 1 };
            assert_eq!(late.encode(&frame, copies, limit), Ok(vec![i]));
            assert_eq!(late.frames_behind(), 2);
        }
        assert!(start.elapsed() < late.patience);

        // With an unknown one, the frame is repeated until something comes out.
        let mut unknown = fake_pipe(1, 0);
        assert_eq!(unknown.encode(&frame, 1, limit), Ok(vec![1]));
        assert_eq!((unknown.input.frames, unknown.frames_behind()), (2, 1));

        unknown.input.out = None;
        let ended = unknown.encode(&frame, 1, limit).unwrap_err();
        assert_eq!(ended, "has ended");
        let mut stuck = fake_pipe(100, 0);
        let e = stuck
            .encode(&frame, 1, Duration::from_millis(5))
            .unwrap_err();
        assert_eq!(e, "returned nothing in time");
    }

    #[test]
    fn frame_pipe_catches_up_after_a_slow_start() {
        let (frame, limit) = (any_frame(), Duration::from_secs(5));
        // Three frames went in before the encoder was ready, then it returned all of them.
        let mut pipe = fake_pipe(0, 3);
        assert_eq!(pipe.encode(&frame, 3, limit), Ok(vec![1]));
        assert_eq!(pipe.frames_behind(), 2);
        // The next two frames are not written, but count as not visible yet.
        assert_eq!(pipe.encode(&frame, 1, limit), Ok(vec![2]));
        assert_eq!((pipe.input.frames, pipe.frames_behind()), (3, 2));
        assert_eq!(pipe.encode(&frame, 1, limit), Ok(vec![3]));
        assert_eq!((pipe.input.frames, pipe.frames_behind()), (3, 1));
        assert_eq!(pipe.encode(&frame, 1, limit), Ok(vec![4]));
        assert_eq!((pipe.input.frames, pipe.frames_behind()), (4, 0));
    }

    #[cfg(unix)]
    #[test]
    fn dropping_the_encoder_also_ends_an_ffmpeg_behind_a_wrapper() {
        // The shell stands for the wrapper, `cat` for the real ffmpeg.
        let start = |script: &str| {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", script]);
            FfmpegPipeProcess::start(cmd, (2, 2), (2, 2), Duration::from_secs(5)).unwrap()
        };
        let mut wrapped = start("echo ready >&2; cat; :");
        // `cat` returns the frame. It is no H.264, so nothing comes out of the parser.
        write_raw_frame_to_writer(&mut wrapped.pipe.input, &any_frame()).unwrap();
        while wrapped.log.summary() != "ready" {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(20));
        let begin = Instant::now();
        drop(wrapped);
        assert!(begin.elapsed() < Duration::from_millis(400));

        // One that goes on regardless must not block the caller.
        let deaf = start("sleep 3; :");
        std::thread::sleep(Duration::from_millis(20));
        let begin = Instant::now();
        drop(deaf);
        assert!(begin.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_forced_keyframe_restarts_only_an_encoder_that_ignores_the_gop_length() {
        let mut enc = FfmpegHwEncoder::new(HwEncoder::new("h264_mf", &[]), 6000, 60, 1920);
        assert_eq!(gop_length(60), 30);
        enc.frames_since_idr = 59;
        enc.force_keyframe();
        assert!(!enc.keyframe_overdue());
        enc.frames_since_idr = 60;
        assert!(enc.keyframe_overdue());
        enc.force_next_idr = false;
        assert!(!enc.keyframe_overdue());
        assert_eq!(enc.frames_behind(), 0);
    }

    #[test]
    fn write_raw_frame_to_writer_handles_bgra_stride_and_rgba_swizzle() {
        let bgra_contiguous = RawFrame {
            width: 2,
            height: 2,
            stride: 8,
            format: PixelFormat::Bgra,
            data: vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255],
            timestamp_ms: 1,
        };
        let mut out = Vec::new();
        write_raw_frame_to_writer(&mut out, &bgra_contiguous).unwrap();
        assert_eq!(out, bgra_contiguous.data);

        let bgra_strided = RawFrame {
            width: 1,
            height: 2,
            stride: 8,
            format: PixelFormat::Bgra,
            data: vec![1, 2, 3, 255, 99, 99, 99, 99, 4, 5, 6, 255, 88, 88, 88, 88],
            timestamp_ms: 2,
        };
        out.clear();
        write_raw_frame_to_writer(&mut out, &bgra_strided).unwrap();
        assert_eq!(out, vec![1, 2, 3, 255, 4, 5, 6, 255]);

        let rgba = RawFrame {
            width: 1,
            height: 1,
            stride: 4,
            format: PixelFormat::Rgba,
            data: vec![10, 20, 30, 255],
            timestamp_ms: 3,
        };
        out.clear();
        write_raw_frame_to_writer(&mut out, &rgba).unwrap();
        assert_eq!(out, vec![30, 20, 10, 255]);
    }

    #[test]
    fn hw_recovery_backoff_schedule_caps_and_resets() {
        let mut st = HwRecoveryState::new();
        let t0 = Instant::now();
        assert!(!st.should_retry(t0));

        assert_eq!(st.on_failure(t0), Duration::from_secs(2));
        assert!(!st.should_retry(t0 + Duration::from_secs(1)));
        assert!(st.should_retry(t0 + Duration::from_secs(2)));

        assert_eq!(st.on_failure(t0), Duration::from_secs(4));
        assert_eq!(st.on_failure(t0), Duration::from_secs(8));
        assert_eq!(st.on_failure(t0), Duration::from_secs(16));
        assert_eq!(st.on_failure(t0), Duration::from_secs(30));
        assert_eq!(st.on_failure(t0), Duration::from_secs(30));

        st.on_success();
        assert_eq!(st.consecutive_failures, 0);
        assert_eq!(st.on_failure(t0), Duration::from_secs(2));
    }

    #[test]
    fn dirty_rect_i420_incremental_matches_full_conversion() {
        let w = 640u32;
        let h = 540u32;
        let stride = (w * 4) as usize;
        let mut base = RawFrame {
            width: w,
            height: h,
            stride: stride as u32,
            format: PixelFormat::Bgra,
            data: vec![32u8; stride * h as usize],
            timestamp_ms: 1,
        };
        let mut inc = ReusableI420Buffer::new();
        inc.ensure_dims(w as usize, h as usize);
        fill_yuv_from_frame(&base, w, h, &mut inc);

        // Mutate an odd-aligned rectangle [17..99, 23..111]
        for y in 23..111usize {
            for x in 17..99usize {
                let off = y * stride + x * 4;
                base.data[off] = ((x * 7 + y) & 0xff) as u8;
                base.data[off + 1] = ((x + y * 5) & 0xff) as u8;
                base.data[off + 2] = (((x * 3) ^ y) & 0xff) as u8;
                base.data[off + 3] = 255;
            }
        }

        let dirty = DirtyRect {
            x: 17,
            y: 23,
            width: 82,
            height: 88,
        };
        let x0 = dirty.x & !1;
        let y0 = dirty.y & !1;
        let x1 = (dirty.x + dirty.width + 1) & !1;
        let y1 = (dirty.y + dirty.height + 1) & !1;
        fill_yuv_rect_1to1(&base, w, h, x0, y0, x1, y1, &mut inc);

        let mut full = ReusableI420Buffer::new();
        full.ensure_dims(w as usize, h as usize);
        fill_yuv_from_frame(&base, w, h, &mut full);

        assert_eq!(inc.raw, full.raw);

        // Also verify OpenH264Encoder::encode_packet_with_damage succeeds on incremental path.
        let mut h264 = OpenH264Encoder::new(4000, 60, 1920).expect("openh264");
        let _ = h264.encode_packet_with_damage(&base, &[]).expect("first");
        let pkt = h264
            .encode_packet_with_damage(&base, &[dirty])
            .expect("incremental");
        assert!(!pkt.data.is_empty());
        assert_eq!(pkt.width, w);
        assert_eq!(pkt.height, h);
    }

    #[test]
    fn tile_delta_photographic_full_reset_skips_png_for_jpeg() {
        let w = 256u32;
        let h = 256u32;
        let mut photo_data = vec![0u8; (w * h * 4) as usize];
        let mut state: u32 = 0x1234_5678;
        for px in photo_data.as_chunks_mut::<4>().0 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            px[0] = (state >> 16) as u8;
            px[1] = (state >> 8) as u8;
            px[2] = state as u8;
            px[3] = 255;
        }
        let photo_frame = RawFrame {
            width: w,
            height: h,
            stride: w * 4,
            format: PixelFormat::Bgra,
            data: photo_data,
            timestamp_ms: 1,
        };
        let mut enc = TileDeltaEncoder::new(86, 1920);
        let pkt = enc
            .encode_with_damage(&photo_frame, &[])
            .expect("encode photo")
            .expect("full reset packet");
        assert!(pkt.full_frame_reset);
        // Header (24 bytes) + record header (x:2, y:2, w:2, h:2, codec:1) -> codec at index 32
        assert_eq!(pkt.packet[32], TILE_CODEC_JPEG);

        // Clean solid UI frame should still choose lossless PNG.
        let ui_frame = RawFrame {
            width: w,
            height: h,
            stride: w * 4,
            format: PixelFormat::Bgra,
            data: vec![200u8; (w * h * 4) as usize],
            timestamp_ms: 2,
        };
        enc.force_keyframe();
        let ui_pkt = enc
            .encode_with_damage(&ui_frame, &[])
            .expect("encode ui")
            .expect("ui reset packet");
        assert!(ui_pkt.full_frame_reset);
        assert_eq!(ui_pkt.packet[32], TILE_CODEC_PNG);
    }
}
