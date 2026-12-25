//! Pictures as tiles, for viewers that cannot play H.264. Above all these are browsers on `http://`.
//!
//! Text and windows are sent as PNG, without loss. That makes photos and videos far too large, so
//! those are sent as JPEG: small while they move, and again in good quality once they stay still.
//! What was scrolled is not sent again; the viewers move it themselves.

use std::time::{Duration, Instant};

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::ImageEncoder;
use jpeg_encoder::SamplingFactor;

use crate::encoder::scaled_even_dimensions;
use crate::scroll::{self, Move};
use crate::{parallel, scale, CaptureError, DirtyRect, PixelFormat, RawFrame};

/// Wire packet magic for `0x04` Dirty-Tile Delta Frame.
pub const TILE_DELTA_MAGIC: u8 = 0x04;
pub const TILE_FLAG_FULL_FRAME_RESET: u8 = 0x01;
pub const TILE_CODEC_RAW_RGBA: u8 = 0;
pub const TILE_CODEC_PNG: u8 = 1;
pub const TILE_CODEC_JPEG: u8 = 2;
/// Not a picture, but where to copy it from: the column and the row, each as `u16`.
pub const TILE_CODEC_MOVE: u8 = 3;
pub const TILE_SIZE: u32 = 64;

/// With more than this share of the tiles changed, the whole picture is sent. Viewers may then skip
/// older ones that they have not painted yet.
const WHOLE_PICTURE_PERCENT: usize = 60;
/// With fewer changed tiles, it is not worth looking for what was scrolled.
const SCROLLED_TILES: usize = 8;
/// Joined tiles are at most this many rows high, so that several threads can share the work.
const ROWS_PER_AREA: u32 = 2;
/// Photos with no more pixels than this are sent in good quality right away.
const SMALL_PHOTO: usize = 16 * (TILE_SIZE * TILE_SIZE) as usize;
const GOOD_JPEG: u8 = 92;
/// How long a photo has to stay still until it is sent in good quality.
const STILL_AFTER: Duration = Duration::from_millis(200);

/// Result of encoding a frame with `TileDeltaEncoder`.
#[derive(Debug, Clone)]
pub struct EncodedTileFrame {
    pub packet: Vec<u8>,
    pub seq: u32,
    /// The same as `seq` if this packet only makes the picture better. No later packet needs it.
    pub base_seq: u32,
    pub width: u32,
    pub height: u32,
    pub tile_count: u16,
    pub full_frame_reset: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Coding {
    Png,
    RoughJpeg(u8),
    GoodJpeg,
}

/// What a tile looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Content {
    Text,
    /// Perhaps the edge of a photo or a video.
    Unclear,
    Photo,
}

/// The quality of photos while they move. A short movement looks the way the viewer chose. A video that
/// goes on would take many times the data of H.264, so its quality falls until it fits the data rate.
struct MovingPhotos {
    best: f32,
    quality: f32,
    /// Bytes per second that a video may take.
    goal: f32,
    /// Bytes per second lately.
    rate: f32,
    last: Instant,
}

impl MovingPhotos {
    /// The quality never falls below this share of the best one.
    const LOWEST: f32 = 0.55;
    /// How much the quality changes at most, per second.
    const FASTEST: f32 = 30.0;
    /// How much it changes per second, times how far `rate` is from `goal`. With more, it swings.
    const GAIN: f32 = 75.0;
    /// The time in seconds that `rate` looks back.
    const LATELY: f32 = 0.3;
    /// What moves after such a pause is something new.
    const PAUSE: Duration = Duration::from_secs(1);

    fn new(best: u8) -> Self {
        let best = f32::from(best.clamp(25, 95));
        Self {
            best,
            quality: best,
            goal: f32::INFINITY,
            rate: 0.0,
            last: Instant::now(),
        }
    }

    fn quality(&mut self, now: Instant) -> u8 {
        if now.saturating_duration_since(self.last) > Self::PAUSE {
            self.quality = self.best;
        }
        self.quality as u8
    }

    fn on_sent(&mut self, bytes: usize, now: Instant) {
        let passed = now.saturating_duration_since(self.last).as_secs_f32();
        let passed = passed.max(0.001);
        self.last = now;
        let keep = (-passed / Self::LATELY).exp();
        self.rate = self.rate * keep + bytes as f32 / passed * (1.0 - keep);
        let change = Self::GAIN * (self.goal / self.rate - 1.0);
        self.quality += change.clamp(-Self::FASTEST, Self::FASTEST) * passed.min(0.1);
        self.quality = self.quality.clamp(self.best * Self::LOWEST, self.best);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Area {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    fn pixels(&self) -> usize {
        (self.width * self.height) as usize
    }

    /// The columns and rows of the tiles that it touches.
    fn tiles(&self) -> (std::ops::Range<u32>, std::ops::Range<u32>) {
        let touched =
            |from: u32, length: u32| from / TILE_SIZE..(from + length).div_ceil(TILE_SIZE);
        (touched(self.x, self.width), touched(self.y, self.height))
    }
}

/// The tiles of a picture, numbered row by row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Grid {
    width: u32,
    height: u32,
}

impl Grid {
    fn columns(self) -> u32 {
        self.width.div_ceil(TILE_SIZE)
    }

    fn rows(self) -> u32 {
        self.height.div_ceil(TILE_SIZE)
    }

    fn tiles(self) -> usize {
        (self.columns() * self.rows()) as usize
    }

    /// The pixels of the tiles in these columns and rows.
    fn area(self, columns: std::ops::Range<u32>, rows: std::ops::Range<u32>) -> Area {
        let (x, y) = (columns.start * TILE_SIZE, rows.start * TILE_SIZE);
        Area {
            x,
            y,
            width: (columns.end * TILE_SIZE).min(self.width) - x,
            height: (rows.end * TILE_SIZE).min(self.height) - y,
        }
    }

    /// The smallest area with all of these tiles.
    fn around(self, tiles: &[bool]) -> Area {
        let (mut columns, mut rows) = (self.columns()..0, self.rows()..0);
        for i in (0..tiles.len()).filter(|i| tiles[*i]) {
            let (column, row) = (i as u32 % self.columns(), i as u32 / self.columns());
            columns = columns.start.min(column)..columns.end.max(column + 1);
            rows = rows.start.min(row)..rows.end.max(row + 1);
        }
        self.area(columns, rows)
    }

    fn tile(self, index: usize) -> Area {
        let (column, row) = (index as u32 % self.columns(), index as u32 / self.columns());
        self.area(column..column + 1, row..row + 1)
    }

    /// The tile and those around it.
    fn near(self, index: usize) -> impl Iterator<Item = usize> {
        let columns = self.columns() as usize;
        let (column, row) = (index % columns, index / columns);
        let rows = row.saturating_sub(1)..(row + 2).min(self.rows() as usize);
        let across = column.saturating_sub(1)..(column + 2).min(columns);
        rows.flat_map(move |row| across.clone().map(move |column| row * columns + column))
    }

    /// The tiles that these rectangles touch; no rectangles mean all of them.
    fn touched_by(self, damage: &[DirtyRect]) -> Vec<bool> {
        if damage.is_empty() {
            return vec![true; self.tiles()];
        }
        let mut touched = vec![false; self.tiles()];
        for r in damage {
            let right = r.x.saturating_add(r.width).min(self.width);
            let bottom = r.y.saturating_add(r.height).min(self.height);
            if r.x >= right || r.y >= bottom {
                continue;
            }
            for row in r.y / TILE_SIZE..bottom.div_ceil(TILE_SIZE) {
                let first = row * self.columns();
                let columns = r.x / TILE_SIZE..right.div_ceil(TILE_SIZE);
                touched[(first + columns.start) as usize..(first + columns.end) as usize]
                    .fill(true);
            }
        }
        touched
    }

    /// Joins neighbouring tiles, because letters that repeat then cost next to nothing.
    fn join(self, wanted: impl Fn(usize) -> bool) -> Vec<Area> {
        let columns = self.columns();
        let mut joined: Vec<(std::ops::Range<u32>, std::ops::Range<u32>)> = Vec::new();
        for row in 0..self.rows() {
            let in_row = |column: u32| wanted((row * columns + column) as usize);
            let mut column = 0;
            while column < columns {
                if !in_row(column) {
                    column += 1;
                    continue;
                }
                let start = column;
                while column < columns && in_row(column) {
                    column += 1;
                }
                let above = joined.iter_mut().rev().find(|(across, down)| {
                    *across == (start..column)
                        && down.end == row
                        && down.end - down.start < ROWS_PER_AREA
                });
                match above {
                    Some((_, down)) => down.end += 1,
                    None => joined.push((start..column, row..row + 1)),
                }
            }
        }
        joined
            .into_iter()
            .map(|(across, down)| self.area(across, down))
            .collect()
    }
}

/// Pixels of four bytes, with `stride` bytes from one row to the next.
#[derive(Clone, Copy)]
pub(crate) struct Pixels<'a> {
    pub data: &'a [u8],
    pub stride: usize,
}

impl<'a> Pixels<'a> {
    pub fn rows(self, area: Area) -> impl Iterator<Item = &'a [u8]> {
        let (from, length) = (area.x as usize * 4, area.width as usize * 4);
        (area.y as usize..(area.y + area.height) as usize)
            .map(move |y| &self.data[y * self.stride + from..][..length])
    }

    /// Photos and soft gradients change little by little, or everywhere. In text and windows, a pixel
    /// is mostly the same as the one beside or above it. Where the edges of letters are colored, some
    /// are almost the same as the paper, but the next one is not.
    ///
    /// Not even the densest text counts as a photo. At the edge of a video, a few pixels with a grain
    /// that goes across and down have to be enough.
    fn content(self, tile: Area) -> Content {
        let difference = |a: &[u8; 4], b: &[u8; 4]| {
            let colors = (0..3).map(|c| a[c].abs_diff(b[c]));
            colors.max().unwrap_or(0)
        };
        let slight = |step: u8| (1..=4).contains(&step);
        let (mut soft, mut grain, mut new, mut all) = (0, 0, 0, 0);
        for (above, row) in self.rows(tile).zip(self.rows(tile).skip(1)).step_by(4) {
            let (above, row) = (above.as_chunks::<4>().0, row.as_chunks::<4>().0);
            let mut steps = [0; TILE_SIZE as usize];
            let steps = &mut steps[1..row.len()];
            for (step, pair) in steps.iter_mut().zip(row.windows(2)) {
                *step = difference(&pair[0], &pair[1]);
            }
            for near in steps.windows(3) {
                soft += u32::from(slight(near[1]) && near[0] <= 4 && near[2] <= 4);
            }
            for (across, (above, here)) in steps.iter().zip(above.iter().zip(row).skip(1)) {
                let down = difference(above, here);
                grain += u32::from(slight(*across) && slight(down));
                new += u32::from(*across > 0 && down > 0);
            }
            all += steps.len() as u32;
        }
        if soft * 20 > all || new * 5 > all * 3 {
            Content::Photo
        } else if grain * 64 > all {
            Content::Unclear
        } else {
            Content::Text
        }
    }
}

/// Dirty-tile delta encoder producing `0x04` binary packets.
pub struct TileDeltaEncoder {
    max_edge: u32,
    moving: MovingPhotos,
    seq: u32,
    grid: Grid,
    format: PixelFormat,
    /// What the viewers show, apart from what JPEG took away. Without padding.
    shown: Vec<u8>,
    /// Since when a tile is shown in low quality.
    rough: Vec<Option<Instant>>,
    small: RawFrame,
    force_reset: bool,
    may_move: bool,
}

impl TileDeltaEncoder {
    pub fn new(jpeg_quality: u8, max_edge: u32) -> Self {
        Self {
            max_edge: max_edge.clamp(240, 3840),
            moving: MovingPhotos::new(jpeg_quality),
            seq: 0,
            grid: Grid::default(),
            format: PixelFormat::Bgra,
            shown: Vec::new(),
            rough: Vec::new(),
            small: RawFrame::default(),
            force_reset: true,
            may_move: false,
        }
    }

    /// For viewers that know [`TILE_CODEC_MOVE`].
    pub fn with_moves(mut self, may_move: bool) -> Self {
        self.may_move = may_move;
        self
    }

    /// Videos will not take much more than this.
    pub fn with_data_rate(mut self, kbps: u32) -> Self {
        if kbps > 0 {
            self.moving.goal = kbps as f32 * 1000.0 / 8.0 * 1.5;
        }
        self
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
        let size = scaled_even_dimensions(frame.width, frame.height, self.max_edge);
        if size == (frame.width, frame.height) {
            return self.encode_unscaled(frame, dirty_rects);
        }
        let mut small = std::mem::take(&mut self.small);
        let result =
            scale::shrink(frame, size, &mut small).and_then(|()| self.encode_unscaled(&small, &[]));
        self.small = small;
        result
    }

    fn encode_unscaled(
        &mut self,
        frame: &RawFrame,
        damage: &[DirtyRect],
    ) -> Result<Option<EncodedTileFrame>, CaptureError> {
        let grid = Grid {
            width: frame.width,
            height: frame.height,
        };
        let row_bytes = grid.width as usize * 4;
        let new = Pixels {
            data: &frame.data,
            stride: (frame.stride as usize).max(row_bytes),
        };
        if new.data.len() < (grid.height as usize - 1) * new.stride + row_bytes {
            return Err(CaptureError::Encoder("truncated frame buffer".into()));
        }
        let other_kind = grid != self.grid || frame.format != self.format || self.seq == 0;
        if other_kind {
            self.grid = grid;
            self.format = frame.format;
            self.shown = vec![0; row_bytes * grid.height as usize];
            self.rough = vec![None; grid.tiles()];
        }

        let mut changed = grid.touched_by(damage);
        if !other_kind {
            self.keep_different(new, &mut changed);
        }
        let count = |changed: &[bool]| changed.iter().filter(|c| **c).count();
        let forced = std::mem::take(&mut self.force_reset) || other_kind;
        if count(&changed) == 0 && !forced {
            return Ok(None);
        }
        let mut moved = None;
        if self.may_move && !forced && count(&changed) >= SCROLLED_TILES {
            moved = self.scroll(new, &mut changed);
        }
        let whole = forced || count(&changed) * 100 > changed.len() * WHOLE_PICTURE_PERCENT;
        if whole {
            changed.fill(true);
            moved = None;
        }

        let columns = grid.columns() as usize;
        let mut rows: Vec<_> = changed
            .chunks(columns)
            .zip(self.shown.chunks_mut(row_bytes * TILE_SIZE as usize))
            .enumerate()
            .map(|(row, (changed, shown))| (row, changed, shown, vec![Content::Text; columns]))
            .collect();
        let much_to_do = count(&changed) >= SCROLLED_TILES;
        parallel::for_each_if(much_to_do, &mut rows, |(row, changed, shown, content)| {
            for column in (0..columns).filter(|column| changed[*column]) {
                let tile = grid.tile(*row * columns + column);
                let left = tile.x as usize * 4;
                for (shown, new) in shown.chunks_mut(row_bytes).zip(new.rows(tile)) {
                    shown[left..][..new.len()].copy_from_slice(new);
                }
                content[column] = new.content(tile);
            }
        });
        let content: Vec<_> = rows.into_iter().flat_map(|(.., content)| content).collect();
        let is_photo = |i: usize| content[i] == Content::Photo;
        let photo: Vec<bool> = (0..content.len())
            .map(|i| is_photo(i) || content[i] == Content::Unclear && grid.near(i).any(is_photo))
            .collect();
        let photos = grid.join(|i| photo[i]);
        let photo_pixels: usize = photos.iter().map(Area::pixels).sum();
        let now = Instant::now();
        let jpeg = if photo_pixels <= SMALL_PHOTO {
            Coding::GoodJpeg
        } else {
            Coding::RoughJpeg(self.moving.quality(now))
        };
        for (i, rough) in self.rough.iter_mut().enumerate() {
            if changed[i] {
                let good = !photo[i] || is_photo(i) && jpeg == Coding::GoodJpeg;
                *rough = (!good).then_some(now);
            }
        }

        let mut areas: Vec<(Area, Coding)> = grid
            .join(|i| changed[i] && !photo[i])
            .into_iter()
            .map(|area| (area, Coding::Png))
            .collect();
        areas.extend(photos.into_iter().map(|area| (area, jpeg)));

        let base_seq = self.seq;
        self.seq = self.seq.wrapping_add(1).max(1);
        self.packet(moved, &areas, base_seq, whole, frame.timestamp_ms)
            .map(Some)
    }

    fn shown(&self) -> Pixels<'_> {
        Pixels {
            data: &self.shown,
            stride: self.grid.width as usize * 4,
        }
    }

    /// Of these tiles, keeps those that look different in `new`.
    fn keep_different(&self, new: Pixels, tiles: &mut [bool]) {
        let (grid, shown) = (self.grid, self.shown());
        let much_to_do = tiles.iter().filter(|t| **t).count() >= SCROLLED_TILES;
        let columns = grid.columns() as usize;
        let mut rows: Vec<_> = tiles.chunks_mut(columns).enumerate().collect();
        parallel::for_each_if(much_to_do, &mut rows, |(row, tiles)| {
            for (i, tile) in (*row * columns..).zip(tiles.iter_mut()) {
                *tile = *tile && shown.rows(grid.tile(i)).ne(new.rows(grid.tile(i)));
            }
        });
    }

    /// If a part of the picture was scrolled, moves it in the same way as the viewers will. The tiles
    /// that are still different after that stay in `changed`.
    fn scroll(&mut self, new: Pixels, changed: &mut [bool]) -> Option<Move> {
        let within = self.grid.around(changed);
        let moved = scroll::find(self.shown(), new, within)?;
        let Move { to, from } = moved;
        let left = to.x as usize * 4;
        scroll::copy_within(
            &mut self.shown,
            self.grid.width as usize * 4,
            (left, from as usize),
            (left, to.y as usize),
            (to.width as usize * 4, to.height as usize),
        );

        // What is in low quality stays so, wherever it is now.
        let before = self.rough.clone();
        let index = |column: u32, row: u32| (row * self.grid.columns() + column) as usize;
        let (columns, rows) = to.tiles();
        for row in rows {
            let top = to.y.max(row * TILE_SIZE);
            let bottom = (to.y + to.height).min((row + 1) * TILE_SIZE);
            let source = Area {
                y: from + top - to.y,
                height: bottom - top,
                ..to
            };
            let (_, source) = source.tiles();
            for column in columns.clone() {
                let i = index(column, row);
                changed[i] = true;
                if source
                    .clone()
                    .any(|row| before[index(column, row)].is_some())
                {
                    self.rough[i] = Some(Instant::now());
                }
            }
        }
        self.keep_different(new, changed);
        Some(moved)
    }

    /// When [`Self::refine`] will have something to do, if nothing changes until then.
    pub fn refine_at(&self) -> Option<Instant> {
        let oldest = self.rough.iter().flatten().min()?;
        Some(*oldest + STILL_AFTER)
    }

    /// Sends photos again in good quality that have stopped moving, but not more than `tiles` tiles.
    /// What is not clearly a photo, such as text that was scrolled to where one was, is sent as it is.
    pub fn refine(
        &mut self,
        tiles: usize,
        timestamp_ms: u64,
    ) -> Result<Option<EncodedTileFrame>, CaptureError> {
        let now = Instant::now();
        let mut chosen = vec![false; self.rough.len()];
        let still = self
            .rough
            .iter_mut()
            .zip(&mut chosen)
            .filter(|(since, _)| since.is_some_and(|t| now >= t + STILL_AFTER));
        for (since, chosen) in still.take(tiles) {
            *since = None;
            *chosen = true;
        }
        let (grid, shown) = (self.grid, self.shown());
        let photo: Vec<bool> = (0..chosen.len())
            .map(|i| chosen[i] && shown.content(grid.tile(i)) == Content::Photo)
            .collect();
        let text = grid.join(|i| chosen[i] && !photo[i]).into_iter();
        let mut areas: Vec<_> = text.map(|area| (area, Coding::Png)).collect();
        let photos = grid.join(|i| photo[i]).into_iter();
        areas.extend(photos.map(|area| (area, Coding::GoodJpeg)));
        if areas.is_empty() {
            return Ok(None);
        }
        self.packet(None, &areas, self.seq, false, timestamp_ms)
            .map(Some)
    }

    fn packet(
        &mut self,
        moved: Option<Move>,
        areas: &[(Area, Coding)],
        base_seq: u32,
        whole: bool,
        timestamp_ms: u64,
    ) -> Result<EncodedTileFrame, CaptureError> {
        let encode = |(area, coding): &(Area, Coding)| self.encode_area(*area, *coding);
        let much_to_do = areas.iter().map(|(a, _)| a.pixels()).sum::<usize>() > 50_000;
        let encoded = parallel::map_if(much_to_do, areas, encode);

        let mut packet = vec![
            TILE_DELTA_MAGIC,
            if whole { TILE_FLAG_FULL_FRAME_RESET } else { 0 },
        ];
        packet.extend_from_slice(&self.seq.to_be_bytes());
        packet.extend_from_slice(&base_seq.to_be_bytes());
        packet.extend_from_slice(&(self.grid.width as u16).to_be_bytes());
        packet.extend_from_slice(&(self.grid.height as u16).to_be_bytes());
        packet.extend_from_slice(&timestamp_ms.to_be_bytes());
        let count = areas.len() as u16 + u16::from(moved.is_some());
        packet.extend_from_slice(&count.to_be_bytes());
        let mut add = |area: &Area, codec: u8, payload: &[u8]| {
            for value in [area.x, area.y, area.width, area.height] {
                packet.extend_from_slice(&(value as u16).to_be_bytes());
            }
            packet.push(codec);
            packet.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            packet.extend_from_slice(payload);
        };
        // First of all, because it moves what was there before this packet.
        if let Some(Move { to, from }) = moved {
            let from = (to.x << 16 | from).to_be_bytes();
            add(&to, TILE_CODEC_MOVE, &from);
        }
        let mut rough = 0;
        for ((area, coding), payload) in areas.iter().zip(encoded) {
            let payload = payload?;
            let codec = match coding {
                Coding::Png => TILE_CODEC_PNG,
                Coding::RoughJpeg(_) | Coding::GoodJpeg => TILE_CODEC_JPEG,
            };
            if matches!(coding, Coding::RoughJpeg(_)) {
                rough += payload.len();
            }
            add(area, codec, &payload);
        }
        if rough > 0 {
            self.moving.on_sent(rough, Instant::now());
        }
        Ok(EncodedTileFrame {
            packet,
            seq: self.seq,
            base_seq,
            width: self.grid.width,
            height: self.grid.height,
            tile_count: count,
            full_frame_reset: whole,
        })
    }

    fn encode_area(&self, area: Area, coding: Coding) -> Result<Vec<u8>, CaptureError> {
        let mut rgb = Vec::with_capacity(area.pixels() * 3);
        for row in self.shown().rows(area) {
            let row = row.as_chunks::<4>().0;
            match self.format {
                PixelFormat::Bgra => rgb.extend(row.iter().flat_map(|p| [p[2], p[1], p[0]])),
                PixelFormat::Rgba => rgb.extend(row.iter().flat_map(|p| [p[0], p[1], p[2]])),
            }
        }
        let (quality, sampling) = match coding {
            Coding::Png => {
                let mut png = Vec::with_capacity(rgb.len() / 16 + 1024);
                // Without a filter, equal letters look equal to the compressor.
                let (level, filter) = (CompressionType::Level(2), FilterType::NoFilter);
                PngEncoder::new_with_quality(&mut png, level, filter)
                    .write_image(
                        &rgb,
                        area.width,
                        area.height,
                        image::ExtendedColorType::Rgb8,
                    )
                    .map_err(|e| CaptureError::Encoder(e.to_string()))?;
                return Ok(png);
            }
            Coding::RoughJpeg(quality) => (quality, SamplingFactor::F_2_2),
            Coding::GoodJpeg => (GOOD_JPEG, SamplingFactor::F_1_1),
        };
        let size = (area.width, area.height);
        encode_jpeg(&rgb, jpeg_encoder::ColorType::Rgb, size, quality, sampling)
    }
}

pub(crate) fn encode_jpeg(
    pixels: &[u8],
    colors: jpeg_encoder::ColorType,
    (width, height): (u32, u32),
    quality: u8,
    sampling: SamplingFactor,
) -> Result<Vec<u8>, CaptureError> {
    let mut jpeg = Vec::with_capacity(pixels.len() / 16 + 1024);
    let mut encoder = jpeg_encoder::Encoder::new(&mut jpeg, quality);
    encoder.set_sampling_factor(sampling);
    encoder
        .encode(pixels, width as u16, height as u16, colors)
        .map_err(|e| CaptureError::Encoder(e.to_string()))?;
    Ok(jpeg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Viewer {
        width: usize,
        height: usize,
        rgb: Vec<u8>,
        seq: u32,
        codecs: Vec<u8>,
    }

    impl Viewer {
        fn show(&mut self, frame: &EncodedTileFrame) {
            let p = &frame.packet;
            let u16_at = |i: usize| u16::from_be_bytes([p[i], p[i + 1]]) as usize;
            let u32_at = |i: usize| u32::from_be_bytes(p[i..i + 4].try_into().unwrap());
            assert_eq!(p[0], TILE_DELTA_MAGIC);
            assert_eq!(p[1] == TILE_FLAG_FULL_FRAME_RESET, frame.full_frame_reset);
            assert_eq!((u32_at(2), u32_at(6)), (frame.seq, frame.base_seq));
            if frame.full_frame_reset {
                (self.width, self.height) = (u16_at(10), u16_at(12));
                self.rgb = vec![0; self.width * self.height * 3];
            } else {
                assert_eq!(frame.base_seq, self.seq);
            }
            self.seq = frame.seq;
            self.codecs.clear();
            let mut at = 24;
            for _ in 0..u16_at(22) {
                let (x, y, w, h) = (u16_at(at), u16_at(at + 2), u16_at(at + 4), u16_at(at + 6));
                let length = u32_at(at + 9) as usize;
                self.codecs.push(p[at + 8]);
                if p[at + 8] == TILE_CODEC_MOVE {
                    let before = self.rgb.clone();
                    let (from_x, from_y) = (u16_at(at + 13), u16_at(at + 15));
                    for row in 0..h {
                        let from = ((from_y + row) * self.width + from_x) * 3;
                        let to = ((y + row) * self.width + x) * 3;
                        self.rgb[to..to + w * 3].copy_from_slice(&before[from..from + w * 3]);
                    }
                    at += 13 + length;
                    continue;
                }
                let tile = image::load_from_memory(&p[at + 13..at + 13 + length])
                    .unwrap()
                    .to_rgb8();
                assert_eq!(tile.dimensions(), (w as u32, h as u32));
                for (dy, row) in tile.as_raw().chunks_exact(w * 3).enumerate() {
                    let to = ((y + dy) * self.width + x) * 3;
                    self.rgb[to..to + w * 3].copy_from_slice(row);
                }
                at += 13 + length;
            }
            assert_eq!(at, p.len());
        }

        /// The largest and the average difference of a color from `frame`, in these columns.
        fn error(&self, frame: &RawFrame, left: usize, right: usize) -> (u8, f64) {
            let stride = frame.stride as usize;
            let (mut worst, mut sum) = (0, 0u64);
            for y in 0..self.height {
                for x in left..right {
                    let is = &self.rgb[(y * self.width + x) * 3..][..3];
                    let bgra = &frame.data[y * stride + x * 4..][..3];
                    for c in 0..3 {
                        let difference = is[c].abs_diff(bgra[2 - c]);
                        worst = worst.max(difference);
                        sum += u64::from(difference);
                    }
                }
            }
            let values = (right - left) * self.height * 3;
            (worst, sum as f64 / values as f64)
        }
    }

    /// A page of text on the left of `split`, and a photo on the right; both move up by `scrolled`.
    /// The letters have colored edges, as on Windows.
    fn desktop(width: u32, height: u32, split: u32, scrolled: u32) -> RawFrame {
        let stride = width * 4 + 64;
        let mut data = vec![0u8; (stride * height) as usize];
        for y in 0..height {
            for x in 0..width {
                let line = y + scrolled;
                let color = if x < split {
                    let ink = |x: u32| {
                        let in_line = line % 24 < 14 && (x / 9 * 7 + line / 24 * 5) % 11 < 8;
                        in_line && (x % 9 / 2 + line % 24 / 3 + x / 9) % 4 < 1
                    };
                    let near = |by: u32| (ink(x + by), ink(x.saturating_sub(by)));
                    match (ink(x), near(1), near(2)) {
                        (true, ..) => {
                            [[20, 20, 20], [200, 60, 30], [30, 40, 190]][line as usize / 24 % 3]
                        }
                        (_, (true, _), _) => [120, 190, 246],
                        (_, (_, true), _) => [247, 180, 110],
                        (_, _, (true, _)) => [247, 249, 250],
                        (_, _, (_, true)) => [250, 249, 247],
                        _ => [250, 250, 250],
                    }
                } else {
                    let wave = |a: f32, b: f32| (x as f32 * a).sin() * (line as f32 * b).cos();
                    let light = 128.0 + 90.0 * wave(0.011, 0.017) + 25.0 * wave(0.13, 0.09);
                    [light, light * 0.8 + 20.0, 220.0 - light * 0.6].map(|v| v as u8)
                };
                let at = (y * stride + x * 4) as usize;
                data[at..at + 3].copy_from_slice(&color);
            }
        }
        RawFrame {
            width,
            height,
            stride,
            format: PixelFormat::Bgra,
            data,
            timestamp_ms: 5,
        }
    }

    /// Colors with a grain, as in most videos.
    fn video(width: u32, height: u32, seed: u32) -> impl Iterator<Item = ((u32, u32), [u8; 3])> {
        let mut seed = seed;
        let pixels = (0..height).flat_map(move |y| (0..width).map(move |x| (x, y)));
        pixels.map(move |(x, y)| {
            seed = (u64::from(seed) * 48271 % 2_147_483_647) as u32;
            let light = 90 + ((x / 5 + y / 7) % 100 + seed / 8 % 13 + seed / 512 % 13) as u8;
            ((x, y), [light, light - 40, light / 2])
        })
    }

    fn refine_all(encoder: &mut TileDeltaEncoder, viewer: &mut Viewer) -> usize {
        let mut packets = 0;
        while let Some(at) = encoder.refine_at() {
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
            let packet = encoder.refine(48, 6).unwrap().expect("something is due");
            assert!(!packet.full_frame_reset);
            assert_eq!(packet.seq, packet.base_seq);
            viewer.show(&packet);
            packets += 1;
        }
        packets
    }

    #[test]
    fn text_is_exact_even_while_it_scrolls() {
        let mut encoder = TileDeltaEncoder::new(78, 1920);
        let mut viewer = Viewer::default();
        for scrolled in 0..3 {
            let frame = desktop(1280, 720, 1280, scrolled * 7);
            let packet = encoder.encode(&frame).unwrap().expect("a new picture");
            assert!(packet.full_frame_reset);
            viewer.show(&packet);
            assert_eq!(viewer.error(&frame, 0, 1280).0, 0);
            assert!(viewer.codecs.iter().all(|c| *c == TILE_CODEC_PNG));
            assert!(packet.packet.len() < 200_000, "{}", packet.packet.len());
        }
        let last = desktop(1280, 720, 1280, 14);
        assert!(encoder.encode(&last).unwrap().is_none());
        assert_eq!(encoder.refine_at(), None);
    }

    #[test]
    fn text_and_videos_are_told_apart() {
        let text = desktop(1280, 720, 1280, 5);
        let pixels = Pixels {
            data: &text.data,
            stride: text.stride as usize,
        };
        let grid = Grid {
            width: text.width,
            height: text.height,
        };
        for i in 0..grid.tiles() {
            assert_ne!(pixels.content(grid.tile(i)), Content::Photo);
        }

        let tile = Area {
            x: 0,
            y: 0,
            width: TILE_SIZE,
            height: TILE_SIZE,
        };
        let covered = |columns: u32| {
            let mut data = [44, 36, 32, 0].repeat((TILE_SIZE * TILE_SIZE) as usize);
            for ((x, y), color) in video(columns, TILE_SIZE, 7) {
                data[((y * TILE_SIZE + x) * 4) as usize..][..3].copy_from_slice(&color);
            }
            let stride = TILE_SIZE as usize * 4;
            Pixels {
                data: &data,
                stride,
            }
            .content(tile)
        };
        assert_eq!(covered(0), Content::Text);
        assert_eq!(covered(16), Content::Unclear);
        assert_eq!(covered(64), Content::Photo);
    }

    #[test]
    fn the_edges_of_a_video_are_small_as_well() {
        let mut encoder = TileDeltaEncoder::new(60, 1920);
        let mut viewer = Viewer::default();
        let mut frame = desktop(1280, 720, 1280, 0);
        for i in (0..frame.data.len()).step_by(4) {
            frame.data[i..i + 3].copy_from_slice(&[44, 36, 32]);
        }
        viewer.show(&encoder.encode(&frame).unwrap().unwrap());
        for seed in 1..4 {
            for ((x, y), color) in video(640, 360, seed) {
                let at = ((y + 150) * frame.stride + (x + 240) * 4) as usize;
                frame.data[at..at + 3].copy_from_slice(&color);
            }
            viewer.show(&encoder.encode(&frame).unwrap().expect("it moves"));
            assert!(viewer.codecs.iter().all(|c| *c == TILE_CODEC_JPEG));
        }
        // Afterwards they are exact.
        refine_all(&mut encoder, &mut viewer);
        assert!(viewer.codecs.contains(&TILE_CODEC_PNG));
        assert_eq!(viewer.error(&frame, 0, 256).0, 0);
    }

    #[test]
    fn photos_are_small_while_they_move_and_good_when_they_stop() {
        let mut encoder = TileDeltaEncoder::new(60, 1920);
        let mut viewer = Viewer::default();
        for scrolled in 0..3 {
            let frame = desktop(1280, 720, 640, scrolled * 8);
            let packet = encoder.encode(&frame).unwrap().expect("a new picture");
            assert!(packet.full_frame_reset);
            viewer.show(&packet);
        }
        let last = desktop(1280, 720, 640, 16);
        assert!(encoder.encode(&last).unwrap().is_none());
        let moving = viewer.error(&last, 640, 1280);

        let packets = refine_all(&mut encoder, &mut viewer);
        assert_eq!(packets, (10usize * 12).div_ceil(48));
        let still = viewer.error(&last, 640, 1280);
        assert!(still.1 < moving.1 * 0.7, "{still:?} after {moving:?}");
        assert!(still.0 <= 12, "{still:?}");
        assert!(encoder.refine(48, 7).unwrap().is_none());
        assert!(encoder.encode(&last).unwrap().is_none());
    }

    #[test]
    fn a_long_video_gets_smaller_until_it_fits_the_data_rate() {
        let mut encoder = TileDeltaEncoder::new(78, 1920).with_data_rate(100);
        let pictures: Vec<RawFrame> = (0..4).map(|i| desktop(640, 480, 0, i * 9)).collect();
        let start = Instant::now();
        let mut sizes = Vec::new();
        for picture in pictures.iter().cycle() {
            let packet = encoder.encode(picture).unwrap().expect("it moves");
            sizes.push(packet.packet.len());
            if start.elapsed() > Duration::from_millis(1300) && sizes.len() > 14 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let (first, last) = (sizes[0], sizes[sizes.len() - 1]);
        assert!(last * 10 < first * 8, "from {first} to {last} bytes");
    }

    #[test]
    fn the_quality_of_a_video_settles() {
        // How much a picture takes, about as JPEG does.
        let bytes = |quality: u8| {
            let quality = f32::from(quality);
            let coarse = if quality < 50.0 {
                50.0 / quality
            } else {
                2.0 - quality / 50.0
            };
            (70_000.0 * coarse.powf(-0.7)) as usize
        };
        for fps in [12, 30, 60] {
            let mut photos = MovingPhotos::new(78);
            photos.goal = bytes(60) as f32 * fps as f32;
            let start = Instant::now();
            let at = |i: u32| start + Duration::from_secs(1) * i / fps;
            let mut seen = Vec::new();
            for i in 1..fps * 8 {
                let quality = photos.quality(at(i));
                photos.on_sent(bytes(quality), at(i));
                seen.push(quality);
            }
            assert_eq!(seen[0], 78);
            let settled = &seen[fps as usize * 3..];
            let (low, high) = (settled.iter().min().unwrap(), settled.iter().max().unwrap());
            assert!(*low >= 57 && *high <= 62, "{fps}: {low}..{high}");
            assert_eq!(photos.quality(at(fps * 8 + fps * 2)), 78);
        }
    }

    #[test]
    fn what_was_scrolled_is_not_sent_again() {
        let mut encoder = TileDeltaEncoder::new(60, 1920).with_moves(true);
        let mut viewer = Viewer::default();
        let first = encoder.encode(&desktop(1280, 720, 640, 500)).unwrap();
        let first = first.expect("a new picture");
        viewer.show(&first);
        let mut scrolled = 500;
        for by in [3i32, 40, 120, -17, -200, 1, 64] {
            scrolled = (scrolled as i32 + by) as u32;
            let mut frame = desktop(1280, 720, 640, scrolled);
            // The pointer stays where it is.
            for y in 300..316 {
                let at = (y * frame.stride + 1000 * 4) as usize;
                frame.data[at..at + 40].fill(9);
            }
            let packet = encoder.encode(&frame).unwrap().expect("another picture");
            assert!(!packet.full_frame_reset);
            viewer.show(&packet);
            assert_eq!(viewer.codecs[0], TILE_CODEC_MOVE);
            let new_rows = by.unsigned_abs() as usize + 2 * TILE_SIZE as usize;
            let most = first.packet.len() * new_rows / 720 + 3000;
            assert!(packet.packet.len() < most, "{by}: {}", packet.packet.len());
            assert_eq!(viewer.error(&frame, 0, 576).0, 0, "{by}");
        }
        assert!(
            viewer
                .error(&desktop(1280, 720, 640, scrolled), 640, 1280)
                .0
                > 12
        );
        refine_all(&mut encoder, &mut viewer);
        let mut last = desktop(1280, 720, 640, scrolled);
        for y in 300..316 {
            let at = (y * last.stride + 1000 * 4) as usize;
            last.data[at..at + 40].fill(9);
        }
        assert!(encoder.encode(&last).unwrap().is_none());
        assert_eq!(viewer.error(&last, 0, 640).0, 0);
        assert!(viewer.error(&last, 640, 980).0 <= 12);
    }

    #[test]
    fn text_is_exact_where_a_photo_was() {
        let mut encoder = TileDeltaEncoder::new(60, 1920).with_moves(true);
        let mut viewer = Viewer::default();
        let page = |scrolled: u32| {
            let mut frame = desktop(1280, 720, 1280, scrolled);
            let photo = desktop(1280, 720, 0, scrolled);
            // The photo is at the top of the page.
            let end = (200usize.saturating_sub(scrolled as usize)) * frame.stride as usize;
            frame.data[..end].copy_from_slice(&photo.data[..end]);
            frame
        };
        for scrolled in (0..=240).step_by(40) {
            let packet = encoder.encode(&page(scrolled)).unwrap();
            viewer.show(&packet.expect("another picture"));
        }
        assert_eq!(viewer.codecs[0], TILE_CODEC_MOVE);
        assert!(refine_all(&mut encoder, &mut viewer) > 0);
        assert!(viewer.codecs.iter().all(|c| *c == TILE_CODEC_PNG));
        assert_eq!(viewer.error(&page(240), 0, 1280).0, 0);
    }

    #[test]
    fn only_what_changed_is_sent() {
        let mut encoder = TileDeltaEncoder::new(78, 1920);
        let mut viewer = Viewer::default();
        let mut frame = desktop(1280, 720, 1280, 0);
        viewer.show(&encoder.encode(&frame).unwrap().unwrap());

        // In the corner of four tiles, and in the last, narrower row.
        for (x, y) in [(60u32, 60u32), (1270, 710)] {
            for dy in 0..8 {
                let at = ((y + dy) * frame.stride + x * 4) as usize;
                frame.data[at..at + 32].fill(99);
            }
        }
        let packet = encoder.encode(&frame).unwrap().expect("a small change");
        assert!(!packet.full_frame_reset);
        assert_eq!(packet.tile_count, 2);
        assert!(packet.packet.len() < 5000, "{}", packet.packet.len());
        viewer.show(&packet);
        assert_eq!(viewer.error(&frame, 0, 1280).0, 0);
        assert_eq!(encoder.refine_at(), None);
    }

    #[test]
    fn damage_limits_the_search_but_not_the_truth() {
        let mut encoder = TileDeltaEncoder::new(78, 1920);
        let mut frame = desktop(512, 320, 512, 0);
        encoder.encode(&frame).unwrap().unwrap();
        let rect = |x, y, width, height| DirtyRect {
            x,
            y,
            width,
            height,
        };
        let mut encode = |frame: &RawFrame, damage: DirtyRect| {
            encoder
                .encode_with_damage(frame, &[damage])
                .unwrap()
                .map(|packet| packet.tile_count)
        };
        assert_eq!(encode(&frame, rect(0, 0, 5000, u32::MAX)), None);

        let at = (100 * frame.stride + 100 * 4) as usize;
        frame.data[at] ^= 0xFF;
        assert_eq!(encode(&frame, rect(128, 0, 64, 64)), None);
        assert_eq!(encode(&frame, rect(100, 100, 1, 1)), Some(1));
    }

    #[test]
    fn a_video_does_not_hold_up_the_photo_beside_it() {
        let mut encoder = TileDeltaEncoder::new(60, 1920);
        let mut viewer = Viewer::default();
        let mut frame = desktop(1280, 720, 320, 0);
        viewer.show(&encoder.encode(&frame).unwrap().unwrap());

        let stride = frame.stride as usize;
        let moving: Vec<RawFrame> = (1..4).map(|i| desktop(1280, 720, 320, i * 9)).collect();
        let start = Instant::now();
        for moved in moving.iter().cycle() {
            for y in 0..320 {
                let part = y * stride + 320 * 4..y * stride + 640 * 4;
                frame.data[part.clone()].copy_from_slice(&moved.data[part]);
            }
            let packet = encoder.encode(&frame).unwrap().expect("it moves");
            assert!(!packet.full_frame_reset);
            viewer.show(&packet);
            if encoder.refine_at().is_some_and(|at| at <= Instant::now()) {
                viewer.show(&encoder.refine(48, 0).unwrap().unwrap());
            }
            if viewer.error(&frame, 640, 1280).0 <= 12 {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "still rough");
        }
    }

    #[test]
    fn large_screens_are_made_smaller() {
        let mut encoder = TileDeltaEncoder::new(78, 1920);
        let mut viewer = Viewer::default();
        let mut frame = desktop(2880, 1800, 1000, 0);
        let packet = encoder.encode(&frame).unwrap().unwrap();
        assert_eq!((packet.width, packet.height), (1920, 1200));
        viewer.show(&packet);
        assert!(encoder.encode(&frame).unwrap().is_none());

        // The rectangle is in pixels of the screen, not of the picture that is sent.
        let at = (1700 * frame.stride + 2800 * 4) as usize;
        frame.data[at..at + 40].fill(0);
        let corner = DirtyRect {
            x: 2800,
            y: 1700,
            width: 10,
            height: 1,
        };
        let packet = encoder.encode_with_damage(&frame, &[corner]).unwrap();
        assert_eq!(packet.expect("a small change").tile_count, 1);
    }

    #[test]
    fn tiles_are_joined_to_a_few_areas() {
        let grid = Grid {
            width: 1920,
            height: 1080,
        };
        let all = grid.join(|_| true);
        assert_eq!(all.len(), 9);
        assert_eq!((all[8].y, all[8].height), (1024, 56));
        assert_eq!(all.iter().map(Area::pixels).sum::<usize>(), 1920 * 1080);

        let some = [0, 1, 30, 31, 60, 95];
        assert_eq!(
            grid.join(|i| some.contains(&i)),
            [
                grid.area(0..2, 0..2),
                grid.area(0..1, 2..3),
                grid.area(5..6, 3..4)
            ]
        );
    }
}
