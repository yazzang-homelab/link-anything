//! Per-viewer queue of encoded video packets waiting for a slow WebSocket.
//!
//! Dropping a delta breaks the reference chain, so the viewer then needs a full keyframe, which is
//! by far the largest packet. On a slow link that keyframe is still being sent when the next deltas
//! arrive; dropping those forces yet another keyframe and the stream never returns to deltas.
//!
//! The backlog keeps deltas in order instead. It gives up (and asks for a keyframe) only when the
//! queued deltas weigh more than the last keyframe, because only then is a new keyframe cheaper.

use std::collections::VecDeque;

/// Deltas are always allowed to queue up to this size, even after a tiny keyframe.
const MIN_BUDGET_BYTES: usize = 128 * 1024;
/// About two seconds at 60 fps; bounds latency when every delta is tiny.
const MAX_PACKETS: usize = 120;

#[derive(Debug, PartialEq, Eq)]
pub enum Pushed {
    Queued,
    /// The backlog was discarded; the stream must resume from a new keyframe.
    Overflow,
}

#[derive(Debug)]
struct Entry<T> {
    item: T,
    bytes: usize,
}

#[derive(Debug)]
pub struct VideoBacklog<T> {
    queue: VecDeque<Entry<T>>,
    delta_bytes: usize,
    last_keyframe_bytes: usize,
    dropped: u64,
}

impl<T> Default for VideoBacklog<T> {
    fn default() -> Self {
        Self {
            queue: VecDeque::new(),
            delta_bytes: 0,
            last_keyframe_bytes: 0,
            dropped: 0,
        }
    }
}

impl<T> VideoBacklog<T> {
    pub fn push(&mut self, item: T, bytes: usize, is_keyframe: bool) -> Pushed {
        if is_keyframe {
            // A keyframe replaces everything that has not been sent yet.
            self.discard();
            self.last_keyframe_bytes = bytes;
            self.queue.push_back(Entry { item, bytes: 0 });
            return Pushed::Queued;
        }
        let budget = self.last_keyframe_bytes.max(MIN_BUDGET_BYTES);
        let too_much = self.delta_bytes + bytes > budget || self.queue.len() >= MAX_PACKETS;
        if too_much && !self.queue.is_empty() {
            self.discard();
            self.dropped += 1;
            return Pushed::Overflow;
        }
        self.delta_bytes += bytes;
        self.queue.push_back(Entry { item, bytes });
        Pushed::Queued
    }

    pub fn pop(&mut self) -> Option<T> {
        let entry = self.queue.pop_front()?;
        self.delta_bytes -= entry.bytes;
        Some(entry.item)
    }

    /// Drops all queued packets and counts them as dropped frames.
    pub fn discard(&mut self) {
        self.dropped += self.queue.len() as u64;
        self.queue.clear();
        self.delta_bytes = 0;
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Packets discarded since the last call.
    pub fn take_dropped(&mut self) -> u64 {
        std::mem::take(&mut self.dropped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_deltas_in_order_behind_a_slow_keyframe() {
        let mut b = VideoBacklog::default();
        assert_eq!(b.push(0, 500_000, true), Pushed::Queued);
        for i in 1..=20 {
            assert_eq!(b.push(i, 10_000, false), Pushed::Queued);
        }
        let sent: Vec<i32> = std::iter::from_fn(|| b.pop()).collect();
        assert_eq!(sent, (0..=20).collect::<Vec<_>>());
        assert_eq!(b.take_dropped(), 0);
    }

    #[test]
    fn overflows_only_when_deltas_outweigh_the_keyframe() {
        let mut b = VideoBacklog::default();
        b.push(0, 300_000, true);
        b.pop();
        assert_eq!(b.push(1, 200_000, false), Pushed::Queued);
        assert_eq!(b.push(2, 100_000, false), Pushed::Queued);
        assert_eq!(b.push(3, 1, false), Pushed::Overflow);
        assert!(b.is_empty());
        assert_eq!(b.take_dropped(), 3);
        // The budget is free again after the overflow.
        assert_eq!(b.push(4, 200_000, false), Pushed::Queued);
    }

    #[test]
    fn keyframe_supersedes_unsent_packets() {
        let mut b = VideoBacklog::default();
        b.push(1, 1_000, false);
        b.push(2, 1_000, false);
        b.push(3, 50_000, true);
        assert_eq!(b.len(), 1);
        assert_eq!(b.pop(), Some(3));
        assert_eq!(b.take_dropped(), 2);
    }

    #[test]
    fn packet_count_is_bounded() {
        let mut b = VideoBacklog::default();
        for i in 0..MAX_PACKETS {
            assert_eq!(b.push(i, 1, false), Pushed::Queued);
        }
        assert_eq!(b.push(MAX_PACKETS, 1, false), Pushed::Overflow);
    }
}
