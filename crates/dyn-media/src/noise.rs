//! "Web Browsing Mode" filter: hides short-form / social clips playing in a
//! browser so the island only shows real listening sessions.

use dyn_core::NowPlaying;

/// Bundle-id prefixes of web browsers (and their beta/canary variants).
const BROWSER_PREFIXES: &[&str] = &[
    "com.apple.Safari",
    "com.apple.WebKit",
    "com.google.Chrome",
    "org.chromium.Chromium",
    "company.thebrowser.", // Arc, Dia
    "com.brave.Browser",
    "com.microsoft.edgemac",
    "org.mozilla.firefox",
    "org.mozilla.nightly",
    "com.operasoftware.Opera",
    "com.vivaldi.Vivaldi",
    "app.zen-browser.zen",
    "com.kagi.kagimacOS", // Orion
    "net.imput.helium",
];

pub fn is_browser(bundle_id: &str) -> bool {
    BROWSER_PREFIXES.iter().any(|p| bundle_id.starts_with(p))
}

/// Whole words (case-insensitive) that identify short-form/social clips.
const NOISE_WORDS: &[&str] = &[
    "tiktok", "shorts", "reels", "reel", "threads", "facebook", "instagram", "twitter",
];

/// Case-insensitive substrings that identify short-form/social clips.
const NOISE_PHRASES: &[&str] = &["on x:", " / x", " | x", "x.com", "fb.watch"];

fn looks_like_social(s: &str) -> bool {
    let l = s.to_lowercase();
    if l.trim() == "x" || NOISE_PHRASES.iter().any(|m| l.contains(m)) {
        return true;
    }
    l.split(|c: char| !c.is_alphanumeric())
        .any(|w| NOISE_WORDS.contains(&w))
}

/// True when a now-playing item is browser "noise": a browser source and any of
/// duration < 60 s (known), social/short-form markers in title or artist, or no
/// artist at all. Non-browser sources are never noise.
pub fn is_noise(np: &NowPlaying) -> bool {
    if !is_browser(&np.bundle_id) {
        return false;
    }
    (np.duration > 0.0 && np.duration < 60.0)
        || np.artist.trim().is_empty()
        || looks_like_social(&np.title)
        || looks_like_social(&np.artist)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn np(bundle: &str, title: &str, artist: &str, duration: f64) -> NowPlaying {
        NowPlaying {
            title: title.into(),
            artist: artist.into(),
            album: String::new(),
            duration,
            elapsed: 0.0,
            timestamp: SystemTime::now(),
            playback_rate: 1.0,
            is_playing: true,
            bundle_id: bundle.into(),
            artwork: None,
            artwork_id: None,
        }
    }

    #[test]
    fn non_browser_never_noise() {
        assert!(!is_noise(&np("com.spotify.client", "Intro", "", 20.0)));
        assert!(!is_noise(&np("com.apple.Music", "TikTok song", "x", 10.0)));
    }

    #[test]
    fn short_browser_clip_is_noise() {
        assert!(is_noise(&np("com.google.Chrome", "Song", "Artist", 45.0)));
    }

    #[test]
    fn unknown_duration_with_artist_is_not_noise() {
        assert!(!is_noise(&np("com.google.Chrome", "Lofi radio", "Lofi Girl", 0.0)));
    }

    #[test]
    fn missing_artist_is_noise() {
        assert!(is_noise(&np("com.apple.Safari", "Some video", " ", 600.0)));
    }

    #[test]
    fn social_markers_are_noise() {
        assert!(is_noise(&np("company.thebrowser.Browser", "funny cat #shorts", "Chan", 300.0)));
        assert!(is_noise(&np("com.brave.Browser", "Video", "TikTok", 300.0)));
        assert!(is_noise(&np("com.microsoft.edgemac", "Reels", "Instagram", 300.0)));
        assert!(is_noise(&np("com.google.Chrome.canary", "post", "X", 300.0)));
        assert!(is_noise(&np("org.mozilla.firefox", "Someone on X: \"hi\"", "a", 300.0)));
    }

    #[test]
    fn real_music_video_in_browser_is_kept() {
        assert!(!is_noise(&np("com.google.Chrome", "Bohemian Rhapsody", "Queen Official", 355.0)));
        assert!(!is_noise(&np("com.apple.Safari", "Hai đứa nhóc", "Ronboogz", 216.0)));
        assert!(!is_noise(&np("com.apple.Safari", "Steelreels Live", "Band", 216.0)));
    }
}
