//! Suppresses `NowPlaying` events that carry no meaningful change and strips
//! artwork bytes that the consumer has already received.

use dyn_core::NowPlaying;

/// Elapsed-time drift (seconds) from which a sample counts as a seek. Matches
/// the lyric clock's snap threshold so every seek it would act on gets through.
const SEEK_TOLERANCE: f64 = dyn_core::clock::LYRIC_SNAP_SECS;

#[derive(Default)]
pub struct Deduper {
    /// `None` = nothing emitted yet; `Some(None)` = last emitted "nothing playing".
    last: Option<Option<NowPlaying>>,
}

impl Deduper {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the event payload to emit, or `None` to suppress.
    ///
    /// When emitted, `artwork` is `Some` only if `artwork_id` differs from the
    /// last emitted one; otherwise the bytes are dropped (the id is kept) and
    /// the consumer keeps using its cached image.
    pub fn filter(&mut self, next: Option<NowPlaying>) -> Option<Option<NowPlaying>> {
        let prev = self.last.as_ref().map(|p| p.as_ref());
        let changed = match (prev, next.as_ref()) {
            (None, _) => true,
            (Some(None), None) => false,
            (Some(None), Some(_)) | (Some(Some(_)), None) => true,
            (Some(Some(a)), Some(b)) => meaningful_change(a, b),
        };
        if !changed {
            return None;
        }
        let prev_art = prev.flatten().and_then(|p| p.artwork_id.clone());
        let mut out = next.clone();
        if let Some(np) = out.as_mut() {
            if np.artwork_id.is_some() && np.artwork_id == prev_art {
                np.artwork = None;
            }
        }
        self.last = Some(next);
        Some(out)
    }

    /// Forget history so the next sample is always emitted (e.g. after a restart).
    pub fn reset(&mut self) {
        self.last = None;
    }
}

pub fn meaningful_change(a: &NowPlaying, b: &NowPlaying) -> bool {
    if a.title != b.title
        || a.artist != b.artist
        || a.album != b.album
        || a.bundle_id != b.bundle_id
        || a.is_playing != b.is_playing
        || a.artwork_id != b.artwork_id
        || a.shuffle != b.shuffle
        || a.repeat != b.repeat
        || (a.playback_rate - b.playback_rate).abs() > 1e-3
        || (a.duration - b.duration).abs() > 0.5
    {
        return true;
    }
    // Same track & state: only a position jump (seek) matters.
    let expected = extrapolate(a, b);
    (expected - b.elapsed).abs() >= SEEK_TOLERANCE
}

/// Where `a` predicts playback to be at `b.timestamp`.
fn extrapolate(a: &NowPlaying, b: &NowPlaying) -> f64 {
    let dt = match b.timestamp.duration_since(a.timestamp) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    };
    a.elapsed + dt * a.playback_rate
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::{Duration, UNIX_EPOCH};

    fn np(title: &str, elapsed: f64, t: u64) -> NowPlaying {
        NowPlaying {
            title: title.into(),
            artist: "a".into(),
            album: "b".into(),
            duration: 200.0,
            elapsed,
            timestamp: UNIX_EPOCH + Duration::from_secs(t),
            playback_rate: 1.0,
            is_playing: true,
            bundle_id: "com.spotify.client".into(),
            artwork: Some(Arc::new(vec![1, 2, 3])),
            artwork_id: Some("x".into()),
            shuffle: None,
            repeat: None,
        }
    }

    #[test]
    fn first_sample_always_emitted_with_artwork() {
        let mut d = Deduper::new();
        let out = d.filter(Some(np("t", 0.0, 100))).unwrap().unwrap();
        assert!(out.artwork.is_some());
    }

    #[test]
    fn first_none_emitted_once() {
        let mut d = Deduper::new();
        assert_eq!(d.filter(None), Some(None));
        assert_eq!(d.filter(None), None);
    }

    #[test]
    fn shuffle_or_repeat_change_is_emitted() {
        let mut d = Deduper::new();
        d.filter(Some(np("t", 10.0, 100)));
        let mut n = np("t", 10.0, 100);
        n.shuffle = Some(true);
        assert!(d.filter(Some(n.clone())).is_some());
        n.repeat = Some(dyn_core::RepeatMode::One);
        assert!(d.filter(Some(n)).is_some());
    }

    #[test]
    fn steady_progress_is_suppressed() {
        let mut d = Deduper::new();
        d.filter(Some(np("t", 10.0, 100)));
        assert!(d.filter(Some(np("t", 15.2, 105))).is_none());
    }

    #[test]
    fn small_backward_seek_is_emitted() {
        // 1 s back: above the lyric clock's 0.35 s snap threshold.
        let mut d = Deduper::new();
        d.filter(Some(np("t", 10.0, 100)));
        assert!(d.filter(Some(np("t", 10.0, 101))).is_some());
    }

    #[test]
    fn steady_jitter_below_threshold_is_suppressed() {
        let mut d = Deduper::new();
        d.filter(Some(np("t", 10.0, 100)));
        assert!(d.filter(Some(np("t", 10.8, 101))).is_none());
    }

    #[test]
    fn seek_is_emitted_without_artwork_bytes() {
        let mut d = Deduper::new();
        d.filter(Some(np("t", 10.0, 100)));
        let out = d.filter(Some(np("t", 90.0, 101))).unwrap().unwrap();
        assert!(out.artwork.is_none());
        assert_eq!(out.artwork_id.as_deref(), Some("x"));
    }

    #[test]
    fn pause_and_track_change_emitted() {
        let mut d = Deduper::new();
        d.filter(Some(np("t", 10.0, 100)));
        let mut p = np("t", 10.0, 100);
        p.is_playing = false;
        p.playback_rate = 0.0;
        assert!(d.filter(Some(p)).is_some());
        assert!(d.filter(Some(np("other", 0.0, 120))).is_some());
    }

    #[test]
    fn artwork_change_resends_bytes() {
        let mut d = Deduper::new();
        d.filter(Some(np("t", 10.0, 100)));
        let mut n = np("t", 10.0, 100);
        n.artwork_id = Some("y".into());
        let out = d.filter(Some(n)).unwrap().unwrap();
        assert!(out.artwork.is_some());
    }

    #[test]
    fn stop_emits_none() {
        let mut d = Deduper::new();
        d.filter(Some(np("t", 10.0, 100)));
        assert_eq!(d.filter(None), Some(None));
    }
}
