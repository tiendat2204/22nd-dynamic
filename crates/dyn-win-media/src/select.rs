//! Which GSMTC session the island shows.
//!
//! Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/media.rs, modified 2026-12-08
//! (manual pinning dropped; browser test goes through `is_browser_aumid`).

use crate::names::is_browser_aumid;

/// One open media session, as far as selection cares.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Candidate<'a> {
    pub app_id: &'a str,
    pub is_playing: bool,
    /// Windows' own idea of the "current" session.
    pub is_current: bool,
}

/// A dedicated music / media player (Spotify, Apple Music, VLC, ...) as opposed
/// to a generic web browser.
fn is_dedicated_music_app(app_id: &str) -> bool {
    !app_id.is_empty() && !is_browser_aumid(app_id)
}

/// Pure, deterministic session selector:
/// 1. The active playing session stays sticky, so a browser tab autoplaying a
///    video never steals the island from a playing music app (a playing
///    browser session is only dropped once a dedicated app plays too).
/// 2. A playing dedicated music app beats a playing browser session.
/// 3. Any playing browser session.
/// 4. Nothing playing: a previously active dedicated app stays selected rather
///    than jumping to a stale paused browser tab.
/// 5. Fall back to Windows' current session, else the first one.
pub(crate) fn select_best(candidates: &[Candidate<'_>], active: Option<&str>) -> Option<usize> {
    if candidates.is_empty() {
        return None;
    }
    let playing_music = |c: &Candidate<'_>| c.is_playing && is_dedicated_music_app(c.app_id);

    // 1. Sticky active playing session.
    if let Some(active) = active {
        if let Some(idx) = candidates.iter().position(|c| c.app_id == active && c.is_playing) {
            let other_music_playing =
                !is_dedicated_music_app(active) && candidates.iter().any(playing_music);
            if !other_music_playing {
                return Some(idx);
            }
        }
    }
    // 2. A playing dedicated app (the current session first).
    if let Some(idx) = candidates
        .iter()
        .position(|c| playing_music(c) && c.is_current)
        .or_else(|| candidates.iter().position(playing_music))
    {
        return Some(idx);
    }
    // 3. Any playing session (the current one first).
    if let Some(idx) = candidates
        .iter()
        .position(|c| c.is_playing && c.is_current)
        .or_else(|| candidates.iter().position(|c| c.is_playing))
    {
        return Some(idx);
    }
    // 4. Nothing plays: keep a previously active dedicated app.
    if let Some(active) = active.filter(|a| is_dedicated_music_app(a)) {
        if let Some(idx) = candidates.iter().position(|c| c.app_id == active) {
            return Some(idx);
        }
    }
    // 5. Windows' current session, else the first.
    candidates.iter().position(|c| c.is_current).or(Some(0))
}

/// Lowercase fragments of Windows shell / utility surfaces that expose empty
/// non-media sessions (Snipping Tool, Game Bar, Start, Search, ...).
const GHOST_FRAGMENTS: &[&str] = &[
    "screensketch",
    "snippingtool",
    "shellexperiencehost",
    "startmenuexperiencehost",
    "searchhost",
    "searchapp",
    "lockapp",
    "xboxgamingoverlay",
    "windows.internal",
];

pub(crate) fn is_ghost_aumid(aumid: &str) -> bool {
    let lower = aumid.to_ascii_lowercase();
    GHOST_FRAGMENTS.iter().any(|g| lower.contains(g))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(app_id: &str, is_playing: bool, is_current: bool) -> Candidate<'_> {
        Candidate { app_id, is_playing, is_current }
    }

    #[test]
    fn empty_has_no_selection() {
        assert_eq!(select_best(&[], None), None);
        assert_eq!(select_best(&[], Some("Spotify.exe")), None);
    }

    #[test]
    fn browser_video_scroll_does_not_hijack_playing_music_app() {
        let s = [c("chrome.exe", true, true), c("Spotify.exe", true, false)];
        // Active playing Spotify stays sticky even though Chrome is first and current.
        assert_eq!(select_best(&s, Some("Spotify.exe")), Some(1));
        // On a cold start a dedicated app outranks a browser too.
        assert_eq!(select_best(&s, None), Some(1));
    }

    #[test]
    fn playing_browser_session_is_sticky_until_a_music_app_plays() {
        let both = [c("MSEdge", true, true), c("Spotify.exe", true, false)];
        assert_eq!(select_best(&both, Some("MSEdge")), Some(1));
        let only_browser = [c("MSEdge", true, true), c("Spotify.exe", false, false)];
        assert_eq!(select_best(&only_browser, Some("MSEdge")), Some(0));
    }

    #[test]
    fn coc_coc_is_treated_as_a_browser() {
        let s = [c("browser.exe", true, true), c("Spotify.exe", true, false)];
        assert_eq!(select_best(&s, None), Some(1));
        assert_eq!(select_best(&s, Some("browser.exe")), Some(1));
        let only = [c("browser.exe", true, true), c("Spotify.exe", false, false)];
        assert_eq!(select_best(&only, Some("Spotify.exe")), Some(0));
    }

    #[test]
    fn playing_browser_beats_paused_music_app() {
        let s = [c("Spotify.exe", false, false), c("Chrome", true, false)];
        assert_eq!(select_best(&s, Some("Spotify.exe")), Some(1));
    }

    #[test]
    fn current_session_breaks_ties_between_playing_apps() {
        let s = [c("Spotify.exe", true, false), c("VLC", true, true)];
        assert_eq!(select_best(&s, None), Some(1));
        let b = [c("Chrome", true, false), c("MSEdge", true, true)];
        assert_eq!(select_best(&b, None), Some(1));
    }

    #[test]
    fn paused_music_app_stays_sticky_over_paused_browser_video() {
        let s = [c("msedge.exe", false, true), c("Spotify.exe", false, false)];
        assert_eq!(select_best(&s, Some("Spotify.exe")), Some(1));
    }

    #[test]
    fn falls_back_to_current_then_first() {
        let s = [c("Chrome", false, false), c("MSEdge", false, true)];
        assert_eq!(select_best(&s, None), Some(1));
        let s = [c("Chrome", false, false), c("MSEdge", false, false)];
        assert_eq!(select_best(&s, None), Some(0));
        // A stale active id that no longer exists is ignored.
        assert_eq!(select_best(&s, Some("Gone.exe")), Some(0));
    }

    #[test]
    fn ghost_sessions_are_recognised() {
        for id in [
            "Microsoft.ScreenSketch_8wekyb3d8bbwe!App",
            "MicrosoftWindows.Client.CBS_cw5n1h2txyewy!ShellExperienceHost",
            "Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy!App",
            "Microsoft.Windows.SearchHost_cw5n1h2txyewy!App",
            "Microsoft.XboxGamingOverlay_8wekyb3d8bbwe!App",
            "Windows.Internal.Foo",
        ] {
            assert!(is_ghost_aumid(id), "{id}");
        }
        for id in ["Spotify.exe", "Chrome", "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"] {
            assert!(!is_ghost_aumid(id), "{id}");
        }
    }
}
