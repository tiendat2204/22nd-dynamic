//! Windows web browsers: the single table behind both the "Web Browsing Mode"
//! filter ([`crate::is_browser`]) and the display names of the Windows backend
//! (`dyn_win_media::app_name`). Add or fix a browser here, once.
//!
//! Browsers are matched on the *head* of the source app's AppUserModelId (what
//! the system media transport controls report as `SourceAppUserModelId`), see
//! [`windows_head`]. macOS bundle ids live in `noise.rs`, not here.

/// How a table entry matches a [`windows_head`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    /// The head starts with this (lowercase) text.
    Prefix(&'static str),
    /// The head is exactly this (lowercase) text. For short names that would
    /// otherwise match unrelated apps (`Arcade.Player`, `Zenith.Music`).
    Exact(&'static str),
}

/// One Windows browser: how to recognise it and what to call it.
#[derive(Debug, Clone, Copy)]
pub struct WindowsBrowser {
    pub rule: Match,
    /// Display name for the "playing in ..." badge.
    pub name: &'static str,
}

impl WindowsBrowser {
    const fn prefix(prefix: &'static str, name: &'static str) -> Self {
        Self { rule: Match::Prefix(prefix), name }
    }

    const fn exact(exact: &'static str, name: &'static str) -> Self {
        Self { rule: Match::Exact(exact), name }
    }

    /// The text of the match rule (the prefix, or the exact head). It is also
    /// the simplest id that hits this entry.
    pub const fn key(&self) -> &'static str {
        match self.rule {
            Match::Prefix(k) | Match::Exact(k) => k,
        }
    }
}

/// Windows browsers. First match wins within each rule kind, so more specific
/// prefixes go first (`thebrowsercompany.dia` before `thebrowsercompany.`).
pub const WINDOWS_BROWSERS: &[WindowsBrowser] = &[
    WindowsBrowser::prefix("chromium", "Chromium"),
    WindowsBrowser::prefix("chrome", "Chrome"), // Chrome, Chrome.Canary, ChromeBeta, chrome.exe
    WindowsBrowser::prefix("msedge", "Edge"),   // Edge, MSEdgeBeta, msedge.exe
    WindowsBrowser::prefix("microsoft.microsoftedge", "Edge"),
    WindowsBrowser::prefix("microsoftedge", "Edge"),
    WindowsBrowser::prefix("308046b0af4a39cb", "Firefox"), // Firefox (default install)
    WindowsBrowser::prefix("firefox", "Firefox"),
    WindowsBrowser::prefix("brave", "Brave"), // Brave, BraveSoftware.Brave-Browser
    WindowsBrowser::prefix("opera", "Opera"), // Opera, OperaGXStable
    WindowsBrowser::prefix("vivaldi", "Vivaldi"),
    WindowsBrowser::prefix("coccoc", "Cốc Cốc"),
    WindowsBrowser::prefix("thebrowsercompany.dia", "Dia"),
    WindowsBrowser::prefix("thebrowsercompany.", "Arc"),
    WindowsBrowser::prefix("waterfox", "Waterfox"),
    WindowsBrowser::prefix("librewolf", "LibreWolf"),
    WindowsBrowser::prefix("zen.", "Zen"),
    WindowsBrowser::prefix("zenbrowser", "Zen"),
    WindowsBrowser::exact("arc", "Arc"),
    WindowsBrowser::exact("zen", "Zen"),
    // Cốc Cốc's executable is `browser.exe`.
    WindowsBrowser::exact("browser", "Cốc Cốc"),
];

/// App part of a Windows id, lowercased: before `!`, then the file name when
/// the id is an exe path (some apps report one instead of an AUMID), without a
/// trailing `.exe`. `Chrome.Canary` -> `chrome.canary`,
/// `C:\...\browser.exe` -> `browser`.
pub fn windows_head(id: &str) -> String {
    let lower = id.to_ascii_lowercase();
    let head = lower.split('!').next().unwrap_or_default();
    let head = head.rsplit(['\\', '/']).next().unwrap_or_default();
    head.strip_suffix(".exe").unwrap_or(head).to_owned()
}

/// The table entry whose `Exact` rule equals `head` (from [`windows_head`]).
pub fn find_exact(head: &str) -> Option<&'static WindowsBrowser> {
    WINDOWS_BROWSERS
        .iter()
        .find(|b| matches!(b.rule, Match::Exact(e) if e == head))
}

/// The first table entry whose `Prefix` rule `head` starts with.
pub fn find_prefix(head: &str) -> Option<&'static WindowsBrowser> {
    WINDOWS_BROWSERS
        .iter()
        .find(|b| matches!(b.rule, Match::Prefix(p) if head.starts_with(p)))
}

/// True when a Windows AUMID / exe path is a web browser. Installed web apps
/// (PWAs: `Chrome._crx_<id>`, `MSEdge._crx_<id>`) are dedicated apps with their
/// own window, not browser tabs, so they are not browsers.
pub fn is_windows_browser(id: &str) -> bool {
    if id.to_ascii_lowercase().contains("_crx_") {
        return false;
    }
    let head = windows_head(id);
    find_exact(&head).is_some() || find_prefix(&head).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_is_recognised_as_a_browser() {
        for b in WINDOWS_BROWSERS {
            let id = b.key();
            assert!(is_windows_browser(id), "{id}");
            assert!(crate::is_browser(id), "{id}");
            // With a suffix (prefix rules only), an exe name, and an exe path.
            if matches!(b.rule, Match::Prefix(_)) {
                assert!(crate::is_browser(&format!("{id}.Beta")), "{id}.Beta");
            }
            assert!(crate::is_browser(&format!("{}.exe", id.to_uppercase())), "{id}.exe");
            assert!(crate::is_browser(&format!(r"C:\Apps\{id}\{id}.exe")), "{id} path");
        }
    }

    #[test]
    fn keys_are_lowercase_unique_and_not_shadowed() {
        for (i, b) in WINDOWS_BROWSERS.iter().enumerate() {
            let k = b.key();
            assert_eq!(k, k.to_ascii_lowercase(), "{k} must be lowercase");
            assert!(WINDOWS_BROWSERS[..i].iter().all(|o| o.rule != b.rule), "{k} duplicated");
            // Looking the entry's own key up must find that entry, not an
            // earlier, broader prefix (which would give it the wrong name).
            let found = match b.rule {
                Match::Prefix(_) => find_prefix(k),
                Match::Exact(_) => find_exact(k),
            }
            .expect("own key is found");
            assert_eq!(found.rule, b.rule, "{k} is shadowed by {:?}", found.rule);
        }
    }

    #[test]
    fn head_normalisation() {
        assert_eq!(windows_head("Chrome.Canary"), "chrome.canary");
        assert_eq!(
            windows_head("Microsoft.MicrosoftEdge_8wekyb3d8bbwe!MicrosoftEdge"),
            "microsoft.microsoftedge_8wekyb3d8bbwe"
        );
        assert_eq!(windows_head(r"C:\CocCoc\Browser\Application\browser.exe"), "browser");
        assert_eq!(windows_head("FIREFOX.EXE"), "firefox");
        assert_eq!(windows_head(""), "");
    }

    #[test]
    fn short_names_match_only_exactly() {
        for id in ["Arc", "Zen", "browser.exe"] {
            assert!(is_windows_browser(id), "{id}");
        }
        for id in ["Arcade.Player", "Zenith.Music", "Browser.Player", "Archive", ""] {
            assert!(!is_windows_browser(id), "{id}");
        }
    }

    #[test]
    fn pwas_are_not_browsers_but_keep_a_name_entry() {
        assert!(!is_windows_browser("Chrome._crx_cinhimbnkkaeohfgghhklpknlkffjgod"));
        assert!(!is_windows_browser("MSEdge._crx_abcdefghijklmnop"));
        // The Windows backend still labels a PWA after its host browser.
        assert_eq!(find_prefix(&windows_head("Chrome._crx_abc")).map(|b| b.name), Some("Chrome"));
    }
}
