//! Displays that stand on their side or upside down. Windows delivers their picture the way the
//! panel is wired, so it has to be turned.

use crate::DirtyRect;

/// How far a picture has to be turned clockwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Rotation {
    #[default]
    None,
    By90,
    By180,
    By270,
}

impl Rotation {
    /// The size of a picture after turning it.
    pub(crate) fn size(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Self::None | Self::By180 => (width, height),
            Self::By90 | Self::By270 => (height, width),
        }
    }

    /// Where a part of a picture is after turning the picture, which was `width` x `height` before.
    pub(crate) fn rect(self, rect: DirtyRect, width: u32, height: u32) -> DirtyRect {
        let right = width - rect.x - rect.width;
        let bottom = height - rect.y - rect.height;
        let (x, y) = match self {
            Self::None => (rect.x, rect.y),
            Self::By90 => (bottom, rect.x),
            Self::By180 => (right, bottom),
            Self::By270 => (rect.y, right),
        };
        let (width, height) = self.size(rect.width, rect.height);
        DirtyRect {
            x,
            y,
            width,
            height,
        }
    }

    /// Copies a picture with four bytes per pixel and turns it. The rows of `from` begin every
    /// `stride` bytes, those of `to` follow each other directly. Does nothing if one is too short.
    pub(crate) fn copy(
        self,
        from: &[u8],
        stride: usize,
        width: usize,
        height: usize,
        to: &mut [u8],
    ) {
        let row = width * 4;
        if row == 0
            || height == 0
            || stride < row
            || from.len() < stride * (height - 1) + row
            || to.len() < row * height
        {
            return;
        }
        if self == Self::None {
            for (to, from) in to.chunks_exact_mut(row).zip(from.chunks(stride)) {
                to.copy_from_slice(&from[..row]);
            }
            return;
        }
        // Where the first pixel goes, and how far the next one in a row and in a column is from it.
        let (w, h) = (width as isize, height as isize);
        let (first, right, down) = match self {
            Self::None => (0, 1, w),
            Self::By90 => (h - 1, h, -1),
            Self::By180 => (w * h - 1, -1, -w),
            Self::By270 => ((w - 1) * h, -h, 1),
        };
        let to = to.as_chunks_mut::<4>().0;
        // In squares, because walking along whole columns is slow.
        const SQUARE: usize = 32;
        for top in (0..height).step_by(SQUARE) {
            for left in (0..width).step_by(SQUARE) {
                let end = (left + SQUARE).min(width);
                for y in top..(top + SQUARE).min(height) {
                    let pixels = &from[y * stride..][left * 4..end * 4];
                    let mut at = first + left as isize * right + y as isize * down;
                    for pixel in pixels.as_chunks::<4>().0 {
                        to[at as usize] = *pixel;
                        at += right;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Rotation; 4] = [
        Rotation::None,
        Rotation::By90,
        Rotation::By180,
        Rotation::By270,
    ];

    /// A picture with the number of the pixel in every pixel, and some bytes between the rows.
    fn picture(width: usize, height: usize, stride: usize) -> Vec<u8> {
        let mut data = vec![0xEE; stride * height];
        for y in 0..height {
            for x in 0..width {
                let number = (y * width + x) as u32;
                data[y * stride + x * 4..][..4].copy_from_slice(&number.to_le_bytes());
            }
        }
        data
    }

    fn turned(rotation: Rotation, width: usize, height: usize) -> Vec<u32> {
        let stride = width * 4 + 12;
        let mut out = vec![0; width * height * 4];
        rotation.copy(
            &picture(width, height, stride),
            stride,
            width,
            height,
            &mut out,
        );
        out.chunks(4)
            .map(|p| u32::from_le_bytes(p.try_into().unwrap()))
            .collect()
    }

    #[test]
    fn turns_clockwise() {
        // 0 1 2
        // 3 4 5
        assert_eq!(turned(Rotation::None, 3, 2), [0, 1, 2, 3, 4, 5]);
        assert_eq!(turned(Rotation::By90, 3, 2), [3, 0, 4, 1, 5, 2]);
        assert_eq!(turned(Rotation::By180, 3, 2), [5, 4, 3, 2, 1, 0]);
        assert_eq!(turned(Rotation::By270, 3, 2), [2, 5, 1, 4, 0, 3]);
    }

    #[test]
    fn changed_parts_are_where_their_pixels_went() {
        // Larger than a square, and not a multiple of it.
        let (width, height) = (75, 41);
        let part = DirtyRect {
            x: 33,
            y: 5,
            width: 20,
            height: 30,
        };
        for rotation in ALL {
            let out = turned(rotation, width, height);
            let (out_width, _) = rotation.size(width as u32, height as u32);
            let to = rotation.rect(part, width as u32, height as u32);
            let mut inside: Vec<u32> = (to.y..to.y + to.height)
                .flat_map(|y| (to.x..to.x + to.width).map(move |x| y * out_width + x))
                .map(|at| out[at as usize])
                .collect();
            inside.sort();
            let expected: Vec<u32> = (part.y..part.y + part.height)
                .flat_map(|y| (part.x..part.x + part.width).map(move |x| y * width as u32 + x))
                .collect();
            assert_eq!(inside, expected, "{rotation:?}");
        }
    }

    #[test]
    fn short_buffers_are_left_alone() {
        for rotation in ALL {
            let mut out = vec![7; 24];
            rotation.copy(&[1; 20], 12, 3, 2, &mut out);
            rotation.copy(&[1; 24], 8, 3, 2, &mut out);
            rotation.copy(&[1; 24], 12, 3, 2, &mut out[..20]);
            rotation.copy(&[], 0, 0, 0, &mut out);
            assert_eq!(out, [7; 24]);
        }
    }
}
