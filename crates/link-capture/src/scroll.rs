//! Finds what was scrolled up or down, so that it does not have to be sent again.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::parallel;
use crate::tiles::{Area, Pixels, TILE_SIZE};

/// Single rows repeat within a letter. So many together rarely do.
const BLOCK: usize = 8;
/// Fewer blocks that turn up again elsewhere could be chance.
const ENOUGH_BLOCKS: usize = 8;
/// It has to spare the viewers at least this many tiles.
const WORTH_TILES: i32 = 4;

/// `to` shows what began at the row `from` before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Move {
    pub to: Area,
    pub from: u32,
}

/// Copies a rectangle to another place in the same picture; both may overlap. All in bytes and rows.
pub fn copy_within(
    picture: &mut [u8],
    stride: usize,
    (from_x, from_y): (usize, usize),
    (to_x, to_y): (usize, usize),
    (width, height): (usize, usize),
) {
    let mut copy = |row: usize| {
        let from = (from_y + row) * stride + from_x;
        let to = (to_y + row) * stride + to_x;
        picture.copy_within(from..from + width, to);
    };
    // No row may be overwritten before it was copied.
    if from_y < to_y {
        (0..height).rev().for_each(&mut copy);
    } else {
        (0..height).for_each(&mut copy);
    }
}

/// Looks for one rectangle that was moved up or down. Not every pixel in it has to be right.
pub(crate) fn find(old: Pixels, new: Pixels, within: Area) -> Option<Move> {
    let strips: Vec<Area> = (0..within.width.div_ceil(TILE_SIZE))
        .map(|i| Area {
            x: within.x + i * TILE_SIZE,
            width: TILE_SIZE.min(within.width - i * TILE_SIZE),
            ..within
        })
        .collect();
    let strips = parallel::map(&strips, |area| Strip::new(old, new, *area));
    let by = distance(&strips, within.height as usize)?;
    let (columns, rows) = best_part(&strips, by, within.height as usize)?;

    let x = within.x + columns.start as u32 * TILE_SIZE;
    let mut found = Move {
        to: Area {
            x,
            y: within.y + rows.start as u32,
            width: (columns.len() as u32 * TILE_SIZE).min(within.x + within.width - x),
            height: rows.len() as u32,
        },
        from: (i64::from(within.y) + rows.start as i64 + by) as u32,
    };
    // Windows rarely begin and end where tiles do.
    let to = found.to;
    let left = TILE_SIZE.min(to.x - within.x);
    let right = TILE_SIZE.min(within.x + within.width - to.x - to.width);
    let beside = |x, width| {
        let to = Area { x, width, ..to };
        let from = Area {
            y: found.from,
            ..to
        };
        new.rows(to).zip(old.rows(from))
    };
    let left = beside(to.x - left, left).fold(left as usize, |most, (a, b)| {
        let (a, b) = (a.as_chunks::<4>().0, b.as_chunks::<4>().0);
        let same = a.iter().rev().zip(b.iter().rev()).take(most);
        same.take_while(|(a, b)| a == b).count()
    });
    let right = beside(to.x + to.width, right).fold(right as usize, |most, (a, b)| {
        let (a, b) = (a.as_chunks::<4>().0, b.as_chunks::<4>().0);
        let same = a.iter().zip(b).take(most);
        same.take_while(|(a, b)| a == b).count()
    });
    found.to.x -= left as u32;
    found.to.width += (left + right) as u32;
    Some(found)
}

/// A column of tiles. Every row of it as a number that is the same for the same pixels.
struct Strip {
    old: Vec<u64>,
    new: Vec<u64>,
    /// How far down the changed blocks were before, as far as that is certain.
    distances: Vec<i64>,
}

impl Strip {
    fn new(old: Pixels, new: Pixels, area: Area) -> Self {
        let old: Vec<u64> = old.rows(area).map(fingerprint).collect();
        let new: Vec<u64> = new.rows(area).map(fingerprint).collect();
        let blocks = |rows: &[u64]| -> Vec<u64> {
            let blocks = rows.windows(BLOCK);
            blocks
                .map(|b| b.iter().fold(0, |a, b| mix(a, *b)))
                .collect()
        };
        let (was, is) = (blocks(&old), blocks(&new));
        // Empty rows are everywhere. Only those blocks say something that were there once.
        let mut places = HashMap::<u64, Option<usize>, BuildHasherDefault<AsIs>>::default();
        places.reserve(was.len());
        for (y, block) in was.iter().enumerate() {
            places
                .entry(*block)
                .and_modify(|y| *y = None)
                .or_insert(Some(y));
        }
        let changed = (0..is.len()).filter(|&y| is[y] != was[y]);
        let distances = changed
            .filter_map(|y| Some((*places.get(&is[y])?)? as i64 - y as i64))
            .collect();
        Self {
            old,
            new,
            distances,
        }
    }

    /// Whether moving helps this row (1), damages it (-1), or makes no difference.
    fn gain(&self, y: usize, by: i64) -> i32 {
        let before = usize::try_from(y as i64 + by).ok();
        let right_after = before.and_then(|y| self.old.get(y)) == Some(&self.new[y]);
        let right_already = self.old[y] == self.new[y];
        i32::from(right_after) - i32::from(right_already)
    }
}

/// How far down most of what changed was before; negative if it was further up.
fn distance(strips: &[Strip], height: usize) -> Option<i64> {
    let mut votes = vec![0usize; height * 2];
    for distance in strips.iter().flat_map(|s| &s.distances) {
        votes[(distance + height as i64) as usize] += 1;
    }
    let (at, count) = (0..).zip(votes).max_by_key(|(_, count)| *count)?;
    (count >= ENOUGH_BLOCKS).then_some(at - height as i64)
}

/// The columns and rows where moving helps most.
fn best_part(
    strips: &[Strip],
    by: i64,
    height: usize,
) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let gains = parallel::map(strips, |strip| {
        (0..height).map(|y| strip.gain(y, by)).collect::<Vec<_>>()
    });
    let mut most = WORTH_TILES * TILE_SIZE as i32 - 1;
    let mut best = None;
    for first in 0..gains.len() {
        // The gain of each row in the columns from `first` to `last`.
        let mut row_gains = vec![0; height];
        for (last, gains) in gains.iter().enumerate().skip(first) {
            let (mut sum, mut start) = (0, 0);
            for (y, (row_gain, gain)) in row_gains.iter_mut().zip(gains).enumerate() {
                *row_gain += gain;
                if sum <= 0 {
                    (sum, start) = (0, y);
                }
                sum += *row_gain;
                if sum > most {
                    most = sum;
                    best = Some((first..last + 1, start..y + 1));
                }
            }
        }
    }
    best
}

fn mix(sum: u64, value: u64) -> u64 {
    (sum.rotate_left(5) ^ value).wrapping_mul(0x517c_c1b7_2722_0a95)
}

fn fingerprint(row: &[u8]) -> u64 {
    // Four at a time, because a multiplication has to wait for the one before.
    let (blocks, rest) = row.as_chunks::<32>();
    let mut sums = [0; 4];
    for block in blocks {
        for (sum, word) in sums.iter_mut().zip(block.as_chunks::<8>().0) {
            *sum = mix(*sum, u64::from_ne_bytes(*word));
        }
    }
    let rest = rest.as_chunks::<8>().0.iter();
    let sum = rest.fold(0, |sum, word| mix(sum, u64::from_ne_bytes(*word)));
    let sum = sums.iter().fold(sum, |a, b| mix(a, *b));
    sum ^ (sum >> 32)
}

/// For keys that are as good as random already.
#[derive(Default)]
struct AsIs(u64);

impl Hasher for AsIs {
    fn write(&mut self, bytes: &[u8]) {
        self.0 = fingerprint(bytes);
    }

    fn write_u64(&mut self, key: u64) {
        self.0 = key;
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 640;
    const HEIGHT: usize = 480;

    /// Lines of text in a window, between x 100 and 500 and y 50 and 400, on a striped desktop.
    fn screen(scrolled: i64) -> Vec<u8> {
        let mut data = vec![0; WIDTH * HEIGHT * 4];
        for (i, pixel) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % WIDTH, i / WIDTH);
            *pixel = if (100..500).contains(&x) && (50..400).contains(&y) {
                let line = y as i64 + scrolled;
                let letter = (x as i64 / 8 * 31 + line.div_euclid(20) * 17).rem_euclid(97);
                let ink = line.rem_euclid(20) < 12 && (letter >> (line.rem_euclid(20) / 2)) & 1 > 0;
                [if ink { 10 } else { 250 }; 4]
            } else {
                [(x / 40 * 16) as u8, (y / 40 * 16) as u8, 90, 255]
            };
        }
        data
    }

    fn pixels(data: &[u8]) -> Pixels<'_> {
        Pixels {
            data,
            stride: WIDTH * 4,
        }
    }

    const ALL: Area = Area {
        x: 0,
        y: 0,
        width: WIDTH as u32,
        height: HEIGHT as u32,
    };

    #[test]
    fn a_scrolled_window_is_found_exactly() {
        for by in [1i64, 7, 40, 130, -3, -60] {
            let (old, new) = (screen(1000), screen(1000 + by));
            let found = find(pixels(&old), pixels(&new), ALL).expect("it was scrolled");
            assert_eq!(i64::from(found.from) - i64::from(found.to.y), by);
            assert!(found.to.x <= 100 && found.to.x + found.to.width >= 500);
            // Up to the empty rows between two lines.
            let height = 350 - by.unsigned_abs() as u32;
            assert!(found.to.height + 24 >= height && found.to.height <= height + 24);
        }
    }

    #[test]
    fn what_covers_the_window_does_not_matter() {
        let (mut old, mut new) = (screen(0), screen(24));
        // The pointer, which stays, and a small video.
        for (data, color) in [(&mut old, 60), (&mut new, 200)] {
            for y in 200..220 {
                data[(y * WIDTH + 300) * 4..][..80].fill(77);
                data[(y * WIDTH + 400) * 4..][..160].fill(color);
            }
        }
        let found = find(pixels(&old), pixels(&new), ALL).expect("it was scrolled");
        assert_eq!(found.from - found.to.y, 24);
        assert!(found.to.width >= 380 && found.to.height >= 300, "{found:?}");
    }

    #[test]
    fn other_changes_are_no_scrolling() {
        let (old, mut new) = (screen(0), screen(0));
        assert_eq!(find(pixels(&old), pixels(&new), ALL), None);
        for (i, byte) in new.iter_mut().enumerate() {
            *byte ^= (i * i / 7) as u8 & 31;
        }
        assert_eq!(find(pixels(&old), pixels(&new), ALL), None);
        // Another page of the same text.
        let new = screen(7777);
        if let Some(found) = find(pixels(&old), pixels(&new), ALL) {
            assert!(found.to.height < 350);
        }
    }
}
