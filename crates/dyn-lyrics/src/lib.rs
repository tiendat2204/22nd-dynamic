//! Synced lyrics for 22nd Dynamic.
//!
//! [`LyricsService`] resolves time-synced lyrics for the playing track on a
//! background thread and publishes them as [`dyn_core::Event::Lyrics`]:
//!
//! 1. fresh disk cache (one JSON file per track, 14-day TTL; 3 days for "not found")
//! 2. [LRCLIB](https://lrclib.net) exact lookup, then fuzzy search
//! 3. NetEase Cloud Music search, with translations when available
//! 4. stale cache if the network is unavailable
//!
//! Titles are cleaned before matching ("(Official Video)", "feat. X",
//! "Artist - Title", pipe-separated YouTube titles, ...). Slowed / sped-up /
//! nightcore edits are matched against the original and rescaled.
//!
//! ```no_run
//! # use std::sync::Arc;
//! # fn demo(np: &dyn_core::NowPlaying) {
//! let sink: dyn_core::EventSink = Arc::new(|event| { /* forward to main thread */ });
//! let lyrics = dyn_lyrics::LyricsService::new("/tmp/lyrics-cache".into(), sink);
//! lyrics.request(np);
//! # }
//! ```

mod cache;
mod clean;
mod http;
mod lrc;
mod matching;
mod providers;
mod service;

pub use lrc::parse_lrc;
pub use service::LyricsService;
