//! The YouTube video id of the browser tab playing, for lyrics timed to
//! that exact video (`LyricsService::request_with_video_id`).
//!
//! Pure parsing here ([`video_id_from_url`], [`tab_shows_track`],
//! [`front_tab_script`]); the platforms read the URL: Windows from the
//! browser's address bar over UI Automation (`dyn_win_media`), macOS with
//! AppleScript from the front tab ([`browser_video_id`]).

/// The 11-character video id in a YouTube / YouTube Music URL (with or
/// without the scheme, as an address bar shows it): `watch?v=`, `youtu.be/`,
/// `/shorts/`, `/embed/`, `/live/`. `None` for anything else.
pub fn video_id_from_url(raw_url: &str) -> Option<String> {
    let url = raw_url.trim();
    let low = url.to_ascii_lowercase();
    let is_yt = low.contains("youtube.com/") || low.contains("youtu.be/");
    if url.is_empty() || !is_yt {
        return None;
    }
    let valid = |s: &str| s.len() == 11 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if let Some(q) = url.find('?') {
        let query = url[q + 1..].split('#').next().unwrap_or_default();
        for pair in query.split('&') {
            if let Some(v) = pair.strip_prefix("v=").or_else(|| pair.strip_prefix("V=")) {
                if valid(v) {
                    return Some(v.to_string());
                }
            }
        }
    }
    for marker in ["youtu.be/", "/shorts/", "/embed/", "/live/"] {
        if let Some(pos) = low.find(marker) {
            let cand = url[pos + marker.len()..].split(['?', '&', '/', '#']).next().unwrap_or_default();
            if valid(cand) {
                return Some(cand.to_string());
            }
        }
    }
    None
}

/// The track's title without a trailing " (…)", " | …" or " - …" part.
fn clean_title(title: &str) -> &str {
    let t = title.trim();
    let t = t.split(" (").next().unwrap_or(t);
    let t = t.split(" | ").next().unwrap_or(t);
    t.split(" - ").next().unwrap_or(t).trim()
}

/// A browser window / tab title shows this YouTube track: it mentions
/// YouTube and the track's title (or its title without a suffix), at least
/// two characters of it — so the id read from that tab belongs to the track.
pub fn tab_shows_track(tab_title: &str, track_title: &str) -> bool {
    let tab = tab_title.to_lowercase();
    if !tab.contains("youtube") {
        return false;
    }
    let full = track_title.trim().to_lowercase();
    let clean = clean_title(track_title).to_lowercase();
    [full, clean].iter().any(|t| t.chars().count() >= 2 && tab.contains(t.as_str()))
}

/// AppleScript printing "URL<tab>title" of the front tab of the browser with
/// `bundle_id`, without launching it (`None`: not a scriptable browser).
pub fn front_tab_script(bundle_id: &str) -> Option<String> {
    const CHROMIUM: &[&str] = &[
        "com.google.Chrome",
        "com.brave.Browser",
        "com.microsoft.edgemac",
        "company.thebrowser.Browser",
        "org.chromium.Chromium",
        "com.vivaldi.Vivaldi",
    ];
    let tab = if bundle_id.starts_with("com.apple.Safari") {
        "current tab"
    } else if CHROMIUM.iter().any(|p| bundle_id.starts_with(p)) {
        "active tab"
    } else {
        return None;
    };
    let title = if tab == "current tab" { "name" } else { "title" };
    let id = bundle_id.replace('"', "");
    Some(format!(
        "if application id \"{id}\" is running then\n\
         tell application id \"{id}\"\n\
         if (count of windows) > 0 then\n\
         set t to {tab} of front window\n\
         return (URL of t) & tab & ({title} of t)\n\
         end if\n\
         end tell\n\
         end if\n\
         return \"\""
    ))
}

/// The video id of the front tab of the browser with `bundle_id` when that
/// tab shows `track_title` (macOS; blocking: runs `osascript`).
#[cfg(target_os = "macos")]
pub fn browser_video_id(bundle_id: &str, track_title: &str) -> Option<String> {
    let out = crate::applescript::osascript(&front_tab_script(bundle_id)?, &[])?;
    let (url, title) = out.trim_end_matches(['\r', '\n']).split_once('\t')?;
    tab_shows_track(title, track_title).then(|| video_id_from_url(url)).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "abcDEF_12-x";

    #[test]
    fn watch_urls_with_and_without_scheme() {
        assert_eq!(video_id_from_url(&format!("https://www.youtube.com/watch?v={ID}&list=x")).as_deref(), Some(ID));
        assert_eq!(video_id_from_url(&format!("music.youtube.com/watch?v={ID}&list=RD")).as_deref(), Some(ID));
        assert_eq!(video_id_from_url(&format!("youtube.com/watch?feature=share&v={ID}#t=3")).as_deref(), Some(ID));
    }

    #[test]
    fn path_forms() {
        for u in [
            format!("https://youtu.be/{ID}?si=abc"),
            format!("youtube.com/shorts/{ID}"),
            format!("https://www.youtube.com/embed/{ID}/"),
            format!("youtube.com/live/{ID}?feature=x"),
        ] {
            assert_eq!(video_id_from_url(&u).as_deref(), Some(ID), "{u}");
        }
    }

    #[test]
    fn not_a_video() {
        for u in [
            "",
            "https://www.youtube.com/",
            "https://www.youtube.com/watch?v=short",
            "https://example.com/watch?v=abcDEF_12-x",
            "youtube.com/watch?v=abcDEF_12-x!",
            "open.spotify.com/track/abc",
        ] {
            assert_eq!(video_id_from_url(u), None, "{u}");
        }
    }

    #[test]
    fn tab_must_show_the_track_on_youtube() {
        assert!(tab_shows_track("Song Name (Official Video) - YouTube", "Song Name (Official Video)"));
        assert!(tab_shows_track("Song Name - YouTube Music", "Song Name - Live"), "title without suffix");
        assert!(!tab_shows_track("Song Name - Spotify", "Song Name"));
        assert!(!tab_shows_track("Other - YouTube", "Song Name"));
        assert!(!tab_shows_track("A - YouTube", "A"), "too short to trust");
    }

    #[test]
    fn scripts_only_for_scriptable_browsers_and_never_launch() {
        let s = front_tab_script("com.google.Chrome").unwrap();
        assert!(s.starts_with("if application id \"com.google.Chrome\" is running"));
        assert!(s.contains("active tab of front window") && s.contains("title of t"));
        let s = front_tab_script("com.apple.Safari").unwrap();
        assert!(s.contains("current tab of front window") && s.contains("name of t"));
        assert!(front_tab_script("company.thebrowser.Browser").is_some(), "Arc");
        assert!(front_tab_script("com.microsoft.edgemac.Beta").is_some());
        assert!(front_tab_script("org.mozilla.firefox").is_none());
        assert!(front_tab_script("com.spotify.client").is_none());
    }
}
