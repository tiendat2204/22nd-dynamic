//! Stale-artwork gate on track change.
//!
//! Players often announce the new title before the new cover, so for a moment
//! the previous track's artwork rides along with the new track. The gate hides
//! the previous cover after a track change; when the two tracks plausibly share
//! a cover (same album or artist) it is accepted again after [`STALE_GRACE`].
//!
//! Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/media.rs
//! `ThumbnailTracker` + `tracks_may_share_artwork`, modified 2026-12-08: keyed by
//! artwork id, no retry window (the macOS adapter streams changes).

use std::time::{Duration, Instant};

use dyn_core::NowPlaying;

pub const STALE_GRACE: Duration = Duration::from_millis(2200);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtDecision {
    /// Leave the shown artwork as it is.
    Keep,
    /// Show the artwork with this id.
    Show(String),
    /// Hide the artwork (placeholder).
    Clear,
}

#[derive(Debug, Default)]
pub struct ArtworkGate {
    current: Option<String>,
    stale: Option<String>,
    /// `Some(t)`: the stale id is accepted from `t` on. `None`: rejected for good.
    allow_after: Option<Instant>,
}

impl ArtworkGate {
    pub fn observe(&mut self, prev: Option<&NowPlaying>, next: &NowPlaying, track_changed: bool, now: Instant) -> ArtDecision {
        if track_changed {
            // Keep the rejected id across quick skips until a new cover is accepted.
            if let Some(c) = self.current.take() {
                self.stale = Some(c);
            }
            self.allow_after = match prev {
                Some(p) if shares_art(p, next) => Some(now + STALE_GRACE),
                _ => None,
            };
        }
        let changed = |d| if track_changed { ArtDecision::Clear } else { d };
        let Some(id) = next.artwork_id.as_deref() else {
            return changed(ArtDecision::Keep);
        };
        let rejected = self.stale.as_deref() == Some(id) && self.allow_after.is_none_or(|t| now < t);
        if rejected {
            return changed(ArtDecision::Keep);
        }
        if self.current.as_deref() != Some(id) {
            self.current = Some(id.to_string());
            self.stale = None;
            self.allow_after = None;
            return ArtDecision::Show(id.to_string());
        }
        ArtDecision::Keep
    }

    /// When a held-back shared cover becomes acceptable (schedule one re-check).
    pub fn recheck_at(&self) -> Option<Instant> {
        self.stale.as_ref().and(self.allow_after)
    }
}

/// Consecutive tracks plausibly share a cover: same non-empty album or artist.
fn shares_art(a: &NowPlaying, b: &NowPlaying) -> bool {
    let same = |x: &str, y: &str| !x.trim().is_empty() && x.trim().eq_ignore_ascii_case(y.trim());
    same(&a.album, &b.album) || same(&a.artist, &b.artist)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant, SystemTime};

    fn t(artist: &str, album: &str, art: Option<&str>) -> NowPlaying {
        NowPlaying {
            title: "T".into(),
            artist: artist.into(),
            album: album.into(),
            duration: 200.0,
            elapsed: 0.0,
            timestamp: SystemTime::now(),
            playback_rate: 1.0,
            is_playing: true,
            bundle_id: "com.spotify.client".into(),
            artwork: None,
            artwork_id: art.map(String::from),
            shuffle: None,
            repeat: None,
        }
    }

    #[test]
    fn new_art_shown() {
        let now = Instant::now();
        let mut g = ArtworkGate::default();
        let a = t("X", "", Some("a"));
        assert_eq!(g.observe(None, &a, true, now), ArtDecision::Show("a".into()));
        assert_eq!(g.observe(Some(&a), &a, false, now), ArtDecision::Keep);
    }

    #[test]
    fn unrelated_track_stale_art_rejected_forever() {
        let now = Instant::now();
        let mut g = ArtworkGate::default();
        let a = t("X", "", Some("a"));
        let b = t("Y", "", Some("a"));
        g.observe(None, &a, true, now);
        assert_eq!(g.observe(Some(&a), &b, true, now), ArtDecision::Clear);
        assert_eq!(g.recheck_at(), None);
        assert_eq!(g.observe(Some(&b), &b, false, now + Duration::from_secs(5)), ArtDecision::Keep);
    }

    #[test]
    fn same_album_same_art_accepted_after_grace() {
        let t0 = Instant::now();
        let mut g = ArtworkGate::default();
        let a = t("X", "Z", Some("a"));
        let b = t("X", "Z", Some("a"));
        g.observe(None, &a, true, t0);
        assert_eq!(g.observe(Some(&a), &b, true, t0), ArtDecision::Clear);
        assert_eq!(g.recheck_at(), Some(t0 + STALE_GRACE));
        assert_eq!(g.observe(Some(&b), &b, false, t0 + Duration::from_millis(2300)), ArtDecision::Show("a".into()));
    }

    #[test]
    fn second_change_during_grace_keeps_stale_id() {
        let t0 = Instant::now();
        let mut g = ArtworkGate::default();
        let a = t("X", "Z", Some("a"));
        let b = t("X", "Z", Some("a"));
        let c = t("Y", "", Some("a"));
        g.observe(None, &a, true, t0);
        assert_eq!(g.observe(Some(&a), &b, true, t0), ArtDecision::Clear);
        // Skip again before the grace ends; source still reports A's cover.
        assert_eq!(g.observe(Some(&b), &c, true, t0 + Duration::from_millis(500)), ArtDecision::Clear);
        assert_eq!(g.observe(Some(&c), &c, false, t0 + Duration::from_secs(5)), ArtDecision::Keep);
    }

    #[test]
    fn fresh_art_after_change_shown() {
        let now = Instant::now();
        let mut g = ArtworkGate::default();
        let a = t("X", "", Some("a"));
        let b = t("Y", "", Some("b"));
        g.observe(None, &a, true, now);
        assert_eq!(g.observe(Some(&a), &b, true, now), ArtDecision::Show("b".into()));
    }

    #[test]
    fn missing_art_on_change_clears() {
        let now = Instant::now();
        let mut g = ArtworkGate::default();
        let a = t("X", "", Some("a"));
        let b = t("Y", "", None);
        g.observe(None, &a, true, now);
        assert_eq!(g.observe(Some(&a), &b, true, now), ArtDecision::Clear);
    }
}
