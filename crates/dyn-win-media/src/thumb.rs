//! Artwork bookkeeping across track changes.
//!
//! Chromium delivers metadata in two steps: the first `MediaPropertiesChanged`
//! carries the new title / artist while `Thumbnail` is still empty or still the
//! PREVIOUS track's bitmap; the real cover arrives 0.2 - 1.5 s later in a second
//! event. [`ThumbnailTracker`] rejects the stale bitmap, accepts the new one, and
//! asks for a few slow retries after a track change in case no second event comes.
//!
//! Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/media.rs, modified 2026-12-08
//! (content ids are `dyn_media::artwork_id`; the tracker owns the current art).

use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long the previous track's identical bitmap is refused when the two
/// tracks may legitimately share a cover (same album / artist).
pub(crate) const STALE_REJECT_WINDOW: Duration = Duration::from_millis(2200);
/// How long after a track change an empty / rejected thumbnail is retried.
pub(crate) const RETRY_WINDOW: Duration = Duration::from_millis(4500);
/// Gap between retries (no event arrives for a missing cover, so we ask again).
pub(crate) const RETRY_INTERVAL: Duration = Duration::from_secs(1);

/// Encoded cover image (PNG / JPEG) and its content id.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Art {
    pub bytes: Arc<Vec<u8>>,
    pub id: String,
}

impl Art {
    pub fn new(bytes: Vec<u8>) -> Self {
        let id = dyn_media::artwork_id(&bytes);
        Art { bytes: Arc::new(bytes), id }
    }
}

#[derive(Default)]
pub(crate) struct ThumbnailTracker {
    current: Option<Art>,
    stale_prev_id: Option<String>,
    /// `Some(deadline)`: identical art is refused until then, accepted after.
    /// `None` with a `stale_prev_id`: the previous bytes are always refused
    /// (unrelated tracks must never inherit each other's cover).
    stale_allow_after: Option<Instant>,
    retry_until: Option<Instant>,
}

impl ThumbnailTracker {
    pub fn current(&self) -> Option<&Art> {
        self.current.as_ref()
    }

    /// A different track started. `may_share_art`: same album / artist as before.
    pub fn on_track_changed(&mut self, now: Instant, may_share_art: bool) {
        match self.current.take() {
            Some(prev) => {
                self.stale_prev_id = Some(prev.id);
                self.stale_allow_after = may_share_art.then(|| now + STALE_REJECT_WINDOW);
            }
            None => {
                self.stale_prev_id = None;
                self.stale_allow_after = None;
            }
        }
        self.retry_until = Some(now + RETRY_WINDOW);
    }

    /// Forget everything (session ended).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Still inside the post-track-change retry window.
    #[cfg(test)]
    pub fn is_retrying(&self, now: Instant) -> bool {
        self.retry_until.is_some_and(|u| now < u)
    }

    /// Time until the next scheduled re-read, while a retry window is open
    /// (zero once the window has lapsed but not yet been closed by a read).
    pub fn next_retry_in(&self, now: Instant) -> Option<Duration> {
        let until = self.retry_until?;
        Some(until.saturating_duration_since(now).min(RETRY_INTERVAL))
    }

    /// Whether the thumbnail should be read on this refresh.
    pub fn should_read(&self, track_changed: bool, props_changed: bool) -> bool {
        track_changed || props_changed || self.retry_until.is_some()
    }

    /// Feeds a freshly read thumbnail (or `None` when absent). Returns true when
    /// the current art changed. Every path closes an expired retry window.
    pub fn apply(&mut self, read: Option<Art>, now: Instant) -> bool {
        let expired = self.retry_until.is_some_and(|u| now >= u);
        let close_if_expired = |t: &mut Self| {
            if expired {
                t.retry_until = None;
            }
        };
        let Some(art) = read else {
            close_if_expired(self);
            return false;
        };

        let stale = self.stale_prev_id.as_deref() == Some(art.id.as_str())
            && self.stale_allow_after.map(|u| now < u).unwrap_or(true);
        if stale {
            close_if_expired(self);
            return false;
        }

        self.stale_prev_id = None;
        self.stale_allow_after = None;
        close_if_expired(self);
        if self.current.as_ref().map(|c| &c.id) == Some(&art.id) {
            return false;
        }
        self.current = Some(art);
        self.retry_until = None;
        true
    }
}

/// Two consecutive tracks plausibly share a cover: same non-empty album or the
/// same non-empty artist.
pub(crate) fn tracks_may_share_artwork(
    prev_artist: &str,
    prev_album: &str,
    next_artist: &str,
    next_album: &str,
) -> bool {
    let (pa, na) = (prev_album.trim(), next_album.trim());
    if !pa.is_empty() && pa.eq_ignore_ascii_case(na) {
        return true;
    }
    let (par, nar) = (prev_artist.trim(), next_artist.trim());
    !par.is_empty() && par.eq_ignore_ascii_case(nar)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn art(fill: u8, len: usize) -> Art {
        Art::new(vec![fill; len])
    }

    #[test]
    fn share_artwork_rules() {
        assert!(tracks_may_share_artwork("A", "Album", "B", "album"));
        assert!(tracks_may_share_artwork("Queen", "x", "queen", "y"));
        assert!(!tracks_may_share_artwork("A", "", "B", ""));
        assert!(!tracks_may_share_artwork("", "", "", ""));
        assert!(!tracks_may_share_artwork("A", "One", "B", "Two"));
    }

    #[test]
    fn first_art_is_accepted_and_unchanged_art_is_not_a_change() {
        let mut t = ThumbnailTracker::default();
        let t0 = Instant::now();
        t.on_track_changed(t0, false);
        assert!(t.apply(Some(art(1, 64)), t0));
        assert_eq!(t.current().unwrap().id, art(1, 64).id);
        assert!(!t.apply(Some(art(1, 64)), t0));
    }

    #[test]
    fn stale_previous_cover_is_rejected_and_the_real_one_accepted() {
        let mut t = ThumbnailTracker::default();
        let t0 = Instant::now();
        t.on_track_changed(t0, false);
        assert!(t.apply(Some(art(1, 64)), t0));

        // Track B by a different artist: event 1 still carries A's bitmap.
        let t1 = t0 + Duration::from_secs(10);
        t.on_track_changed(t1, tracks_may_share_artwork("X", "Y", "Z", ""));
        assert!(t.current().is_none(), "old cover must not linger on the new track");
        assert!(!t.apply(Some(art(1, 64)), t1));
        // ... even 3 s later it must never leak onto the unrelated track.
        assert!(!t.apply(Some(art(1, 64)), t1 + Duration::from_secs(3)));
        assert!(t.current().is_none());
        // Event 2: the real cover.
        assert!(t.apply(Some(art(2, 96)), t1 + Duration::from_millis(450)));
        assert_eq!(t.current().unwrap().id, art(2, 96).id);
    }

    #[test]
    fn same_album_cover_is_held_during_the_race_window_then_accepted() {
        let mut t = ThumbnailTracker::default();
        let t0 = Instant::now();
        t.on_track_changed(t0, false);
        t.apply(Some(art(2, 96)), t0);

        let t1 = t0 + Duration::from_secs(20);
        t.on_track_changed(t1, tracks_may_share_artwork("Artist", "Same Album", "Artist", "Same Album"));
        assert!(!t.apply(Some(art(2, 96)), t1));
        assert!(t.current().is_none());
        let later = t1 + STALE_REJECT_WINDOW + Duration::from_millis(50);
        assert!(t.apply(Some(art(2, 96)), later));
        assert_eq!(t.current().unwrap().id, art(2, 96).id);
    }

    #[test]
    fn retry_window_schedules_slow_rereads_then_closes() {
        let mut t = ThumbnailTracker::default();
        let t0 = Instant::now();
        assert!(!t.is_retrying(t0));
        assert_eq!(t.next_retry_in(t0), None);
        assert!(!t.should_read(false, false));

        t.on_track_changed(t0, false);
        assert!(t.is_retrying(t0));
        assert!(t.should_read(false, false));
        assert_eq!(t.next_retry_in(t0), Some(RETRY_INTERVAL));
        // near the end of the window the wait shrinks to the remainder
        let near = t0 + RETRY_WINDOW - Duration::from_millis(200);
        assert_eq!(t.next_retry_in(near), Some(Duration::from_millis(200)));

        // an empty read after expiry closes the window
        let after = t0 + RETRY_WINDOW + Duration::from_millis(1);
        assert!(!t.apply(None, after));
        assert!(!t.is_retrying(after));
        assert!(!t.should_read(false, false));
    }

    #[test]
    fn accepting_art_closes_the_retry_window() {
        let mut t = ThumbnailTracker::default();
        let t0 = Instant::now();
        t.on_track_changed(t0, false);
        assert!(t.apply(Some(art(3, 10)), t0 + Duration::from_millis(300)));
        assert!(!t.is_retrying(t0 + Duration::from_millis(300)));
    }

    #[test]
    fn props_change_or_track_change_triggers_a_read() {
        let t = ThumbnailTracker::default();
        assert!(t.should_read(true, false));
        assert!(t.should_read(false, true));
        assert!(!t.should_read(false, false));
    }

    #[test]
    fn reset_clears_everything() {
        let mut t = ThumbnailTracker::default();
        let t0 = Instant::now();
        t.on_track_changed(t0, false);
        t.apply(Some(art(1, 8)), t0);
        t.reset();
        assert!(t.current().is_none());
        assert!(!t.is_retrying(t0));
    }
}
