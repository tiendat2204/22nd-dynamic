//! The update card, the same words on both platforms (`dyn_update` decides
//! *when*): shown once per new version.
//!
//! - **Card**: the down-arrow circle on Rex's *blocked* attention blue (news
//!   to act on, as the meeting and port cards), "22nd Dynamic 0.3.0 is
//!   available" over the notes' first line, and two buttons: **Later**
//!   (plain capsule, dismisses) and **Update** (filled, the trailing primary,
//!   as HIG orders a pair). macOS draws it on the alert card, wider to fit
//!   ([`card_rects`]); Windows on the notification banner.
//! - **Downloading**: the download pill — the system-blue ring around the
//!   arrow ([`crate::download::RING_ICON`]), "Updating to 0.3.0" and the
//!   percentage — never the attention blue (it needs nothing from the user).
//! - **Failed**: the error status's card with the reason.

use dyn_settings::i18n::{t_in, Language};

use crate::layout::Rect;
use crate::status::Status;
use crate::{alert, calendar};

/// The card's glyph (Phosphor `arrow-circle-down-bold` via `crate::mark`).
pub const GLYPH: &str = "arrow.down.circle";
/// The card's status: news the user may act on.
pub const CARD_STATUS: Status = Status::Blocked;
/// Seconds the card stays (hover holds it); then it is gone (Studio › About
/// still offers the update).
pub const CARD_SECS: f64 = 20.0;
/// Seconds the "drag to Applications" card stays.
pub const DRAG_SECS: f64 = 8.0;
/// The download pill lasts this long without progress (re-pushed on each tick).
pub const PROGRESS_SECS: f64 = 60.0;

/// The card's words for `version` with the release notes' first line `note`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Texts {
    pub title: String,
    pub subtitle: String,
    /// What VoiceOver / Narrator says for the card.
    pub speech: String,
}

pub fn texts(lang: Language, version: &str, note: &str) -> Texts {
    let title = t_in(lang, "update.card.title").replace("{n}", version);
    let subtitle = match note.trim() {
        "" => t_in(lang, "update.card.subtitle").to_string(),
        n => n.to_string(),
    };
    Texts { speech: format!("{title}. {subtitle}"), title, subtitle }
}

/// The download pill's text and ring label ("Updating to 0.3.0", "46%").
pub fn progress_texts(lang: Language, version: &str, fraction: Option<f32>) -> (String, String) {
    let label = fraction.map_or_else(String::new, |f| format!("{}%", (f.clamp(0.0, 1.0) * 100.0).floor() as u32));
    (t_in(lang, "update.card.downloading").replace("{n}", version), label)
}

// ---------------------------------------------------------------- layout

/// Padding either side of a button's label.
pub const BUTTON_PAD: f32 = calendar::JOIN_PAD;
/// Narrowest and widest card: the alert card's width up to what still sits
/// well under a notch.
pub const MIN_W: f32 = alert::SIZE.0;
pub const MAX_W: f32 = 540.0;

/// Where the update card's parts sit (relative to its top-left).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardRects {
    pub size: (f32, f32),
    pub title: Rect,
    pub subtitle: Rect,
    /// "Later" (plain) and "Update" (primary, trailing).
    pub later: Rect,
    pub update: Rect,
}

/// The card for a title measured `title_w` wide and buttons whose labels
/// measure `later_w` and `update_w` (the button adds [`BUTTON_PAD`] each
/// side): wide enough for the whole title within [`MIN_W`]..=[`MAX_W`]; the
/// subtitle gets the same column (and truncates).
pub fn card_rects(title_w: f32, later_w: f32, update_w: f32) -> CardRects {
    let base = alert::rects();
    let h = alert::SIZE.1;
    let lw = (later_w.max(0.0) + 2.0 * BUTTON_PAD).ceil();
    let uw = (update_w.max(0.0) + 2.0 * BUTTON_PAD).ceil();
    let buttons = lw + calendar::BUTTON_GAP + uw;
    let need = base.title.x + title_w.max(0.0).ceil() + calendar::BUTTON_GAP + buttons + calendar::BUTTON_END;
    let w = need.clamp(MIN_W, MAX_W).round();
    let y = (h - calendar::BUTTON_H) / 2.0;
    let update = Rect::new(w - calendar::BUTTON_END - uw, y, uw, calendar::BUTTON_H);
    let later = Rect::new(update.x - calendar::BUTTON_GAP - lw, y, lw, calendar::BUTTON_H);
    let tw = (later.x - calendar::BUTTON_GAP - base.title.x).max(0.0);
    CardRects {
        size: (w, h),
        title: Rect::new(base.title.x, base.title.y, tw, base.title.h),
        subtitle: Rect::new(base.subtitle.x, base.subtitle.y, tw, base.subtitle.h),
        later,
        update,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_in_every_language() {
        for lang in [Language::En, Language::Vi, Language::Zh] {
            let t = texts(lang, "0.3.0", "Faster lyrics.");
            assert!(t.title.contains("0.3.0"), "{lang:?}: {}", t.title);
            assert!(!t.title.contains("{n}"));
            assert_eq!(t.subtitle, "Faster lyrics.");
            assert!(t.speech.contains(&t.title) && t.speech.contains(&t.subtitle));
            let empty = texts(lang, "0.3.0", "  ");
            assert_eq!(empty.subtitle, t_in(lang, "update.card.subtitle"));
        }
        assert_eq!(texts(Language::En, "0.3.0", "").title, "22nd Dynamic 0.3.0 is available");
    }

    #[test]
    fn progress_label() {
        assert_eq!(progress_texts(Language::En, "0.3.0", Some(0.468)), ("Updating to 0.3.0".into(), "46%".into()));
        assert_eq!(progress_texts(Language::En, "0.3.0", Some(1.5)).1, "100%");
        assert_eq!(progress_texts(Language::En, "0.3.0", None).1, "");
    }

    #[test]
    fn card_fits_the_title_and_orders_the_buttons() {
        let r = card_rects(230.0, 36.0, 48.0);
        assert!(r.size.0 > MIN_W && r.size.0 <= MAX_W);
        assert!(r.title.w >= 230.0, "the whole title fits: {}", r.title.w);
        // Later before Update, Update at the trailing end inside the cap.
        assert!(r.later.right() + calendar::BUTTON_GAP <= r.update.x + 0.01);
        assert!((r.update.right() - (r.size.0 - calendar::BUTTON_END)).abs() < 0.01);
        assert!(r.title.right() + calendar::BUTTON_GAP <= r.later.x + 0.01);
        // Centred vertically.
        assert!((r.update.y + r.update.h / 2.0 - r.size.1 / 2.0).abs() < 0.01);
        assert_eq!(r.size.1, alert::SIZE.1);
    }

    #[test]
    fn card_width_is_bounded() {
        assert_eq!(card_rects(10.0, 30.0, 40.0).size.0, MIN_W);
        let huge = card_rects(2000.0, 30.0, 40.0);
        assert_eq!(huge.size.0, MAX_W);
        assert!(huge.title.w > 0.0, "the title truncates, keeps a column");
    }

    #[test]
    fn glyph_is_a_phosphor_mark() {
        assert!(crate::mark::Mark::resolve(GLYPH).is_some());
    }
}
