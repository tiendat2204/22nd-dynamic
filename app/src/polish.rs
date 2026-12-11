//! Pure pieces of the Apple + Rex polish on macOS: which spring runs which
//! axis, where rolled digits sit, what a press looks like, when the alert
//! card shows, and how system notices read. No AppKit, so the tests run on
//! every host (`cargo test -p twentysecond-dynamic`).
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use dyn_core::notice::SysNotice;
use dyn_style::status::Status;
use dyn_style::timing::{ContentTransition, Materialize, CONTENT, GLYPH_PRESS};
use dyn_style::{Spring, Springs};

// ---------------------------------------------------------------- axes (G2)

/// The two springs of a staggered morph and the height's start lag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axes {
    pub w: Spring,
    pub h: Spring,
    /// Seconds the height waits (unslowed).
    pub h_delay: f64,
}

/// The height's lag on expand ("widen, then drip down").
pub const H_LAG: f64 = 0.02;

/// Expand: width leads (8 % quicker), height drips (4 % slower, [`H_LAG`]
/// later). Collapse: the height retracts first (7 % quicker), the width
/// follows (2 % slower). Both keep `base`'s bounce, so Natural expand
/// (0.5 / 0.15) gives 0.46 and 0.52, Natural collapse (0.45 / 0) ≈ 0.46 and
/// 0.42 — the G2 numbers.
pub fn axes(base: Spring, expanding: bool) -> Axes {
    let k = |f: f64| Spring { duration: base.duration * f, ..base };
    if expanding {
        Axes { w: k(0.92), h: k(1.04), h_delay: H_LAG }
    } else {
        Axes { w: k(1.02), h: k(0.93), h_delay: 0.0 }
    }
}

/// Whether a move from `prev_expanded` to `next_expanded` staggers its axes,
/// and which way (`Some(true)` = expanding). Only an animated, elastic morph
/// into or out of the card, and never while the bubble's split path shapes
/// the body (its outline is one path on one spring).
pub fn stagger(elastic: bool, animate: bool, split: bool, prev_expanded: bool, next_expanded: bool) -> Option<bool> {
    if !elastic || !animate || split || prev_expanded == next_expanded {
        None
    } else {
        Some(next_expanded)
    }
}

// ---------------------------------------------------------------- press (G6, G7)

/// What a glyph button looks like pressed (`down`) or at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphLook {
    pub scale: f64,
    pub platter_alpha: f64,
    pub platter_scale: f64,
    /// The pointer glow spreads (down) / fades (up).
    pub glow: bool,
}

/// The glyph shrinks to `GLYPH_PRESS.scale` (no dim) over a white platter
/// growing from `platter_scale_from`, with a pointer glow. The fade path
/// (Off / Reduce Motion) keeps the platter as an opacity change only;
/// Increase Contrast keeps the platter and drops the glow.
pub fn glyph_look(down: bool, fade: bool, high_contrast: bool) -> GlyphLook {
    let p = GLYPH_PRESS;
    if !down {
        return GlyphLook { scale: 1.0, platter_alpha: 0.0, platter_scale: if fade { 1.0 } else { p.platter_scale_from }, glow: false };
    }
    GlyphLook {
        scale: if fade { 1.0 } else { p.scale },
        platter_alpha: p.platter_alpha,
        platter_scale: 1.0,
        glow: !fade && !high_contrast,
    }
}

/// The island swells under a press: elastic motion only, never the card.
pub fn swells(elastic: bool, expanded: bool) -> bool {
    elastic && !expanded
}

/// A press held `ISLAND_PRESS.hold` opens the island (Apple's long-press):
/// with hover-to-open off (a hover would have opened it already), on the
/// resting island, while the button is still down and the press never
/// became a drag.
pub fn hold_expands(hover_open: bool, expanded: bool, still_down: bool, dragged: bool) -> bool {
    !hover_open && !expanded && still_down && !dragged
}

/// A release opens the island: a press armed as a drag that never moved
/// (`drag` = `Some(false)`), or — where no drag can arm (notch, position
/// locked) — a press still pending its click (not already opened by a hold).
pub fn click_on_release(drag: Option<bool>, pending: bool) -> bool {
    match drag {
        Some(dropped) => !dropped,
        None => pending,
    }
}

// ---------------------------------------------------------------- tab track (Rex #3)

/// The 1 px divider between tab `i` and `i + 1` shows only between two
/// unselected tabs (Rex: no line beside the raised capsule).
pub fn divider_visible(i: usize, selected: usize) -> bool {
    i != selected && i + 1 != selected
}

// ---------------------------------------------------------------- digits (G4)

/// How a rolled value sits in its label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Left x of each glyph of a value whose glyphs are `widths` wide, laid out
/// in a label `bounds_w` wide with `inset` on the aligned side (the text
/// field cell's own padding).
pub fn slot_xs(widths: &[f64], bounds_w: f64, align: Align, inset: f64) -> Vec<f64> {
    let total: f64 = widths.iter().sum();
    let mut x = match align {
        Align::Left => inset,
        Align::Center => (bounds_w - total) / 2.0,
        Align::Right => bounds_w - inset - total,
    };
    widths
        .iter()
        .map(|w| {
            let at = x;
            x += w;
            at
        })
        .collect()
}

/// A roll's travel `dy` (`dyn_style::roll`, down positive) in a layer
/// whose y grows downwards (`flipped`) or upwards.
pub fn layer_dy(dy: f32, flipped: bool) -> f64 {
    if flipped {
        f64::from(dy)
    } else {
        -f64::from(dy)
    }
}

// ---------------------------------------------------------------- symbols (G5)

/// A glyph swap that plays the Replace effect (play ⇄ pause, mute ⇄
/// unmute): a different symbol where one was already shown.
pub fn replaces(old: Option<&str>, new: &str) -> bool {
    old.is_some_and(|o| o != new)
}

// ---------------------------------------------------------------- materialize (G13)

/// The content transition of a surface growing out of the island: the
/// usual timing, from `m`'s scale and blur.
pub fn materialize(m: Materialize) -> ContentTransition {
    ContentTransition { scale: m.scale_from, blur: m.blur_from, ..CONTENT }
}

// ---------------------------------------------------------------- specular (G12)

/// The pointer-following rim spot may run: the setting, the motion budget
/// (`Springs::specular`: not Off / Reduce Motion / low power), not Increase
/// Contrast, and only where the rim shows (rim light on, glass not black).
pub fn specular_on(setting: bool, springs: &Springs, high_contrast: bool, rim_shown: bool) -> bool {
    setting && springs.specular && !high_contrast && rim_shown
}

// ---------------------------------------------------------------- alert card (G8)

/// An arriving activity with a status is presented as the alert card;
/// level ticks and plain activities stay in the pill.
pub fn shows_card(status: Option<Status>, arrival: bool) -> bool {
    status.is_some() && arrival
}

/// A card is up (`card_id`) and another statused event comes without
/// arriving (same kind, within the activity window): the card takes the
/// new content and restarts its dwell.
pub fn refreshes_card(card_id: Option<u64>, status: Option<Status>, id: u64) -> bool {
    status.is_some() && card_id.is_some_and(|c| c != id)
}

/// How a system notice reads on the card: glyph, status, title (an i18n key
/// or the text itself) and subtitle key.
#[derive(Clone, Debug, PartialEq)]
pub struct NoticeCard {
    pub icon: &'static str,
    pub status: Status,
    pub title: Text,
    pub subtitle: Option<Text>,
}

/// A string on the card: an i18n key, literal text (a device name), or the
/// charger's watts in [`WATTS_KEY`]'s wording.
#[derive(Clone, Debug, PartialEq)]
pub enum Text {
    Key(&'static str),
    Literal(String),
    Watts(u32),
}

/// i18n key of the adapter line ("{n} W adapter").
pub const WATTS_KEY: &str = "island.adapter";

/// The words of `t`, with `tr` looking an i18n key up.
pub fn text_of(t: &Text, tr: impl Fn(&'static str) -> String) -> String {
    match t {
        Text::Key(k) => tr(k),
        Text::Literal(s) => s.clone(),
        Text::Watts(w) => tr(WATTS_KEY).replace("{n}", &w.to_string()),
    }
}

/// System notice → card (Rex vocabulary): changes the user made or wanted
/// are Done, a battery that wants the charger Blocked ("Needs you"), a lost
/// connection Error.
pub fn notice_card(n: &SysNotice) -> NoticeCard {
    use Text::{Key, Literal};
    match n {
        SysNotice::OutputChanged { name } => {
            let l = name.to_lowercase();
            let icon = if l.contains("airpods") {
                "airpods"
            } else if l.contains("headphone") || l.contains("buds") {
                "headphones"
            } else {
                "hifispeaker.fill"
            };
            NoticeCard { icon, status: Status::Done, title: Literal(name.clone()), subtitle: Some(Key("system.notify_output")) }
        }
        SysNotice::MicMuted(true) => NoticeCard {
            icon: "mic.slash.fill",
            status: Status::Done,
            title: Key("island.mic_muted"),
            subtitle: Some(Key("island.mic_muted.desc")),
        },
        SysNotice::MicMuted(false) => NoticeCard {
            icon: "mic.fill",
            status: Status::Done,
            title: Key("island.mic_on"),
            subtitle: Some(Key("island.mic_on.desc")),
        },
        SysNotice::BatteryLow { percent, .. } => NoticeCard {
            icon: if *percent <= 10 { "battery.0percent" } else { "battery.25percent" },
            status: Status::Blocked,
            title: Key("island.low_battery"),
            subtitle: Some(Literal(format!("{percent}%"))),
        },
        SysNotice::BatteryFull => NoticeCard { icon: "battery.100percent", status: Status::Done, title: Key("island.charged"), subtitle: Some(Literal("100%".into())) },
        SysNotice::ChargingWatts(w) => NoticeCard {
            icon: "bolt.fill",
            status: Status::Done,
            title: Key("island.charging"),
            subtitle: Some(Text::Watts(*w)),
        },
        SysNotice::Network { online: true } => NoticeCard {
            icon: "wifi",
            status: Status::Done,
            title: Key("island.online"),
            subtitle: Some(Key("island.online.desc")),
        },
        SysNotice::Network { online: false } => NoticeCard {
            icon: "wifi.slash",
            status: Status::Error,
            title: Key("island.offline"),
            subtitle: Some(Key("island.offline.desc")),
        },
        // Shared wording (`dyn_style::quota::card`), in the current language.
        SysNotice::Quota(q) => {
            let c = dyn_style::quota::card(q, quota_language(), quota_now());
            NoticeCard { icon: c.icon, status: c.status, title: Literal(c.title), subtitle: Some(Literal(c.subtitle)) }
        }
        // Shown as a plain pill, not a card (`controller::on_notice`).
        SysNotice::MixerQuiet { name, muted } => NoticeCard {
            icon: if *muted { "speaker.slash.fill" } else { "speaker.wave.1.fill" },
            status: Status::Done,
            title: Literal(name.clone()),
            subtitle: Some(Key(if *muted { "island.mixer.cue.muted" } else { "island.mixer.cue.quiet" })),
        },
    }
}

/// The quota card's language: the app's setting; English in host-side unit tests,
/// where the macOS-only settings module is not built.
#[cfg(target_os = "macos")]
fn quota_language() -> dyn_settings::Language {
    crate::settings::language()
}
#[cfg(not(target_os = "macos"))]
fn quota_language() -> dyn_settings::Language {
    dyn_settings::Language::En
}

/// Unix seconds now (the macOS-only controller's clock on the Mac).
#[cfg(target_os = "macos")]
fn quota_now() -> i64 {
    crate::controller::unix_now()
}
#[cfg(not(target_os = "macos"))]
fn quota_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

// ---------------------------------------------------------------- alert trailing slot

/// A system notice's value for the alert card's trailing slot (Apple's
/// trailing presentation): a battery level, a charger's watts. `None`: the
/// card keeps its subtitle.
pub fn notice_trailing(n: &SysNotice) -> Option<String> {
    match n {
        SysNotice::BatteryLow { percent, .. } => Some(format!("{percent}%")),
        SysNotice::BatteryFull => Some("100%".into()),
        SysNotice::ChargingWatts(w) => Some(format!("{w} W")),
        _ => None,
    }
}

/// What the plain alert card's trailing slot shows: the activity's own
/// value, else the time a timed (developer / agent) card came, else nothing.
pub fn alert_trailing(value: Option<&str>, came: Option<&str>) -> Option<String> {
    value.or(came).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// The trailing value's slot width for a text measured `text_w` wide.
pub fn trailing_slot_w(text_w: f32) -> f32 {
    text_w.ceil().clamp(0.0, dyn_style::alert::BUTTON_W)
}

/// The trailing value's frame in the slot `slot_w` wide (right-aligned,
/// vertically centred, a little room before it for a wider glyph).
pub fn trailing_rect(slot_w: f32) -> dyn_style::layout::Rect {
    let s = dyn_style::alert::slot(slot_w);
    dyn_style::layout::Rect::new(s.x - 8.0, s.y + (s.h - 20.0) / 2.0, s.w + 8.0, 20.0)
}

/// The plain card's title and subtitle beside a trailing slot `slot_w`
/// wide (0: none); a title alone is centred on the card.
pub fn alert_text_rects(slot_w: f32, one_line: bool) -> (dyn_style::layout::Rect, dyn_style::layout::Rect) {
    let r = dyn_style::alert::rects_with(slot_w);
    let mut title = r.title;
    if one_line {
        title.y = (dyn_style::alert::SIZE.1 - title.h) / 2.0;
    }
    (title, r.subtitle)
}

// ---------------------------------------------------------------- action card

/// The action capsule (Join, Open, Update, Show): its height and narrowest /
/// widest width (the label plus `calendar::JOIN_PAD` each side).
pub const ACTION_H: f32 = 28.0;
pub const ACTION_MIN_W: f32 = 60.0;
pub const ACTION_MAX_W: f32 = 132.0;
/// The capsule keeps this far from the card's trailing end (inside the cap).
pub const ACTION_RIGHT: f32 = 18.0;
/// Between the text column and the capsule.
pub const ACTION_GAP: f32 = 10.0;
/// The hover-only × on the tile's corner.
pub const CLOSE_SIDE: f32 = 20.0;
/// The widest action card (a long update title; still sits under a notch).
pub const ACTION_CARD_MAX_W: f32 = 540.0;
/// Narrowest card with an action: it fits its text and capsule from here
/// (the alert card's 380 left a short "node · 5.2 GB memory" card mostly
/// empty, "too long").
pub const ACTION_CARD_MIN_W: f32 = 300.0;

/// An action card: the alert card (84 pt) with the action as a capsule at
/// its trailing end and the × on the tile's top-left corner (hover only).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActionRects {
    pub size: (f32, f32),
    pub title: dyn_style::layout::Rect,
    pub subtitle: dyn_style::layout::Rect,
    /// `None`: no action (only the ×).
    pub action: Option<dyn_style::layout::Rect>,
    pub close: dyn_style::layout::Rect,
}

/// The action card for a capsule `capsule_w` wide (its label plus padding;
/// `None`: no action) and text measured `title_w` wide (the wider of the
/// title and the subtitle): as wide as the text needs, from
/// [`ACTION_CARD_MIN_W`] (the alert card's width without an action) up to
/// [`ACTION_CARD_MAX_W`];
/// the text column stops [`ACTION_GAP`] before the capsule.
pub fn action_rects(capsule_w: Option<f32>, title_w: f32, one_line: bool) -> ActionRects {
    use dyn_style::alert;
    use dyn_style::layout::Rect;
    let base = alert::rects();
    let h = alert::SIZE.1;
    let cw = capsule_w.map(|w| w.clamp(ACTION_MIN_W, ACTION_MAX_W));
    let trail = cw.map_or(alert::TRAIL, |w| ACTION_GAP + w + ACTION_RIGHT);
    // No action: the plain alert card's width, as before.
    let min = if cw.is_some() { ACTION_CARD_MIN_W } else { alert::SIZE.0 };
    let w = (base.title.x + title_w.ceil() + trail).clamp(min, ACTION_CARD_MAX_W);
    let action = cw.map(|cw| Rect::new(w - ACTION_RIGHT - cw, (h - ACTION_H) / 2.0, cw, ACTION_H));
    let tw = (w - trail - base.title.x).max(0.0);
    let ty = if one_line { (h - base.title.h) / 2.0 } else { base.title.y };
    // The ×'s centre on the tile's circle at 45° (top-left).
    let t = base.tile;
    let r = t.w / 2.0;
    let c = t.x + r - r * std::f32::consts::FRAC_1_SQRT_2;
    let close = Rect::new(c - CLOSE_SIDE / 2.0, c - CLOSE_SIDE / 2.0, CLOSE_SIDE, CLOSE_SIDE);
    ActionRects {
        size: (w, h),
        title: Rect::new(base.title.x, ty, tw, base.title.h),
        subtitle: Rect::new(base.subtitle.x, base.subtitle.y, tw, base.subtitle.h),
        action,
        close,
    }
}

// ---------------------------------------------------------------- volume HUD guard

/// A reported volume at or below this is "0" (1/16 steps never land between).
const ZERO_VOLUME: f32 = 1e-3;

/// The level a volume HUD shows, or `None` to show none. A muted or non-zero
/// report shows as is. A level of 0 shows only when the system's live volume
/// (`live`, read again at that moment) agrees: a 0 from a stale or unknown
/// state shows the live level instead, and nothing when the live volume is
/// unknown — a HUD never claims "0" the system does not report.
pub fn volume_hud_level(reported: f32, muted: bool, live: Option<f32>) -> Option<f32> {
    if muted || reported > ZERO_VOLUME {
        return Some(reported);
    }
    live.map(|v| v.clamp(0.0, 1.0))
}

// ---------------------------------------------------------------- segmented HUD (A1)

/// Segments of the segmented HUD bar: one per 1/16 key step, as macOS 27.2.
pub const HUD_SEGMENTS: usize = 16;
/// Gap between two segments, points.
pub const HUD_SEGMENT_GAP: f64 = 2.0;
/// Alpha of an empty segment (white).
pub const HUD_SEGMENT_EMPTY_ALPHA: f64 = 0.18;

/// One segment: its x and width in the bar, and how much of it is filled
/// (0, ¼, ½, ¾ or 1 — the ⌥⇧ quarter steps).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HudSegment {
    pub x: f64,
    pub w: f64,
    pub fill: f64,
}

/// The segmented bar in a track `width` wide at `level` (0..=1): equal
/// segments with [`HUD_SEGMENT_GAP`] between them, filled from the left in
/// quarter segments (a level between quarters rounds to the nearest).
pub fn hud_segments(width: f64, level: f32) -> Vec<HudSegment> {
    let n = HUD_SEGMENTS as f64;
    let w = ((width - HUD_SEGMENT_GAP * (n - 1.0)) / n).max(0.5);
    let quarters = (f64::from(level.clamp(0.0, 1.0)) * n * 4.0).round();
    (0..HUD_SEGMENTS)
        .map(|i| {
            let fill = ((quarters - i as f64 * 4.0) / 4.0).clamp(0.0, 1.0);
            HudSegment { x: i as f64 * (w + HUD_SEGMENT_GAP), w, fill }
        })
        .collect()
}

// ---------------------------------------------------------------- collapse (audit #5)

/// Seconds into a collapse (the height spring `h`, from `from_h` to `to_h`)
/// until the height is within `1.3 ×` the target: the incoming compact
/// content waits for it, so it never sits at its final place while the
/// shape is still tall around the flying artwork (shape first, content
/// last). At least `CONTENT.in_delay`, at most 75 % of the spring.
pub fn collapse_content_delay(h: Spring, from_h: f64, to_h: f64) -> f64 {
    let floor = CONTENT.in_delay;
    let limit = (h.duration * 0.75).max(floor);
    let near = to_h * 1.3;
    if from_h <= near {
        return floor;
    }
    let mut t = 0.0;
    while t < limit {
        let (y, _) = h.state_at(t, from_h, to_h, 0.0);
        if y <= near {
            return t.max(floor);
        }
        t += 1.0 / 240.0;
    }
    limit
}

// ---------------------------------------------------------------- karaoke (audit #6)

/// The current lyric line waits dimmed for its karaoke fill only while a
/// fill for that very line exists (`fill_text`); a line with no fill (no
/// word timing, a fill for another line) is drawn in full.
pub fn karaoke_dims(karaoke: bool, fill_text: Option<&str>, current: Option<&str>) -> bool {
    karaoke && fill_text.is_some_and(|f| current.is_some_and(|c| c == f))
}

// ---------------------------------------------------------------- text swap (audit #4)

/// Opacity keyframes over a text cross-fade: the old text fades out, the
/// label passes through nothing, then the new text fades in — never two
/// legible lines on top of each other. (key times, values)
pub const TEXT_SWAP_KEYS: ([f64; 4], [f64; 4]) = ([0.0, 0.42, 0.58, 1.0], [1.0, 0.0, 0.0, 1.0]);

// ---------------------------------------------------------------- glass density (audit #1)

/// The black dim over the macOS 26 Liquid Glass that brings the glass (its
/// preset `tint`, drawn at full alpha by `NSGlassEffectView`) to at least
/// `floor` total darkening (`dyn_style::glass::COMPACT_FLOOR` /
/// `CARD_FLOOR`, as on Windows); the user's dim stays live as a delta from
/// the preset's default.
pub fn glass_dim_floor(tint: (f64, f64, f64, f64), default_dim: f64, user_dim: f64, floor: f32) -> f32 {
    let (r, g, b, a) = tint;
    let tint_dark = a * (1.0 - (r + g + b) / 3.0);
    let floor_dim = (1.0 - (1.0 - f64::from(floor)) / (1.0 - tint_dark).max(1e-3)).clamp(0.0, 1.0);
    (floor_dim.max(default_dim) + (user_dim - default_dim)).clamp(0.0, 1.0) as f32
}

// ---------------------------------------------------------------- dev flags

/// `--glass-merge`: the macOS 26 `NSGlassEffectContainerView` experiment.
pub fn glass_merge_flag(args: &[String]) -> bool {
    args.iter().any(|a| a == "--glass-merge")
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_style::{springs_for, MotionStyle};

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn levels_and_times_trail_the_alert_card() {
        assert_eq!(notice_trailing(&SysNotice::BatteryFull).as_deref(), Some("100%"));
        assert_eq!(notice_trailing(&SysNotice::ChargingWatts(65)).as_deref(), Some("65 W"));
        assert_eq!(notice_trailing(&SysNotice::MicMuted(true)), None);
        assert_eq!(alert_trailing(Some("80%"), Some("9:41")).as_deref(), Some("80%"));
        assert_eq!(alert_trailing(None, Some("9:41")).as_deref(), Some("9:41"));
        assert_eq!(alert_trailing(Some("  "), None), None);
        assert_eq!(trailing_slot_w(30.2), 31.0);
        assert_eq!(trailing_slot_w(500.0), dyn_style::alert::BUTTON_W);
        // The text stops before the slot; a lone title is centred.
        let (t, s) = alert_text_rects(31.0, true);
        assert_eq!(t.right(), dyn_style::alert::slot(31.0).x - dyn_style::alert::GAP);
        assert_eq!(t.y + t.h / 2.0, dyn_style::alert::SIZE.1 / 2.0);
        assert_eq!(s.w, t.w);
        assert_eq!(alert_text_rects(0.0, false).0, dyn_style::alert::rects().title);
        let tr = trailing_rect(31.0);
        assert_eq!(tr.right(), dyn_style::alert::SIZE.0 - dyn_style::alert::INSET);
        assert_eq!(tr.y + tr.h / 2.0, dyn_style::alert::SIZE.1 / 2.0);
    }

    #[test]
    fn an_action_is_a_trailing_capsule_and_the_close_sits_on_the_tile() {
        use dyn_style::alert::{RADIUS, SIZE};
        let r = action_rects(Some(72.0), 100.0, false);
        assert_eq!(r.size, (ACTION_CARD_MIN_W, SIZE.1), "a short title: the narrowest action card");
        let a = r.action.unwrap();
        assert_eq!((a.w, a.h, a.right()), (72.0, ACTION_H, ACTION_CARD_MIN_W - ACTION_RIGHT));
        assert_eq!(a.y + a.h / 2.0, SIZE.1 / 2.0, "centred on the card");
        assert!(r.title.right() + ACTION_GAP <= a.x + 0.01);
        assert_eq!(r.subtitle.w, r.title.w);
        // A long title widens the card, never past the cap.
        let text_x = dyn_style::alert::rects().title.x;
        assert_eq!(action_rects(Some(72.0), 300.0, false).size.0, text_x + 300.0 + ACTION_GAP + 72.0 + ACTION_RIGHT);
        assert_eq!(action_rects(Some(72.0), 2000.0, false).size.0, ACTION_CARD_MAX_W);
        // Label width clamps; no action: the text runs to the usual end.
        assert_eq!(action_rects(Some(999.0), 0.0, false).action.unwrap().w, ACTION_MAX_W);
        assert_eq!(action_rects(Some(10.0), 0.0, false).action.unwrap().w, ACTION_MIN_W);
        let bare = action_rects(None, 0.0, true);
        assert_eq!((bare.action, bare.title.right()), (None, dyn_style::alert::rects().title.right()));
        assert_eq!(bare.title.y + bare.title.h / 2.0, SIZE.1 / 2.0);
        // Capsule corners and the × disc stay inside the capsule outline.
        for w in [None, Some(120.0)] {
            let r = action_rects(w, 400.0, false);
            let cap = |x: f32, y: f32| {
                let cx = x.clamp(RADIUS, r.size.0 - RADIUS);
                ((x - cx).powi(2) + (y - RADIUS).powi(2)).sqrt()
            };
            if let Some(a) = r.action {
                for (x, y) in [(a.right(), a.y), (a.right(), a.bottom())] {
                    assert!(cap(x, y) <= RADIUS, "({x}, {y})");
                }
            }
            let c = r.close;
            assert!(cap(c.x + c.w / 2.0, c.y + c.h / 2.0) + c.w / 2.0 <= RADIUS + 0.01, "{c:?}");
            // Over the tile's top-left, overlapping it.
            let t = dyn_style::alert::rects().tile;
            assert!(c.x < t.x + t.w / 2.0 && c.y < t.y + t.h / 2.0 && c.right() > t.x && c.bottom() > t.y);
        }
    }

    #[test]
    fn hud_segments_fill_by_key_steps_and_quarters() {
        let s = hud_segments(160.0, 0.5);
        assert_eq!(s.len(), HUD_SEGMENTS);
        // 16 segments and 15 gaps span the track.
        let last = s[HUD_SEGMENTS - 1];
        assert!(close(last.x + last.w, 160.0));
        assert!(close(s[1].x - (s[0].x + s[0].w), HUD_SEGMENT_GAP));
        assert_eq!(s.iter().filter(|x| x.fill == 1.0).count(), 8, "8 of 16 at one half");
        assert!(s[8..].iter().all(|x| x.fill == 0.0));
        // One ⌥⇧ quarter step past 8 segments.
        let q = hud_segments(160.0, 0.5 + 1.0 / 64.0);
        assert!(close(q[8].fill, 0.25));
        assert!(hud_segments(160.0, 0.0).iter().all(|x| x.fill == 0.0));
        assert!(hud_segments(160.0, 1.0).iter().all(|x| x.fill == 1.0));
        assert!(hud_segments(160.0, 2.0).iter().all(|x| x.fill == 1.0), "clamped");
    }

    #[test]
    fn compact_content_waits_for_the_collapse() {
        let h = Spring { duration: 0.42, bounce: 0.0 };
        let d = collapse_content_delay(h, 220.0, 34.0);
        assert!(d > CONTENT.in_delay, "waits past the plain delay: {d}");
        assert!(d <= 0.42 * 0.75 + 1e-9);
        let (y, _) = h.state_at(d, 220.0, 34.0, 0.0);
        assert!(y <= 34.0 * 1.3 + 0.5, "near the compact height by then: {y}");
        // Already short: no extra wait.
        assert!(close(collapse_content_delay(h, 40.0, 34.0), CONTENT.in_delay));
    }

    #[test]
    fn karaoke_dims_only_a_line_with_its_fill() {
        assert!(karaoke_dims(true, Some("la la"), Some("la la")));
        assert!(!karaoke_dims(true, None, Some("la la")), "no fill: full white");
        assert!(!karaoke_dims(true, Some("old line"), Some("la la")), "a fill for another line");
        assert!(!karaoke_dims(false, Some("la la"), Some("la la")));
    }

    #[test]
    fn glass_floor_raises_light_presets_only() {
        use dyn_settings::GlassPreset;
        use dyn_style::glass::{CARD_FLOOR, COMPACT_FLOOR};
        let total = |p: GlassPreset, dim: f32| {
            let (r, g, b, a) = p.tint();
            let t = a * (1.0 - (r + g + b) / 3.0);
            1.0 - (1.0 - t) * (1.0 - f64::from(dim))
        };
        for p in GlassPreset::ALL {
            for floor in [COMPACT_FLOOR, CARD_FLOOR] {
                let d = glass_dim_floor(p.tint(), p.default_dim(), p.default_dim(), floor);
                assert!(total(p, d) >= f64::from(floor) - 1e-4, "{p:?} at {floor}: {}", total(p, d));
                assert!(f64::from(d) >= p.default_dim() - 1e-6, "never lighter than the preset");
            }
        }
        // Liquid is dark already: its dim stays the user's.
        let l = GlassPreset::Liquid;
        assert!((f64::from(glass_dim_floor(l.tint(), l.default_dim(), 0.5, CARD_FLOOR)) - 0.5).abs() < 1e-6);
        // The user's change stays a delta.
        let c = GlassPreset::Crystal;
        let base = glass_dim_floor(c.tint(), c.default_dim(), c.default_dim(), COMPACT_FLOOR);
        let more = glass_dim_floor(c.tint(), c.default_dim(), c.default_dim() + 0.1, COMPACT_FLOOR);
        assert!((more - base - 0.1).abs() < 1e-6);
    }

    #[test]
    fn text_swap_never_shows_both() {
        let (t, v) = TEXT_SWAP_KEYS;
        assert!(t.windows(2).all(|w| w[0] <= w[1]) && t[0] == 0.0 && t[3] == 1.0);
        assert_eq!(v, [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn a_zero_volume_hud_needs_the_system_to_agree() {
        assert_eq!(volume_hud_level(0.5, false, None), Some(0.5));
        assert_eq!(volume_hud_level(0.0, true, None), Some(0.0));
        // Stale 0: the live level wins; unknown: no HUD.
        assert_eq!(volume_hud_level(0.0, false, Some(0.375)), Some(0.375));
        assert_eq!(volume_hud_level(0.0, false, None), None);
        // The system really is at 0.
        assert_eq!(volume_hud_level(0.0, false, Some(0.0)), Some(0.0));
    }

    #[test]
    fn expand_widens_then_drips() {
        let n = Springs::NATURAL;
        let a = axes(n.expand, true);
        assert!(close(a.w.duration, 0.46) && close(a.h.duration, 0.52), "{a:?}");
        assert_eq!((a.w.bounce, a.h.bounce), (0.15, 0.15));
        assert_eq!(a.h_delay, H_LAG);
        assert!(a.w.duration < a.h.duration);
        // Collapse: height first, no lag.
        let c = axes(n.collapse, false);
        assert!(c.h.duration < c.w.duration && c.h_delay == 0.0, "{c:?}");
        assert!((c.w.duration - 0.46).abs() < 0.01 && (c.h.duration - 0.42).abs() < 0.01, "{c:?}");
        assert_eq!(c.w.bounce, 0.0);
    }

    #[test]
    fn stagger_only_for_elastic_card_moves() {
        assert_eq!(stagger(true, true, false, false, true), Some(true));
        assert_eq!(stagger(true, true, false, true, false), Some(false));
        assert_eq!(stagger(true, true, false, true, true), None, "page change: one spring");
        assert_eq!(stagger(true, true, false, false, false), None);
        assert_eq!(stagger(false, true, false, false, true), None, "fade path / low elastic");
        assert_eq!(stagger(true, false, false, false, true), None, "jump");
        assert_eq!(stagger(true, true, true, false, true), None, "split path");
    }

    #[test]
    fn glyph_press_is_apple_shrink_platter_and_glow() {
        let down = glyph_look(true, false, false);
        assert_eq!(down, GlyphLook { scale: 0.90, platter_alpha: 0.14, platter_scale: 1.0, glow: true });
        let up = glyph_look(false, false, false);
        assert_eq!((up.scale, up.platter_alpha, up.glow), (1.0, 0.0, false));
        assert_eq!(up.platter_scale, GLYPH_PRESS.platter_scale_from);
        // Increase Contrast: platter only.
        assert!(!glyph_look(true, false, true).glow);
        assert_eq!(glyph_look(true, false, true).platter_alpha, 0.14);
        // Fade path: no scale anywhere, platter by opacity alone.
        let f = glyph_look(true, true, false);
        assert_eq!((f.scale, f.platter_scale, f.glow), (1.0, 1.0, false));
        assert_eq!(glyph_look(false, true, false).platter_scale, 1.0);
    }

    #[test]
    fn island_press_swells_and_holds() {
        assert!(swells(true, false));
        assert!(!swells(false, false) && !swells(true, true));
        assert!(hold_expands(false, false, true, false));
        assert!(!hold_expands(true, false, true, false), "hover already opens");
        assert!(!hold_expands(false, true, true, false));
        assert!(!hold_expands(false, false, false, false), "released early: a click");
        assert!(!hold_expands(false, false, true, true), "became a drag");
    }

    #[test]
    fn a_release_clicks_with_or_without_a_drag() {
        assert!(click_on_release(Some(false), false), "armed, never moved");
        assert!(!click_on_release(Some(true), false), "dropped");
        assert!(click_on_release(None, true), "notch / locked: the press's click");
        assert!(!click_on_release(None, false), "a hold already opened it");
    }

    #[test]
    fn dividers_skip_the_selected_tab() {
        // Four tabs, three dividers (0|1, 1|2, 2|3); tab 1 selected.
        let shown: Vec<bool> = (0..3).map(|i| divider_visible(i, 1)).collect();
        assert_eq!(shown, [false, false, true]);
        let shown: Vec<bool> = (0..3).map(|i| divider_visible(i, 0)).collect();
        assert_eq!(shown, [false, true, true]);
        let shown: Vec<bool> = (0..3).map(|i| divider_visible(i, 3)).collect();
        assert_eq!(shown, [true, true, false]);
    }

    #[test]
    fn digits_line_up_like_the_label() {
        let w = [7.0, 7.0, 3.0, 7.0, 7.0];
        assert_eq!(slot_xs(&w, 60.0, Align::Right, 2.0), vec![27.0, 34.0, 41.0, 44.0, 51.0]);
        assert_eq!(slot_xs(&w, 60.0, Align::Left, 2.0), vec![2.0, 9.0, 16.0, 19.0, 26.0]);
        assert_eq!(slot_xs(&w, 61.0, Align::Center, 2.0), vec![15.0, 22.0, 29.0, 32.0, 39.0]);
        assert!(slot_xs(&[], 60.0, Align::Right, 2.0).is_empty());
        assert_eq!(layer_dy(5.0, true), 5.0);
        assert_eq!(layer_dy(5.0, false), -5.0);
    }

    #[test]
    fn only_a_changed_glyph_replaces() {
        assert!(replaces(Some("play.fill"), "pause.fill"));
        assert!(!replaces(Some("play.fill"), "play.fill"));
        assert!(!replaces(None, "play.fill"), "first image: no effect");
    }

    #[test]
    fn materialize_grows_from_the_token() {
        let t = materialize(dyn_style::timing::MATERIALIZE);
        assert_eq!((t.scale, t.blur), (0.6, 8.0));
        assert_eq!((t.in_delay, t.in_duration, t.out_duration), (CONTENT.in_delay, CONTENT.in_duration, CONTENT.out_duration));
        let off = materialize(Materialize::under(&springs_for(MotionStyle::Off, false, false)));
        assert_eq!((off.scale, off.blur), (1.0, 0.0));
    }

    #[test]
    fn specular_needs_setting_budget_and_rim() {
        let n = springs_for(MotionStyle::Natural, false, false);
        assert!(specular_on(true, &n, false, true));
        assert!(!specular_on(false, &n, false, true));
        assert!(!specular_on(true, &n, true, true), "Increase Contrast");
        assert!(!specular_on(true, &n, false, false), "no rim / notch black");
        assert!(!specular_on(true, &springs_for(MotionStyle::Natural, false, true), false, true), "low power");
        assert!(!specular_on(true, &springs_for(MotionStyle::Off, false, false), false, true));
    }

    #[test]
    fn statused_arrivals_get_the_card() {
        assert!(shows_card(Some(Status::Done), true));
        assert!(!shows_card(Some(Status::Done), false), "a tick of a shown card");
        assert!(!shows_card(None, true), "HUDs stay pills");
    }

    #[test]
    fn a_second_notice_of_a_kind_refreshes_the_card() {
        assert!(refreshes_card(Some(1), Some(Status::Done), 2));
        assert!(!refreshes_card(Some(2), Some(Status::Done), 2), "the same event");
        assert!(!refreshes_card(None, Some(Status::Done), 2), "no card up");
        assert!(!refreshes_card(Some(1), None, 2), "a HUD tick");
    }

    #[test]
    fn notices_read_in_rex_vocabulary() {
        let c = notice_card(&SysNotice::OutputChanged { name: "AirPods Pro".into() });
        assert_eq!((c.icon, c.status), ("airpods", Status::Done));
        assert_eq!(c.title, Text::Literal("AirPods Pro".into()));
        assert_eq!(notice_card(&SysNotice::OutputChanged { name: "MacBook Speakers".into() }).icon, "hifispeaker.fill");
        let low = notice_card(&SysNotice::BatteryLow { percent: 10, threshold: 10 });
        assert_eq!((low.status, low.icon), (Status::Blocked, "battery.0percent"));
        assert_eq!(low.subtitle, Some(Text::Literal("10%".into())));
        let off = notice_card(&SysNotice::Network { online: false });
        assert_eq!((off.status, off.icon, off.title), (Status::Error, "wifi.slash", Text::Key("island.offline")));
        assert_eq!(off.subtitle, Some(Text::Key("island.offline.desc")));
        let on = notice_card(&SysNotice::Network { online: true });
        assert_eq!((on.status, on.title), (Status::Done, Text::Key("island.online")));
        let muted = notice_card(&SysNotice::MicMuted(true));
        assert_eq!((muted.icon, muted.title), ("mic.slash.fill", Text::Key("island.mic_muted")));
        let live = notice_card(&SysNotice::MicMuted(false));
        assert_eq!((live.icon, live.title), ("mic.fill", Text::Key("island.mic_on")));
        // Every card has its own subtitle: never the bare status word ("Done").
        assert!(live.subtitle.is_some() && on.subtitle.is_some());
        // The adapter's watts, in the card's own wording (`{n}` filled by the app).
        assert_eq!(notice_card(&SysNotice::ChargingWatts(96)).subtitle, Some(Text::Watts(96)));
        assert_eq!(text_of(&Text::Watts(96), |_| "{n} W adapter".into()), "96 W adapter");
        assert_eq!(text_of(&Text::Key("x"), |k| format!("<{k}>")), "<x>");
        assert_eq!(text_of(&Text::Literal("AirPods".into()), |_| unreachable!()), "AirPods");
        // Every key the cards use exists in the shared table.
        for n in [
            SysNotice::OutputChanged { name: "x".into() },
            SysNotice::MicMuted(true),
            SysNotice::BatteryLow { percent: 20, threshold: 20 },
            SysNotice::BatteryFull,
            SysNotice::ChargingWatts(30),
            SysNotice::Network { online: false },
            SysNotice::MixerQuiet { name: "Spotify".into(), muted: true },
            SysNotice::MixerQuiet { name: "Spotify".into(), muted: false },
        ] {
            let c = notice_card(&n);
            for t in [Some(c.title), c.subtitle].into_iter().flatten() {
                match t {
                    Text::Key(k) => assert!(dyn_settings::i18n::has_key(k), "{k}"),
                    Text::Watts(_) => assert!(dyn_settings::i18n::has_key(WATTS_KEY)),
                    Text::Literal(_) => {}
                }
            }
        }
    }

    #[test]
    fn glass_merge_is_opt_in() {
        assert!(glass_merge_flag(&["app".into(), "--glass-merge".into()]));
        assert!(!glass_merge_flag(&["app".into(), "--glass-merged".into()]));
        assert!(!glass_merge_flag(&[]));
    }
}
