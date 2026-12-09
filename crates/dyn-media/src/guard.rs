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
    /// The previous raw sample was noise (a clip was frontmost). A following
    /// `None` then means the clip went away, not the music app.
    last_raw_noise: bool,
}

impl MusicGuard {
    /// Filter a now-playing update (Web Browsing Mode on). Returns what to show.
    pub fn filter(&mut self, next: Option<NowPlaying>) -> Option<NowPlaying> {
        let after_noise = std::mem::replace(&mut self.last_raw_noise, next.as_ref().is_some_and(is_noise));
        if next.is_none() && !after_noise {
            // The held source itself stopped (e.g. the app quit).
            self.held = None;
            return None;
        }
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

    /// The user seeked the shown (held) track.
    pub fn note_seek(&mut self, secs: f64) {
        if let Some(h) = self.held.as_mut() {
            h.elapsed = secs;
            h.timestamp = SystemTime::now();
        }
    }

    /// How long until the held track expires (the caller re-filters then, since
    /// no new now-playing event may arrive while a clip keeps playing).
    pub fn expires_in(&self) -> Option<Duration> {
        self.held.as_ref().map(remaining)
    }
}

/// Time left before the held track stops being shown (never fakes endless playback).
fn remaining(h: &NowPlaying) -> Duration {
    let age = SystemTime::now().duration_since(h.timestamp).unwrap_or_default();
    if h.duration >= MIN_TIMED_TRACK_S {
        let rate = if h.playback_rate > 0.0 { h.playback_rate } else { 1.0 };
        let left = (h.duration - (h.elapsed + age.as_secs_f64() * rate)) / rate;
        Duration::from_secs_f64(left.max(0.0))
    } else {
        UNKNOWN_HOLD.saturating_sub(age)
    }
}

fn alive(h: &NowPlaying) -> bool {
    !remaining(h).is_zero()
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
            shuffle: None,
            repeat: None,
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
    fn none_after_clip_keeps_music() {
        // The clip went away: the music is still playing underneath.
        let mut g = MusicGuard::default();
        g.filter(Some(spotify(0.0, true)));
        g.filter(Some(shorts()));
        assert_eq!(g.filter(None).map(|n| n.title), Some("Midnight City".to_string()));
    }

    #[test]
    fn none_after_held_source_drops_guard() {
        // The music app itself went away (quit): don't fake it playing.
        let mut g = MusicGuard::default();
        g.filter(Some(spotify(0.0, true)));
        assert_eq!(g.filter(None), None);
        assert!(!g.is_holding());
    }

    #[test]
    fn seek_moves_the_held_copy() {
        let mut g = MusicGuard::default();
        g.filter(Some(spotify(0.0, true)));
        g.note_seek(120.0);
        let shown = g.filter(Some(shorts())).unwrap();
        assert!((shown.position_now() - 120.0).abs() < 0.5);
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
    fn expires_in_tracks_the_held_song() {
        let mut g = MusicGuard::default();
        assert_eq!(g.expires_in(), None);
        g.filter(Some(spotify(0.0, true))); // 10 s into 243 s
        let left = g.expires_in().unwrap().as_secs_f64();
        assert!((left - 233.0).abs() < 1.0, "{left}");
        let mut g = MusicGuard::default();
        g.filter(Some(np("com.spotify.client", "Radio", "Station", 0.0, 0.0, true)));
        let left = g.expires_in().unwrap().as_secs_f64();
        assert!((left - 600.0).abs() < 1.0, "{left}");
    }

    #[test]
    fn nothing_held_noise_is_none() {
        let mut g = MusicGuard::default();
        assert_eq!(g.filter(Some(shorts())), None);
    }
}
