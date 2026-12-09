//! Conversions between GSMTC's timeline / playback values and `NowPlaying`
//! fields. Pure, so they can be unit-tested without a media session.
//!
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/media.rs, modified 2026-12-08
// (`split_artist_album`, `is_stale_timeline`, the playback-rate clamp and the
// "extrapolate from LastUpdatedTime" rule come from its timeline handling).

use dyn_core::RepeatMode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// WinRT `TimeSpan` / `DateTime` unit: 100 ns.
pub(crate) const TICKS_PER_SEC: f64 = 10_000_000.0;
/// 1601-01-01 -> 1970-01-01, in 100 ns ticks (WinRT `DateTime` epoch).
const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;

/// A timeline older than this many seconds past the track's end (or one hour
/// when the duration is unknown) cannot be extrapolated from.
const STALE_SLACK_SECS: f64 = 5.0;
const UNKNOWN_DURATION_MAX_AGE_SECS: f64 = 3600.0;

pub(crate) fn ticks_to_secs(ticks: i64) -> f64 {
    ticks as f64 / TICKS_PER_SEC
}

pub(crate) fn secs_to_ticks(secs: f64) -> i64 {
    (secs.max(0.0) * TICKS_PER_SEC).round() as i64
}

/// Playback rate to report: 0 while not playing, otherwise the session's rate
/// when it is sane (0.1..=4), else 1.
pub(crate) fn effective_rate(reported: Option<f64>, playing: bool) -> f64 {
    if !playing {
        return 0.0;
    }
    match reported {
        Some(r) if r > 0.1 && r <= 4.0 => r,
        _ => 1.0,
    }
}

/// WinRT `DateTime` ticks (since 1601) -> `SystemTime`; `None` when unset or
/// before the Unix epoch (apps that never fill `LastUpdatedTime` report 0).
pub(crate) fn winrt_ticks_to_system_time(ticks: i64) -> Option<SystemTime> {
    let since_unix = ticks.checked_sub(UNIX_EPOCH_TICKS).filter(|t| *t >= 0)?;
    let secs = (since_unix / 10_000_000) as u64;
    let nanos = ((since_unix % 10_000_000) * 100) as u32;
    Some(UNIX_EPOCH + Duration::new(secs, nanos))
}

/// The moment the timeline's position was sampled. Uses the session's
/// `LastUpdatedTime` when it is plausible, otherwise `now` (so a missing or
/// stale value degrades to "position as of now" instead of a wild extrapolation).
pub(crate) fn sanitize_timestamp(
    last_updated: Option<SystemTime>,
    now: SystemTime,
    duration_secs: f64,
) -> SystemTime {
    let Some(t) = last_updated else { return now };
    let max_age = if duration_secs > 0.0 {
        duration_secs + STALE_SLACK_SECS
    } else {
        UNKNOWN_DURATION_MAX_AGE_SECS
    };
    match now.duration_since(t) {
        Ok(age) if age.as_secs_f64() < max_age => t,
        // Too old to extrapolate from, or in the future (clock skew): use now.
        _ => now,
    }
}

/// `GlobalSystemMediaTransportControlsSessionTimelineProperties`, raw.
/// All values are WinRT ticks (100 ns); `last_updated` is a `DateTime`
/// (ticks since 1601), the rest are `TimeSpan`s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RawTimeline {
    pub start: i64,
    pub end: i64,
    pub position: i64,
    pub last_updated: i64,
}

/// Where a track stands, in `NowPlaying` terms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Position {
    pub duration: f64,
    /// Elapsed seconds at `timestamp`.
    pub elapsed: f64,
    pub timestamp: SystemTime,
}

/// Turns a session's timeline into duration / elapsed / sample time.
/// `stale`: the timeline still belongs to the previous track, report nothing.
pub(crate) fn resolve_position(tl: Option<RawTimeline>, now: SystemTime, stale: bool) -> Position {
    let zero = Position { duration: 0.0, elapsed: 0.0, timestamp: now };
    let Some(tl) = tl.filter(|_| !stale) else { return zero };
    let duration = ticks_to_secs((tl.end - tl.start).max(0));
    let mut elapsed = ticks_to_secs((tl.position - tl.start).max(0));
    if duration > 0.0 {
        elapsed = elapsed.min(duration);
    }
    let timestamp = sanitize_timestamp(winrt_ticks_to_system_time(tl.last_updated), now, duration);
    Position { duration, elapsed, timestamp }
}

// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/media.rs, modified 2026-12-08
/// Apple Music for Windows packs "Artist - Album" into the artist field and
/// often leaves the album empty. Splits on an em / en dash.
pub(crate) fn split_artist_album(artist: &str, album: &str) -> (String, String) {
    for dash in [" \u{2014} ", " \u{2013} "] {
        if let Some((a, b)) = artist.split_once(dash) {
            let (a, b) = (a.trim(), b.trim());
            if !a.is_empty() {
                let album = if album.trim().is_empty() { b } else { album };
                return (a.to_owned(), album.to_owned());
            }
        }
    }
    (artist.to_owned(), album.to_owned())
}

// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/media.rs, modified 2026-12-08
/// Right after a track change some players keep reporting the previous track's
/// position / end for a moment. True when `(pos, end)` equals that previous
/// signature and is clearly mid-track (> 2 s).
pub(crate) fn is_stale_timeline(prev: Option<(i64, i64)>, pos_ticks: i64, end_ticks: i64) -> bool {
    prev.is_some_and(|(pp, pe)| pp == pos_ticks && pe == end_ticks && pos_ticks > 20_000_000)
}

/// `MediaPlaybackAutoRepeatMode` values (None, Track, List).
pub(crate) const REPEAT_NONE: i32 = 0;
pub(crate) const REPEAT_TRACK: i32 = 1;
pub(crate) const REPEAT_LIST: i32 = 2;

/// Shuffle / repeat for `NowPlaying` from a session's playback info: `None`
/// when its controls can't change them (the island hides the button). A
/// session that can but reports no state counts as off.
pub(crate) fn modes(
    can_shuffle: bool,
    shuffle: Option<bool>,
    can_repeat: bool,
    repeat: Option<i32>,
) -> (Option<bool>, Option<RepeatMode>) {
    let shuffle = can_shuffle.then_some(shuffle.unwrap_or(false));
    let repeat = can_repeat.then_some(match repeat {
        Some(REPEAT_TRACK) => RepeatMode::One,
        Some(REPEAT_LIST) => RepeatMode::All,
        _ => RepeatMode::Off,
    });
    (shuffle, repeat)
}

/// The `MediaPlaybackAutoRepeatMode` value for `m`.
pub(crate) fn repeat_raw(m: RepeatMode) -> i32 {
    match m {
        RepeatMode::Off => REPEAT_NONE,
        RepeatMode::One => REPEAT_TRACK,
        RepeatMode::All => REPEAT_LIST,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: f64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs_f64(secs)
    }

    #[test]
    fn tick_conversions() {
        assert_eq!(ticks_to_secs(10_000_000), 1.0);
        assert_eq!(ticks_to_secs(15_000_000), 1.5);
        assert_eq!(secs_to_ticks(1.5), 15_000_000);
        assert_eq!(secs_to_ticks(-3.0), 0);
        assert_eq!(secs_to_ticks(215.25), 2_152_500_000);
    }

    #[test]
    fn rate_is_zero_when_paused_and_sane_when_playing() {
        assert_eq!(effective_rate(Some(1.5), true), 1.5);
        assert_eq!(effective_rate(Some(1.0), true), 1.0);
        assert_eq!(effective_rate(None, true), 1.0);
        assert_eq!(effective_rate(Some(0.0), true), 1.0); // apps that report 0 while playing
        assert_eq!(effective_rate(Some(9.0), true), 1.0);
        assert_eq!(effective_rate(Some(-1.0), true), 1.0);
        assert_eq!(effective_rate(Some(1.5), false), 0.0);
        assert_eq!(effective_rate(None, false), 0.0);
    }

    #[test]
    fn winrt_ticks_to_unix_time() {
        assert_eq!(winrt_ticks_to_system_time(UNIX_EPOCH_TICKS), Some(UNIX_EPOCH));
        assert_eq!(
            winrt_ticks_to_system_time(UNIX_EPOCH_TICKS + 10_000_000),
            Some(UNIX_EPOCH + Duration::from_secs(1))
        );
        assert_eq!(winrt_ticks_to_system_time(0), None);
        assert_eq!(winrt_ticks_to_system_time(-5), None);
        assert_eq!(winrt_ticks_to_system_time(UNIX_EPOCH_TICKS - 1), None);
    }

    #[test]
    fn timestamp_uses_plausible_last_updated() {
        let now = at(1_000_000.0);
        assert_eq!(sanitize_timestamp(Some(at(999_990.0)), now, 200.0), at(999_990.0));
    }

    #[test]
    fn timestamp_falls_back_to_now() {
        let now = at(1_000_000.0);
        assert_eq!(sanitize_timestamp(None, now, 200.0), now);
        // far past the end of a 200 s track
        assert_eq!(sanitize_timestamp(Some(at(999_000.0)), now, 200.0), now);
        // unknown duration: more than an hour old
        assert_eq!(sanitize_timestamp(Some(at(990_000.0)), now, 0.0), now);
        // within the hour is fine for a live stream
        assert_eq!(sanitize_timestamp(Some(at(998_000.0)), now, 0.0), at(998_000.0));
        // clearly in the future
        assert_eq!(sanitize_timestamp(Some(at(1_000_060.0)), now, 200.0), now);
    }

    #[test]
    fn timestamp_clamps_tiny_future_skew() {
        let now = at(1_000_000.0);
        assert_eq!(sanitize_timestamp(Some(at(1_000_000.1)), now, 200.0), now);
    }

    #[test]
    fn apple_music_artist_album_split() {
        let split = |a, b| split_artist_album(a, b);
        assert_eq!(split("Daft Punk \u{2014} Discovery", ""), ("Daft Punk".into(), "Discovery".into()));
        assert_eq!(split("Daft Punk \u{2013} Discovery", ""), ("Daft Punk".into(), "Discovery".into()));
        // an existing album is kept
        assert_eq!(split("A \u{2014} B", "Real Album"), ("A".into(), "Real Album".into()));
        // nothing to split
        assert_eq!(split("Plain Artist", "Alb"), ("Plain Artist".into(), "Alb".into()));
        // empty artist part: untouched
        assert_eq!(split(" \u{2014} B", ""), (" \u{2014} B".into(), String::new()));
    }

    fn tl(start_s: f64, end_s: f64, pos_s: f64, updated: i64) -> RawTimeline {
        RawTimeline {
            start: secs_to_ticks(start_s),
            end: secs_to_ticks(end_s),
            position: secs_to_ticks(pos_s),
            last_updated: updated,
        }
    }

    #[test]
    fn position_from_a_normal_timeline() {
        let now = at(1_000_000.0);
        let updated = UNIX_EPOCH_TICKS + secs_to_ticks(999_995.0);
        let p = resolve_position(Some(tl(0.0, 215.0, 42.5, updated)), now, false);
        assert_eq!(p.duration, 215.0);
        assert_eq!(p.elapsed, 42.5);
        assert_eq!(p.timestamp, at(999_995.0));
    }

    #[test]
    fn position_is_relative_to_the_timeline_start() {
        let now = at(1_000_000.0);
        let p = resolve_position(Some(tl(5.0, 105.0, 35.0, 0)), now, false);
        assert_eq!(p.duration, 100.0);
        assert_eq!(p.elapsed, 30.0);
        // no LastUpdatedTime: sampled "now"
        assert_eq!(p.timestamp, now);
    }

    #[test]
    fn position_is_clamped_and_never_negative() {
        let now = at(1_000_000.0);
        assert_eq!(resolve_position(Some(tl(0.0, 100.0, 140.0, 0)), now, false).elapsed, 100.0);
        assert_eq!(resolve_position(Some(tl(10.0, 100.0, 4.0, 0)), now, false).elapsed, 0.0);
        // unknown duration: elapsed is not clamped
        let p = resolve_position(Some(tl(0.0, 0.0, 77.0, 0)), now, false);
        assert_eq!((p.duration, p.elapsed), (0.0, 77.0));
    }

    #[test]
    fn stale_or_missing_timeline_reports_nothing() {
        let now = at(1_000_000.0);
        let zero = Position { duration: 0.0, elapsed: 0.0, timestamp: now };
        assert_eq!(resolve_position(Some(tl(0.0, 100.0, 50.0, 0)), now, true), zero);
        assert_eq!(resolve_position(None, now, false), zero);
    }

    #[test]
    fn stale_timeline_detection() {
        let prev = Some((100_000_000, 2_000_000_000));
        assert!(is_stale_timeline(prev, 100_000_000, 2_000_000_000));
        // different end => the new track's timeline
        assert!(!is_stale_timeline(prev, 100_000_000, 1_800_000_000));
        // start-of-track positions are never "stale"
        assert!(!is_stale_timeline(Some((10_000_000, 2_000_000_000)), 10_000_000, 2_000_000_000));
        assert!(!is_stale_timeline(None, 100_000_000, 2_000_000_000));
    }

    #[test]
    fn modes_hidden_unless_the_controls_allow_them() {
        assert_eq!(modes(false, Some(true), false, Some(REPEAT_LIST)), (None, None));
        assert_eq!(modes(true, Some(true), true, Some(REPEAT_TRACK)), (Some(true), Some(RepeatMode::One)));
        assert_eq!(modes(true, None, true, None), (Some(false), Some(RepeatMode::Off)));
        assert_eq!(modes(true, Some(false), true, Some(REPEAT_LIST)), (Some(false), Some(RepeatMode::All)));
    }

    #[test]
    fn repeat_round_trips_through_the_winrt_value() {
        for m in [RepeatMode::Off, RepeatMode::One, RepeatMode::All] {
            assert_eq!(modes(false, None, true, Some(repeat_raw(m))).1, Some(m));
        }
    }
}
