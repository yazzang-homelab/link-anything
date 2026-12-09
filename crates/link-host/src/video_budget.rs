//! Backlog-age & Input-RTT Video Congestion Governor ("Disposable Video").
//!
//! Protects interactive control latency by treating rising input/ping RTT queuing delay
//! (`q = rtt_ms - baseline_rtt_ms`) and video queue drops as immediate signals to throttle video:
//! 1. **Instant zero-restart FPS pacing**: reduces outgoing non-keyframe FPS immediately without
//!    killing/respawning FFmpeg.
//! 2. **Hysteresis-guarded bitrate/resolution step-down**: only changes `QualityBucket` after
//!    sustained congestion (>= 3s) with a >= 5s cooldown between bucket changes to avoid oscillation.

use std::time::{Duration, Instant};

use crate::rtc::QualityBucket;

const BITRATE_TIERS: [f32; 4] = [1.0, 0.60, 0.35, 0.20];
const SUSTAINED_CONGESTION_FOR_BUCKET: Duration = Duration::from_secs(3);
const SUSTAINED_CLEAN_FOR_RECOVERY: Duration = Duration::from_secs(6);
const BUCKET_CHANGE_COOLDOWN: Duration = Duration::from_secs(5);
const BASELINE_RESET_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetAction {
    None,
    PacingAdjusted,
    BucketChanged,
}

#[derive(Debug, Clone)]
pub struct VideoBudgetGovernor {
    base_fps: u32,
    target_fps: u32,
    tier_idx: usize,
    baseline_rtt_ms: Option<u32>,
    baseline_updated_at: Instant,
    congested_since: Option<Instant>,
    clean_since: Option<Instant>,
    last_bucket_change: Instant,
    last_frame_sent: Option<Instant>,
}

impl VideoBudgetGovernor {
    pub fn new(base_fps: u32) -> Self {
        let now = Instant::now();
        let clamped = base_fps.clamp(5, 60);
        Self {
            base_fps: clamped,
            target_fps: clamped,
            tier_idx: 0,
            baseline_rtt_ms: None,
            baseline_updated_at: now,
            congested_since: None,
            clean_since: None,
            last_bucket_change: now - BUCKET_CHANGE_COOLDOWN,
            last_frame_sent: None,
        }
    }

    pub fn set_base_fps(&mut self, base_fps: u32) {
        self.base_fps = base_fps.clamp(5, 60);
        if self.target_fps > self.base_fps {
            self.target_fps = self.base_fps;
        }
    }

    pub fn target_fps(&self) -> u32 {
        self.target_fps
    }

    pub fn bitrate_scale(&self) -> f32 {
        BITRATE_TIERS[self.tier_idx]
    }

    pub fn baseline_rtt_ms(&self) -> Option<u32> {
        self.baseline_rtt_ms
    }

    pub fn on_rtt_sample(&mut self, rtt_ms: u32, now: Instant) -> BudgetAction {
        match self.baseline_rtt_ms {
            None => {
                self.baseline_rtt_ms = Some(rtt_ms);
                self.baseline_updated_at = now;
            }
            Some(base) => {
                if rtt_ms <= base {
                    self.baseline_rtt_ms = Some(rtt_ms);
                    self.baseline_updated_at = now;
                } else if now.duration_since(self.baseline_updated_at) >= BASELINE_RESET_INTERVAL {
                    // Gently drift baseline upward if network path permanently shifted.
                    self.baseline_rtt_ms =
                        Some(((base as f32 * 0.8) + (rtt_ms as f32 * 0.2)) as u32);
                    self.baseline_updated_at = now;
                }
            }
        }

        let base = self.baseline_rtt_ms.unwrap_or(rtt_ms);
        let q_ms = rtt_ms.saturating_sub(base);

        if q_ms > 30 {
            self.clean_since = None;
            let congested_at = *self.congested_since.get_or_insert(now);
            let prev_fps = self.target_fps;
            self.target_fps = ((self.target_fps as f32 * 0.75).floor() as u32).max(10);

            if now.duration_since(congested_at) >= SUSTAINED_CONGESTION_FOR_BUCKET
                && now.duration_since(self.last_bucket_change) >= BUCKET_CHANGE_COOLDOWN
                && self.tier_idx + 1 < BITRATE_TIERS.len()
            {
                self.tier_idx += 1;
                self.last_bucket_change = now;
                self.congested_since = Some(now);
                return BudgetAction::BucketChanged;
            }
            if self.target_fps != prev_fps {
                return BudgetAction::PacingAdjusted;
            }
        } else if q_ms < 12 {
            self.congested_since = None;
            let clean_at = *self.clean_since.get_or_insert(now);
            let prev_fps = self.target_fps;
            if now.duration_since(clean_at) >= Duration::from_secs(2)
                && self.target_fps < self.base_fps
            {
                self.target_fps = (self.target_fps + 5).min(self.base_fps);
            }
            if now.duration_since(clean_at) >= SUSTAINED_CLEAN_FOR_RECOVERY
                && now.duration_since(self.last_bucket_change) >= BUCKET_CHANGE_COOLDOWN
                && self.tier_idx > 0
            {
                self.tier_idx -= 1;
                self.last_bucket_change = now;
                self.clean_since = Some(now);
                return BudgetAction::BucketChanged;
            }
            if self.target_fps != prev_fps {
                return BudgetAction::PacingAdjusted;
            }
        } else {
            // Neutral band (12..=30ms): hold steady to prevent oscillation.
            self.clean_since = None;
        }

        BudgetAction::None
    }

    pub fn on_video_drop(&mut self, now: Instant) -> BudgetAction {
        self.clean_since = None;
        let congested_at = *self.congested_since.get_or_insert(now);
        let prev_fps = self.target_fps;
        self.target_fps = ((self.target_fps as f32 * 0.70).floor() as u32).max(10);

        if now.duration_since(congested_at) >= SUSTAINED_CONGESTION_FOR_BUCKET
            && now.duration_since(self.last_bucket_change) >= BUCKET_CHANGE_COOLDOWN
            && self.tier_idx + 1 < BITRATE_TIERS.len()
        {
            self.tier_idx += 1;
            self.last_bucket_change = now;
            self.congested_since = Some(now);
            return BudgetAction::BucketChanged;
        }
        if self.target_fps != prev_fps {
            BudgetAction::PacingAdjusted
        } else {
            BudgetAction::None
        }
    }

    /// Gates outgoing non-keyframe packets to `target_fps` without restarting the encoder.
    /// Keyframes always pass through so H.264/Tile reference chains stay intact.
    pub fn should_send_frame(&mut self, now: Instant, is_keyframe: bool) -> bool {
        if is_keyframe || self.target_fps >= self.base_fps {
            self.last_frame_sent = Some(now);
            return true;
        }
        let min_gap = Duration::from_millis((1000 / self.target_fps.max(1)).max(1) as u64);
        match self.last_frame_sent {
            Some(prev) if now.duration_since(prev) < min_gap => false,
            _ => {
                self.last_frame_sent = Some(now);
                true
            }
        }
    }

    pub fn effective_bucket(&self, base: QualityBucket) -> QualityBucket {
        let scale = BITRATE_TIERS[self.tier_idx];
        let bitrate_kbps = if base.bitrate_kbps > 0 {
            ((base.bitrate_kbps as f32 * scale).round() as u32).clamp(400, base.bitrate_kbps)
        } else {
            0
        };
        let max_edge = if self.tier_idx >= 2 {
            base.max_edge.min(1280)
        } else {
            base.max_edge
        };
        QualityBucket {
            fps: self.target_fps.min(base.fps),
            max_edge,
            bitrate_kbps,
            jpeg_quality: base.jpeg_quality,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_budget_governor_adapts_on_queuing_delay_and_recovers_cleanly() {
        let mut gov = VideoBudgetGovernor::new(60);
        let t0 = Instant::now();

        // Establish baseline RTT = 80ms
        assert_eq!(gov.on_rtt_sample(80, t0), BudgetAction::None);
        assert_eq!(gov.target_fps(), 60);
        assert_eq!(gov.bitrate_scale(), 1.0);

        // Spike to 130ms (q = 50ms > 30ms) -> immediate FPS pacing cut, no bucket thrash yet
        assert_eq!(
            gov.on_rtt_sample(130, t0 + Duration::from_millis(500)),
            BudgetAction::PacingAdjusted
        );
        assert!(gov.target_fps() < 60);
        assert_eq!(gov.bitrate_scale(), 1.0);

        // Sustained congestion >= 3s -> bitrate tier steps down once
        assert_eq!(
            gov.on_rtt_sample(140, t0 + Duration::from_secs(4)),
            BudgetAction::BucketChanged
        );
        assert_eq!(gov.bitrate_scale(), 0.60);

        // Clean RTT (82ms, q = 2ms < 12ms) for >= 6s + cooldown -> recovers tier back to 1.0
        assert_eq!(
            gov.on_rtt_sample(82, t0 + Duration::from_secs(5)),
            BudgetAction::None
        );
        assert_eq!(
            gov.on_rtt_sample(82, t0 + Duration::from_secs(12)),
            BudgetAction::BucketChanged
        );
        assert_eq!(gov.bitrate_scale(), 1.0);
    }

    #[test]
    fn effective_bucket_scales_bitrate_and_resolution_only_at_severe_tiers() {
        let mut gov = VideoBudgetGovernor::new(60);
        let base = QualityBucket {
            fps: 60,
            max_edge: 1920,
            bitrate_kbps: 6000,
            jpeg_quality: 0,
        };
        assert_eq!(gov.effective_bucket(base).bitrate_kbps, 6000);
        assert_eq!(gov.effective_bucket(base).max_edge, 1920);

        let t0 = Instant::now();
        gov.on_video_drop(t0);
        gov.on_video_drop(t0 + Duration::from_secs(4));
        assert_eq!(gov.effective_bucket(base).bitrate_kbps, 3600);
        assert_eq!(gov.effective_bucket(base).max_edge, 1920);

        gov.on_video_drop(t0 + Duration::from_secs(10));
        assert_eq!(gov.effective_bucket(base).bitrate_kbps, 2100);
        assert_eq!(gov.effective_bucket(base).max_edge, 1280);
    }
}
