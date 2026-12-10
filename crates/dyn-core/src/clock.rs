//! Playback clock for lyrics and the progress bar.
//!
//! Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/ui.rs
//! `estimate_pos_at` / snap rule and `effective_lyrics_offset`, modified 2026-12-08:
//! event-driven (no per-frame convergence), backward jitter is held instead of eased.

use std::time::{Duration, Instant};

/// A backward correction larger than this is a real seek and is applied at once.
pub const LYRIC_SNAP_SECS: f64 = 0.35;

/// After the user seeks, samples for the same track are ignored this long: players
/// often still report the old position (or a paused blip) right after a seek.
pub const SEEK_HOLD: Duration = Duration::from_millis(1200);

/// Monotonic playback position: follows now-playing samples forward, but never
/// steps back for small backward jitter, so a lyric line never flickers back.
#[derive(Debug, Clone)]
pub struct LyricClock {
    key: String,
    anchor_pos: f64,
    anchor_at: Instant,
    rate: f64,
    playing: bool,
    duration: f64,
    hold_until: Option<Instant>,
}

impl Default for LyricClock {
    fn default() -> Self {
        Self::new()
    }
}

impl LyricClock {
    pub fn new() -> Self {
        LyricClock {
            key: String::new(),
            anchor_pos: 0.0,
            anchor_at: Instant::now(),
            rate: 1.0,
            playing: false,
            duration: 0.0,
            hold_until: None,
        }
    }

    /// Feed a now-playing sample (`sample_pos` = position at `now`).
    pub fn observe(&mut self, track_key: &str, sample_pos: f64, rate: f64, playing: bool, duration: f64, now: Instant) {
        if track_key == self.key && self.hold_until.is_some_and(|t| now < t) {
            // Just after a seek: ignore the (likely stale) position, keep play state.
            self.anchor_pos = self.position(now);
            self.anchor_at = now;
            self.rate = if rate.is_finite() { rate } else { 1.0 };
            self.playing = playing;
            return;
        }
        self.hold_until = None;
        let predicted = self.position(now);
        let snap = track_key != self.key
            || !playing
            || !self.playing
            || sample_pos > predicted
            || predicted - sample_pos >= LYRIC_SNAP_SECS;
        self.anchor_pos = if snap { sample_pos } else { predicted };
        self.anchor_at = now;
        if track_key != self.key {
            self.key = track_key.to_string();
        }
        self.rate = if rate.is_finite() { rate } else { 1.0 };
        self.playing = playing;
        self.duration = duration;
    }

    /// The user moved the playhead: jump there exactly.
    pub fn seek(&mut self, pos: f64, now: Instant) {
        self.anchor_pos = pos;
        self.anchor_at = now;
        self.hold_until = Some(now + SEEK_HOLD);
    }

    /// Position at `now`, clamped to `[0, duration]` when the duration is known.
    pub fn position(&self, now: Instant) -> f64 {
        let p = if self.playing {
            self.anchor_pos + now.saturating_duration_since(self.anchor_at).as_secs_f64() * self.rate
        } else {
            self.anchor_pos
        };
        if self.duration > 0.0 {
            p.clamp(0.0, self.duration)
        } else {
            p.max(0.0)
        }
    }
}

/// Lyric offset in seconds (positive = lyrics later). While audio goes to a
/// Bluetooth device its own offset replaces the global one; the per-track
/// fine-tune is added on top.
pub fn effective_lyric_offset(global_s: f64, bluetooth_s: f64, on_bluetooth: bool, per_track_s: f64) -> f64 {
    (if on_bluetooth { bluetooth_s } else { global_s }) + per_track_s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioDevice, AudioDeviceKind, AudioState};
    use std::time::{Duration, Instant};

    fn s(x: f64) -> Duration {
        Duration::from_secs_f64(x)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn advances_while_playing() {
        let t0 = Instant::now();
        let mut c = LyricClock::new();
        c.observe("k", 10.0, 1.0, true, 200.0, t0);
        assert!(close(c.position(t0 + s(1.0)), 11.0));
    }

    #[test]
    fn forward_sample_followed() {
        let t0 = Instant::now();
        let mut c = LyricClock::new();
        c.observe("k", 10.0, 1.0, true, 200.0, t0);
        c.observe("k", 11.2, 1.0, true, 200.0, t0 + s(1.0));
        assert!(close(c.position(t0 + s(1.0)), 11.2));
    }

    #[test]
    fn small_backward_jitter_ignored() {
        let t0 = Instant::now();
        let mut c = LyricClock::new();
        c.observe("k", 10.0, 1.0, true, 200.0, t0);
        c.observe("k", 10.8, 1.0, true, 200.0, t0 + s(1.0));
        assert!(close(c.position(t0 + s(1.0)), 11.0));
        assert!(close(c.position(t0 + s(2.0)), 12.0));
    }

    #[test]
    fn big_backward_jump_snaps() {
        let t0 = Instant::now();
        let mut c = LyricClock::new();
        c.observe("k", 10.0, 1.0, true, 200.0, t0);
        c.observe("k", 5.0, 1.0, true, 200.0, t0 + s(1.0));
        assert!(close(c.position(t0 + s(1.0)), 5.0));
    }

    #[test]
    fn track_change_snaps() {
        let t0 = Instant::now();
        let mut c = LyricClock::new();
        c.observe("a", 100.0, 1.0, true, 200.0, t0);
        c.observe("b", 0.5, 1.0, true, 200.0, t0 + s(1.0));
        assert!(close(c.position(t0 + s(1.0)), 0.5));
    }

    #[test]
    fn paused_is_frozen() {
        let t0 = Instant::now();
        let mut c = LyricClock::new();
        c.observe("k", 30.0, 1.0, false, 200.0, t0);
        assert!(close(c.position(t0 + s(5.0)), 30.0));
    }

    #[test]
    fn seek_then_stale_sample_within_threshold_is_ignored() {
        let t0 = Instant::now();
        let mut c = LyricClock::new();
        c.observe("k", 10.0, 1.0, true, 200.0, t0);
        c.seek(60.0, t0 + s(1.0));
        c.observe("k", 59.8, 1.0, true, 200.0, t0 + s(1.1));
        assert!(close(c.position(t0 + s(1.1)), 60.1));
    }

    #[test]
    fn samples_ignored_briefly_after_seek() {
        // Players often report the old position (or a paused blip) right after a seek.
        let t0 = Instant::now();
        let mut c = LyricClock::new();
        c.observe("k", 10.0, 1.0, true, 200.0, t0);
        c.seek(60.0, t0 + s(1.0));
        c.observe("k", 10.5, 1.0, false, 200.0, t0 + s(1.1));
        assert!(close(c.position(t0 + s(1.1)), 60.1));
        // After the hold, samples count again.
        c.observe("k", 30.0, 1.0, true, 200.0, t0 + s(2.5));
        assert!(close(c.position(t0 + s(2.5)), 30.0));
    }

    #[test]
    fn pause_during_seek_hold_is_kept() {
        let t0 = Instant::now();
        let mut c = LyricClock::new();
        c.observe("k", 10.0, 1.0, true, 200.0, t0);
        c.seek(60.0, t0 + s(1.0));
        // Paused 0.1 s after the seek (stale position ignored, pause applied).
        c.observe("k", 10.5, 0.0, false, 200.0, t0 + s(1.1));
        assert!(close(c.position(t0 + s(3.0)), 60.1));
    }

    #[test]
    fn clamped_to_duration() {
        let t0 = Instant::now();
        let mut c = LyricClock::new();
        c.observe("k", 199.5, 1.0, true, 200.0, t0);
        assert!(close(c.position(t0 + s(5.0)), 200.0));
    }

    #[test]
    fn offset_bluetooth_replaces_global() {
        assert!(close(effective_lyric_offset(0.1, 0.22, false, 0.05), 0.15));
        assert!(close(effective_lyric_offset(0.1, 0.22, true, 0.05), 0.27));
    }

    #[test]
    fn default_bluetooth_detection() {
        let dev = |id, kind| AudioDevice { id, kind, ..Default::default() };
        let mut a = AudioState {
            default_output: Some(2),
            outputs: vec![dev(1, AudioDeviceKind::BuiltInSpeaker), dev(2, AudioDeviceKind::Bluetooth)],
            volume: 0.5,
            muted: false,
        };
        assert!(a.default_is_bluetooth());
        a.default_output = Some(1);
        assert!(!a.default_is_bluetooth());
        a.default_output = None;
        assert!(!a.default_is_bluetooth());
    }
}
