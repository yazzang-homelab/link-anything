//! The description of colors in H.264 streams. Without one, players guess how to turn the picture back
//! into RGB, and a wrong guess shows: green becomes darker, red turns orange.

use crate::encoder::extract_annex_b_nalus;

/// `matrix_coefficients` for the conversion of [`crate::encoder`].
pub const BT709: u8 = 1;
/// The value for "not specified".
const UNKNOWN: u8 = 2;

const SPS: u8 = 7;

/// The matrix that `stream` was converted with. `None` if it does not start a new sequence.
pub fn color_matrix(stream: &[u8]) -> Option<u8> {
    let sps = extract_annex_b_nalus(stream)
        .into_iter()
        .map(|nalu| split_start_code(nalu).1)
        .find(|nalu| nal_type(nalu) == SPS)?;
    let matrix = find_vui(&unescape(&sps[1..])).and_then(|vui| vui.matrix);
    Some(matrix.unwrap_or(UNKNOWN))
}

/// Writes into a sequence parameter set (with start code) that the picture is sRGB, converted with
/// BT.709 to the limited range. Returns `None` for all other units and what cannot be read.
pub(crate) fn describe_colors(nalu: &[u8]) -> Option<Vec<u8>> {
    let (start_code, nalu) = split_start_code(nalu);
    if nal_type(nalu) != SPS {
        return None;
    }
    let sps = unescape(&nalu[1..]);
    let vui = find_vui(&sps)?;
    let end = position_of_stop_bit(&sps)?;

    let mut out = BitWriter::default();
    out.copy(&sps, 0..vui.flag_at);
    out.bits(1, 1);
    match &vui.colors {
        Some(colors) => out.copy(&sps, vui.flag_at + 1..colors.start),
        // Neither an aspect ratio nor overscan.
        None => out.bits(0, 2),
    }
    out.bits(1, 1);
    out.bits(5, 3); // Unspecified video format
    out.bits(0, 1); // Limited range
    out.bits(1, 1); // With a description:
    out.bits(1, 8); // the primaries of sRGB,
    out.bits(13, 8); // its transfer function,
    out.bits(BT709.into(), 8); // and the matrix.
    match &vui.colors {
        Some(colors) => out.copy(&sps, colors.end..end),
        // No chroma location, timing, HRD parameters (two kinds), picture structure and restrictions.
        None => out.bits(0, 6),
    }
    let mut unit = start_code.to_vec();
    unit.push(nalu[0]);
    unit.extend(escape(&out.finish()));
    Some(unit)
}

fn split_start_code(nalu: &[u8]) -> (&[u8], &[u8]) {
    nalu.split_at(if nalu.starts_with(&[0, 0, 0, 1]) {
        4
    } else {
        nalu.len().min(3)
    })
}

fn nal_type(nalu: &[u8]) -> u8 {
    nalu.first().map_or(0, |header| header & 0x1F)
}

/// The part of a sequence parameter set that says how to show the picture.
struct Vui {
    /// Position of the bit that says whether there is one.
    flag_at: usize,
    /// The bits about colors, if there is one.
    colors: Option<std::ops::Range<usize>>,
    matrix: Option<u8>,
}

fn find_vui(sps: &[u8]) -> Option<Vui> {
    const WITH_CHROMA_FORMAT: [u32; 13] =
        [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135];
    let mut r = BitReader { data: sps, at: 0 };
    let profile = r.bits(8)?;
    r.bits(16)?; // Constraints and level
    r.number()?; // Id
    if WITH_CHROMA_FORMAT.contains(&profile) {
        if r.number()? == 3 {
            r.bits(1)?;
        }
        r.number()?; // Bit depths
        r.number()?;
        r.bits(1)?;
        if r.bits(1)? == 1 {
            return None; // Scaling matrices. No encoder in use here has them.
        }
    }
    r.number()?; // Frame numbers
    match r.number()? {
        0 => {
            r.number()?;
        }
        1 => {
            r.bits(1)?;
            r.number()?;
            r.number()?;
            for _ in 0..r.number()? {
                r.number()?;
            }
        }
        _ => {}
    }
    r.number()?; // Reference frames
    r.bits(1)?;
    r.number()?; // Width and height
    r.number()?;
    if r.bits(1)? == 0 {
        r.bits(1)?; // Interlaced
    }
    r.bits(1)?;
    if r.bits(1)? == 1 {
        for _ in 0..4 {
            r.number()?; // Cropping
        }
    }

    let flag_at = r.at;
    if r.bits(1)? == 0 {
        return Some(Vui {
            flag_at,
            colors: None,
            matrix: None,
        });
    }
    const CUSTOM_ASPECT_RATIO: u32 = 255;
    if r.bits(1)? == 1 && r.bits(8)? == CUSTOM_ASPECT_RATIO {
        r.bits(32)?;
    }
    if r.bits(1)? == 1 {
        r.bits(1)?; // Overscan
    }
    let start = r.at;
    let mut matrix = None;
    if r.bits(1)? == 1 {
        r.bits(4)?; // Format and range
        if r.bits(1)? == 1 {
            r.bits(16)?; // Primaries and transfer function
            matrix = Some(r.bits(8)? as u8);
        }
    }
    Some(Vui {
        flag_at,
        colors: Some(start..r.at),
        matrix,
    })
}

/// The data ends with a 1 and zeros up to the next byte.
fn position_of_stop_bit(data: &[u8]) -> Option<usize> {
    let last = data.iter().rposition(|&byte| byte != 0)?;
    Some(last * 8 + 7 - data[last].trailing_zeros() as usize)
}

/// Removes the 3 that follows two zeros so that the data never looks like a start code.
fn unescape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut zeros = 0;
    for &byte in data {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

fn escape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 4);
    let mut zeros = 0;
    for &byte in data {
        if zeros >= 2 && byte <= 3 {
            out.push(3);
            zeros = 0;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

struct BitReader<'a> {
    data: &'a [u8],
    at: usize,
}

impl BitReader<'_> {
    fn bits(&mut self, count: u32) -> Option<u32> {
        let mut value = 0;
        for _ in 0..count {
            let byte = *self.data.get(self.at / 8)?;
            value = value << 1 | u32::from(byte >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        Some(value)
    }

    /// An Exp-Golomb code: as many zeros as there are bits after the first 1.
    fn number(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bits(1)? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1 << zeros) - 1 + self.bits(zeros)?)
    }
}

#[derive(Default)]
struct BitWriter {
    data: Vec<u8>,
    length: usize,
}

impl BitWriter {
    /// Appends the lowest `count` bits.
    fn bits(&mut self, value: u32, count: u32) {
        for i in (0..count).rev() {
            if self.length.is_multiple_of(8) {
                self.data.push(0);
            }
            let bit = (value >> i & 1) as u8;
            self.data[self.length / 8] |= bit << (7 - self.length % 8);
            self.length += 1;
        }
    }

    fn copy(&mut self, from: &[u8], bits: std::ops::Range<usize>) {
        for at in bits {
            self.bits((from[at / 8] >> (7 - at % 8)).into(), 1);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        self.bits(1, 1);
        self.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1920x1080, baseline, from x264 without any information about colors but with frame timing.
    const WITH_TIMING: [u8; 27] = [
        0, 0, 0, 1, 0x67, 0x42, 0xC0, 0x28, 0xDA, 0x01, 0xE0, 0x08, 0x9F, 0x96, 0x10, 0x00, 0x00,
        0x03, 0x00, 0x10, 0x00, 0x00, 0x03, 0x03, 0xC0, 0xF1, 0x83,
    ];

    /// The smallest set: 128x128, baseline, nothing about how to show it.
    fn without_vui() -> Vec<u8> {
        let mut w = BitWriter::default();
        w.bits(66, 8);
        w.bits(0xC0, 8);
        w.bits(30, 8);
        // Id 0, 16 frame numbers, order type 2, one reference frame, no gaps.
        for (value, count) in [(1, 1), (1, 1), (3, 3), (2, 3), (0, 1)] {
            w.bits(value, count);
        }
        // 8x8 macroblocks, whole frames, no cropping, no VUI.
        for (value, count) in [(8, 7), (8, 7), (1, 1), (1, 1), (0, 1), (0, 1)] {
            w.bits(value, count);
        }
        [&[0, 0, 1, 0x67][..], &escape(&w.finish())].concat()
    }

    fn payload(nalu: &[u8]) -> Vec<u8> {
        unescape(&split_start_code(nalu).1[1..])
    }

    #[test]
    fn colors_are_described_and_everything_else_stays() {
        for sps in [WITH_TIMING.to_vec(), without_vui()] {
            assert_eq!(color_matrix(&sps), Some(UNKNOWN));
            let described = describe_colors(&sps).expect("readable");
            assert_eq!(color_matrix(&described), Some(BT709));
            assert_eq!(split_start_code(&described).0, split_start_code(&sps).0);
            // Doing it again changes nothing.
            assert_eq!(describe_colors(&described).as_ref(), Some(&described));

            let (old, new) = (payload(&sps), payload(&described));
            let (a, b) = (find_vui(&old).unwrap(), find_vui(&new).unwrap());
            assert_eq!(a.flag_at, b.flag_at);
            let bits = |data: &[u8], range: std::ops::Range<usize>| {
                let mut w = BitWriter::default();
                w.copy(data, range);
                (w.length, w.data)
            };
            assert_eq!(bits(&old, 0..a.flag_at), bits(&new, 0..b.flag_at));
            if let Some(colors) = a.colors {
                let tail =
                    |data: &[u8], from| bits(data, from..position_of_stop_bit(data).unwrap());
                assert_eq!(tail(&old, colors.end), tail(&new, b.colors.unwrap().end));
            }
        }
    }

    #[test]
    fn other_and_damaged_units_are_left_alone() {
        assert_eq!(describe_colors(&[0, 0, 1, 0x68, 0xCE, 0x3C, 0x80]), None);
        assert_eq!(color_matrix(&[0, 0, 1, 0x65, 1, 2, 3]), None);
        let whole = WITH_TIMING;
        for length in 0..whole.len() {
            // Must not panic. A cut one may still have all that matters.
            let _ = describe_colors(&whole[..length]);
            let _ = color_matrix(&whole[..length]);
        }
    }

    #[test]
    fn escaping_is_undone() {
        let data = [0, 0, 0, 0, 0, 1, 0, 0, 2, 0, 0, 3, 7, 0, 0];
        let escaped = escape(&data);
        assert!(!escaped.windows(3).any(|w| w[..2] == [0, 0] && w[2] < 3));
        assert_eq!(unescape(&escaped), data);
    }
}
