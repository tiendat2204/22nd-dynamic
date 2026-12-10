//! First-run setup and What's New, shared by the macOS and Windows apps.
//!
//! - [`launch`]: what a launch shows (the setup on the first run, What's New
//!   once after an update, never both) and what it remembers
//!   (`config.welcome`).
//! - [`flow`]: the setup's steps (Welcome → Permissions → Layout → Done),
//!   each skippable; the permissions each platform explains before asking,
//!   and the setting whose switch makes the system ask; the layout choices.
//! - [`notes`]: the release notes cached when the updater finds or downloads
//!   a release (`whats-new.json` next to `config.json`), so What's New needs
//!   no network at launch.
//!
//! The apps own the windows, the island card and the system calls; this is
//! pure and tested everywhere.

pub mod flow;
pub mod launch;
pub mod notes;

pub use flow::{Flow, Layout, Permission, Platform, Step};
pub use launch::Plan;
pub use notes::Notes;

/// The island card: how long it stays (seconds; the pointer over it holds it).
/// Long enough to read and reach its See capsule: Studio › About is the only way back.
pub const CARD_SECS: f64 = 8.0;
/// The card's glyph (SF Symbol name; the Windows app maps it to its icon font).
pub const CARD_GLYPH: &str = "sparkle";

/// The island card's title and subtitle in `lang` ("Updated to 0.3.3",
/// "What's new in this version"); the card's action is its See capsule / button.
pub fn card_texts(lang: dyn_settings::Language, version: &str) -> (String, String) {
    let t = |k: &'static str| dyn_settings::i18n::t_in(lang, k);
    (t("whatsnew.card.title").replace("{n}", version), t("whatsnew.card.body").to_string())
}

/// What's New's body: the cached notes for `version` as "• item" lines, or
/// the line that points to the release page when there are none.
pub fn notes_text(lang: dyn_settings::Language, notes: Option<&Notes>, version: &str) -> String {
    match notes.filter(|n| n.version == version && !n.items.is_empty()) {
        Some(n) => n.items.iter().map(|i| format!("• {i}")).collect::<Vec<_>>().join("\n"),
        None => dyn_settings::i18n::t_in(lang, "whatsnew.none").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_settings::Language;

    #[test]
    fn card_texts_name_the_version() {
        let (title, sub) = card_texts(Language::En, "0.3.3");
        assert_eq!(title, "Updated to 0.3.3");
        assert!(sub.contains("What's new"), "{sub}");
        assert!(!sub.contains("Click"), "the capsule is the action, not the body text");
        assert!((6.0..=10.0).contains(&CARD_SECS), "long enough to reach the capsule");
        for lang in Language::ALL {
            let (t, s) = card_texts(lang, "1.2.3");
            assert!(t.contains("1.2.3") && !s.is_empty());
        }
    }

    #[test]
    fn notes_text_lists_items_or_points_to_github() {
        let n = Notes::new("0.3.3", "", vec!["Faster lyrics".into(), "New card".into()]);
        assert_eq!(notes_text(Language::En, Some(&n), "0.3.3"), "• Faster lyrics\n• New card");
        // Notes of another version, or none: the pointer line.
        let none = notes_text(Language::En, None, "0.3.3");
        assert!(none.contains("GitHub"), "{none}");
        assert_eq!(notes_text(Language::En, Some(&n), "0.3.4"), none);
        let empty = Notes::new("0.3.3", "", Vec::new());
        assert_eq!(notes_text(Language::En, Some(&empty), "0.3.3"), none);
    }
}
