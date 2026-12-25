//! Makes a picture smaller by averaging, so that text and thin lines stay readable.

use crate::parallel;
use crate::{CaptureError, RawFrame};

/// Rows that one thread works on.
const BAND: usize = 64;

/// The source pixels that make up one pixel of the result, with weights that add up to 256.
struct Taps {
    first: usize,
    weights: Vec<u16>,
}

fn taps(from: usize, to: usize) -> Vec<Taps> {
    (0..to)
        .map(|i| {
            // In units of 1/`to` of a source pixel.
            let (start, end) = (i * from, (i + 1) * from);
            let (first, last) = (start / to, (end - 1) / to);
            let mut before = 0;
            let weights = (first..=last)
                .map(|pixel| {
                    let covered = ((pixel + 1) * to).min(end) - start;
                    let sum = (covered * 256 + from / 2) / from;
                    let weight = (sum - before) as u16;
                    before = sum;
                    weight
                })
                .collect();
            Taps { first, weights }
        })
        .collect()
}

/// Makes `small` a copy of `frame` with this size, which must not be larger than that of `frame`.
pub fn shrink(
    frame: &RawFrame,
    (width, height): (u32, u32),
    small: &mut RawFrame,
) -> Result<(), CaptureError> {
    let (w, h) = (width as usize, height as usize);
    let (src_w, src_h) = (frame.width as usize, frame.height as usize);
    let stride = (frame.stride as usize).max(src_w * 4);
    if w == 0 || h == 0 || w > src_w || h > src_h {
        return Err(CaptureError::Encoder("invalid size".into()));
    }
    if frame.data.len() < (src_h - 1) * stride + src_w * 4 {
        return Err(CaptureError::Encoder("truncated frame buffer".into()));
    }
    small.width = width;
    small.height = height;
    small.stride = width * 4;
    small.format = frame.format;
    small.timestamp_ms = frame.timestamp_ms;
    small.data.resize(w * h * 4, 0);
    let bands = small.data.chunks_mut(BAND * w * 4).enumerate();
    let mut bands: Vec<(usize, &mut [u8])> = bands.collect();

    // Encoders want even sizes. Leaving out the last column or row keeps everything else sharp.
    if src_w - w <= 1 && src_h - h <= 1 {
        parallel::for_each(&mut bands, |(band, rows)| {
            for (i, row) in rows.chunks_exact_mut(w * 4).enumerate() {
                let at = (*band * BAND + i) * stride;
                row.copy_from_slice(&frame.data[at..at + w * 4]);
            }
        });
        return Ok(());
    }

    let (across, down) = (taps(src_w, w), taps(src_h, h));
    parallel::for_each(&mut bands, |(band, rows)| {
        let mut sums = vec![0u16; src_w * 4];
        for (row, tap) in rows.chunks_exact_mut(w * 4).zip(&down[*band * BAND..]) {
            sums.fill(128);
            for (i, &weight) in tap.weights.iter().enumerate() {
                let at = (tap.first + i) * stride;
                for (sum, &value) in sums.iter_mut().zip(&frame.data[at..at + src_w * 4]) {
                    *sum += u16::from(value) * weight;
                }
            }
            for (pixel, tap) in row.as_chunks_mut::<4>().0.iter_mut().zip(&across) {
                let mut sum = [128u16; 4];
                let source = sums[tap.first * 4..].as_chunks::<4>().0;
                for (value, &weight) in source.iter().zip(&tap.weights) {
                    for c in 0..4 {
                        sum[c] += (value[c] >> 8) * weight;
                    }
                }
                *pixel = sum.map(|s| (s >> 8) as u8);
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PixelFormat;

    fn frame(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> RawFrame {
        let stride = width * 4 + 12;
        let mut data = vec![7u8; (stride * height) as usize];
        for y in 0..height {
            for x in 0..width {
                let at = (y * stride + x * 4) as usize;
                data[at..at + 4].copy_from_slice(&pixel(x, y));
            }
        }
        RawFrame {
            width,
            height,
            stride,
            format: PixelFormat::Bgra,
            data,
            timestamp_ms: 0,
        }
    }

    #[test]
    fn weights_add_up_and_cover_every_pixel_once() {
        for (from, to) in [
            (2880, 1920),
            (1800, 1200),
            (3840, 1920),
            (1367, 1024),
            (5, 3),
        ] {
            let all = taps(from, to);
            for tap in &all {
                assert_eq!(tap.weights.iter().sum::<u16>(), 256, "{from} to {to}");
            }
            assert_eq!(all[0].first, 0);
            let last = all.last().unwrap();
            assert_eq!(last.first + last.weights.len(), from);
        }
    }

    #[test]
    fn plain_colors_stay_exact() {
        let source = frame(300, 200, |_, _| [255, 3, 128, 255]);
        let mut small = RawFrame::default();
        shrink(&source, (200, 134), &mut small).unwrap();
        assert_eq!((small.width, small.height, small.stride), (200, 134, 800));
        assert_eq!(small.data.len(), 200 * 134 * 4);
        let pixels = small.data.as_chunks::<4>().0;
        assert!(pixels.iter().all(|p| *p == [255, 3, 128, 255]));
    }

    #[test]
    fn no_line_disappears() {
        // Picking single pixels would skip every third line.
        let source = frame(288, 180, |x, _| if x % 6 == 2 { [0; 4] } else { [255; 4] });
        let mut small = RawFrame::default();
        shrink(&source, (192, 120), &mut small).unwrap();
        let row = &small.data[..192 * 4];
        let dark = row.as_chunks::<4>().0.iter().filter(|p| p[0] < 100).count();
        assert_eq!(dark, 288 / 6);
    }

    #[test]
    fn an_odd_size_is_cut_and_not_blurred() {
        let source = frame(101, 51, |x, y| [x as u8, y as u8, (x * y) as u8, 255]);
        let mut small = RawFrame::default();
        shrink(&source, (100, 50), &mut small).unwrap();
        for y in 0..50u32 {
            for x in 0..100u32 {
                let at = ((y * 100 + x) * 4) as usize;
                assert_eq!(
                    small.data[at..at + 4],
                    [x as u8, y as u8, (x * y) as u8, 255]
                );
            }
        }
        let mut short = source;
        short.data.truncate(1000);
        assert!(shrink(&short, (100, 50), &mut small).is_err());
    }
}
