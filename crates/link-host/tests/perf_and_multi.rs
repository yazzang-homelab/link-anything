use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use image::ImageFormat;
use link_capture::displays::{
    map_normalized_to_desktop_px, map_normalized_to_u16_virtual, select_display, virtual_bounds,
};
use link_capture::encoder::{
    extract_annex_b_nalus, AdaptiveH264Encoder, JpegEncoder, OpenH264Encoder, TileDeltaEncoder,
    VideoEncoder, TILE_CODEC_JPEG, TILE_CODEC_PNG, TILE_CODEC_RAW_RGBA, TILE_DELTA_MAGIC,
    TILE_FLAG_FULL_FRAME_RESET,
};
use link_capture::headless::{HeadlessCapturer, MockInputInjector};
use link_capture::{CaptureError, CaptureStatus, DirtyRect, PixelFormat, RawFrame, ScreenCapturer};
use link_host::config::HostStore;
use link_host::rtc::RemoteHub;
use link_host::server::{build_router, AppState};
use link_protocol::{
    ArbitrationPolicy, ControlMessage, DisplayInfo, HostPermissions, HostSessionSummary,
    InputEvent, InputRole, KeyModifiers, MouseBtn, OsKind, QualityPreset, TransportMode,
};
use serde::Deserialize;
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::{connect_async, tungstenite::Message as TMsg};

fn make_test_store(config_dir: &std::path::Path, shared_root: &std::path::Path) -> Arc<HostStore> {
    let store =
        HostStore::load_or_init(Some(config_dir.to_path_buf())).expect("load_or_init store");
    {
        let mut cfg = store.config.write().expect("cfg write");
        cfg.host_name = "test-host".into();
        cfg.bind = "127.0.0.1:0".into();
        cfg.shared_roots = vec![shared_root.to_path_buf()];
        cfg.auto_approve = true;
        cfg.capture_backend = "headless".into();
        cfg.permissions = HostPermissions {
            allow_remote: true,
            allow_files: true,
            allow_file_write: true,
            allow_clipboard: true,
            allow_audio: false,
        };
    }
    let _ = store.save_config();
    store
}

static TEST_SERIALIZE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Deserialize)]
struct PairResponse {
    token: Option<String>,
}

/// Deterministic 1920x1080 desktop UI frame generator matching `BASELINE.md`'s `UI-1080p` profile:
/// light document card with crisp 1px glyph strokes, dark terminal card, 80px grid, and a moving
/// 24x24 cursor/highlight + 64x16 status indicator.
fn build_ui_1080p_background() -> Vec<u8> {
    let w = 1920usize;
    let h = 1080usize;
    let mut buf = vec![0u8; w * h * 4];

    for y in 0..h {
        let row = y * w * 4;
        let is_y_grid = y % 80 == 0;
        for x in 0..w {
            let off = row + x * 4;
            let is_x_grid = x % 80 == 0;

            let (b, g, r) = if (120..940).contains(&x) && (90..960).contains(&y) {
                // Light document card with crisp 1px glyph text lines
                let lx = x - 120;
                let ly = y - 90;
                let in_header = ly < 48;
                let glyph_band =
                    !in_header && (ly % 20 >= 6 && ly % 20 <= 14) && (28..=760).contains(&lx);
                let is_glyph_stroke = glyph_band
                    && ((lx % 7 == 0 && ly % 20 >= 7 && ly % 20 <= 13)
                        || (ly % 20 == 9 && lx % 7 <= 3)
                        || (ly % 20 == 13 && lx % 11 <= 4))
                    && (lx % 53 < 44);
                if in_header {
                    (238, 232, 224)
                } else if is_glyph_stroke {
                    (32, 28, 24)
                } else {
                    (250, 249, 247)
                }
            } else if (980..1820).contains(&x) && (90..960).contains(&y) {
                // Dark terminal card with crisp 1px colored code glyphs
                let tx = x - 980;
                let ty = y - 90;
                let in_header = ty < 40;
                let code_band =
                    !in_header && (ty % 18 >= 5 && ty % 18 <= 13) && (24..=790).contains(&tx);
                let is_glyph =
                    code_band && ((tx % 6 == 0) || (ty % 18 == 8 && tx % 6 <= 2)) && (tx % 47 < 36);
                if in_header {
                    (46, 38, 34)
                } else if is_glyph {
                    if (ty / 18) % 3 == 0 {
                        (130, 230, 180)
                    } else if (ty / 18) % 3 == 1 {
                        (240, 190, 110)
                    } else {
                        (230, 230, 235)
                    }
                } else {
                    (30, 24, 22)
                }
            } else if is_y_grid || is_x_grid {
                (64, 56, 48)
            } else {
                (
                    30u8.saturating_add(((x * 20) / w) as u8),
                    24u8.saturating_add(((y * 20) / h) as u8),
                    20u8,
                )
            };

            buf[off] = b;
            buf[off + 1] = g;
            buf[off + 2] = r;
            buf[off + 3] = 255;
        }
    }
    buf
}

fn cursor_rect_for_tick(tick: u64) -> (u32, u32, u32, u32) {
    let cx = 160 + ((tick * 16) % 1500) as u32;
    let cy = 180 + ((tick * 8) % 680) as u32;
    (cx, cy, 24, 24)
}

fn paint_ui_rect(buf: &mut [u8], width: u32, rect: (u32, u32, u32, u32), bgra: [u8; 4]) {
    let stride = (width * 4) as usize;
    let (rx, ry, rw, rh) = rect;
    for y in ry..(ry + rh) {
        let row_off = (y as usize) * stride;
        for x in rx..(rx + rw) {
            let off = row_off + (x as usize) * 4;
            buf[off..off + 4].copy_from_slice(&bgra);
        }
    }
}

fn restore_ui_rect(buf: &mut [u8], bg: &[u8], width: u32, rect: (u32, u32, u32, u32)) {
    let stride = (width * 4) as usize;
    let (rx, ry, rw, rh) = rect;
    let byte_w = (rw * 4) as usize;
    for y in ry..(ry + rh) {
        let off = (y as usize) * stride + (rx as usize) * 4;
        buf[off..off + byte_w].copy_from_slice(&bg[off..off + byte_w]);
    }
}

fn make_ui_1080p_frame(bg: &[u8], tick: u64, ts_us: u64) -> RawFrame {
    let mut data = bg.to_vec();
    let rect = cursor_rect_for_tick(tick);
    paint_ui_rect(&mut data, 1920, rect, [255, 160, 60, 255]);
    RawFrame {
        width: 1920,
        height: 1080,
        stride: 1920 * 4,
        format: PixelFormat::Bgra,
        data,
        timestamp_ms: ts_us,
    }
}

struct Ui1080pBenchCapturer {
    bg: Vec<u8>,
    origin: Instant,
    tick: u64,
    frame_seq: u64,
    prev_rect: Option<(u32, u32, u32, u32)>,
    static_mode: Arc<AtomicBool>,
    emitted_static: bool,
}

impl Ui1080pBenchCapturer {
    fn new(origin: Instant, static_mode: Arc<AtomicBool>) -> Self {
        Self {
            bg: build_ui_1080p_background(),
            origin,
            tick: 0,
            frame_seq: 0,
            prev_rect: None,
            static_mode,
            emitted_static: false,
        }
    }

    fn display_info() -> DisplayInfo {
        DisplayInfo {
            id: "bench-1080p".into(),
            name: "Bench UI 1080p".into(),
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
            scale: 1.0,
            primary: true,
        }
    }
}

impl ScreenCapturer for Ui1080pBenchCapturer {
    fn displays(&self) -> Vec<DisplayInfo> {
        vec![Self::display_info()]
    }

    fn capture_frame(&mut self, display_id: Option<&str>) -> Result<RawFrame, CaptureError> {
        let mut out = RawFrame::default();
        self.capture_into(display_id, &mut out)?;
        Ok(out)
    }

    fn capture_into(
        &mut self,
        display_id: Option<&str>,
        out: &mut RawFrame,
    ) -> Result<CaptureStatus, CaptureError> {
        if let Some(id) = display_id {
            if id != "bench-1080p" {
                return Err(CaptureError::InvalidDisplay(id.to_string()));
            }
        }

        let ts_us = self.origin.elapsed().as_micros() as u64;
        let expected_len = 1920 * 1080 * 4;

        if self.static_mode.load(Ordering::Relaxed)
            && self.emitted_static
            && out.data.len() == expected_len
        {
            return Ok(CaptureStatus::Unchanged);
        }

        self.tick = self.tick.wrapping_add(1);
        self.frame_seq = self.frame_seq.wrapping_add(1);
        let cur_rect = cursor_rect_for_tick(self.tick);

        let dirty_rects = if out.data.len() == expected_len
            && out.width == 1920
            && out.height == 1080
            && out.stride == 1920 * 4
            && out.format == PixelFormat::Bgra
        {
            let mut rects = Vec::with_capacity(2);
            if let Some(prev) = self.prev_rect {
                restore_ui_rect(&mut out.data, &self.bg, 1920, prev);
                rects.push(DirtyRect {
                    x: prev.0,
                    y: prev.1,
                    width: prev.2,
                    height: prev.3,
                });
            }
            paint_ui_rect(&mut out.data, 1920, cur_rect, [255, 160, 60, 255]);
            rects.push(DirtyRect {
                x: cur_rect.0,
                y: cur_rect.1,
                width: cur_rect.2,
                height: cur_rect.3,
            });
            rects
        } else {
            out.data.resize(expected_len, 0);
            out.data.copy_from_slice(&self.bg);
            paint_ui_rect(&mut out.data, 1920, cur_rect, [255, 160, 60, 255]);
            vec![DirtyRect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            }]
        };

        self.prev_rect = Some(cur_rect);
        self.emitted_static = self.static_mode.load(Ordering::Relaxed);
        out.width = 1920;
        out.height = 1080;
        out.stride = 1920 * 4;
        out.format = PixelFormat::Bgra;
        out.timestamp_ms = ts_us;

        Ok(CaptureStatus::Captured {
            dirty_rects,
            frame_seq: self.frame_seq,
        })
    }

    fn backend_name(&self) -> &'static str {
        "bench-ui"
    }
}

/// Client-side `0x04` dirty-tile compositor mirroring the native/web viewer invariant (`base_seq == last_seq`).
struct TileFramebuffer {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    last_seq: u32,
}

impl TileFramebuffer {
    fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            rgba: Vec::new(),
            last_seq: 0,
        }
    }

    /// Applies a `0x04` binary packet and returns `(seq, ts_field, full_frame_reset)`.
    fn apply_packet(&mut self, pkt: &[u8]) -> Result<(u32, u64, bool), String> {
        if pkt.len() < 24 || pkt[0] != TILE_DELTA_MAGIC {
            return Err("invalid 0x04 tile header".into());
        }
        let flags = pkt[1];
        let full_reset = (flags & TILE_FLAG_FULL_FRAME_RESET) != 0;
        let seq = u32::from_be_bytes(pkt[2..6].try_into().unwrap());
        let base_seq = u32::from_be_bytes(pkt[6..10].try_into().unwrap());
        let fb_w = u16::from_be_bytes(pkt[10..12].try_into().unwrap()) as u32;
        let fb_h = u16::from_be_bytes(pkt[12..14].try_into().unwrap()) as u32;
        let ts_field = u64::from_be_bytes(pkt[14..22].try_into().unwrap());
        let tile_count = u16::from_be_bytes(pkt[22..24].try_into().unwrap()) as usize;

        if !full_reset && base_seq != self.last_seq {
            return Err(format!(
                "base_seq mismatch: expected {}, got {base_seq}",
                self.last_seq
            ));
        }

        let needed = (fb_w * fb_h * 4) as usize;
        if self.width != fb_w || self.height != fb_h || self.rgba.len() != needed {
            self.width = fb_w;
            self.height = fb_h;
            self.rgba.resize(needed, 0);
        }

        let fb_stride = (fb_w * 4) as usize;
        let mut cursor = 24usize;
        for _ in 0..tile_count {
            if cursor + 13 > pkt.len() {
                return Err("truncated tile record header".into());
            }
            let x = u16::from_be_bytes(pkt[cursor..cursor + 2].try_into().unwrap()) as usize;
            let y = u16::from_be_bytes(pkt[cursor + 2..cursor + 4].try_into().unwrap()) as usize;
            let tw = u16::from_be_bytes(pkt[cursor + 4..cursor + 6].try_into().unwrap()) as usize;
            let th = u16::from_be_bytes(pkt[cursor + 6..cursor + 8].try_into().unwrap()) as usize;
            let codec = pkt[cursor + 8];
            let payload_len =
                u32::from_be_bytes(pkt[cursor + 9..cursor + 13].try_into().unwrap()) as usize;
            cursor += 13;
            if cursor + payload_len > pkt.len() {
                return Err("truncated tile payload".into());
            }
            let payload = &pkt[cursor..cursor + payload_len];
            cursor += payload_len;

            let tile_rgba: Vec<u8> = match codec {
                TILE_CODEC_RAW_RGBA => payload.to_vec(),
                TILE_CODEC_PNG => {
                    let img = image::load_from_memory_with_format(payload, ImageFormat::Png)
                        .map_err(|e| format!("png decode: {e}"))?;
                    img.to_rgba8().into_raw()
                }
                TILE_CODEC_JPEG => {
                    let img = image::load_from_memory_with_format(payload, ImageFormat::Jpeg)
                        .map_err(|e| format!("jpeg decode: {e}"))?;
                    img.to_rgba8().into_raw()
                }
                other => return Err(format!("unknown tile codec {other}")),
            };

            let row_bytes = tw * 4;
            for dy in 0..th {
                let src_off = dy * row_bytes;
                let dst_off = (y + dy) * fb_stride + x * 4;
                if src_off + row_bytes <= tile_rgba.len() && dst_off + row_bytes <= self.rgba.len()
                {
                    self.rgba[dst_off..dst_off + row_bytes]
                        .copy_from_slice(&tile_rgba[src_off..src_off + row_bytes]);
                }
            }
        }

        self.last_seq = seq;
        Ok((seq, ts_field, full_reset))
    }
}

/// Computes full-reference `(PSNR dB, mean 8x8 luma SSIM)` comparing `dec_rgba` (possibly
/// downscaled and nearest-neighbor stretched back to native resolution, matching `BASELINE.md`)
/// against `ref_bgra`.
fn compute_psnr_and_ssim(
    ref_bgra: &[u8],
    ref_w: u32,
    ref_h: u32,
    dec_rgba: &[u8],
    dec_w: u32,
    dec_h: u32,
) -> (f64, f64) {
    let rw = ref_w as usize;
    let rh = ref_h as usize;
    let dw = dec_w as usize;
    let dh = dec_h as usize;

    let mut mse_sum = 0.0f64;
    let same_dims = rw == dw && rh == dh;

    // 8x8 block luma SSIM
    const C1: f64 = (0.01 * 255.0) * (0.01 * 255.0);
    const C2: f64 = (0.03 * 255.0) * (0.03 * 255.0);
    let blocks_x = rw / 8;
    let blocks_y = rh / 8;
    let mut ssim_sum = 0.0f64;
    let mut block_count = 0usize;

    for by in 0..blocks_y {
        for bx in 0..blocks_x {
            let mut sum_x = 0.0f64;
            let mut sum_y = 0.0f64;
            let mut sum_xx = 0.0f64;
            let mut sum_yy = 0.0f64;
            let mut sum_xy = 0.0f64;

            for dy in 0..8 {
                let y = by * 8 + dy;
                let sy = if same_dims { y } else { (y * dh) / rh };
                let r_row = y * rw * 4;
                let d_row = sy * dw * 4;
                for dx in 0..8 {
                    let x = bx * 8 + dx;
                    let sx = if same_dims { x } else { (x * dw) / rw };
                    let ro = r_row + x * 4;
                    let doff = d_row + sx * 4;

                    let rb = ref_bgra[ro] as f64;
                    let rg = ref_bgra[ro + 1] as f64;
                    let rr = ref_bgra[ro + 2] as f64;

                    let dr = dec_rgba[doff] as f64;
                    let dg = dec_rgba[doff + 1] as f64;
                    let db = dec_rgba[doff + 2] as f64;

                    let e_r = rr - dr;
                    let e_g = rg - dg;
                    let e_b = rb - db;
                    mse_sum += e_r * e_r + e_g * e_g + e_b * e_b;

                    let lx = 0.299 * rr + 0.587 * rg + 0.114 * rb;
                    let ly = 0.299 * dr + 0.587 * dg + 0.114 * db;

                    sum_x += lx;
                    sum_y += ly;
                    sum_xx += lx * lx;
                    sum_yy += ly * ly;
                    sum_xy += lx * ly;
                }
            }

            let n = 64.0f64;
            let mu_x = sum_x / n;
            let mu_y = sum_y / n;
            let var_x = (sum_xx / n - mu_x * mu_x).max(0.0);
            let var_y = (sum_yy / n - mu_y * mu_y).max(0.0);
            let cov_xy = sum_xy / n - mu_x * mu_y;

            let num = (2.0 * mu_x * mu_y + C1) * (2.0 * cov_xy + C2);
            let den = (mu_x * mu_x + mu_y * mu_y + C1) * (var_x + var_y + C2);
            ssim_sum += num / den;
            block_count += 1;
        }
    }

    let pixel_channels = (blocks_x * 8 * blocks_y * 8 * 3) as f64;
    let mse = mse_sum / pixel_channels.max(1.0);
    let psnr = if mse <= 1e-12 {
        99.99
    } else {
        10.0 * ((255.0 * 255.0) / mse).log10()
    };
    let ssim = ssim_sum / (block_count.max(1) as f64);
    (psnr, ssim)
}

fn percentile_ms(samples: &[f64], p: usize) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((sorted.len() - 1) * p) / 100;
    sorted[idx]
}

/// Bounds a frame-collection loop as a whole. Per-message timeouts alone let a loop spin forever
/// when frames keep arriving but never match what the stage waits for (slow debug/CI machines).
struct StageDeadline {
    stage: &'static str,
    until: Instant,
}

impl StageDeadline {
    const LIMIT: Duration = Duration::from_secs(30);

    fn new(stage: &'static str) -> Self {
        Self {
            stage,
            until: Instant::now() + Self::LIMIT,
        }
    }

    fn check(&self, progress: impl std::fmt::Debug) {
        assert!(
            Instant::now() < self.until,
            "{}: no result within {:?} (progress: {progress:?})",
            self.stage,
            Self::LIMIT
        );
    }
}

async fn pair_token(
    client: &reqwest::Client,
    addr: std::net::SocketAddr,
    code: &str,
    id: &str,
) -> String {
    let resp: PairResponse = client
        .post(format!("http://{addr}/api/auth/pair"))
        .json(&json!({
            "code": code,
            "device_id": id,
            "device_name": format!("Test {id}"),
            "os": "linux"
        }))
        .send()
        .await
        .expect("pair request")
        .json()
        .await
        .expect("pair json");
    resp.token.expect("approved token")
}

#[tokio::test]
async fn perf_benchmark_20x_latency_and_quality() {
    let _serial = TEST_SERIALIZE.lock().await;
    let is_release = !cfg!(debug_assertions);
    let codec_iters: u64 = if is_release { 12 } else { 3 };
    let ws_tile_iters: usize = if is_release { 20 } else { 4 };
    let ws_mjpeg_iters: usize = if is_release { 6 } else { 2 };
    let ws_h264_iters: usize = if is_release { 12 } else { 3 };

    let bg = build_ui_1080p_background();

    // -------------------------------------------------------------------------
    // 1. Local Pipeline Benchmark: v0.1.1 Baseline vs TileDelta (0x04) vs H.264
    // -------------------------------------------------------------------------
    // 1a. v0.1.1 baseline: full-frame copy + JpegEncoder(q=72, max_edge=1600) + image decode + RGBA copy
    let mut v011_jpeg = JpegEncoder::new(72, 1600);
    let mut v011_enc_ms = Vec::new();
    let mut v011_dec_ms = Vec::new();
    let mut v011_bytes = Vec::new();
    let mut v011_psnr = 0.0;
    let mut v011_ssim = 0.0;
    let mut rgba_copy_scratch = Vec::new();

    let mut v011_last_frame = None;
    let mut v011_last_dims = (0u32, 0u32);

    for i in 0..=codec_iters {
        let frame = make_ui_1080p_frame(&bg, i, i * 33);
        let t_enc = Instant::now();
        let (jpeg, out_w, out_h) = v011_jpeg.encode(&frame).expect("v0.1.1 jpeg encode");
        let enc_elapsed = t_enc.elapsed().as_secs_f64() * 1000.0;

        let t_dec = Instant::now();
        let img = image::load_from_memory_with_format(&jpeg, ImageFormat::Jpeg)
            .expect("v0.1.1 jpeg decode");
        let rgba = img.to_rgba8();
        rgba_copy_scratch.resize(rgba.as_raw().len(), 0);
        rgba_copy_scratch.copy_from_slice(rgba.as_raw());
        let dec_elapsed = t_dec.elapsed().as_secs_f64() * 1000.0;

        if i > 0 {
            v011_enc_ms.push(enc_elapsed);
            v011_dec_ms.push(dec_elapsed);
            v011_bytes.push(jpeg.len());
            v011_last_frame = Some(frame);
            v011_last_dims = (out_w, out_h);
        }
    }
    if let Some(ref last_frame) = v011_last_frame {
        let (psnr, ssim) = compute_psnr_and_ssim(
            &last_frame.data,
            1920,
            1080,
            &rgba_copy_scratch,
            v011_last_dims.0,
            v011_last_dims.1,
        );
        v011_psnr = psnr;
        v011_ssim = ssim;
    }

    let v011_avg_enc = v011_enc_ms.iter().sum::<f64>() / v011_enc_ms.len() as f64;
    let v011_avg_dec = v011_dec_ms.iter().sum::<f64>() / v011_dec_ms.len() as f64;
    let v011_avg_total = v011_avg_enc + v011_avg_dec;
    let v011_avg_kb = (v011_bytes.iter().sum::<usize>() as f64 / v011_bytes.len() as f64) / 1024.0;
    let v011_bitrate_30fps_kbps = (v011_avg_kb * 1024.0 * 8.0 * 30.0) / 1000.0;

    // 1b. Upgraded TileDelta (0x04) on UI-1080p (initial reset + steady-state cursor/UI delta + idle skip)
    let mut tile_enc = TileDeltaEncoder::new(88, 1920);
    let mut tile_fb = TileFramebuffer::new();
    let mut tile_frame = make_ui_1080p_frame(&bg, 0, 1);
    let pkt0 = tile_enc
        .encode(&tile_frame)
        .expect("tile initial")
        .expect("initial packet");
    assert!(pkt0.full_frame_reset);
    tile_fb
        .apply_packet(&pkt0.packet)
        .expect("apply initial reset");

    // Idle frame must skip with 0 bytes
    assert!(
        tile_enc.encode(&tile_frame).expect("tile idle").is_none(),
        "TileDeltaEncoder must return None on pixel-identical frame"
    );

    let mut tile_enc_ms = Vec::new();
    let mut tile_dec_ms = Vec::new();
    let mut tile_bytes = Vec::new();

    let tile_warmup = 3u64;
    for i in 1..=(codec_iters + tile_warmup) {
        restore_ui_rect(&mut tile_frame.data, &bg, 1920, cursor_rect_for_tick(i - 1));
        paint_ui_rect(
            &mut tile_frame.data,
            1920,
            cursor_rect_for_tick(i),
            [255, 160, 60, 255],
        );
        tile_frame.timestamp_ms = i * 16;

        let t_enc = Instant::now();
        let pkt = tile_enc
            .encode(&tile_frame)
            .expect("tile delta encode")
            .expect("cursor moved");
        let enc_elapsed = t_enc.elapsed().as_secs_f64() * 1000.0;

        let t_dec = Instant::now();
        tile_fb
            .apply_packet(&pkt.packet)
            .expect("tile composite decode");
        let dec_elapsed = t_dec.elapsed().as_secs_f64() * 1000.0;

        if i > tile_warmup {
            tile_enc_ms.push(enc_elapsed);
            tile_dec_ms.push(dec_elapsed);
            tile_bytes.push(pkt.packet.len());
        }
    }
    let (tile_psnr, tile_ssim) = compute_psnr_and_ssim(
        &tile_frame.data,
        1920,
        1080,
        &tile_fb.rgba,
        tile_fb.width,
        tile_fb.height,
    );

    let tile_avg_enc = tile_enc_ms.iter().sum::<f64>() / tile_enc_ms.len() as f64;
    let tile_avg_dec = tile_dec_ms.iter().sum::<f64>() / tile_dec_ms.len() as f64;
    let tile_avg_total = tile_avg_enc + tile_avg_dec;
    let tile_avg_kb = (tile_bytes.iter().sum::<usize>() as f64 / tile_bytes.len() as f64) / 1024.0;
    let tile_bitrate_60fps_kbps = (tile_avg_kb * 1024.0 * 8.0 * 60.0) / 1000.0;

    // 1c. Upgraded H.264 (AdaptiveH264Encoder / OpenH264Encoder with zero-alloc ReusableI420Buffer)
    let mut h264_enc = AdaptiveH264Encoder::new(6000, 60, 1920).expect("h264 encoder");
    let mut h264_enc_ms = Vec::new();
    let mut h264_bytes = Vec::new();
    let mut h264_backend = h264_enc.backend_name().to_string();

    for i in 0..=codec_iters {
        let frame = make_ui_1080p_frame(&bg, i, i * 16);
        let t_enc = Instant::now();
        let pkt = h264_enc.encode_h264(&frame).expect("h264 encode");
        let enc_elapsed = t_enc.elapsed().as_secs_f64() * 1000.0;
        h264_backend = pkt.backend.clone();
        if i == 0 {
            assert!(pkt.is_keyframe, "first H.264 packet must be IDR keyframe");
            let nal_types: Vec<u8> = extract_annex_b_nalus(&pkt.data)
                .into_iter()
                .filter_map(|n| {
                    let sc = if n.starts_with(&[0, 0, 0, 1]) { 4 } else { 3 };
                    n.get(sc).map(|b| b & 0x1F)
                })
                .collect();
            assert!(nal_types.contains(&7), "missing SPS in {nal_types:?}");
            assert!(nal_types.contains(&8), "missing PPS in {nal_types:?}");
            assert!(nal_types.contains(&5), "missing IDR in {nal_types:?}");
        } else {
            h264_enc_ms.push(enc_elapsed);
            h264_bytes.push(pkt.data.len());
        }
    }
    let h264_avg_enc = h264_enc_ms.iter().sum::<f64>() / h264_enc_ms.len() as f64;
    let h264_avg_kb = (h264_bytes.iter().sum::<usize>() as f64 / h264_bytes.len() as f64) / 1024.0;
    let h264_bitrate_60fps_kbps = (h264_avg_kb * 1024.0 * 8.0 * 60.0) / 1000.0;

    // Also test OpenH264Encoder directly at 720p (matching Headless-720p baseline)
    let mut sw_720 = OpenH264Encoder::new(6000, 60, 1920).expect("openh264 720p");
    let mut cap720 = HeadlessCapturer::default();
    let f720 = cap720.capture_frame(None).expect("headless 720p");
    let p720 = sw_720.encode_packet(&f720).expect("encode 720p");
    assert_eq!((p720.width, p720.height), (1280, 720));

    // -------------------------------------------------------------------------
    // 2. Loopback WebSocket E2E Benchmark (`build_router` + `tokio-tungstenite`)
    // -------------------------------------------------------------------------
    let bench_origin = Instant::now();
    let static_flag = Arc::new(AtomicBool::new(false));
    let dir = tempfile::tempdir().unwrap();
    let store = make_test_store(dir.path(), dir.path());
    let capturer = Ui1080pBenchCapturer::new(bench_origin, Arc::clone(&static_flag));
    let remote = Arc::new(RemoteHub::with_components(
        Arc::clone(&store),
        Some(Box::new(capturer)),
        Box::new(MockInputInjector::default()),
    ));
    let state = AppState::with_remote(Arc::clone(&store), Arc::clone(&remote));
    let code = state.auth.current_code();
    let app = build_router(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let client = reqwest::Client::new();
    let token = pair_token(&client, addr, &code, "bench-viewer").await;

    // 2a. Upgraded 0x04 WS TileDelta E2E (1920x1080 native, 60fps Auto) — run first for clean CPU
    let (mut ws_tile, _) = connect_async(format!("ws://{addr}/ws/remote?token={token}"))
        .await
        .unwrap();
    ws_tile
        .send(TMsg::Text(
            serde_json::to_string(&ControlMessage::Hello {
                viewer_id: Some("bench-tile".into()),
                device_name: Some("Bench Tile Viewer".into()),
                os: Some(OsKind::Linux),
                supports_h264: false,
                supports_tile: true,
                supports_tile_moves: true,
                preferred_transport: Some(TransportMode::WsTile),
                audio_only: false,
            })
            .unwrap(),
        ))
        .await
        .unwrap();

    let mut ws_tile_fb = TileFramebuffer::new();
    let mut warmup_deltas = 0usize;
    let mut saw_reset = false;
    // Continuously read frames without sleeping so `video_tx` never overflows or triggers resync
    // resets; drain 15 steady deltas after the single full-frame reset so startup Jpeg settles.
    let deadline = StageDeadline::new("ws-tile warmup");
    while !saw_reset || warmup_deltas < 15 {
        deadline.check((saw_reset, warmup_deltas));
        let msg = tokio::time::timeout(Duration::from_secs(5), ws_tile.next())
            .await
            .expect("ws-tile warmup timeout")
            .unwrap()
            .unwrap();
        if let TMsg::Binary(bin) = msg {
            if bin.len() > 24 && bin[0] == TILE_DELTA_MAGIC {
                let (_, _, full_reset) = ws_tile_fb.apply_packet(&bin).expect("ws 0x04 warmup");
                if full_reset {
                    saw_reset = true;
                    warmup_deltas = 0;
                } else if saw_reset {
                    warmup_deltas += 1;
                }
            }
        }
    }

    let mut tile_e2e_latencies = Vec::new();
    let mut tile_e2e_bytes = Vec::new();
    let tile_e2e_wall_start = Instant::now();
    let deadline = StageDeadline::new("ws-tile e2e");
    while tile_e2e_latencies.len() < ws_tile_iters {
        deadline.check(tile_e2e_latencies.len());
        let msg = tokio::time::timeout(Duration::from_secs(5), ws_tile.next())
            .await
            .expect("ws-tile timeout")
            .unwrap()
            .unwrap();
        if let TMsg::Binary(bin) = msg {
            if bin.len() > 24 && bin[0] == TILE_DELTA_MAGIC {
                let (_seq, cap_us, full_reset) =
                    ws_tile_fb.apply_packet(&bin).expect("ws 0x04 decode");
                let ready_us = bench_origin.elapsed().as_micros() as u64;
                if !full_reset {
                    tile_e2e_latencies.push(ready_us.saturating_sub(cap_us) as f64 / 1000.0);
                    tile_e2e_bytes.push(bin.len());
                }
            }
        }
    }
    let tile_wall_secs = tile_e2e_wall_start.elapsed().as_secs_f64().max(0.001);
    let tile_e2e_avg_ms = tile_e2e_latencies.iter().sum::<f64>() / tile_e2e_latencies.len() as f64;
    let tile_e2e_fps = tile_e2e_latencies.len() as f64 / tile_wall_secs;
    let tile_e2e_kbps =
        (tile_e2e_bytes.iter().sum::<usize>() as f64 * 8.0) / (tile_wall_secs * 1000.0);
    let _ = ws_tile.close(None).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    // 2b. Upgraded 0x03 WS H.264 E2E
    let (mut ws_h264, _) = connect_async(format!("ws://{addr}/ws/remote?token={token}"))
        .await
        .unwrap();
    ws_h264
        .send(TMsg::Text(
            serde_json::to_string(&ControlMessage::Hello {
                viewer_id: Some("bench-h264".into()),
                device_name: Some("Bench H264 Viewer".into()),
                os: Some(OsKind::Linux),
                supports_h264: true,
                supports_tile: true,
                supports_tile_moves: true,
                preferred_transport: Some(TransportMode::WsH264),
                audio_only: false,
            })
            .unwrap(),
        ))
        .await
        .unwrap();

    let mut h264_e2e_latencies = Vec::new();
    let mut h264_e2e_bytes = Vec::new();
    let mut got_idr_sps_pps = false;
    let h264_wall_start = Instant::now();
    let deadline = StageDeadline::new("ws-h264 e2e");
    while h264_e2e_latencies.len() < ws_h264_iters {
        deadline.check(h264_e2e_latencies.len());
        let msg = tokio::time::timeout(Duration::from_secs(5), ws_h264.next())
            .await
            .expect("ws-h264 timeout")
            .unwrap()
            .unwrap();
        if let TMsg::Binary(bin) = msg {
            if bin.len() > 18 && bin[0] == 0x03 {
                let flags = bin[1];
                let cap_us = u64::from_be_bytes(bin[10..18].try_into().unwrap());
                let ready_us = bench_origin.elapsed().as_micros() as u64;
                if (flags & 0x01) != 0 {
                    let nal_types: Vec<u8> = extract_annex_b_nalus(&bin[18..])
                        .into_iter()
                        .filter_map(|n| {
                            let sc = if n.starts_with(&[0, 0, 0, 1]) { 4 } else { 3 };
                            n.get(sc).map(|b| b & 0x1F)
                        })
                        .collect();
                    assert!(
                        nal_types.contains(&7) && nal_types.contains(&8) && nal_types.contains(&5)
                    );
                    got_idr_sps_pps = true;
                }
                h264_e2e_latencies.push(ready_us.saturating_sub(cap_us) as f64 / 1000.0);
                h264_e2e_bytes.push(bin.len());
            }
        }
    }
    assert!(got_idr_sps_pps, "expected 0x03 IDR with SPS+PPS over WS");
    let h264_wall_secs = h264_wall_start.elapsed().as_secs_f64().max(0.001);
    let h264_e2e_avg_ms = h264_e2e_latencies.iter().sum::<f64>() / h264_e2e_latencies.len() as f64;
    let h264_e2e_fps = h264_e2e_latencies.len() as f64 / h264_wall_secs;
    let h264_e2e_kbps =
        (h264_e2e_bytes.iter().sum::<usize>() as f64 * 8.0) / (h264_wall_secs * 1000.0);
    let _ = ws_h264.close(None).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    // 2c. Legacy 0x01 WS MJPEG E2E (no Hello; v0.1.1 defaults max_edge=1600, fps=30)
    let (mut ws_legacy, _) = connect_async(format!("ws://{addr}/ws/remote?token={token}"))
        .await
        .unwrap();
    ws_legacy
        .send(TMsg::Text(
            serde_json::to_string(&ControlMessage::SetQuality {
                preset: QualityPreset::Balanced,
                fps: Some(30),
                max_edge: Some(1600),
                bitrate_kbps: Some(3000),
            })
            .unwrap(),
        ))
        .await
        .unwrap();

    let mut legacy_e2e_latencies = Vec::new();
    let mut legacy_e2e_bytes = Vec::new();
    let mut legacy_e2e_psnr = 0.0;
    let mut legacy_e2e_ssim = 0.0;
    let legacy_wall_start = Instant::now();
    let mut legacy_last_dims = (0u32, 0u32);
    let deadline = StageDeadline::new("ws-mjpeg e2e");
    while legacy_e2e_latencies.len() < ws_mjpeg_iters {
        deadline.check((legacy_e2e_latencies.len(), legacy_last_dims));
        let msg = tokio::time::timeout(Duration::from_secs(5), ws_legacy.next())
            .await
            .expect("legacy ws timeout")
            .unwrap()
            .unwrap();
        if let TMsg::Binary(bin) = msg {
            if bin.len() > 13 && bin[0] == 0x01 {
                let w = u16::from_be_bytes([bin[1], bin[2]]) as u32;
                let h = u16::from_be_bytes([bin[3], bin[4]]) as u32;
                let cap_us = u64::from_be_bytes(bin[5..13].try_into().unwrap());
                let img = image::load_from_memory_with_format(&bin[13..], ImageFormat::Jpeg)
                    .expect("decode ws 0x01");
                let rgba = img.to_rgba8();
                let ready_us = bench_origin.elapsed().as_micros() as u64;
                legacy_last_dims = (w, h);
                if w == 1600 && h == 900 {
                    legacy_e2e_latencies.push(ready_us.saturating_sub(cap_us) as f64 / 1000.0);
                    legacy_e2e_bytes.push(bin.len());
                    let ref_frame = make_ui_1080p_frame(&bg, 1, 0);
                    let (psnr, ssim) =
                        compute_psnr_and_ssim(&ref_frame.data, 1920, 1080, rgba.as_raw(), w, h);
                    legacy_e2e_psnr = psnr;
                    legacy_e2e_ssim = ssim;
                }
            }
        }
    }
    let legacy_wall_secs = legacy_wall_start.elapsed().as_secs_f64().max(0.001);
    let legacy_e2e_avg_ms =
        legacy_e2e_latencies.iter().sum::<f64>() / legacy_e2e_latencies.len() as f64;
    let legacy_e2e_fps = legacy_e2e_latencies.len() as f64 / legacy_wall_secs;
    let legacy_e2e_kbps =
        (legacy_e2e_bytes.iter().sum::<usize>() as f64 * 8.0) / (legacy_wall_secs * 1000.0);
    let _ = ws_legacy.close(None).await;

    // -------------------------------------------------------------------------
    // 3. Report Reproducible Benchmark Table vs BASELINE.md
    // -------------------------------------------------------------------------
    let speedup_vs_baseline_codec = 207.30 / tile_avg_total.max(0.001);
    let speedup_vs_baseline_e2e = 266.91 / tile_e2e_avg_ms.max(0.001);
    let speedup_vs_measured_codec = v011_avg_total / tile_avg_total.max(0.001);

    println!("\n=== R1 Benchmark: v0.1.1 Baseline vs Upgraded Pipeline (UI-1080p) ===");
    println!(
        "Build profile: {}",
        if is_release { "RELEASE" } else { "DEBUG" }
    );
    println!("BASELINE.md v0.1.1 UI-1080p: codec=207.30 ms, loopback_e2e=266.91 ms, PSNR=22.08 dB, SSIM=0.8853");
    println!(
        "Local v0.1.1 (Jpeg 72, 1600px): enc={v011_avg_enc:.2} ms, dec+copy={v011_avg_dec:.2} ms, total={v011_avg_total:.2} ms, max_fps={:.1}, bitrate@30fps={v011_bitrate_30fps_kbps:.0} kbps, PSNR={v011_psnr:.2} dB, SSIM={v011_ssim:.4}",
        1000.0 / v011_avg_total.max(0.001)
    );
    println!(
        "Local Upgraded TileDelta (0x04, 1080p): enc={tile_avg_enc:.3} ms, dec+comp={tile_avg_dec:.3} ms, total={tile_avg_total:.3} ms, max_fps={:.1}, bitrate@60fps={tile_bitrate_60fps_kbps:.0} kbps, PSNR={tile_psnr:.2} dB, SSIM={tile_ssim:.4}",
        1000.0 / tile_avg_total.max(0.001)
    );
    println!(
        "Local Upgraded H.264 ({h264_backend}, 1080p): enc={h264_avg_enc:.2} ms, max_fps={:.1}, avg_frame={h264_avg_kb:.2} KB, bitrate@60fps={h264_bitrate_60fps_kbps:.0} kbps",
        1000.0 / h264_avg_enc.max(0.001)
    );
    println!(
        "Loopback WS E2E 0x01 (ws-mjpeg): avg_e2e={legacy_e2e_avg_ms:.2} ms, fps={legacy_e2e_fps:.2}, bitrate={legacy_e2e_kbps:.0} kbps, PSNR={legacy_e2e_psnr:.2} dB, SSIM={legacy_e2e_ssim:.4}"
    );
    println!(
        "Loopback WS E2E 0x04 (ws-tile):  avg_e2e={tile_e2e_avg_ms:.2} ms, fps={tile_e2e_fps:.2}, bitrate={tile_e2e_kbps:.0} kbps, PSNR={tile_psnr:.2} dB, SSIM={tile_ssim:.4}"
    );
    println!(
        "Loopback WS E2E 0x03 (ws-h264):  avg_e2e={h264_e2e_avg_ms:.2} ms, fps={h264_e2e_fps:.2}, bitrate={h264_e2e_kbps:.0} kbps"
    );
    let tile_enc_p50 = percentile_ms(&tile_enc_ms, 50);
    let tile_enc_p95 = percentile_ms(&tile_enc_ms, 95);
    let tile_enc_p99 = percentile_ms(&tile_enc_ms, 99);
    let tile_e2e_p50 = percentile_ms(&tile_e2e_latencies, 50);
    let tile_e2e_p95 = percentile_ms(&tile_e2e_latencies, 95);
    let tile_e2e_p99 = percentile_ms(&tile_e2e_latencies, 99);
    let h264_enc_p50 = percentile_ms(&h264_enc_ms, 50);
    let h264_enc_p95 = percentile_ms(&h264_enc_ms, 95);
    let h264_enc_p99 = percentile_ms(&h264_enc_ms, 99);
    let h264_e2e_p50 = percentile_ms(&h264_e2e_latencies, 50);
    let h264_e2e_p95 = percentile_ms(&h264_e2e_latencies, 95);
    let h264_e2e_p99 = percentile_ms(&h264_e2e_latencies, 99);

    // Measure photographic 1080p full-frame reset encode time (non-uniform gradient + texture).
    let mut photo_buf = vec![0u8; 1920 * 1080 * 4];
    for y in 0..1080usize {
        for x in 0..1920usize {
            let off = (y * 1920 + x) * 4;
            let wave = (((x * 13 + y * 7) ^ (x * y / 31)) & 0xFF) as u8;
            photo_buf[off] = ((x * 255) / 1920) as u8 ^ (wave >> 2);
            photo_buf[off + 1] = ((y * 255) / 1080) as u8 ^ (wave >> 1);
            photo_buf[off + 2] = wave;
            photo_buf[off + 3] = 255;
        }
    }
    let photo_frame = RawFrame {
        width: 1920,
        height: 1080,
        stride: 1920 * 4,
        format: PixelFormat::Bgra,
        data: photo_buf,
        timestamp_ms: 1,
    };
    let mut photo_enc = TileDeltaEncoder::new(88, 1920);
    let t_photo = Instant::now();
    let photo_pkt = photo_enc
        .encode(&photo_frame)
        .expect("photo full-frame reset")
        .expect("photo packet");
    let photo_reset_ms = t_photo.elapsed().as_secs_f64() * 1000.0;
    assert!(photo_pkt.full_frame_reset);

    println!(
        "Speedup (TileDelta vs BASELINE.md): codec={speedup_vs_baseline_codec:.1}x, loopback_e2e={speedup_vs_baseline_e2e:.1}x (vs local v0.1.1 codec={speedup_vs_measured_codec:.1}x)"
    );
    println!(
        "Percentiles (ms): tile_enc p50={tile_enc_p50:.3} p95={tile_enc_p95:.3} p99={tile_enc_p99:.3} | tile_e2e p50={tile_e2e_p50:.2} p95={tile_e2e_p95:.2} p99={tile_e2e_p99:.2} | h264_enc p50={h264_enc_p50:.2} p95={h264_enc_p95:.2} p99={h264_enc_p99:.2} | h264_e2e p50={h264_e2e_p50:.2} p95={h264_e2e_p95:.2} p99={h264_e2e_p99:.2} | photo_full_frame_reset={photo_reset_ms:.2} ms"
    );

    // Functional & visual quality assertions in both debug and release
    assert!(
        tile_psnr >= 40.0,
        "expected PSNR >= 40 dB, got {tile_psnr:.2}"
    );
    assert!(
        tile_ssim >= 0.99,
        "expected SSIM >= 0.99, got {tile_ssim:.4}"
    );
    assert!(
        tile_bitrate_60fps_kbps * 5.0 <= v011_bitrate_30fps_kbps,
        "expected <= 1/5th of v0.1.1 MJPEG bitrate ({tile_bitrate_60fps_kbps:.0} vs {v011_bitrate_30fps_kbps:.0})"
    );
    assert!(
        tile_avg_total < v011_avg_total,
        "expected upgraded pipeline ({tile_avg_total:.2} ms) faster than v0.1.1 ({v011_avg_total:.2} ms)"
    );

    // Strict >=20x calibrated pass assertions in --release mode
    if is_release {
        assert!(
            tile_avg_total <= 10.0,
            "RELEASE R1 FAIL: local pipeline {tile_avg_total:.2} ms > 10.0 ms (20x vs 207.3 ms baseline)"
        );
        assert!(
            tile_e2e_avg_ms <= 13.0,
            "RELEASE R1 FAIL: loopback E2E {tile_e2e_avg_ms:.2} ms > 13.0 ms (20x vs 266.91 ms baseline)"
        );
        assert!(
            speedup_vs_baseline_codec >= 20.0,
            "RELEASE R1 FAIL: codec speedup {speedup_vs_baseline_codec:.1}x < 20x"
        );
        assert!(
            speedup_vs_baseline_e2e >= 20.0,
            "RELEASE R1 FAIL: loopback E2E speedup {speedup_vs_baseline_e2e:.1}x < 20x"
        );
        assert!(
            tile_e2e_kbps * 5.0 <= v011_bitrate_30fps_kbps,
            "RELEASE R1 FAIL: ws-tile E2E bitrate {tile_e2e_kbps:.0} kbps > 1/5th MJPEG"
        );
    }
}

#[tokio::test]
async fn multi_controller_shared_fanout_and_arbitration() {
    let _serial = TEST_SERIALIZE.lock().await;
    let cfg_dir = tempfile::tempdir().unwrap();
    let root_dir = tempfile::tempdir().unwrap();
    let store = make_test_store(cfg_dir.path(), root_dir.path());
    let mock_inj = MockInputInjector::default();
    let recorded_inputs: Arc<Mutex<Vec<InputEvent>>> = Arc::clone(&mock_inj.events);
    let remote = Arc::new(RemoteHub::with_components(
        Arc::clone(&store),
        Some(Box::new(HeadlessCapturer::default())),
        Box::new(mock_inj),
    ));
    let state = AppState::with_remote(Arc::clone(&store), Arc::clone(&remote));
    let auth = Arc::clone(&state.auth);
    let app = build_router(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let client = reqwest::Client::new();
    let tok1 = pair_token(&client, addr, &auth.current_code(), "ctrl-1").await;
    let tok2 = pair_token(&client, addr, &auth.current_code(), "ctrl-2").await;

    // Start in SingleLock policy
    let pol_resp = client
        .post(format!("http://{addr}/api/remote/sessions/policy"))
        .bearer_auth(&tok1)
        .json(&json!({ "policy": "single_lock" }))
        .send()
        .await
        .unwrap();
    assert_eq!(pol_resp.status(), 200);

    // Connect Viewer 1 (WsH264) and wait for SessionState so lock ownership is deterministic
    let (mut ws1, _) = connect_async(format!("ws://{addr}/ws/remote?token={tok1}"))
        .await
        .unwrap();
    ws1.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::Hello {
            viewer_id: Some("ctrl-1".into()),
            device_name: Some("Controller One".into()),
            os: Some(OsKind::Linux),
            supports_h264: true,
            supports_tile: true,
            supports_tile_moves: true,
            preferred_transport: Some(TransportMode::WsH264),
            audio_only: false,
        })
        .unwrap(),
    ))
    .await
    .unwrap();

    let mut v1_got_session = false;
    for _ in 0..20 {
        let msg = tokio::time::timeout(Duration::from_secs(3), ws1.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let TMsg::Text(txt) = msg {
            if let Ok(ControlMessage::SessionState {
                role, lock_holder, ..
            }) = serde_json::from_str::<ControlMessage>(&txt)
            {
                assert_eq!(role, InputRole::Controller);
                assert!(lock_holder.is_some());
                v1_got_session = true;
                break;
            }
        }
    }
    assert!(v1_got_session, "viewer 1 should receive SessionState");

    // Connect Viewer 2 (WsH264) to same (headless-1, h264, Auto)
    let (mut ws2, _) = connect_async(format!("ws://{addr}/ws/remote?token={tok2}"))
        .await
        .unwrap();
    ws2.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::Hello {
            viewer_id: Some("ctrl-2".into()),
            device_name: Some("Controller Two".into()),
            os: Some(OsKind::Web),
            supports_h264: true,
            supports_tile: true,
            supports_tile_moves: true,
            preferred_transport: Some(TransportMode::WsH264),
            audio_only: false,
        })
        .unwrap(),
    ))
    .await
    .unwrap();

    // Connect WebRTC audio_only sidecar WS -> must NOT create a 3rd viewer session
    let (mut ws_aud, _) = connect_async(format!("ws://{addr}/ws/remote?token={tok2}"))
        .await
        .unwrap();
    ws_aud
        .send(TMsg::Text(
            serde_json::to_string(&ControlMessage::SwitchTransport {
                mode: TransportMode::WebRtc,
                audio_only: true,
            })
            .unwrap(),
        ))
        .await
        .unwrap();

    // Warm up until both ws1 and ws2 receive H.264 frames cleanly without resync lag,
    // then measure shared capture/encode fan-out over >=10 concurrent frames on both viewers.
    let mut ready_1 = 0usize;
    let mut ready_2 = 0usize;
    let warmup_deadline = Instant::now() + Duration::from_secs(10);
    while (ready_1 < 3 || ready_2 < 3) && Instant::now() < warmup_deadline {
        tokio::select! {
            Some(Ok(msg)) = ws1.next() => {
                if let TMsg::Binary(bin) = msg {
                    if bin.len() > 18 && bin[0] == 0x03 {
                        ready_1 += 1;
                    }
                }
            }
            Some(Ok(msg)) = ws2.next() => {
                if let TMsg::Binary(bin) = msg {
                    if bin.len() > 18 && bin[0] == 0x03 {
                        ready_2 += 1;
                    }
                }
            }
        }
    }
    assert!(
        ready_1 >= 3 && ready_2 >= 3,
        "both viewers must receive steady 0x03 H.264"
    );

    let cap_before = remote.capture_count();
    let enc_before = remote.encode_count();
    let fanout_start = Instant::now();
    let mut frames_1 = 0usize;
    let mut frames_2 = 0usize;
    let mut answered_ping_1 = false;
    let mut answered_ping_2 = false;
    let deadline = Instant::now() + Duration::from_secs(20);

    while (frames_1 < 12 || frames_2 < 12 || !answered_ping_1 || !answered_ping_2)
        && Instant::now() < deadline
    {
        tokio::select! {
            Some(Ok(msg)) = ws1.next() => {
                match msg {
                    TMsg::Binary(bin) if bin.len() > 18 && bin[0] == 0x03 => {
                        frames_1 += 1;
                    }
                    TMsg::Text(txt) => {
                        if let Ok(ControlMessage::Ping { ts }) = serde_json::from_str::<ControlMessage>(&txt) {
                            let _ = ws1.send(TMsg::Text(
                                serde_json::to_string(&ControlMessage::Pong { ts }).unwrap(),
                            )).await;
                            answered_ping_1 = true;
                        }
                    }
                    _ => {}
                }
            }
            Some(Ok(msg)) = ws2.next() => {
                match msg {
                    TMsg::Binary(bin) if bin.len() > 18 && bin[0] == 0x03 => {
                        frames_2 += 1;
                    }
                    TMsg::Text(txt) => {
                        if let Ok(ControlMessage::Ping { ts }) = serde_json::from_str::<ControlMessage>(&txt) {
                            let _ = ws2.send(TMsg::Text(
                                serde_json::to_string(&ControlMessage::Pong { ts }).unwrap(),
                            )).await;
                            answered_ping_2 = true;
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    let fanout_elapsed = fanout_start.elapsed().as_secs_f64().max(0.1);
    let cap_delta = remote.capture_count().saturating_sub(cap_before);
    let enc_delta = remote.encode_count().saturating_sub(enc_before);

    assert!(
        frames_1 >= 10,
        "expected >=10 frames on ws1, got {frames_1}"
    );
    assert!(
        frames_2 >= 10,
        "expected >=10 frames on ws2, got {frames_2}"
    );
    assert!(
        answered_ping_1 && answered_ping_2,
        "expected host Ping/Pong on both viewers"
    );

    // Verify shared fan-out: 1 subscribed worker, encode_count ~1x (NOT 2x), capture rate <= 1x (<=60fps)
    assert_eq!(remote.active_subscribed_worker_count(), 1);
    let total_delivered = (frames_1 + frames_2) as u64;
    let max_single_viewer = frames_1.max(frames_2) as u64;
    let max_1x_captures = (fanout_elapsed * 65.0).ceil() as u64 + 8;
    assert!(
        cap_delta <= max_1x_captures,
        "capture_delta ({cap_delta}) exceeded 1x 60fps ceiling ({max_1x_captures}) over {fanout_elapsed:.2}s"
    );
    assert!(
        enc_delta < total_delivered && enc_delta <= (max_single_viewer * 3 / 2) + 8,
        "encode_delta ({enc_delta}) should be ~1x (single_max={max_single_viewer}), not 2x ({total_delivered})"
    );

    // Allow host to process Pong + 1s stats tick
    tokio::time::sleep(Duration::from_millis(120)).await;

    // Verify GET /api/remote/sessions telemetry and audio-only exclusion
    let summary: HostSessionSummary = client
        .get(format!("http://{addr}/api/remote/sessions"))
        .bearer_auth(&tok1)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(summary.policy, ArbitrationPolicy::SingleLock);
    assert_eq!(
        summary.viewers.len(),
        2,
        "audio_only sidecar must not register duplicate viewer"
    );

    let v1 = summary
        .viewers
        .iter()
        .find(|v| v.device_id == "ctrl-1")
        .unwrap();
    let v2 = summary
        .viewers
        .iter()
        .find(|v| v.device_id == "ctrl-2")
        .unwrap();
    assert!(v1.has_input_lock);
    assert!(!v2.has_input_lock);
    assert_eq!(v1.display_id, "headless-1");
    assert_eq!(v1.role, InputRole::Controller);
    assert_eq!(v1.transport, "ws-h264");
    assert!(v1.fps > 0.0, "expected populated fps, got {}", v1.fps);
    assert!(v1.bitrate_kbps > 0, "expected populated bitrate_kbps");
    assert!(
        v1.rtt_ms.is_some(),
        "expected populated rtt_ms after Ping/Pong"
    );
    assert!(v2.rtt_ms.is_some(), "expected populated rtt_ms on viewer 2");

    let v1_id = v1.session_id.clone();
    let v2_id = v2.session_id.clone();

    // Helper to poll recorded_inputs
    async fn wait_for_input<F>(events: &Arc<Mutex<Vec<InputEvent>>>, pred: F) -> bool
    where
        F: Fn(&InputEvent) -> bool,
    {
        for _ in 0..30 {
            if events.lock().unwrap().iter().any(&pred) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }

    // 1. SingleLock: v1 holds KeyA + MouseBtn::Left; v2's KeyB is rejected
    ws1.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::Input(InputEvent::Key {
            code: "KeyA".into(),
            key: "a".into(),
            down: true,
            modifiers: KeyModifiers::default(),
        }))
        .unwrap(),
    ))
    .await
    .unwrap();
    ws1.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::Input(InputEvent::MouseButton {
            button: MouseBtn::Left,
            down: true,
        }))
        .unwrap(),
    ))
    .await
    .unwrap();
    assert!(
        wait_for_input(
            &recorded_inputs,
            |e| matches!(e, InputEvent::Key { code, down: true, .. } if code == "KeyA")
        )
        .await
    );
    assert!(
        wait_for_input(&recorded_inputs, |e| matches!(
            e,
            InputEvent::MouseButton {
                button: MouseBtn::Left,
                down: true
            }
        ))
        .await
    );

    ws2.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::Input(InputEvent::Key {
            code: "KeyB".into(),
            key: "b".into(),
            down: true,
            modifiers: KeyModifiers::default(),
        }))
        .unwrap(),
    ))
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(
        !recorded_inputs
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, InputEvent::Key { code, .. } if code == "KeyB")),
        "non-holder KeyB must be rejected"
    );

    // 2. RequestInputControl transfers lock to v2 AND releases v1's held KeyA + MouseBtn::Left
    ws2.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::RequestInputControl).unwrap(),
    ))
    .await
    .unwrap();
    assert!(
        wait_for_input(
            &recorded_inputs,
            |e| matches!(e, InputEvent::Key { code, down: false, .. } if code == "KeyA")
        )
        .await,
        "v1 held KeyA must be released on lock transfer"
    );
    assert!(
        wait_for_input(&recorded_inputs, |e| matches!(
            e,
            InputEvent::MouseButton {
                button: MouseBtn::Left,
                down: false
            }
        ))
        .await,
        "v1 held MouseBtn::Left must be released on lock transfer"
    );

    // Verify v2 now holds lock via HTTP API
    let after_req: HostSessionSummary = client
        .get(format!("http://{addr}/api/remote/sessions"))
        .bearer_auth(&tok1)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        after_req.lock_holder_session_id.as_deref(),
        Some(v2_id.as_str())
    );

    // v2 injects KeyD (accepted), v1 injects KeyC (rejected)
    ws2.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::Input(InputEvent::Key {
            code: "KeyD".into(),
            key: "d".into(),
            down: true,
            modifiers: KeyModifiers::default(),
        }))
        .unwrap(),
    ))
    .await
    .unwrap();
    ws1.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::Input(InputEvent::Key {
            code: "KeyC".into(),
            key: "c".into(),
            down: true,
            modifiers: KeyModifiers::default(),
        }))
        .unwrap(),
    ))
    .await
    .unwrap();
    assert!(
        wait_for_input(
            &recorded_inputs,
            |e| matches!(e, InputEvent::Key { code, down: true, .. } if code == "KeyD")
        )
        .await
    );
    assert!(!recorded_inputs
        .lock()
        .unwrap()
        .iter()
        .any(|e| matches!(e, InputEvent::Key { code, .. } if code == "KeyC")));

    // 3. Downgrade v2 to ViewOnly -> KeyD auto-released and subsequent KeyE rejected
    let role_down = client
        .post(format!("http://{addr}/api/remote/sessions/{v2_id}/role"))
        .bearer_auth(&tok1)
        .json(&json!({ "role": InputRole::ViewOnly }))
        .send()
        .await
        .unwrap();
    assert_eq!(role_down.status(), 200);
    assert!(
        wait_for_input(
            &recorded_inputs,
            |e| matches!(e, InputEvent::Key { code, down: false, .. } if code == "KeyD")
        )
        .await,
        "ViewOnly downgrade must release held KeyD"
    );

    ws2.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::Input(InputEvent::Key {
            code: "KeyE".into(),
            key: "e".into(),
            down: true,
            modifiers: KeyModifiers::default(),
        }))
        .unwrap(),
    ))
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(!recorded_inputs
        .lock()
        .unwrap()
        .iter()
        .any(|e| matches!(e, InputEvent::Key { code, .. } if code == "KeyE")));

    // 4. Grant lock back to v1, hold KeyM, then disconnect ws1 -> KeyM auto-released
    let role_up = client
        .post(format!("http://{addr}/api/remote/sessions/{v1_id}/role"))
        .bearer_auth(&tok1)
        .json(&json!({ "role": InputRole::Controller, "grant_lock": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(role_up.status(), 200);
    ws1.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::Input(InputEvent::Key {
            code: "KeyM".into(),
            key: "m".into(),
            down: true,
            modifiers: KeyModifiers::default(),
        }))
        .unwrap(),
    ))
    .await
    .unwrap();
    assert!(
        wait_for_input(
            &recorded_inputs,
            |e| matches!(e, InputEvent::Key { code, down: true, .. } if code == "KeyM")
        )
        .await
    );
    let _ = ws1.close(None).await;
    drop(ws1);
    assert!(
        wait_for_input(
            &recorded_inputs,
            |e| matches!(e, InputEvent::Key { code, down: false, .. } if code == "KeyM")
        )
        .await,
        "disconnect must release held KeyM"
    );

    // 5. HostPriority: promote v2 back to Controller, hold KeyH, notify_host_activity() releases KeyH & suppresses KeyJ
    let role_v2_ctrl = client
        .post(format!("http://{addr}/api/remote/sessions/{v2_id}/role"))
        .bearer_auth(&tok1)
        .json(&json!({ "role": InputRole::Controller }))
        .send()
        .await
        .unwrap();
    assert_eq!(role_v2_ctrl.status(), 200);
    let pol_hp = client
        .post(format!("http://{addr}/api/remote/sessions/policy"))
        .bearer_auth(&tok1)
        .json(&json!({ "policy": "host_priority" }))
        .send()
        .await
        .unwrap();
    assert_eq!(pol_hp.status(), 200);

    ws2.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::Input(InputEvent::Key {
            code: "KeyH".into(),
            key: "h".into(),
            down: true,
            modifiers: KeyModifiers::default(),
        }))
        .unwrap(),
    ))
    .await
    .unwrap();
    assert!(
        wait_for_input(
            &recorded_inputs,
            |e| matches!(e, InputEvent::Key { code, down: true, .. } if code == "KeyH")
        )
        .await
    );

    remote.notify_host_activity();
    assert!(
        wait_for_input(
            &recorded_inputs,
            |e| matches!(e, InputEvent::Key { code, down: false, .. } if code == "KeyH")
        )
        .await,
        "HostPriority host activity must release held KeyH"
    );

    ws2.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::Input(InputEvent::Key {
            code: "KeyJ".into(),
            key: "j".into(),
            down: true,
            modifiers: KeyModifiers::default(),
        }))
        .unwrap(),
    ))
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(
        !recorded_inputs
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, InputEvent::Key { code, .. } if code == "KeyJ")),
        "HostPriority must suppress remote input while host active"
    );

    // 6. DELETE /api/remote/sessions/:id kicks v2 cleanly
    let kick_resp = client
        .delete(format!("http://{addr}/api/remote/sessions/{v2_id}"))
        .bearer_auth(&tok1)
        .send()
        .await
        .unwrap();
    assert_eq!(kick_resp.status(), 200);

    let after_kick: HostSessionSummary = client
        .get(format!("http://{addr}/api/remote/sessions"))
        .bearer_auth(&tok1)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        after_kick.viewers.len(),
        0,
        "expected 0 viewers after v1 closed & v2 kicked"
    );

    let _ = ws2.close(None).await;
    let _ = ws_aud.close(None).await;
}

#[tokio::test]
async fn multi_display_switching_and_input_coords() {
    let _serial = TEST_SERIALIZE.lock().await;
    // 1. Direct link_capture::displays negative-offset & mixed-DPI coordinate checks
    let mixed = vec![
        DisplayInfo {
            id: "left-1080p".into(),
            name: "Left".into(),
            width: 1920,
            height: 1080,
            x: -1920,
            y: 360,
            scale: 1.0,
            primary: false,
        },
        DisplayInfo {
            id: "main-4k".into(),
            name: "Main 4K".into(),
            width: 3840,
            height: 2160,
            x: 0,
            y: 0,
            scale: 2.0,
            primary: true,
        },
        DisplayInfo {
            id: "top-1440p".into(),
            name: "Top".into(),
            width: 2560,
            height: 1440,
            x: 640,
            y: -1440,
            scale: 1.5,
            primary: false,
        },
    ];
    assert_eq!(select_display(&mixed, None).unwrap().id, "main-4k");
    assert_eq!(virtual_bounds(&mixed), (-1920, -1440, 5760, 3600));
    assert_eq!(
        map_normalized_to_desktop_px(&mixed, Some("left-1080p"), 0.0, 0.0),
        (-1920, 360)
    );
    assert_eq!(
        map_normalized_to_desktop_px(&mixed, Some("left-1080p"), 1.0, 1.0),
        (-1, 1439)
    );
    assert_eq!(
        map_normalized_to_u16_virtual(&mixed, Some("left-1080p"), 0.0, 0.0).0,
        0
    );
    assert_eq!(
        map_normalized_to_u16_virtual(&mixed, Some("top-1440p"), 0.0, 0.0).1,
        0
    );
    assert_eq!(
        map_normalized_to_u16_virtual(&mixed, Some("main-4k"), 1.0, 1.0),
        (65535, 65535)
    );

    // 2. Host + WS multi-display integration with HeadlessCapturer
    let cfg_dir = tempfile::tempdir().unwrap();
    let root_dir = tempfile::tempdir().unwrap();
    let store = make_test_store(cfg_dir.path(), root_dir.path());
    let mock_inj = MockInputInjector::default();
    let recorded_inputs: Arc<Mutex<Vec<InputEvent>>> = Arc::clone(&mock_inj.events);
    let remote = Arc::new(RemoteHub::with_components(
        Arc::clone(&store),
        Some(Box::new(HeadlessCapturer::default())),
        Box::new(mock_inj),
    ));
    let state = AppState::with_remote(Arc::clone(&store), Arc::clone(&remote));
    let code = state.auth.current_code();
    let app = build_router(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let client = reqwest::Client::new();
    let token = pair_token(&client, addr, &code, "disp-viewer").await;

    // Verify GET /api/remote/displays exposes headless-1 (1280x720 primary) + headless-2 (1024x768 @ x=1280)
    let displays: Vec<DisplayInfo> = client
        .get(format!("http://{addr}/api/remote/displays"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(displays.len(), 2);
    assert_eq!(displays[0].id, "headless-1");
    assert_eq!(
        (displays[0].width, displays[0].height, displays[0].primary),
        (1280, 720, true)
    );
    assert_eq!(displays[1].id, "headless-2");
    assert_eq!(
        (
            displays[1].width,
            displays[1].height,
            displays[1].x,
            displays[1].primary
        ),
        (1024, 768, 1280, false)
    );
    assert_eq!(virtual_bounds(&displays), (0, 0, 2304, 768));

    // Connect WS viewer using WsTile so we validate exact frame dimensions (1280x720 -> 1024x768)
    let (mut ws, _) = connect_async(format!("ws://{addr}/ws/remote?token={token}"))
        .await
        .unwrap();
    ws.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::Hello {
            viewer_id: Some("disp-viewer".into()),
            device_name: Some("Display Tester".into()),
            os: Some(OsKind::Linux),
            supports_h264: true,
            supports_tile: true,
            supports_tile_moves: true,
            preferred_transport: Some(TransportMode::WsTile),
            audio_only: false,
        })
        .unwrap(),
    ))
    .await
    .unwrap();

    let mut initial_primary_ok = false;
    let mut initial_frame_1280x720 = false;
    for _ in 0..30 {
        let msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        match msg {
            TMsg::Text(txt) => {
                if let Ok(ControlMessage::SessionState { active_display, .. }) =
                    serde_json::from_str::<ControlMessage>(&txt)
                {
                    if active_display == "headless-1" {
                        initial_primary_ok = true;
                    }
                }
            }
            TMsg::Binary(bin) if bin.len() > 24 && bin[0] == TILE_DELTA_MAGIC => {
                let fb_w = u16::from_be_bytes([bin[10], bin[11]]);
                let fb_h = u16::from_be_bytes([bin[12], bin[13]]);
                if (fb_w, fb_h) == (1280, 720) {
                    initial_frame_1280x720 = true;
                }
            }
            _ => {}
        }
        if initial_primary_ok && initial_frame_1280x720 {
            break;
        }
    }
    assert!(
        initial_primary_ok,
        "initial SessionState should select primary headless-1"
    );
    assert!(initial_frame_1280x720, "initial frame should be 1280x720");

    // Pointer input on headless-1
    ws.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::Input(InputEvent::MouseMoveAbs {
            x: 0.25,
            y: 0.5,
            display_id: Some("headless-1".into()),
        }))
        .unwrap(),
    ))
    .await
    .unwrap();

    // Switch to headless-2
    ws.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::SelectDisplay {
            id: "headless-2".into(),
        })
        .unwrap(),
    ))
    .await
    .unwrap();

    let mut got_display_selected = false;
    let mut got_frame_1024x768 = false;
    for _ in 0..40 {
        let msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        match msg {
            TMsg::Text(txt) => {
                if let Ok(ControlMessage::DisplaySelected { id, width, height }) =
                    serde_json::from_str::<ControlMessage>(&txt)
                {
                    assert_eq!(id, "headless-2");
                    assert_eq!((width, height), (1024, 768));
                    got_display_selected = true;
                }
            }
            TMsg::Binary(bin) if bin.len() > 24 && bin[0] == TILE_DELTA_MAGIC => {
                let fb_w = u16::from_be_bytes([bin[10], bin[11]]);
                let fb_h = u16::from_be_bytes([bin[12], bin[13]]);
                if (fb_w, fb_h) == (1024, 768) {
                    got_frame_1024x768 = true;
                }
            }
            _ => {}
        }
        if got_display_selected && got_frame_1024x768 {
            break;
        }
    }
    assert!(
        got_display_selected,
        "expected DisplaySelected for headless-2"
    );
    assert!(got_frame_1024x768, "expected subsequent frames at 1024x768");

    // Pointer input on headless-2
    ws.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::Input(InputEvent::MouseMoveAbs {
            x: 0.5,
            y: 0.75,
            display_id: Some("headless-2".into()),
        }))
        .unwrap(),
    ))
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;

    {
        let evs = recorded_inputs.lock().unwrap();
        let mut seen_displays = HashSet::new();
        for ev in evs.iter() {
            if let InputEvent::MouseMoveAbs {
                display_id: Some(id),
                ..
            } = ev
            {
                seen_displays.insert(id.clone());
            }
        }
        assert!(seen_displays.contains("headless-1"));
        assert!(seen_displays.contains("headless-2"));
    }

    // Invalid SelectDisplay -> must emit DisplaysUpdated and continue streaming 1024x768 without freezing!
    ws.send(TMsg::Text(
        serde_json::to_string(&ControlMessage::SelectDisplay {
            id: "nonexistent".into(),
        })
        .unwrap(),
    ))
    .await
    .unwrap();

    let mut got_displays_updated = false;
    let mut frames_after_invalid = 0usize;
    for _ in 0..40 {
        let msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        match msg {
            TMsg::Text(txt) => {
                if let Ok(ControlMessage::DisplaysUpdated { displays: updated }) =
                    serde_json::from_str::<ControlMessage>(&txt)
                {
                    assert_eq!(updated.len(), 2);
                    got_displays_updated = true;
                }
            }
            TMsg::Binary(bin) if bin.len() > 24 && bin[0] == TILE_DELTA_MAGIC => {
                let fb_w = u16::from_be_bytes([bin[10], bin[11]]);
                let fb_h = u16::from_be_bytes([bin[12], bin[13]]);
                assert_eq!((fb_w, fb_h), (1024, 768));
                if got_displays_updated {
                    frames_after_invalid += 1;
                }
            }
            _ => {}
        }
        if got_displays_updated && frames_after_invalid >= 2 {
            break;
        }
    }
    assert!(
        got_displays_updated,
        "expected DisplaysUpdated on invalid display"
    );
    assert!(
        frames_after_invalid >= 2,
        "stream must keep flowing after invalid SelectDisplay, got {frames_after_invalid} frames"
    );

    let _ = ws.close(None).await;
}
