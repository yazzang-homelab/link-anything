//! When photos are sent again in good quality.
//!
//! Such a packet only makes the picture better, so it must not hold up anything. The next one is
//! sent once the last one has arrived, and it is only as large as the link takes in an instant.

use std::collections::HashSet;
use std::time::{Duration, Instant};

const FEWEST_TILES: usize = 4;
const MOST_TILES: usize = 96;
/// Packets that arrive within this time become larger.
const QUICK: Duration = Duration::from_millis(60);
/// Packets that take longer than this become smaller.
const SLOW: Duration = Duration::from_millis(200);
/// How long a slow viewer holds up the others.
const PATIENCE: Duration = Duration::from_secs(1);
/// How long to wait if nobody confirms anything.
const NOBODY_ANSWERS: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub struct RefinePace {
    tiles: usize,
    sent_at: Option<Instant>,
    /// Viewers at which the last packet has not arrived yet.
    on_its_way_to: HashSet<u64>,
    somebody_has_it: bool,
}

impl Default for RefinePace {
    fn default() -> Self {
        Self {
            tiles: 16,
            sent_at: None,
            on_its_way_to: HashSet::new(),
            somebody_has_it: false,
        }
    }
}

impl RefinePace {
    /// How many tiles may be sent now, if it is time for the next packet.
    pub fn next(&self, now: Instant) -> Option<usize> {
        let waited = self
            .sent_at
            .map_or(NOBODY_ANSWERS, |t| now.saturating_duration_since(t));
        let ready = self.on_its_way_to.is_empty()
            || (self.somebody_has_it && waited >= PATIENCE)
            || waited >= NOBODY_ANSWERS;
        ready.then_some(self.tiles)
    }

    pub fn sent(&mut self, viewers: impl IntoIterator<Item = u64>, now: Instant) {
        self.on_its_way_to = viewers.into_iter().collect();
        self.somebody_has_it = false;
        self.sent_at = Some(now);
    }

    pub fn arrived(&mut self, viewer: u64, now: Instant) {
        if !self.on_its_way_to.remove(&viewer) {
            return;
        }
        self.somebody_has_it = true;
        if !self.on_its_way_to.is_empty() {
            return;
        }
        let took = self
            .sent_at
            .map_or(QUICK, |t| now.saturating_duration_since(t));
        if took < QUICK {
            self.tiles = (self.tiles * 2).min(MOST_TILES);
        } else if took > SLOW {
            self.tiles = (self.tiles / 2).max(FEWEST_TILES);
        }
    }

    pub fn left(&mut self, viewer: u64) {
        self.on_its_way_to.remove(&viewer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn packets_wait_for_each_other_and_grow_on_a_fast_link() {
        let mut pace = RefinePace::default();
        let mut now = Instant::now();
        let mut sizes = Vec::new();
        for _ in 0..5 {
            sizes.push(pace.next(now).unwrap());
            pace.sent([7], now);
            assert_eq!(pace.next(now + ms(10)), None);
            now += ms(20);
            pace.arrived(7, now);
        }
        assert_eq!(sizes, [16, 32, 64, 96, 96]);
    }

    #[test]
    fn packets_shrink_on_a_slow_link() {
        let mut pace = RefinePace::default();
        let mut now = Instant::now();
        for _ in 0..4 {
            pace.sent([7], now);
            now += ms(700);
            assert_eq!(pace.next(now), None);
            pace.arrived(7, now);
        }
        assert_eq!(pace.next(now), Some(FEWEST_TILES));
    }

    #[test]
    fn a_slow_viewer_does_not_hold_up_the_others_for_long() {
        let mut pace = RefinePace::default();
        let now = Instant::now();
        pace.sent([1, 2], now);
        pace.arrived(1, now + ms(20));
        assert_eq!(pace.next(now + ms(900)), None);
        assert!(pace.next(now + ms(1100)).is_some());

        // Nobody answers, or the slow one leaves.
        pace.sent([1, 2], now);
        assert_eq!(pace.next(now + ms(4000)), None);
        assert!(pace.next(now + ms(5000)).is_some());
        pace.arrived(1, now + ms(30));
        pace.left(2);
        assert!(pace.next(now + ms(40)).is_some());
    }
}
