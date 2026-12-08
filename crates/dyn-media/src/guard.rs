//! Playing-music guard for Web Browsing Mode.
//!
//! macOS reports a single "now playing" app: the last one to start audio. When
//! a browser clip starts while Spotify plays, now-playing switches to the clip,
//! the noise filter drops it, and the island would lose the music. The guard
//! remembers the last *playing, real* track and keeps showing it until it ends.
//!
//! Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/media.rs
//! `PlayingMusicGuard`, modified 2026-12-08: single-session macOS model,
//! noise rules from [`crate::is_noise`].

use std::time::{Duration, SystemTime};

use dyn_core::NowPlaying;

use crate::is_noise;

/// Tracks shorter than this have no trustworthy end; use [`UNKNOWN_HOLD`].
const MIN_TIMED_TRACK_S: f64 = 15.0;
/// How long a track with unknown duration is held.
const UNKNOWN_HOLD: Duration = Duration::from_secs(600);

#[derive(Debug, Default)]
pub struct MusicGuard {
    held: Option<NowPlaying>,
}

impl MusicGuard {
    /// Filter a now-playing update (Web Browsing Mode on). Returns what to show.
    pub fn filter(&mut self, next: Option<NowPlaying>) -> Option<NowPlaying> {
        if let Some(n) = next.filter(|n| !is_noise(n)) {
            if n.is_playing {
                self.held = Some(n.clone());
            } else if self.held.as_ref().is_some_and(|h| h.track_key() == n.track_key()) {
                self.held = None;
            }
            return Some(n);
        }
        if self.held.as_ref().is_some_and(alive) {
            return self.held.clone();
        }
        self.held = None;
        None
    }

    pub fn is_holding(&self) -> bool {
        self.held.is_some()
    }
}

/// Still within the real track (never fakes endless playback).
fn alive(h: &NowPlaying) -> bool {
    if h.duration >= MIN_TIMED_TRACK_S {
        let elapsed = SystemTime::now().duration_since(h.timestamp).unwrap_or_default().as_secs_f64();
        let rate = if h.playback_rate > 0.0 { h.playback_rate } else { 1.0 };
        h.elapsed + elapsed * rate < h.duration
    } else {
        SystemTime::now().duration_since(h.timestamp).unwrap_or_default() < UNKNOWN_HOLD
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_core::NowPlaying;
    use std::time::{Duration, SystemTime};

    fn np(bundle: &str, title: &str, artist: &str, duration: f64, ago: f64, playing: bool) -> NowPlaying {
        NowPlaying {
            title: title.into(),
            artist: artist.into(),
            album: String::new(),
            duration,
            elapsed: 10.0,
            timestamp: SystemTime::now() - Duration::from_secs_f64(ago),
            playback_rate: if playing { 1.0 } else { 0.0 },
            is_playing: playing,
            bundle_id: bundle.into(),
            artwork: None,
            artwork_id: None,
        }
    }

    fn spotify(ago: f64, playing: bool) -> NowPlaying {
        np("com.spotify.client", "Midnight City", "M83", 243.0, ago, playing)
    }

    fn shorts() -> NowPlaying {
        np("com.google.Chrome", "funny cat #shorts", "", 30.0, 0.0, true)
    }

    #[test]
    fn clip_does_not_replace_playing_music() {
        let mut g = MusicGuard::default();
        g.filter(Some(spotify(0.0, true)));
        let shown = g.filter(Some(shorts()));
        assert_eq!(shown.map(|n| n.title), Some("Midnight City".to_string()));
    }

    #[test]
    fn none_while_guarded_keeps_music() {
        let mut g = MusicGuard::default();
        g.filter(Some(spotify(0.0, true)));
        assert_eq!(g.filter(None).map(|n| n.title), Some("Midnight City".to_string()));
    }

    #[test]
    fn guard_expires_at_track_end() {
        let mut g = MusicGuard::default();
        let mut s = np("com.spotify.client", "Song", "Artist", 200.0, 195.0, true);
        s.elapsed = 10.0;
        g.filter(Some(s));
        assert_eq!(g.filter(Some(shorts())), None);
        assert!(!g.is_holding());
    }

    #[test]
    fn unknown_duration_expires_after_ten_minutes() {
        let mut g = MusicGuard::default();
        g.filter(Some(np("com.spotify.client", "Radio", "Station", 0.0, 601.0, true)));
        assert_eq!(g.filter(Some(shorts())), None);
    }

    #[test]
    fn pause_drops_guard() {
        let mut g = MusicGuard::default();
        g.filter(Some(spotify(0.0, true)));
        let paused = g.filter(Some(spotify(0.0, false)));
        assert_eq!(paused.map(|n| n.is_playing), Some(false));
        assert_eq!(g.filter(Some(shorts())), None);
    }

    #[test]
    fn real_browser_music_replaces_hold() {
        let mut g = MusicGuard::default();
        g.filter(Some(spotify(0.0, true)));
        let yt = np("com.google.Chrome", "Bohemian Rhapsody", "Queen Official", 355.0, 0.0, true);
        assert_eq!(g.filter(Some(yt)).map(|n| n.title), Some("Bohemian Rhapsody".to_string()));
    }

    #[test]
    fn nothing_held_noise_is_none() {
        let mut g = MusicGuard::default();
        assert_eq!(g.filter(Some(shorts())), None);
    }
}
