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

/// Windows AppUserModelId prefixes (lowercase) of web browsers, as reported by
/// the system media transport controls (`SourceAppUserModelId`). Compared
/// against the AUMID's package/app part (before `!`, without `.exe`).
const WINDOWS_BROWSER_PREFIXES: &[&str] = &[
    "chrome", // Chrome, Chrome.Canary, ChromeBeta, chrome.exe
    "chromium",
    "msedge", // Edge, MSEdgeBeta, msedge.exe
    "microsoft.microsoftedge",
    "microsoftedge",
    "308046b0af4a39cb", // Firefox (default install)
    "firefox",
    "brave", // Brave, BraveSoftware.Brave-Browser
    "opera", // Opera, OperaGXStable
    "vivaldi",
    "thebrowsercompany.", // Arc, Dia
    "coccoc",
    "waterfox",
    "librewolf",
    "zen.",
    "zenbrowser",
];

/// Windows AUMIDs that are exactly a (short) browser name. `browser` is Cốc
/// Cốc's executable (`browser.exe`).
const WINDOWS_BROWSER_EXACT: &[&str] = &["arc", "zen", "browser"];

fn is_windows_browser(aumid: &str) -> bool {
    let lower = aumid.to_ascii_lowercase();
    // Installed web apps (PWAs: `Chrome._crx_<id>`, `MSEdge._crx_<id>`) are
    // dedicated apps with their own window, not browser tabs.
    if lower.contains("_crx_") {
        return false;
    }
    let head = lower.split('!').next().unwrap_or_default();
    // Some apps report an exe path instead of an AUMID: use the file name.
    let head = head.rsplit(['\\', '/']).next().unwrap_or_default();
    let head = head.strip_suffix(".exe").unwrap_or(head);
    WINDOWS_BROWSER_EXACT.contains(&head) || WINDOWS_BROWSER_PREFIXES.iter().any(|p| head.starts_with(p))
}

/// True when `bundle_id` (macOS bundle id, or Windows AUMID) is a web browser.
pub fn is_browser(bundle_id: &str) -> bool {
    BROWSER_PREFIXES.iter().any(|p| bundle_id.starts_with(p)) || is_windows_browser(bundle_id)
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
    fn windows_browser_aumids_are_browsers() {
        for id in [
            "Chrome",
            "chrome.exe",
            "Chrome.Canary",
            "ChromeBeta",
            "MSEdge",
            "MSEdgeBeta",
            "MSEdge.edgeprofile.Default",
            "msedge.exe",
            "Microsoft.MicrosoftEdge_8wekyb3d8bbwe!MicrosoftEdge",
            "308046B0AF4A39CB",
            "firefox.exe",
            "Brave",
            "BraveSoftware.Brave-Browser.Beta",
            "Opera",
            "OperaGXStable",
            "Vivaldi.W3Q5EK6RZ7CLEJLQA2OHDG5MBY",
            "TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc",
            "Arc",
            "CocCoc",
            "Chromium",
            // Cốc Cốc's executable, bare or as an exe path.
            "browser.exe",
            "Browser",
            r"C:\Users\Admin\AppData\Local\CocCoc\Browser\Application\browser.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        ] {
            assert!(is_browser(id), "{id} should be a browser");
        }
    }

    #[test]
    fn coc_coc_exe_clips_are_noise() {
        assert!(is_noise(&np("browser.exe", "Funny cat", "Chan", 30.0)));
        assert!(!is_noise(&np("browser.exe", "Bohemian Rhapsody", "Queen Official", 355.0)));
    }

    #[test]
    fn windows_music_apps_are_not_browsers() {
        for id in [
            "Spotify.exe",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
            "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App",
            "AppleInc.iTunes_nzyj5cx40ttqa!iTunes",
            "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic",
            "VLC media player",
            "foobar2000.exe",
            "Arcade.Player",
            "Zenith.Music",
            "Browser.Player",
            r"C:\Program Files\VideoLAN\VLC\vlc.exe",
            "",
            // Installed web apps (PWAs) are dedicated apps, not browser tabs.
            "Chrome._crx_cinhimbnkkaeohfgghhklpknlkffjgod",
            "MSEdge._crx_abcdefghijklmnop",
        ] {
            assert!(!is_browser(id), "{id} should not be a browser");
        }
    }

    #[test]
    fn short_windows_browser_clip_is_noise_but_spotify_is_not() {
        assert!(is_noise(&np("MSEdge", "Funny cat", "Chan", 30.0)));
        assert!(is_noise(&np("Chrome", "Video", "", 600.0)));
        assert!(is_noise(&np("308046B0AF4A39CB", "post", "Someone", 20.0)));
        assert!(!is_noise(&np("Spotify.exe", "Intro", "", 20.0)));
        assert!(!is_noise(&np("MSEdge", "Bohemian Rhapsody", "Queen Official", 355.0)));
    }

    #[test]
    fn real_music_video_in_browser_is_kept() {
        assert!(!is_noise(&np("com.google.Chrome", "Bohemian Rhapsody", "Queen Official", 355.0)));
        assert!(!is_noise(&np("com.apple.Safari", "Hai đứa nhóc", "Ronboogz", 216.0)));
        assert!(!is_noise(&np("com.apple.Safari", "Steelreels Live", "Band", 216.0)));
    }
}
