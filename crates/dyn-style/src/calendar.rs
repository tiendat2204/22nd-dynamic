//! How the next meeting reads and sits, the same on both platforms
//! (`dyn_core::calendar` decides *when*):
//!
//! - **Countdown pill** (from the lead time, ongoing until the end): the
//!   calendar glyph in calendar red and "in 5 min" (the compact island's
//!   trailing wing holds a short word; the title is in what VoiceOver /
//!   Narrator says, and on the card). Low rank:
//!   playing media keeps the island and the meeting is the bubble.
//! - **Meeting card** (a minute before the start): Rex's *blocked* status —
//!   the meeting waits for the user — so the attention blue and a bounce; the
//!   title, "10:00 · in 1 min", a **Join** button (when the event
//!   has a link) and a × to dismiss. macOS draws it on the alert card
//!   ([`card_rects`]); Windows on the notification banner (its button slot).

use dyn_core::calendar::{Countdown, Meeting};
use dyn_settings::i18n::{t_in, Language};

use crate::alert;
use crate::layout::Rect;
use crate::status::Status;

/// The pill's and the bubble's glyph.
pub const GLYPH: &str = "calendar";
/// The card's glyph when the meeting has a join link.
pub const VIDEO_GLYPH: &str = "video.fill";
/// The Join button's glyph (Windows banner button).
pub const JOIN_GLYPH: &str = "video.fill";
/// Calendar red (the pill's glyph).
pub const TINT: (f64, f64, f64) = crate::look::SYSTEM_RED;
/// [`TINT`] as `0xRRGGBB` (the Windows banner's accent).
pub fn tint_rgb24() -> u32 {
    let (r, g, b) = TINT;
    let c = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (c(r) << 16) | (c(g) << 8) | c(b)
}

/// The card's status: the meeting needs the user now.
pub const CARD_STATUS: Status = Status::Blocked;
/// Characters of the title kept on the card.
pub const CARD_TITLE_MAX: usize = 60;

/// The words of one meeting at one moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Texts {
    /// "in 5 min" (the pill's trailing wing).
    pub pill: String,
    /// The card's title ("Meeting" when the event has none).
    pub title: String,
    /// "10:00 · in 1 min" (the start in the user's clock).
    pub subtitle: String,
    /// What VoiceOver / Narrator says for the bubble: "Standup, in 5 min".
    pub speech: String,
}

/// `m`'s texts in `lang`, with `clock` formatting a Unix time as the
/// user's time of day ("10:00", "10:00 AM").
pub fn texts(m: &Meeting, c: Countdown, lang: Language, clock: impl Fn(i64) -> String) -> Texts {
    let title = if m.title.trim().is_empty() { t_in(lang, "calendar.untitled").to_string() } else { m.title.trim().to_string() };
    let words = c.text(|k| t_in(lang, k).to_string());
    Texts {
        pill: words.clone(),
        subtitle: format!("{} · {words}", clock(m.start)),
        speech: format!("{title}, {words}"),
        title: shorten(&title, CARD_TITLE_MAX),
    }
}

/// The card's glyph: a camera when there is a link to join, else the calendar.
pub fn card_glyph(m: &Meeting) -> &'static str {
    if m.join.is_some() {
        VIDEO_GLYPH
    } else {
        GLYPH
    }
}

fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max - 1).collect::<String>().trim_end())
    }
}

// ---------------------------------------------------------------- card buttons

/// Height of the card's buttons (Join capsule, × disc).
pub const BUTTON_H: f32 = 28.0;
/// Padding either side of the Join label.
pub const JOIN_PAD: f32 = 14.0;
/// The × disc's side.
pub const CLOSE: f32 = 28.0;
/// Gap between the text and the buttons, and between the buttons.
pub const BUTTON_GAP: f32 = 8.0;
/// The × keeps this far from the card's trailing end (inside the cap).
pub const BUTTON_END: f32 = 20.0;
/// Join label size (points, semibold).
pub const JOIN_PT: f32 = 13.0;

/// Where the meeting card's parts sit on the alert card ([`alert::SIZE`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardRects {
    pub title: Rect,
    pub subtitle: Rect,
    /// `None` without a join link.
    pub join: Option<Rect>,
    pub close: Rect,
}

/// The card with a Join button `join_w` wide (its label measured plus
/// 2 × [`JOIN_PAD`]), or without one (`None`): the buttons at the trailing
/// end, centred vertically; the text column ends before them.
pub fn card_rects(join_w: Option<f32>) -> CardRects {
    let base = alert::rects();
    let (w, h) = alert::SIZE;
    let y = (h - BUTTON_H) / 2.0;
    let close = Rect::new(w - BUTTON_END - CLOSE, y, CLOSE, BUTTON_H);
    let join = join_w.map(|jw| Rect::new(close.x - BUTTON_GAP - jw, y, jw, BUTTON_H));
    let text_end = join.map_or(close.x, |j| j.x) - BUTTON_GAP;
    let tw = (text_end - base.title.x).max(0.0);
    CardRects {
        title: Rect::new(base.title.x, base.title.y, tw, base.title.h),
        subtitle: Rect::new(base.subtitle.x, base.subtitle.y, tw, base.subtitle.h),
        join,
        close,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_core::calendar::Countdown;

    fn meeting(title: &str, join: bool) -> Meeting {
        Meeting {
            id: "1".into(),
            title: title.into(),
            start: 36_000,
            end: 37_800,
            join: join.then(|| "https://meet.google.com/abc-defg-hij".into()),
            ..Default::default()
        }
    }

    fn clock(t: i64) -> String {
        format!("{:02}:{:02}", t / 3600 % 24, t / 60 % 60)
    }

    #[test]
    fn texts_in_every_language() {
        let m = meeting("Standup", true);
        let t = texts(&m, Countdown::In(5), Language::En, clock);
        assert_eq!(t.pill, "in 5 min");
        assert_eq!(t.subtitle, "10:00 · in 5 min");
        assert_eq!(t.speech, "Standup, in 5 min");
        assert_eq!(texts(&m, Countdown::Now, Language::En, clock).pill, "now");
        assert_eq!(texts(&m, Countdown::EndsIn(12), Language::Vi, clock).pill, "còn 12 phút");
        assert_eq!(texts(&m, Countdown::In(3), Language::Zh, clock).pill, "3 分钟后");
        let untitled = texts(&meeting("  ", false), Countdown::Now, Language::En, clock);
        assert_eq!(untitled.title, "Meeting");
        let long = texts(&meeting(&"Quarterly planning ".repeat(5), false), Countdown::In(1), Language::En, clock);
        assert_eq!(long.title.chars().count(), CARD_TITLE_MAX);
        assert!(long.title.ends_with('…'));
        assert_eq!(card_glyph(&m), VIDEO_GLYPH);
        assert_eq!(card_glyph(&meeting("x", false)), GLYPH);
    }

    #[test]
    fn tint_as_rgb24() {
        assert_eq!(tint_rgb24(), 0xFF453A, "system red");
    }

    #[test]
    fn card_buttons_sit_at_the_end_and_the_text_stops_before_them() {
        let r = card_rects(Some(64.0));
        let (w, h) = alert::SIZE;
        assert_eq!(r.close.right(), w - BUTTON_END);
        let j = r.join.unwrap();
        assert_eq!(j.right() + BUTTON_GAP, r.close.x);
        assert_eq!(r.title.right() + BUTTON_GAP, j.x);
        assert_eq!(r.title.w, r.subtitle.w);
        assert!(r.title.w >= 140.0, "room for a title: {}", r.title.w);
        // Vertically centred, inside the card.
        assert_eq!(j.y * 2.0 + j.h, h);
        // No link: only the ×, the text runs up to it.
        let r = card_rects(None);
        assert_eq!(r.join, None);
        assert_eq!(r.title.right() + BUTTON_GAP, r.close.x);
        // Nothing smaller than 10 pt.
        const { assert!(JOIN_PT >= 10.0) };
    }
}
