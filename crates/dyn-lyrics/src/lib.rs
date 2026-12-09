//! Synced lyrics for 22nd Dynamic.
//!
//! [`LyricsService`] resolves time-synced lyrics for the playing track on a
//! background thread and publishes them as [`dyn_core::Event::Lyrics`]:
//!
//! 1. fresh disk cache (one JSON file per track, 14-day TTL; 3 days for "not found")
//! 2. with a YouTube video id: [Unison](https://unison.betterlyrics.org) lyrics for that video
//! 3. [LRCLIB](https://lrclib.net) exact lookup, then fuzzy search
//! 4. NetEase Cloud Music search (word-timed YRC when available, translations)
//! 5. stale cache if the network is unavailable
//!
//! Titles are cleaned before matching ("(Official Video)", "feat. X",
//! "Artist - Title", pipe-separated YouTube titles, ...). Slowed / sped-up /
//! nightcore edits are matched against the original and rescaled. With a video
//! id, studio-timed lyrics are shifted past music-video intros / skits using
//! SponsorBlock. Lines carry [`dyn_core::LyricWord`] timings when the source has them.
//!
//! ```no_run
//! # use std::sync::Arc;
//! # fn demo(np: &dyn_core::NowPlaying) {
//! let sink: dyn_core::EventSink = Arc::new(|event| { /* forward to main thread */ });
//! let lyrics = dyn_lyrics::LyricsService::new("/tmp/lyrics-cache".into(), sink);
//! lyrics.request(np);
//! lyrics.request_with_video_id(np, Some("dQw4w9WgXcQ")); // YouTube / YouTube Music
//! # }
//! ```

mod cache;
mod clean;
mod http;
mod lrc;
mod matching;
mod providers;
mod service;
mod youtube;

pub use lrc::{parse_lrc, parse_yrc};
pub use service::LyricsService;
