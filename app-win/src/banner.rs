//! Notification banners (pure): which banner the island shows and for how
//! long, what its lines say, and where its parts sit.
//!
//! - [`Queue`]: one banner on screen, a few waiting. A banner from the source
//!   already on screen (same app and target) replaces it in place; one from a
//!   source already waiting replaces that entry; anything else waits its turn
//!   and cuts the shown banner short ([`MIN_SECS`] after it came, so a burst
//!   reads one by one). A due banner stays while the pointer is over it
//!   ([`GRACE_SECS`] more each time it comes due).
//! - [`lines`]: the header ("INSTAGRAM · now"), the title and the body, from a
//!   `dyn_core::Banner` (an unread count reads "3 new notifications").
//! - [`Layout`]: the banner's size and parts (icon or brand badge, header,
//!   title, 1–2 body lines, ×) and the hit test.
//!
//! The arbiter (`dyn_core::activity`) ranks the shown banner against media,
//! the timer and HUDs; [`crate::system::SystemState`] keeps both in step.

use std::collections::VecDeque;

use dyn_core::Banner;
use dyn_settings::i18n::{t_in, Language};

use crate::layout::Rect;

/// Each banner of a burst stays at least this long before the next one.
pub const MIN_SECS: f64 = 2.0;
/// A due banner under the pointer stays this much longer (and again while hovered).
pub const GRACE_SECS: f64 = 1.2;
/// Banners waiting behind the shown one; the oldest goes when another arrives.
pub const MAX_PENDING: usize = 4;
/// A one-shot timer may fire this early and still count as due.
const SLACK: f64 = dyn_core::activity::EXPIRE_SLACK;

/// The activity glyph of a banner (and its bubble when a HUD covers it).
pub const ICON: &str = "bell.fill";

/// Longest title / body kept (DirectWrite trims what doesn't fit with an ellipsis).
const TITLE_CHARS: usize = 120;
const BODY_CHARS: usize = 240;

/// The banner on screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Current {
    pub banner: Banner,
    /// When it came on screen (clock seconds).
    pub since: f64,
    /// When it goes.
    pub until: f64,
}

/// What a queue step changed on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Nothing visible.
    None,
    /// A banner comes on screen (a new one, or the next in line).
    Show,
    /// The shown banner's content changed (same source): replace it in place.
    Update,
    /// Only the shown banner's deadline moved.
    Deadline,
    /// No banner any more.
    Gone,
}

/// Same app and same place to bring forward.
fn same_source(a: &Banner, b: &Banner) -> bool {
    a.app == b.app && a.target.hint == b.target.hint
}

/// The shown banner and the ones waiting (see the module doc).
#[derive(Debug, Default)]
pub struct Queue {
    pending: VecDeque<Banner>,
    current: Option<Current>,
}

impl Queue {
    pub fn current(&self) -> Option<&Current> {
        self.current.as_ref()
    }

    #[cfg(test)]
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Life of a banner shown now: the full `secs`, or [`MIN_SECS`] while others wait.
    fn life(&self, secs: f64) -> f64 {
        if self.pending.is_empty() {
            secs
        } else {
            MIN_SECS.min(secs)
        }
    }

    /// A banner arrived at `now`; banners stay `secs`.
    pub fn offer(&mut self, b: Banner, now: f64, secs: f64) -> Change {
        if let Some(cur) = self.current.as_mut().filter(|c| same_source(&c.banner, &b)) {
            cur.banner = b;
            let life = if self.pending.is_empty() { secs } else { MIN_SECS.min(secs) };
            cur.until = now + life;
            return Change::Update;
        }
        if let Some(slot) = self.pending.iter_mut().find(|p| same_source(p, &b)) {
            *slot = b;
            return Change::None;
        }
        let Some(cur) = self.current.as_mut() else {
            self.current = Some(Current { banner: b, since: now, until: now + secs });
            return Change::Show;
        };
        if self.pending.len() >= MAX_PENDING {
            self.pending.pop_front();
        }
        self.pending.push_back(b);
        let cut = (cur.since + MIN_SECS).max(now);
        if cut < cur.until {
            cur.until = cut;
            Change::Deadline
        } else {
            Change::None
        }
    }

    /// The one-shot fired at `now`: a due banner stays while `hovered`, else
    /// the next one comes (or none).
    pub fn due(&mut self, now: f64, secs: f64, hovered: bool) -> Change {
        let Some(cur) = self.current.as_mut() else { return Change::None };
        if cur.until > now + SLACK {
            return Change::None;
        }
        if hovered {
            cur.until = now + GRACE_SECS;
            return Change::Deadline;
        }
        self.advance(now, secs)
    }

    /// The shown banner was clicked or dismissed: the next one comes (or none).
    pub fn dismiss(&mut self, now: f64, secs: f64) -> Change {
        if self.current.is_none() {
            return Change::None;
        }
        self.advance(now, secs)
    }

    fn advance(&mut self, now: f64, secs: f64) -> Change {
        match self.pending.pop_front() {
            Some(b) => {
                let until = now + self.life(secs);
                self.current = Some(Current { banner: b, since: now, until });
                Change::Show
            }
            None => {
                self.current = None;
                Change::Gone
            }
        }
    }

    /// Banners turned off (or the island hidden): drop everything.
    pub fn clear(&mut self) -> Change {
        self.pending.clear();
        if self.current.take().is_some() {
            Change::Gone
        } else {
            Change::None
        }
    }
}

// ---------------------------------------------------------------- text

/// What the banner's labels say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lines {
    /// "INSTAGRAM · now" (drawn in caps).
    pub header: String,
    pub title: String,
    /// May be empty.
    pub body: String,
}

/// Collapse whitespace runs (line breaks included) to single spaces, cap at
/// `max` characters (with an ellipsis).
pub fn tidy(s: &str, max: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        let mut out: String = flat.chars().take(max.saturating_sub(1)).collect();
        out.truncate(out.trim_end().len());
        out.push('…');
        out
    }
}

/// The banner's lines in `lang`: an unread count first ("3 new
/// notifications", then the tab's title); a toast with no body shows the app
/// under its title.
pub fn lines(b: &Banner, lang: Language) -> Lines {
    let app = tidy(&b.app, 40);
    let header = format!("{app} \u{00B7} {}", t_in(lang, "island.notification.now"));
    let title = tidy(&b.title, TITLE_CHARS);
    let body = tidy(&b.body, BODY_CHARS);
    let (title, body) = if b.unread > 0 {
        let count = if b.unread == 1 {
            t_in(lang, "island.notification.new").to_string()
        } else {
            t_in(lang, "island.notification.news").replace("{n}", &b.unread.to_string())
        };
        (count, if title.is_empty() { app.clone() } else { title })
    } else if title.is_empty() {
        (app.clone(), body)
    } else if body.is_empty() {
        (title, app.clone())
    } else {
        (title, body)
    };
    Lines { header, title, body }
}

/// What a screen reader hears: "Instagram: 3 new notifications, Anna".
pub fn spoken(b: &Banner, lang: Language) -> String {
    let l = lines(b, lang);
    let app = tidy(&b.app, 40);
    match (l.title.is_empty(), l.body.is_empty() || l.body == app) {
        (true, _) => app,
        (false, true) => format!("{app}: {}", l.title),
        (false, false) => format!("{app}: {}, {}", l.title, l.body),
    }
}

/// `0xRRGGBB` as sRGB 0..1.
pub fn accent_rgb(accent: u32) -> (f64, f64, f64) {
    let c = |shift: u32| f64::from((accent >> shift) & 0xff) / 255.0;
    (c(16), c(8), c(0))
}

/// A light brand colour (WhatsApp green is fine, a near-white badge is not)
/// gets dark badge text.
pub fn badge_text_dark(accent: u32) -> bool {
    let (r, g, b) = accent_rgb(accent);
    0.2126 * r + 0.7152 * g + 0.0722 * b > 0.7
}

// ---------------------------------------------------------------- layout

/// Banner width (DIPs, before the island's Size).
pub const WIDTH: f32 = 376.0;
/// Height with one body line; a second line adds [`BODY_LINE`].
pub const HEIGHT: f32 = 72.0;
pub const BODY_LINE: f32 = 17.0;
/// App icon / brand badge side and corner radius.
pub const ICON_SIDE: f32 = 42.0;
pub const ICON_RADIUS: f32 = 13.0;
/// The × button's side.
pub const CLOSE_SIDE: f32 = 22.0;
const PAD: f32 = 14.0;
const GAP: f32 = 12.0;
/// Room right of the text for the × button.
const RIGHT: f32 = 38.0;
/// The press target around the × (bigger than its glyph).
const CLOSE_HIT: f32 = 34.0;
/// The action capsule's height (Copy code, Join, Open, Update).
pub const COPY_H: f32 = 24.0;
/// A card with an action: the alert card's height (`dyn_style::alert::SIZE`).
pub const ACTION_H: f32 = dyn_style::alert::SIZE.1;
/// The action capsule keeps this far from the trailing end (inside the cap).
const ACTION_RIGHT: f32 = 18.0;
/// Between the text column and the capsule.
const ACTION_GAP: f32 = 10.0;

/// The capsule's width for a label `button_w` wide.
fn action_w(button_w: f32) -> f32 {
    button_w.clamp(60.0, 132.0)
}

/// Body lines for a body `measured_w` wide in a `box_w` column: 1 or 2 (the
/// second ends in an ellipsis when it still doesn't fit).
pub fn body_lines(measured_w: f32, box_w: f32) -> u8 {
    if measured_w > box_w {
        2
    } else {
        1
    }
}

/// Where a banner's parts sit, relative to the island's top-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub size: (f32, f32),
    pub icon: Rect,
    pub header: Rect,
    pub title: Rect,
    pub body: Rect,
    pub close: Rect,
    /// The "Copy code" button (a banner with a one-time code), its width
    /// fitted by [`Layout::with_copy`].
    pub copy: Option<Rect>,
}

/// What a press on the banner hits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// Bring the source forward (and dismiss).
    Open,
    /// The ×: dismiss.
    Close,
    /// "Copy code": the one-time code to the clipboard.
    Copy,
}

impl Layout {
    /// The banner with `lines` (1–2) of body.
    pub fn new(lines: u8) -> Layout {
        let lines = lines.clamp(1, 2);
        let h = HEIGHT + BODY_LINE * f32::from(lines - 1);
        let tx = PAD + ICON_SIDE + GAP;
        let tw = WIDTH - tx - RIGHT;
        Layout {
            size: (WIDTH, h),
            icon: Rect::new(PAD, (h - ICON_SIDE) / 2.0, ICON_SIDE, ICON_SIDE),
            header: Rect::new(tx, 9.0, tw, 14.0),
            title: Rect::new(tx, 25.0, tw, 19.0),
            body: Rect::new(tx, 45.0, tw, BODY_LINE * f32::from(lines)),
            close: Rect::new(WIDTH - 32.0, (h - CLOSE_SIDE) / 2.0, CLOSE_SIDE, CLOSE_SIDE),
            copy: None,
        }
    }

    /// A card with an action (Copy code, a meeting's Join, a port's Open,
    /// Update) and `lines` of body: the action is a capsule `button_w` wide
    /// trailing the text, where the × was (Apple / Rex); the × moves onto
    /// the icon's corner and shows on hover only; the card is the alert
    /// card's [`ACTION_H`] tall (no in-between height).
    pub fn with_action(lines: u8, button_w: f32) -> Layout {
        let base = Layout::new(lines);
        let h = base.size.1.max(ACTION_H);
        let dy = (h - base.size.1) / 2.0;
        let bw = action_w(button_w);
        let cx = WIDTH - ACTION_RIGHT - bw;
        let tw = Layout::action_text_w(button_w);
        let down = |r: Rect| Rect::new(r.x, r.y + dy, tw, r.h);
        let icon = Rect::new(PAD, (h - ICON_SIDE) / 2.0, ICON_SIDE, ICON_SIDE);
        Layout {
            size: (WIDTH, h),
            icon,
            header: down(base.header),
            title: down(base.title),
            body: down(base.body),
            // 3 pt left of the icon (4 pt put its corner outside the 72 pt
            // card's cap).
            close: Rect::new(icon.x - 3.0, icon.y - 4.0, CLOSE_SIDE, CLOSE_SIDE),
            copy: Some(Rect::new(cx, (h - COPY_H) / 2.0, bw, COPY_H)),
        }
    }

    /// The text column's width beside an action capsule `button_w` wide.
    pub fn action_text_w(button_w: f32) -> f32 {
        WIDTH - ACTION_RIGHT - action_w(button_w) - ACTION_GAP - (PAD + ICON_SIDE + GAP)
    }

    /// Width of the text column (title, body).
    pub fn text_w() -> f32 {
        Layout::new(1).title.w
    }

    /// What a press at `p` (island DIPs) hits; `None` outside the banner.
    pub fn hit(&self, p: (f32, f32)) -> Option<Hit> {
        let (x, y) = p;
        if x < 0.0 || y < 0.0 || x > self.size.0 || y > self.size.1 {
            return None;
        }
        if let Some(c) = self.copy {
            // A little slack around the button.
            if x >= c.x - 4.0 && x <= c.x + c.w + 4.0 && y >= c.y - 4.0 && y <= c.y + c.h + 4.0 {
                return Some(Hit::Copy);
            }
        }
        let (cx, cy) = (self.close.x + self.close.w / 2.0, self.close.y + self.close.h / 2.0);
        if (x - cx).abs() <= CLOSE_HIT / 2.0 && (y - cy).abs() <= CLOSE_HIT / 2.0 {
            Some(Hit::Close)
        } else {
            Some(Hit::Open)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_core::BannerTarget;

    fn banner(app: &str, title: &str, body: &str) -> Banner {
        Banner {
            id: 1,
            app: app.into(),
            title: title.into(),
            body: body.into(),
            icon: None,
            accent: 0xE1306C,
            badge: "IG",
            unread: 0,
            target: BannerTarget { window: 0, hint: app.into() },
            otp: None,
            join: None,
            update: false,
        }
    }

    fn shown(q: &Queue) -> Option<(&str, f64)> {
        q.current().map(|c| (c.banner.title.as_str(), c.until))
    }

    #[test]
    fn a_lone_banner_shows_for_its_duration_then_goes() {
        let mut q = Queue::default();
        assert_eq!(q.offer(banner("Zalo", "An", "hi"), 0.0, 5.0), Change::Show);
        assert_eq!(shown(&q), Some(("An", 5.0)));
        assert_eq!(q.due(4.0, 5.0, false), Change::None, "not due yet");
        assert_eq!(q.due(5.0 - 0.004, 5.0, false), Change::Gone, "an early one-shot still counts");
        assert_eq!(q.current(), None);
        assert_eq!(q.due(6.0, 5.0, false), Change::None);
    }

    #[test]
    fn same_source_replaces_in_place_and_restarts_the_clock() {
        let mut q = Queue::default();
        q.offer(banner("Messenger", "An", "hi"), 0.0, 5.0);
        assert_eq!(q.offer(banner("Messenger", "An", "are you there?"), 3.0, 5.0), Change::Update);
        let c = q.current().unwrap();
        assert_eq!((c.banner.body.as_str(), c.since, c.until), ("are you there?", 0.0, 8.0));
        assert_eq!(q.pending(), 0);
    }

    #[test]
    fn a_burst_queues_and_reads_one_by_one() {
        let mut q = Queue::default();
        q.offer(banner("Zalo", "A", ""), 0.0, 5.0);
        // B waits; A is cut to MIN_SECS after it came.
        assert_eq!(q.offer(banner("Discord", "B", ""), 0.5, 5.0), Change::Deadline);
        assert_eq!(shown(&q), Some(("A", MIN_SECS)));
        // C waits too; A's cut doesn't move again.
        assert_eq!(q.offer(banner("Telegram", "C", ""), 0.8, 5.0), Change::None);
        assert_eq!(q.pending(), 2);
        // A due: B comes for MIN_SECS (C still waits)...
        assert_eq!(q.due(MIN_SECS, 5.0, false), Change::Show);
        assert_eq!(shown(&q), Some(("B", 2.0 * MIN_SECS)));
        // ...then C, alone, for the full duration.
        assert_eq!(q.due(2.0 * MIN_SECS, 5.0, false), Change::Show);
        assert_eq!(shown(&q), Some(("C", 2.0 * MIN_SECS + 5.0)));
        assert_eq!(q.due(20.0, 5.0, false), Change::Gone);
    }

    #[test]
    fn a_late_arrival_cuts_the_shown_banner_now() {
        let mut q = Queue::default();
        q.offer(banner("Zalo", "A", ""), 0.0, 5.0);
        assert_eq!(q.offer(banner("Discord", "B", ""), 3.0, 5.0), Change::Deadline);
        assert_eq!(shown(&q), Some(("A", 3.0)));
    }

    #[test]
    fn a_waiting_source_coalesces_in_place() {
        let mut q = Queue::default();
        q.offer(banner("Zalo", "A", ""), 0.0, 5.0);
        q.offer(banner("Discord", "B1", ""), 0.1, 5.0);
        q.offer(banner("Telegram", "C", ""), 0.2, 5.0);
        assert_eq!(q.offer(banner("Discord", "B2", ""), 0.3, 5.0), Change::None);
        assert_eq!(q.pending(), 2);
        q.dismiss(1.0, 5.0);
        assert_eq!(q.current().unwrap().banner.title, "B2", "keeps its place in line");
    }

    #[test]
    fn the_queue_is_bounded_dropping_the_oldest() {
        let mut q = Queue::default();
        q.offer(banner("App0", "0", ""), 0.0, 5.0);
        for i in 1..=MAX_PENDING + 2 {
            q.offer(banner(&format!("App{i}"), &i.to_string(), ""), 0.1, 5.0);
        }
        assert_eq!(q.pending(), MAX_PENDING);
        q.dismiss(1.0, 5.0);
        assert_eq!(q.current().unwrap().banner.title, "3", "1 and 2 were dropped");
    }

    #[test]
    fn hovering_holds_a_due_banner() {
        let mut q = Queue::default();
        q.offer(banner("Zalo", "A", ""), 0.0, 5.0);
        assert_eq!(q.due(5.0, 5.0, true), Change::Deadline);
        assert_eq!(shown(&q), Some(("A", 5.0 + GRACE_SECS)));
        assert_eq!(q.due(5.0 + GRACE_SECS, 5.0, true), Change::Deadline);
        assert_eq!(q.due(5.0 + 2.0 * GRACE_SECS, 5.0, false), Change::Gone);
    }

    #[test]
    fn dismiss_shows_the_next_or_nothing() {
        let mut q = Queue::default();
        assert_eq!(q.dismiss(0.0, 5.0), Change::None);
        q.offer(banner("Zalo", "A", ""), 0.0, 5.0);
        q.offer(banner("Discord", "B", ""), 0.5, 5.0);
        assert_eq!(q.dismiss(1.0, 5.0), Change::Show);
        assert_eq!(shown(&q), Some(("B", 6.0)));
        assert_eq!(q.dismiss(2.0, 5.0), Change::Gone);
        q.offer(banner("Zalo", "A", ""), 3.0, 5.0);
        q.offer(banner("Discord", "B", ""), 3.0, 5.0);
        assert_eq!(q.clear(), Change::Gone);
        assert_eq!((q.current(), q.pending()), (None, 0));
        assert_eq!(q.clear(), Change::None);
    }

    #[test]
    fn duration_follows_the_clamped_setting() {
        use dyn_settings::config::Notifications;
        let secs = |ms| Notifications { duration_ms: ms, ..Default::default() }.duration_secs();
        let mut q = Queue::default();
        q.offer(banner("Zalo", "A", ""), 0.0, secs(500));
        assert_eq!(shown(&q), Some(("A", 2.0)));
        q.offer(banner("Zalo", "A", ""), 0.0, secs(60_000));
        assert_eq!(shown(&q), Some(("A", 15.0)));
        q.offer(banner("Zalo", "A", ""), 0.0, secs(7_000));
        assert_eq!(shown(&q), Some(("A", 7.0)));
        // A very short setting never exceeds itself for a burst.
        q.offer(banner("Discord", "B", ""), 0.0, secs(2_000));
        q.due(2.0, secs(2_000), false);
        assert_eq!(shown(&q), Some(("B", 4.0)));
    }

    #[test]
    fn lines_for_toasts_and_unread_tabs() {
        let en = Language::En;
        let l = lines(&banner("Zalo", "Anna", "See you\nat 8"), en);
        assert_eq!(l, Lines { header: "Zalo · now".into(), title: "Anna".into(), body: "See you at 8".into() });
        // No body: the app under the title.
        let l = lines(&banner("Windows Security", "Scan finished", ""), en);
        assert_eq!((l.title.as_str(), l.body.as_str()), ("Scan finished", "Windows Security"));
        // No title: the app as the title.
        let l = lines(&banner("Mail", "", "New mail"), en);
        assert_eq!((l.title.as_str(), l.body.as_str()), ("Mail", "New mail"));
        // Unread count first, then the tab title.
        let mut b = banner("Instagram", "Anna sent you a message", "");
        b.unread = 3;
        let l = lines(&b, en);
        assert_eq!((l.title.as_str(), l.body.as_str()), ("3 new notifications", "Anna sent you a message"));
        b.unread = 1;
        assert_eq!(lines(&b, en).title, "1 new notification");
        assert_eq!(lines(&b, Language::Vi).title, "1 thông báo mới");
        b.unread = 5;
        assert_eq!(lines(&b, Language::Zh).title, "5 条新通知");
        assert_eq!(lines(&b, Language::Vi).header, "Instagram · vừa xong");
        b.title.clear();
        assert_eq!(lines(&b, en).body, "Instagram");
    }

    #[test]
    fn long_text_is_flattened_and_capped() {
        assert_eq!(tidy("  a \n\t b  ", 10), "a b");
        assert_eq!(tidy("abcdef", 6), "abcdef");
        assert_eq!(tidy("abcdefg", 6), "abcde…");
        assert_eq!(tidy("abcd efgh", 6), "abcd…", "no space before the ellipsis");
        assert_eq!(tidy("ảnh đẹp quá", 5), "ảnh…");
        let long = "x".repeat(1000);
        let l = lines(&banner("Zalo", &long, &long), Language::En);
        assert_eq!(l.title.chars().count(), TITLE_CHARS);
        assert_eq!(l.body.chars().count(), BODY_CHARS);
        assert!(l.title.ends_with('…') && l.body.ends_with('…'));
    }

    #[test]
    fn spoken_reads_app_title_and_body() {
        let en = Language::En;
        assert_eq!(spoken(&banner("Zalo", "Anna", "hi"), en), "Zalo: Anna, hi");
        assert_eq!(spoken(&banner("Windows Security", "Scan finished", ""), en), "Windows Security: Scan finished");
        let mut b = banner("Instagram", "", "");
        b.unread = 2;
        assert_eq!(spoken(&b, en), "Instagram: 2 new notifications");
    }

    #[test]
    fn accent_and_badge_contrast() {
        assert_eq!(accent_rgb(0xFF8000), (1.0, 128.0 / 255.0, 0.0));
        assert!(badge_text_dark(0xE2E8F0));
        assert!(!badge_text_dark(0xE1306C));
        assert!(!badge_text_dark(0x0084FF));
    }

    #[test]
    fn layout_one_and_two_body_lines() {
        let one = Layout::new(1);
        assert_eq!(one.size, (WIDTH, HEIGHT));
        assert_eq!(one.icon, Rect::new(14.0, 15.0, 42.0, 42.0));
        assert_eq!(one.title.x, 68.0);
        assert_eq!(Layout::text_w(), WIDTH - 68.0 - 38.0);
        assert!(one.body.bottom() <= one.size.1 - 9.0);
        assert!(one.close.right() <= WIDTH - 10.0);
        let two = Layout::new(2);
        assert_eq!(two.size.1, HEIGHT + BODY_LINE);
        assert_eq!(two.body.h, 2.0 * BODY_LINE);
        assert!(two.body.bottom() <= two.size.1 - 9.0);
        assert_eq!(two.icon.y, (two.size.1 - 42.0) / 2.0, "icon stays centred");
        assert_eq!(Layout::new(0), one);
        assert_eq!(Layout::new(9), two);
        assert_eq!(body_lines(100.0, 270.0), 1);
        assert_eq!(body_lines(270.0, 270.0), 1);
        assert_eq!(body_lines(271.0, 270.0), 2);
    }

    #[test]
    fn the_parts_stay_inside_the_capsule() {
        // The island draws the banner as a capsule (radius = half the height):
        // corners of the icon and the × must be inside it.
        for lines in [1, 2] {
            let l = Layout::new(lines);
            let r = l.size.1 / 2.0;
            let inside = |x: f32, y: f32| {
                let cx = x.clamp(r, l.size.0 - r);
                ((x - cx).powi(2) + (y - r).powi(2)).sqrt() <= r
            };
            for rect in [l.icon, l.close, l.header, l.title, l.body] {
                for (x, y) in [(rect.x, rect.y), (rect.right(), rect.y), (rect.x, rect.bottom()), (rect.right(), rect.bottom())] {
                    assert!(inside(x, y), "{lines} lines: ({x}, {y}) outside");
                }
            }
        }
    }

    #[test]
    fn hit_test_close_open_outside() {
        let l = Layout::new(1);
        let c = (l.close.x + 11.0, l.close.y + 11.0);
        assert_eq!(l.hit(c), Some(Hit::Close));
        assert_eq!(l.hit((c.0 + 14.0, c.1)), Some(Hit::Close), "generous target");
        assert_eq!(l.hit((30.0, 36.0)), Some(Hit::Open));
        assert_eq!(l.hit((200.0, 60.0)), Some(Hit::Open));
        assert_eq!(l.hit((-1.0, 10.0)), None);
        assert_eq!(l.hit((10.0, 80.0)), None);
    }

    #[test]
    fn an_action_is_a_trailing_capsule_on_an_alert_height_card() {
        let plain = Layout::new(1);
        let l = Layout::with_action(1, 72.0);
        assert_eq!(l.size, (WIDTH, ACTION_H), "the alert card's height, not taller");
        let c = l.copy.unwrap();
        assert_eq!((c.w, c.h, c.right()), (72.0, COPY_H, WIDTH - ACTION_RIGHT));
        assert_eq!(c.y + c.h / 2.0, l.size.1 / 2.0, "centred on the card");
        assert!(l.title.right() + ACTION_GAP <= c.x + 0.01 && l.body.right() <= c.x, "text stops before it");
        assert_eq!(l.title.w, Layout::action_text_w(72.0));
        // The text block and icon stay centred.
        assert_eq!(l.icon.y, (ACTION_H - ICON_SIDE) / 2.0);
        assert_eq!(l.title.y - plain.title.y, (ACTION_H - HEIGHT) / 2.0);
        // The × sits on the icon's corner (shown on hover).
        assert!(l.close.x < l.icon.x && l.close.y < l.icon.y);
        assert_eq!(l.hit((c.x + 10.0, c.y + 10.0)), Some(Hit::Copy));
        assert_eq!(l.hit((l.close.x + 11.0, l.close.y + 11.0)), Some(Hit::Close));
        assert_eq!(l.hit((200.0, 70.0)), Some(Hit::Open));
        assert_eq!(plain.copy, None);
        // Two body lines grow it past 84 only as needed; a huge label is capped.
        assert_eq!(Layout::with_action(2, 72.0).size.1, HEIGHT + BODY_LINE);
        assert_eq!(Layout::with_action(1, 999.0).copy.unwrap().w, 132.0);
        // Everything inside the capsule outline.
        for lines in [1, 2] {
            let l = Layout::with_action(lines, 120.0);
            let r = l.size.1 / 2.0;
            let inside = |x: f32, y: f32| {
                let cx = x.clamp(r, l.size.0 - r);
                ((x - cx).powi(2) + (y - r).powi(2)).sqrt() <= r
            };
            for rect in [l.icon, l.close, l.title, l.body, l.copy.unwrap()] {
                for (x, y) in [(rect.x, rect.y), (rect.right(), rect.y), (rect.x, rect.bottom()), (rect.right(), rect.bottom())] {
                    assert!(inside(x, y), "{lines} lines: ({x}, {y}) outside");
                }
            }
        }
    }
}
