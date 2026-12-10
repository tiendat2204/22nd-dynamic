//! The release notes What's New shows, cached on disk when the updater finds
//! or downloads a release (`whats-new.json` next to `config.json`), so the
//! launch after an update reads them without the network.
//!
//! The file is ours but read back defensively: a version that is not strict
//! is refused, a page that is not this repository's release page becomes the
//! releases page, items are cleaned (control characters off) and capped.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use dyn_update::release::{NOTES_MAX, NOTE_ITEM_MAX};
use dyn_update::Version;

/// The cache's file name.
pub const FILE: &str = "whats-new.json";
/// Largest cache file read.
const MAX_BYTES: u64 = 64 * 1024;

/// One release's notes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    /// The release's version (`0.3.3`).
    pub version: String,
    /// Its page on GitHub (the "Release notes" button).
    pub page: String,
    /// Short plain items (`dyn_update::release::notes`).
    pub items: Vec<String>,
}

impl Notes {
    pub fn new(version: &str, page: &str, items: Vec<String>) -> Notes {
        Notes { version: version.into(), page: page.into(), items }.cleaned()
    }

    /// From a release the updater found.
    pub fn of(r: &dyn_update::Release) -> Notes {
        Notes::new(&r.version.to_string(), &r.page, r.notes.clone())
    }

    /// The page to open: this repository's release page for the version.
    pub fn page_or_default(&self) -> String {
        if self.page.starts_with(&format!("{}/tag/", dyn_update::releases_page())) {
            self.page.clone()
        } else {
            page_for(&self.version)
        }
    }

    fn cleaned(mut self) -> Notes {
        self.version = self.version.trim().to_string();
        self.items = self
            .items
            .iter()
            .map(|i| i.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>())
            .map(|i| i.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|i| !i.is_empty())
            .map(|i| i.chars().take(NOTE_ITEM_MAX).collect())
            .take(NOTES_MAX)
            .collect();
        self.page = self.page_or_default();
        self
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Parse and clean; `None` when it is not JSON or the version is not strict.
    pub fn from_json(text: &str) -> Option<Notes> {
        let n: Notes = serde_json::from_str(text).ok()?;
        Version::parse(n.version.trim())?;
        Some(n.cleaned())
    }
}

/// The release page of `version` (the releases page when it is not a version).
pub fn page_for(version: &str) -> String {
    match Version::parse(version) {
        Some(v) => format!("{}/tag/v{v}", dyn_update::releases_page()),
        None => dyn_update::releases_page(),
    }
}

/// The cache in `dir` (the folder of `config.json`).
pub fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// Write the cache (temp file, then rename).
pub fn save(dir: &Path, n: &Notes) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{FILE}.tmp-{}", std::process::id()));
    std::fs::write(&tmp, n.to_json())?;
    std::fs::rename(&tmp, path(dir)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Read the cache; `None` when missing, too large or not valid.
pub fn load(dir: &Path) -> Option<Notes> {
    let p = path(dir);
    if std::fs::metadata(&p).ok()?.len() > MAX_BYTES {
        return None;
    }
    Notes::from_json(&std::fs::read_to_string(p).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_cleaning() {
        let n = Notes::new(" 0.3.3 ", "https://evil.example/", vec!["a\u{7}b".into(), "  ".into(), "x".repeat(400)]);
        assert_eq!(n.version, "0.3.3");
        assert_eq!(n.page, "https://github.com/tiendat2204/22nd-dynamic/releases/tag/v0.3.3");
        assert_eq!(n.items.len(), 2);
        assert_eq!(n.items[0], "a b");
        assert_eq!(n.items[1].chars().count(), NOTE_ITEM_MAX);
        assert_eq!(Notes::from_json(&n.to_json()), Some(n));
    }

    #[test]
    fn refuses_bad_files() {
        assert_eq!(Notes::from_json("{"), None);
        assert_eq!(Notes::from_json(r#"{"version": "../x", "items": []}"#), None);
        assert_eq!(Notes::from_json(r#"{"items": ["a"]}"#), None);
        let many: Vec<String> = (0..30).map(|i| format!("item {i}")).collect();
        let n = Notes::from_json(&serde_json::json!({"version": "1.0.0", "items": many}).to_string()).unwrap();
        assert_eq!(n.items.len(), NOTES_MAX);
        assert_eq!(page_for("nope"), dyn_update::releases_page());
    }

    #[test]
    fn of_a_parsed_release() {
        let r = dyn_update::Release::demo(Version::parse("0.3.3").unwrap(), "- Faster lyrics\n- New card");
        let n = Notes::of(&r);
        assert_eq!(n.version, "0.3.3");
        assert_eq!(n.items, ["Faster lyrics", "New card"]);
        assert!(n.page.ends_with("/tag/v0.3.3"));
    }

    #[test]
    fn save_and_load() {
        let dir = std::env::temp_dir().join(format!("dyn-onboard-notes-{}", std::process::id()));
        let n = Notes::new("0.3.3", "", vec!["One".into()]);
        save(&dir, &n).unwrap();
        assert_eq!(load(&dir), Some(n));
        std::fs::write(path(&dir), "garbage").unwrap();
        assert_eq!(load(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load(&dir), None);
    }
}
