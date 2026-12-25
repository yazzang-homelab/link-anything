//! Tiles or H.264, for a viewer that can play both, on a PC without a hardware encoder.
//!
//! Tiles show text exactly and cost nothing while the screen stands still, and little while it is
//! scrolled. A video as tiles needs ten times as much as H.264, though.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// With more bytes than this for each picture, H.264 is cheaper.
const LARGE: usize = 25_000;
/// That many large pictures within [`SHORTLY`] are not just a new window or page.
const MANY: usize = 8;
const SHORTLY: Duration = Duration::from_millis(600);
/// H.264 needs more than this per second as long as anything large moves.
const CALM_BYTES_PER_SECOND: f32 = 60_000.0;
const CALM_FOR: Duration = Duration::from_millis(1500);
/// How long to stay away from tiles after they were too much for the link.
const SLOW_LINK_FOR: Duration = Duration::from_secs(60);

/// Starts with tiles.
#[derive(Debug, Default)]
pub struct CodecChoice {
    large_pictures: VecDeque<Instant>,
    /// H.264 is in use, at least until then.
    h264_until: Option<Instant>,
}

impl CodecChoice {
    pub fn uses_h264(&self) -> bool {
        self.h264_until.is_some()
    }

    /// Tiles were sent, so many bytes. Returns whether H.264 is better from now on.
    pub fn on_tiles(&mut self, bytes: usize, now: Instant) -> bool {
        if self.uses_h264() || bytes < LARGE {
            return false;
        }
        self.large_pictures.push_back(now);
        while self
            .large_pictures
            .front()
            .is_some_and(|t| now.duration_since(*t) > SHORTLY)
        {
            self.large_pictures.pop_front();
        }
        self.large_pictures.len() >= MANY && self.use_h264(now + CALM_FOR)
    }

    /// The link cannot keep up. Returns whether H.264 is better from now on.
    pub fn on_congestion(&mut self, now: Instant) -> bool {
        self.use_h264(now + SLOW_LINK_FOR)
    }

    fn use_h264(&mut self, until: Instant) -> bool {
        let before = self.h264_until.replace(until);
        self.h264_until = self.h264_until.max(before);
        self.large_pictures.clear();
        before.is_none()
    }

    /// To be called about once a second. Returns whether tiles are better from now on.
    pub fn on_traffic(&mut self, bytes_per_second: f32, now: Instant) -> bool {
        let Some(until) = self.h264_until else {
            return false;
        };
        if bytes_per_second > CALM_BYTES_PER_SECOND {
            self.h264_until = Some(until.max(now + CALM_FOR));
            return false;
        }
        let calm = now >= until;
        if calm {
            self.h264_until = None;
        }
        calm
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn a_video_uses_h264_until_it_stops() {
        let mut choice = CodecChoice::default();
        let start = Instant::now();
        let switched = (0..20).find(|i| choice.on_tiles(60_000, start + ms(i * 33)));
        assert_eq!(switched, Some(7));
        assert!(choice.uses_h264());

        let mut now = start + ms(300);
        for _ in 0..10 {
            now += ms(1000);
            assert!(!choice.on_traffic(700_000.0, now));
        }
        assert!(!choice.on_traffic(900.0, now + ms(1000)));
        assert!(choice.on_traffic(900.0, now + ms(2000)));
        assert!(!choice.uses_h264());
        assert!(!choice.on_traffic(900.0, now + ms(3000)));
    }

    #[test]
    fn new_pages_and_small_changes_stay_tiles() {
        let mut choice = CodecChoice::default();
        let now = Instant::now();
        for i in 0..50 {
            assert!(!choice.on_tiles(300_000, now + ms(i * 200)));
            assert!(!choice.on_tiles(LARGE - 1, now + ms(i * 200 + 10)));
        }
    }

    #[test]
    fn a_slow_link_uses_h264_for_longer() {
        let mut choice = CodecChoice::default();
        let now = Instant::now();
        assert!(choice.on_congestion(now));
        assert!(!choice.on_congestion(now + ms(1000)));
        assert!(!choice.on_traffic(700_000.0, now + ms(30_000)));
        assert!(!choice.on_traffic(500.0, now + ms(59_000)));
        assert!(choice.on_traffic(500.0, now + ms(62_000)));
    }
}
