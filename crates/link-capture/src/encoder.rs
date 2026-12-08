use std::io::Cursor;
use std::process::Command;

use image::codecs::jpeg::JpegEncoder as ImgJpegEncoder;
use image::{ColorType, ImageEncoder};
use openh264::encoder::{Encoder, EncoderConfig, RateControlMode, SpsPpsStrategy, UsageType};
use openh264::formats::{YUVBuffer, YUVSource};
use openh264::OpenH264API;

use crate::{CaptureError, PixelFormat, RawFrame};

/// Encodes raw frames into H.264 Annex-B NALUs for WebRTC.
pub struct OpenH264Encoder {
    encoder: Encoder,
    bitrate_bps: u32,
    max_fps: f32,
    max_edge: u32,
    yuv_scratch: Option<YUVBuffer>,
    force_next_idr: bool,
}

impl OpenH264Encoder {
    pub fn new(bitrate_kbps: u32, max_fps: u32, max_edge: u32) -> Result<Self, CaptureError> {
        let bitrate_bps = bitrate_kbps.clamp(250, 25_000) * 1000;
        let encoder = Self::build_encoder(bitrate_bps, max_fps as f32)?;
        Ok(Self {
            encoder,
            bitrate_bps,
            max_fps: max_fps.clamp(5, 60) as f32,
            max_edge: max_edge.clamp(320, 3840),
            yuv_scratch: None,
            force_next_idr: true,
        })
    }

    fn build_encoder(bitrate_bps: u32, max_fps: f32) -> Result<Encoder, CaptureError> {
        let config = EncoderConfig::new()
            .set_bitrate_bps(bitrate_bps)
            .max_frame_rate(max_fps)
            .usage_type(UsageType::ScreenContentRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .sps_pps_strategy(SpsPpsStrategy::ConstantId)
            .enable_skip_frame(false)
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
        self.max_edge = max_edge.clamp(320, 3840);
        if new_bps != self.bitrate_bps || (new_fps - self.max_fps).abs() > 0.1 {
            self.bitrate_bps = new_bps;
            self.max_fps = new_fps;
            self.encoder = Self::build_encoder(new_bps, new_fps)?;
            self.force_next_idr = true;
        }
        Ok(())
    }

    pub fn force_keyframe(&mut self) {
        self.force_next_idr = true;
        self.encoder.force_intra_frame();
    }

    /// Encodes a `RawFrame` into H.264 Annex-B bytes and returns `(h264_bytes, out_width, out_height)`.
    pub fn encode(&mut self, frame: &RawFrame) -> Result<(Vec<u8>, u32, u32), CaptureError> {
        if frame.width < 2 || frame.height < 2 {
            return Err(CaptureError::Encoder("frame too small".into()));
        }

        let (target_w, target_h) = scaled_even_dimensions(frame.width, frame.height, self.max_edge);
        let yuv = match &mut self.yuv_scratch {
            Some(buf) if buf.dimensions() == (target_w as usize, target_h as usize) => buf,
            slot => {
                *slot = Some(YUVBuffer::new(target_w as usize, target_h as usize));
                slot.as_mut().expect("just inserted")
            }
        };

        fill_yuv_from_frame(frame, target_w, target_h, yuv);

        if self.force_next_idr {
            self.encoder.force_intra_frame();
            self.force_next_idr = false;
        }

        let bitstream = self
            .encoder
            .encode(yuv)
            .map_err(|e| CaptureError::Encoder(e.to_string()))?;
        Ok((bitstream.to_vec(), target_w, target_h))
    }
}

/// Adaptive JPEG encoder used for WebSocket fallback streaming and thumbnails.
pub struct JpegEncoder {
    quality: u8,
    max_edge: u32,
    rgb_scratch: Vec<u8>,
}

impl JpegEncoder {
    pub fn new(quality: u8, max_edge: u32) -> Self {
        Self {
            quality: quality.clamp(25, 95),
            max_edge: max_edge.clamp(240, 3840),
            rgb_scratch: Vec::new(),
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
        let needed = (target_w * target_h * 3) as usize;
        self.rgb_scratch.resize(needed, 0);

        let stride = frame.stride.max(frame.width * 4) as usize;
        let is_bgra = frame.format == PixelFormat::Bgra;

        for dy in 0..target_h as usize {
            let sy = (dy * frame.height as usize) / target_h as usize;
            let row_off = sy * stride;
            for dx in 0..target_w as usize {
                let sx = (dx * frame.width as usize) / target_w as usize;
                let p = row_off + sx * 4;
                if p + 3 < frame.data.len() {
                    let (r, g, b) = if is_bgra {
                        (frame.data[p + 2], frame.data[p + 1], frame.data[p])
                    } else {
                        (frame.data[p], frame.data[p + 1], frame.data[p + 2])
                    };
                    let out = (dy * target_w as usize + dx) * 3;
                    self.rgb_scratch[out] = r;
                    self.rgb_scratch[out + 1] = g;
                    self.rgb_scratch[out + 2] = b;
                }
            }
        }

        let mut jpeg = Cursor::new(Vec::with_capacity(needed / 8));
        ImgJpegEncoder::new_with_quality(&mut jpeg, self.quality)
            .write_image(
                &self.rgb_scratch,
                target_w,
                target_h,
                ColorType::Rgb8.into(),
            )
            .map_err(|e| CaptureError::Encoder(e.to_string()))?;

        Ok((jpeg.into_inner(), target_w, target_h))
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

/// Converts BGRA/RGBA frame (with nearest-neighbor scaling when needed) directly into I420 `YUVBuffer`.
fn fill_yuv_from_frame(frame: &RawFrame, dst_w: u32, dst_h: u32, yuv: &mut YUVBuffer) {
    let w = dst_w as usize;
    let h = dst_h as usize;
    let stride = frame.stride.max(frame.width * 4) as usize;
    let is_bgra = frame.format == PixelFormat::Bgra;
    let src_w = frame.width as usize;
    let src_h = frame.height as usize;

    // Build contiguous Y, U, V slice in a temporary vec, then load via YUVBuffer::from_vec.
    let y_len = w * h;
    let uv_len = y_len / 4;
    let mut raw = vec![0u8; y_len + uv_len * 2];
    let (y_plane, uv_planes) = raw.split_at_mut(y_len);
    let (u_plane, v_plane) = uv_planes.split_at_mut(uv_len);

    for dy in 0..h {
        let sy = (dy * src_h) / h;
        let row_off = sy * stride;
        let y_row = dy * w;
        for dx in 0..w {
            let sx = (dx * src_w) / w;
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

            let y_val = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
            y_plane[y_row + dx] = y_val.clamp(0, 255) as u8;

            if (dy & 1) == 0 && (dx & 1) == 0 {
                let u_val = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
                let v_val = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
                let uv_idx = (dy / 2) * (w / 2) + (dx / 2);
                u_plane[uv_idx] = u_val.clamp(0, 255) as u8;
                v_plane[uv_idx] = v_val.clamp(0, 255) as u8;
            }
        }
    }

    *yuv = YUVBuffer::from_vec(raw, w, h);
}

/// Probes `ffmpeg` availability and hardware video encoders supported on this host.
pub fn probe_ffmpeg_and_hw_encoders() -> (bool, Vec<String>) {
    let ok = Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        return (false, Vec::new());
    }

    let mut hw = Vec::new();
    if let Ok(out) = Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        for candidate in [
            "h264_vaapi",
            "h264_nvenc",
            "h264_qsv",
            "h264_videotoolbox",
            "h264_mf",
            "hevc_vaapi",
            "hevc_nvenc",
            "hevc_videotoolbox",
        ] {
            if text.contains(candidate) {
                hw.push(candidate.to_string());
            }
        }
    }
    (true, hw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headless::HeadlessCapturer;
    use crate::ScreenCapturer;

    #[test]
    fn openh264_encodes_headless_frame_to_annex_b() {
        let mut cap = HeadlessCapturer::default();
        let frame = cap.capture_frame(None).expect("headless capture");
        let mut enc = OpenH264Encoder::new(2000, 30, 1280).expect("create encoder");
        let (bytes, w, h) = enc.encode(&frame).expect("encode frame");
        assert_eq!((w, h), (1280, 720));
        assert!(!bytes.is_empty());
        // H.264 Annex-B starts with 0x00 00 00 01 or 0x00 00 01 start code.
        assert!(
            bytes.starts_with(&[0, 0, 0, 1]) || bytes.starts_with(&[0, 0, 1]),
            "expected Annex-B start code"
        );
    }

    #[test]
    fn jpeg_encoder_produces_valid_jpeg_with_scaling() {
        let mut cap = HeadlessCapturer::default();
        let frame = cap.capture_frame(None).expect("headless capture");
        let mut enc = JpegEncoder::new(75, 640);
        let (bytes, w, h) = enc.encode(&frame).expect("encode jpeg");
        assert_eq!((w, h), (640, 360));
        assert!(bytes.starts_with(&[0xFF, 0xD8]));
        assert!(bytes.ends_with(&[0xFF, 0xD9]));
    }
}
