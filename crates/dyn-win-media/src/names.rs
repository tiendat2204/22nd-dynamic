//! Pure helpers on Windows AppUserModelIds (what GSMTC reports as
//! `SourceAppUserModelId`).

// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/media.rs, modified 2026-12-08

/// `YouTube Music` PWA id as installed by Chrome / Edge (`<Browser>._crx_<id>`).
const YT_MUSIC_PWA_ID: &str = "cinhimbnkkaeohfgghhklpknlkffjgod";

const COC_COC: &str = "Cốc Cốc";

/// AUMID head (lowercase, before `!`, no `.exe`) prefix -> display name.
/// Longer / more specific prefixes first.
const PREFIX_NAMES: &[(&str, &str)] = &[
    ("chromium", "Chromium"),
    ("chrome", "Chrome"),
    ("msedge", "Edge"),
    ("microsoft.microsoftedge", "Edge"),
    ("microsoftedge", "Edge"),
    ("308046b0af4a39cb", "Firefox"),
    ("firefox", "Firefox"),
    ("brave", "Brave"),
    ("opera", "Opera"),
    ("vivaldi", "Vivaldi"),
    ("coccoc", COC_COC),
    ("thebrowsercompany.dia", "Dia"),
    ("thebrowsercompany.", "Arc"),
    ("waterfox", "Waterfox"),
    ("librewolf", "LibreWolf"),
    ("zen.", "Zen"),
    ("zenbrowser", "Zen"),
];

/// Case-insensitive substring -> display name, for dedicated players.
const CONTAINS_NAMES: &[(&str, &str)] = &[
    ("spotify", "Spotify"),
    ("applemusic", "Apple Music"),
    ("itunes", "Apple Music"),
    ("vlc", "VLC"),
    ("foobar", "foobar2000"),
    ("zunemusic", "Windows Media Player"),
    ("wmplayer", "Windows Media Player"),
    ("windows media player", "Windows Media Player"),
    ("zunevideo", "Movies & TV"),
    ("tidal", "TIDAL"),
    ("deezer", "Deezer"),
    ("aimp", "AIMP"),
    ("musicbee", "MusicBee"),
    ("winamp", "Winamp"),
    ("amazonmusic", "Amazon Music"),
    ("amazon music", "Amazon Music"),
];

/// App part of an AUMID, lowercased: before `!`, without a trailing `.exe`.
fn head_lower(aumid: &str) -> String {
    let lower = aumid.to_lowercase();
    let head = lower.split('!').next().unwrap_or_default();
    head.strip_suffix(".exe").unwrap_or(head).to_owned()
}

/// Human-readable name of the app behind an AUMID, for the "playing in ..." badge.
pub fn app_name(aumid: &str) -> String {
    let lower = aumid.to_lowercase();
    let head = head_lower(aumid);

    if lower.contains(YT_MUSIC_PWA_ID) || (lower.contains("youtube") && lower.contains("music")) {
        return "YouTube Music".into();
    }
    // Short browser names must match the whole AUMID, never a substring.
    match head.as_str() {
        "browser" => return COC_COC.into(), // Cốc Cốc's executable is browser.exe
        "arc" => return "Arc".into(),
        "zen" => return "Zen".into(),
        _ => {}
    }
    // Dedicated players first; browsers match on the AUMID head only so words
    // like "Knowledge" never read as "edge".
    // (a PWA id is random letters, so skip the substring table for those).
    let is_pwa = lower.contains("_crx_");
    if let Some((_, name)) = CONTAINS_NAMES.iter().find(|(k, _)| !is_pwa && lower.contains(k)) {
        return (*name).into();
    }
    if let Some((_, name)) = PREFIX_NAMES.iter().find(|(p, _)| head.starts_with(p)) {
        return (*name).into();
    }
    if lower.contains("apple") && lower.contains("music") {
        return "Apple Music".into();
    }
    if lower.contains("youtube") {
        return "YouTube".into();
    }
    generic_name(aumid)
}

/// `Contoso.CoolPlayer_abc123!App` -> `CoolPlayer`, `Foo.exe` -> `Foo`.
fn generic_name(aumid: &str) -> String {
    let head = aumid.split('!').next().unwrap_or_default();
    let head = match head.len().checked_sub(4).and_then(|i| head.get(i..)) {
        Some(ext) if ext.eq_ignore_ascii_case(".exe") => &head[..head.len() - 4],
        _ => head,
    };
    let head = head.split('_').next().unwrap_or_default(); // package family suffix
    let name = head.rsplit('.').next().unwrap_or_default().trim();
    if name.is_empty() {
        "Media".into()
    } else {
        name.into()
    }
}

/// True when the AUMID belongs to a web browser (tabs mix music with short
/// social clips); installed web apps (PWAs) are not browsers.
pub fn is_browser_aumid(aumid: &str) -> bool {
    dyn_media::is_browser(aumid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn well_known_apps() {
        for (aumid, name) in [
            ("Spotify.exe", "Spotify"),
            ("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "Spotify"),
            ("Chrome", "Chrome"),
            ("chrome.exe", "Chrome"),
            ("Chrome.Canary", "Chrome"),
            ("MSEdge", "Edge"),
            ("MSEdge.edgeprofile.Default", "Edge"),
            ("msedge.exe", "Edge"),
            ("Microsoft.MicrosoftEdge_8wekyb3d8bbwe!MicrosoftEdge", "Edge"),
            ("308046B0AF4A39CB", "Firefox"),
            ("firefox.exe", "Firefox"),
            ("Brave", "Brave"),
            ("BraveSoftware.Brave-Browser", "Brave"),
            ("Opera", "Opera"),
            ("OperaGXStable", "Opera"),
            ("Vivaldi.W3Q5EK6RZ7CLEJLQA2OHDG5MBY", "Vivaldi"),
            ("TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc", "Arc"),
            ("Arc", "Arc"),
            ("CocCoc", "Cốc Cốc"),
            ("AppleInc.AppleMusicWin_nzyj5cx40ttqa!App", "Apple Music"),
            ("AppleInc.iTunes_nzyj5cx40ttqa!iTunes", "Apple Music"),
            ("iTunes.exe", "Apple Music"),
            ("VLC media player", "VLC"),
            ("vlc.exe", "VLC"),
            ("foobar2000.exe", "foobar2000"),
            ("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", "Windows Media Player"),
            ("wmplayer.exe", "Windows Media Player"),
            ("Microsoft.ZuneVideo_8wekyb3d8bbwe!Microsoft.ZuneVideo", "Movies & TV"),
            ("Chrome._crx_cinhimbnkkaeohfgghhklpknlkffjgod", "YouTube Music"),
            ("MSEdge._crx_cinhimbnkkaeohfgghhklpknlkffjgod", "YouTube Music"),
            ("com.github.th-ch.youtube-music", "YouTube Music"),
            ("TIDAL.exe", "TIDAL"),
            ("Deezer.exe", "Deezer"),
            ("AIMP.exe", "AIMP"),
            ("MusicBee.exe", "MusicBee"),
        ] {
            assert_eq!(app_name(aumid), name, "{aumid}");
        }
    }

    #[test]
    fn generic_fallbacks() {
        assert_eq!(app_name("Contoso.CoolPlayer_abc123!App"), "CoolPlayer");
        assert_eq!(app_name("SomePlayer.exe"), "SomePlayer");
        assert_eq!(app_name("Plain"), "Plain");
        assert_eq!(app_name(""), "Media");
        assert_eq!(app_name("!App"), "Media");
    }

    #[test]
    fn substring_traps_do_not_match() {
        // "zen" / "edge" / "arc" must not match inside unrelated names.
        assert_eq!(app_name("Zenith.Music"), "Music");
        assert_eq!(app_name("Knowledge.Player"), "Player");
        assert_eq!(app_name("Arcade.Jukebox"), "Jukebox");
    }

    #[test]
    fn browser_detection() {
        for id in [
            "Chrome",
            "MSEdge",
            "MSEdge.edgeprofile.Default",
            "Microsoft.MicrosoftEdge_8wekyb3d8bbwe!MicrosoftEdge",
            "308046B0AF4A39CB",
            "firefox.exe",
            "Brave",
            "Opera",
            "Vivaldi.W3Q5EK6RZ7CLEJLQA2OHDG5MBY",
            "TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc",
            "CocCoc",
        ] {
            assert!(is_browser_aumid(id), "{id}");
        }
        for id in [
            "Spotify.exe",
            "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App",
            "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic",
            "VLC media player",
            "Chrome._crx_cinhimbnkkaeohfgghhklpknlkffjgod",
            "",
        ] {
            assert!(!is_browser_aumid(id), "{id}");
        }
    }
}
