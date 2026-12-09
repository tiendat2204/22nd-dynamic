//! Pure pieces of the Wave C live activities on macOS: when the "Up Next"
//! peek shows, how downloads, Keep Awake and the weather read, where the idle
//! pill's glyphs sit, and how a recorded shortcut becomes `island.hotkey`
//! text. No AppKit, so the tests run on every host
//! (`cargo test -p twentysecond-dynamic`).
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

// ---------------------------------------------------------------- up next peek

/// Seconds the compact island shows "Title · Artist" after a track change.
pub const PEEK_SECS: f64 = 2.5;
/// A next / previous pressed on the island this recently (seconds): the
/// user is looking at it already, no peek.
pub const SKIP_QUIET: f64 = 3.0;

/// The peek's line: "Title · Artist", or the title alone; nothing without a title.
pub fn peek_text(title: &str, artist: &str) -> Option<String> {
    let (title, artist) = (title.trim(), artist.trim());
    if title.is_empty() {
        None
    } else if artist.is_empty() {
        Some(title.to_string())
    } else {
        Some(format!("{title} · {artist}"))
    }
}

/// What decides a peek on a now-playing update.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PeekInput {
    /// A track was seen before (the launch's first track does not peek).
    pub had_track: bool,
    /// The track differs from the last one seen (`None` gaps between tracks
    /// do not count as a change).
    pub changed: bool,
    pub playing: bool,
    /// The island is open: the expanded page shows the new track already.
    pub expanded: bool,
    /// The island is hidden (a fullscreen app, the status menu).
    pub hidden: bool,
    /// Seconds since next / previous was pressed on the island, if ever.
    pub since_user_skip: Option<f64>,
}

/// A track change briefly peeks (boring.notch "sneak peek"): a new playing
/// track after another, the island closed and on screen, not skipped from
/// the island itself just now.
pub fn peeks(i: PeekInput) -> bool {
    i.had_track
        && i.changed
        && i.playing
        && !i.expanded
        && !i.hidden
        && !i.since_user_skip.is_some_and(|s| (0.0..SKIP_QUIET).contains(&s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peek_line_reads_title_then_artist() {
        assert_eq!(peek_text("Midnight City", "M83").as_deref(), Some("Midnight City · M83"));
        assert_eq!(peek_text(" Intro ", "  ").as_deref(), Some("Intro"));
        assert_eq!(peek_text("", "M83"), None);
    }

    #[test]
    fn peek_only_for_a_new_track_on_a_closed_visible_island() {
        let base = PeekInput { had_track: true, changed: true, playing: true, ..Default::default() };
        assert!(peeks(base));
        assert!(!peeks(PeekInput { had_track: false, ..base }), "first track at launch");
        assert!(!peeks(PeekInput { changed: false, ..base }), "same track (pause / seek)");
        assert!(!peeks(PeekInput { playing: false, ..base }), "paused on a new track");
        assert!(!peeks(PeekInput { expanded: true, ..base }), "already open");
        assert!(!peeks(PeekInput { hidden: true, ..base }), "fullscreen / hidden");
        assert!(!peeks(PeekInput { since_user_skip: Some(1.0), ..base }), "skipped on the island");
        assert!(peeks(PeekInput { since_user_skip: Some(SKIP_QUIET + 0.1), ..base }));
    }
}
