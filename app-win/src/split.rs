//! Split island glue (Windows): what the arbiter's two slots mean for the
//! island, and the compositor expressions of the bridge neck.
//!
//! Pure (no Win32 / Composition), so it is also built and tested off Windows.
//!
//! - [`split`] turns `dyn_core::activity::Arbiter::shown` into the island's
//!   attached activity, whether the compact pill shows the focus timer over
//!   (paused) media, and what the detached bubble shows.
//! - [`bubble_out`] decides whether the bubble is split out at all (never
//!   while expanded, as on iPhone; it comes back on collapse).
//! - The neck: a black capsule under the island, from inside the pill's right
//!   cap to the bubble's centre, whose thickness is
//!   `dyn_style::split::neck_width(separation)`. `neck_rect` is the
//!   geometry (the Rust model the tests check; test-only); [`NeckExpr`] the
//!   same formulas as Composition expression strings, bound once to the springing island and bubble visuals, so the
//!   neck follows them on the compositor (no CPU per frame). `stretch` /
//!   [`NeckExpr::scale`] squash-stretch the bubble while the neck pinches.

use dyn_core::activity::{Arbiter, Entry, Media, Slot};
use dyn_style::layout::BUBBLE;
#[cfg(test)]
use dyn_style::layout::Rect;
use dyn_style::split::NECK_BREAK;
#[cfg(test)]
use dyn_style::split::{neck_width, separation};

/// Peak squash-stretch of the bubble while the neck pinches (Windows only:
/// macOS draws one metaball path instead). Scale.X grows by this, Scale.Y
/// shrinks by half of it.
pub const STRETCH: f32 = 0.12;

/// Merge: the bubble fades only after it has sprung most of the way into the
/// island (seconds after the merge starts), so the neck visibly widens first.
pub const MERGE_FADE_DELAY: f64 = 0.12;

/// Seconds until a merge on `spring` has settled (well under 0.1 % of the
/// travel left), when the neck's expressions are released: 10 time
/// constants of the slowest decaying mode, never under the spring's own
/// duration.
pub fn settle_secs(spring: dyn_style::Spring) -> f64 {
    let (w, z) = (spring.omega(), spring.zeta());
    let decay = if z < 1.0 { z * w } else { w * (z - (z * z - 1.0).sqrt()) };
    (10.0 / decay.max(1e-3)).max(spring.duration)
}

/// What the detached bubble shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Bubble<A> {
    /// The media artwork.
    Media,
    /// The focus timer glyph.
    Timer,
    /// A pushed activity's icon.
    Activity(A),
}

/// The arbiter's answer in island terms.
#[derive(Clone, Debug, PartialEq)]
pub struct Split<A> {
    /// Attached activity (the island's activity presentation), if any.
    pub activity: Option<A>,
    /// The timer is attached over paused media: the compact pill shows the
    /// countdown, the media goes to the bubble.
    pub timer_attached: bool,
    /// The detached bubble.
    pub bubble: Option<Bubble<A>>,
}

impl<A> Default for Split<A> {
    fn default() -> Self {
        Split { activity: None, timer_attached: false, bubble: None }
    }
}

/// Media as the arbiter ranks it.
pub fn media_of(present: bool, playing: bool) -> Media {
    match (present, playing) {
        (false, _) => Media::None,
        (true, false) => Media::Paused,
        (true, true) => Media::Playing,
    }
}

/// Map the arbiter's slots: `make` builds the island's activity from a live
/// entry (it gets the entry's fresh id).
pub fn split<T, A>(arb: &Arbiter<T>, make: impl Fn(&Entry<T>) -> A) -> Split<A> {
    let shown = arb.shown();
    let entry = |slot: Option<Slot>| match slot {
        Some(Slot::Activity(id)) => arb.get(id).map(&make),
        _ => None,
    };
    let bubble = match shown.detached {
        Some(Slot::Media) => Some(Bubble::Media),
        Some(Slot::Timer) => Some(Bubble::Timer),
        Some(Slot::Activity(_)) => entry(shown.detached).map(Bubble::Activity),
        None => None,
    };
    Split {
        activity: entry(shown.attached),
        timer_attached: shown.attached == Some(Slot::Timer) && arb.media() != Media::None,
        bubble,
    }
}

/// The bubble is split out: there is a second activity, the island is not
/// expanded (the expanded island has room for everything) and not tucked
/// away at the screen edge.
pub fn bubble_out(expanded: bool, has_bubble: bool, tucked: bool) -> bool {
    has_bubble && !expanded && !tucked
}

/// Arrival cues (attention bounce, announcement): each arbiter arrival
/// (`Display::arrival`) is consumed the first time the island sees it, and
/// cues only the slot that shows it right then. An activity that arrived
/// hidden or into the bubble and is promoted later, or one that returns from
/// under a HUD (an older id), never cues late.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cues {
    seen: Option<u64>,
}

/// What [`Cues::take`] cues now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cue {
    /// The attached activity just arrived: bounce + announce.
    pub attached: bool,
    /// The bubble's activity just arrived: announce.
    pub bubble: bool,
}

impl Cues {
    /// Consume `arrival` (the latest arrival id) given the ids shown attached
    /// and in the bubble.
    pub fn take(&mut self, arrival: Option<u64>, attached: Option<u64>, bubble: Option<u64>) -> Cue {
        let Some(id) = arrival else { return Cue::default() };
        if self.seen.replace(id) == Some(id) {
            return Cue::default();
        }
        let attached = attached == Some(id);
        Cue { attached, bubble: !attached && bubble == Some(id) }
    }
}

/// The attached activity's last announcement: an arrival is spoken; after
/// it, a new event of the attached kind (a level tick: a new push id) is
/// spoken when its words change, whatever arrived elsewhere meanwhile (a
/// bubble arrival does not silence the attached HUD). Anything else - an
/// activity returning from under a HUD (another kind), a re-render - is
/// silent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spoken {
    kind: String,
    words: String,
}

impl Spoken {
    /// Whether to announce `words` for the attached activity of `kind`
    /// (`cue` = [`Cue::attached`]).
    pub fn should(&mut self, cue: bool, kind: &str, words: &str) -> bool {
        let tick = !cue && !self.kind.is_empty() && kind == self.kind && words != self.words;
        self.kind = kind.to_string();
        self.words = words.to_string();
        (cue || tick) && !words.is_empty()
    }

    /// No activity attached any more: a tick can no longer follow.
    pub fn clear(&mut self) {
        *self = Spoken::default();
    }
}

/// How the bubble moves for one layout ([`bubble_plan`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BubblePlan {
    /// Jump to the docked rect (under the island's right end) first, so it
    /// splits out of the island rather than from wherever it was left.
    pub from_docked: bool,
    /// Move (spring, or jump without a spring) to the target rect; `false`
    /// leaves it where it is.
    pub moves: bool,
    /// Opacity ease `(duration, delay)`; `None` = set at once.
    pub fade: Option<(f64, f64)>,
}

/// The bubble's motion: `show` it (or not), `was_out` before, the island
/// `expanding`, a `spring` moving the island, the neck on (`goo`), `animate`.
///
/// - Split: out of the docked rect when it springs (a stale position, e.g.
///   left behind by an expand, never slides across), fading in.
/// - Merge: springs into the island, fading only after [`MERGE_FADE_DELAY`]
///   with the neck (so the neck visibly widens first), at once without it.
/// - Expanding: gone at once, in place: it never slides over the tall
///   expanded island (with or without reduce motion).
/// - Cross-fade (no spring): a hiding bubble stays where it is.
pub fn bubble_plan(show: bool, was_out: bool, expanding: bool, spring: bool, goo: bool, animate: bool) -> BubblePlan {
    if show {
        return BubblePlan {
            from_docked: !was_out && spring,
            moves: true,
            fade: animate.then_some((dyn_style::timing::BUBBLE_IN, dyn_style::timing::BUBBLE_IN_DELAY)),
        };
    }
    if expanding {
        return BubblePlan { from_docked: false, moves: false, fade: None };
    }
    let delay = if goo { MERGE_FADE_DELAY } else { 0.0 };
    BubblePlan { from_docked: false, moves: spring || !animate, fade: animate.then_some((dyn_style::timing::BUBBLE_OUT, delay)) }
}

/// Neck thickness for an island of height `island_h` at `sep` (the shared
/// `dyn_style::split::neck_width`, full = the bubble, capped by the island).
#[cfg(test)]
pub fn neck_thickness(sep: f32, island_h: f32) -> f32 {
    neck_width(sep, BUBBLE.min(island_h))
}

/// The neck capsule (corner radius = half its height): from the centre of
/// the island's right cap to the bubble's centre, vertically centred on the
/// bubble, `neck_thickness` tall. Width never negative.
#[cfg(test)]
pub fn neck_rect(island: Rect, bubble: Rect) -> Rect {
    let x0 = island.right() - island.h / 2.0;
    let x1 = bubble.x + bubble.w / 2.0;
    let h = neck_thickness(separation(island, bubble), island.h);
    let cy = bubble.y + bubble.h / 2.0;
    Rect::new(x0, cy - h / 2.0, (x1 - x0).max(0.0), h)
}

/// Pinch amount 0..=1..=0 over the neck's break (0 merged, 1 halfway
/// through the break, 0 split): `4u(1 − u)`, `u = sep / NECK_BREAK` clamped.
#[cfg(test)]
pub fn pinch(sep: f32) -> f32 {
    let u = (sep / NECK_BREAK).clamp(0.0, 1.0);
    4.0 * u * (1.0 - u)
}

/// Bubble (Scale.X, Scale.Y) at `sep`: stretched toward the island while
/// the neck pinches, round when merged or split.
#[cfg(test)]
pub fn stretch(sep: f32) -> (f32, f32) {
    let p = pinch(sep);
    (1.0 + STRETCH * p, 1.0 - STRETCH * p / 2.0)
}

/// The neck / bubble formulas as Composition expressions. Reference
/// parameters: `island` (the island's container visual, whose `Offset` and
/// `Size` spring) and `bubble` (the bubble's root visual: `Offset` springs,
/// `Opacity` fades; its size is [`BUBBLE`]).
pub struct NeckExpr;

impl NeckExpr {
    /// Names of the reference parameters.
    pub const ISLAND: &'static str = "island";
    pub const BUBBLE: &'static str = "bubble";

    fn num(v: f32) -> String {
        format!("{v:.4}")
    }

    /// `separation(island, bubble)`.
    fn sep() -> String {
        "(bubble.Offset.X - (island.Offset.X + island.Size.X))".to_string()
    }

    /// `u = clamp(sep / NECK_BREAK, 0, 1)`.
    fn u() -> String {
        format!("Clamp({} / {}, 0.0, 1.0)", Self::sep(), Self::num(NECK_BREAK))
    }

    /// `neck_thickness`: `min(BUBBLE, island.h) · (1 − smoothstep(u))`.
    fn thickness() -> String {
        let u = Self::u();
        format!("(Min({}, island.Size.Y) * (1.0 - {u} * {u} * (3.0 - 2.0 * {u})))", Self::num(BUBBLE))
    }

    fn x0() -> String {
        "(island.Offset.X + island.Size.X - island.Size.Y / 2.0)".to_string()
    }

    fn x1() -> String {
        format!("(bubble.Offset.X + {})", Self::num(BUBBLE / 2.0))
    }

    fn cy() -> String {
        format!("(bubble.Offset.Y + {})", Self::num(BUBBLE / 2.0))
    }

    /// The neck geometry's `Offset` (Vector2).
    pub fn offset() -> String {
        format!("Vector2({}, {} - {} / 2.0)", Self::x0(), Self::cy(), Self::thickness())
    }

    /// The neck geometry's `Size` (Vector2).
    pub fn size() -> String {
        format!("Vector2(Max({} - {}, 0.0), {})", Self::x1(), Self::x0(), Self::thickness())
    }

    /// The neck geometry's `CornerRadius` (Vector2): a capsule.
    pub fn corner() -> String {
        let r = format!("{} / 2.0", Self::thickness());
        format!("Vector2({r}, {r})")
    }

    /// The neck visual's `Opacity`: it shows exactly as much as the bubble.
    pub fn opacity() -> String {
        "bubble.Opacity".to_string()
    }

    /// The bubble's `Scale` (Vector3): `stretch`.
    pub fn scale() -> String {
        let u = Self::u();
        let p = format!("(4.0 * {u} * (1.0 - {u}))");
        let s = Self::num(STRETCH);
        format!("Vector3(1.0 + {s} * {p}, 1.0 - {s} * {p} / 2.0, 1.0)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_core::activity::{Kind, ACTIVITY_SECS, HUD_SECS};
    use dyn_style::split::{bubble_rect, GAP};

    type A = Arbiter<&'static str>;

    fn view(a: &A) -> Split<(u64, &'static str)> {
        split(a, |e| (e.id, e.payload))
    }

    #[test]
    fn nothing_or_one_source_has_no_bubble() {
        let mut a = A::new();
        assert_eq!(view(&a), Split::default());
        a.set_media(media_of(true, true));
        assert_eq!(view(&a), Split::default(), "media alone: compact, no bubble");
        a.set_media(Media::None);
        a.set_timer(true);
        assert_eq!(view(&a), Split::default(), "timer alone is not 'timer over media'");
    }

    #[test]
    fn hud_over_media_puts_the_art_in_the_bubble() {
        let mut a = A::new();
        a.set_media(media_of(true, true));
        let h = a.push(Kind::Volume, "62", 0.0);
        let s = view(&a);
        assert_eq!(s.activity, Some((h.id, "62")));
        assert_eq!(s.bubble, Some(Bubble::Media));
        assert!(!s.timer_attached);
        a.expire(HUD_SECS);
        assert_eq!(view(&a), Split::default());
    }

    #[test]
    fn transient_with_media_goes_to_the_bubble() {
        let mut a = A::new();
        a.set_media(media_of(true, true));
        let c = a.push(Kind::Charging, "85%", 0.0);
        let s = view(&a);
        assert_eq!(s.activity, None, "media stays attached (compact)");
        assert_eq!(s.bubble, Some(Bubble::Activity((c.id, "85%"))));
        a.expire(ACTIVITY_SECS);
        assert_eq!(view(&a).bubble, None);
    }

    #[test]
    fn timer_and_media_split_by_playback() {
        let mut a = A::new();
        a.set_timer(true);
        a.set_media(media_of(true, true));
        let s = view(&a);
        assert_eq!((s.activity, s.timer_attached, s.bubble), (None, false, Some(Bubble::Timer)));
        a.set_media(media_of(true, false));
        let s = view(&a);
        assert_eq!((s.activity, s.timer_attached, s.bubble), (None, true, Some(Bubble::Media)));
    }

    #[test]
    fn hud_with_timer_only_shows_the_timer_bubble() {
        let mut a = A::new();
        a.set_timer(true);
        let h = a.push(Kind::Brightness, "40", 0.0);
        let s = view(&a);
        assert_eq!(s.activity, Some((h.id, "40")));
        assert_eq!(s.bubble, Some(Bubble::Timer));
        assert!(!s.timer_attached, "the HUD is attached, not the timer");
    }

    #[test]
    fn two_transients_attach_the_newest() {
        let mut a = A::new();
        let c = a.push(Kind::Charging, "85%", 0.0);
        let b = a.push(Kind::Bluetooth, "AirPods", 0.5);
        let s = view(&a);
        assert_eq!(s.activity, Some((b.id, "AirPods")));
        assert_eq!(s.bubble, Some(Bubble::Activity((c.id, "85%"))));
    }

    #[test]
    fn ids_are_the_entries_and_ticks_are_not_arrivals() {
        let mut a = A::new();
        let p1 = a.push(Kind::Volume, "50", 0.0);
        let p2 = a.push(Kind::Volume, "56", 0.2);
        assert!(p1.arrival && !p2.arrival);
        assert_eq!(view(&a).activity, Some((p2.id, "56")));
    }

    #[test]
    fn media_from_now_playing() {
        assert_eq!(media_of(false, true), Media::None);
        assert_eq!(media_of(true, false), Media::Paused);
        assert_eq!(media_of(true, true), Media::Playing);
    }

    #[test]
    fn bubble_hides_while_expanded_or_tucked() {
        assert!(bubble_out(false, true, false));
        assert!(!bubble_out(true, true, false), "expanded: no bubble");
        assert!(!bubble_out(false, true, true), "tucked: no bubble");
        assert!(!bubble_out(false, false, false));
        const { assert!(MERGE_FADE_DELAY < dyn_style::timing::BUBBLE_IN + 0.2) };
    }

    #[test]
    fn bubble_plans() {
        use dyn_style::timing::{BUBBLE_IN, BUBBLE_IN_DELAY, BUBBLE_OUT};
        // Split with a spring: out of the island, fading in.
        let p = bubble_plan(true, false, false, true, true, true);
        assert_eq!(p, BubblePlan { from_docked: true, moves: true, fade: Some((BUBBLE_IN, BUBBLE_IN_DELAY)) });
        // Already out (island resizes): just follows.
        assert!(!bubble_plan(true, true, false, true, true, true).from_docked);
        // Reduce motion: no docked jump, cross-fade in at the target.
        assert!(!bubble_plan(true, false, false, false, false, true).from_docked);
        // Merge with the neck: springs in, fades late.
        assert_eq!(bubble_plan(false, true, false, true, true, true).fade, Some((BUBBLE_OUT, MERGE_FADE_DELAY)));
        // Merge without the neck: at once.
        assert_eq!(bubble_plan(false, true, false, true, false, true).fade, Some((BUBBLE_OUT, 0.0)));
        // Cross-fade out: stays where it is.
        assert!(!bubble_plan(false, true, false, false, false, true).moves);
        // Expanding (any motion): gone at once, in place.
        for (spring, goo) in [(true, true), (false, false)] {
            assert_eq!(bubble_plan(false, true, true, spring, goo, true), BubblePlan { from_docked: false, moves: false, fade: None });
        }
        // No animation: placed and set at once.
        assert_eq!(bubble_plan(false, true, false, false, false, false), BubblePlan { from_docked: false, moves: true, fade: None });
    }

    #[test]
    fn each_arrival_cues_once_in_the_slot_that_shows_it() {
        let mut c = Cues::default();
        assert_eq!(c.take(None, Some(1), None), Cue::default());
        // HUD arrives attached: bounce once, re-renders are silent.
        assert_eq!(c.take(Some(5), Some(5), None), Cue { attached: true, bubble: false });
        assert_eq!(c.take(Some(5), Some(5), None), Cue::default());
        // Ticks (new ids, same arrival) never cue.
        assert_eq!(c.take(Some(5), Some(6), None), Cue::default());
        // Charging arrives into the bubble: cued there…
        assert_eq!(c.take(Some(7), None, Some(7)), Cue { attached: false, bubble: true });
        // …and not again when the media ends and it is promoted.
        assert_eq!(c.take(Some(7), Some(7), None), Cue::default());
    }

    #[test]
    fn hidden_arrival_never_cues_late() {
        let mut c = Cues::default();
        // Arrived below media + timer (hidden), shown later.
        assert_eq!(c.take(Some(3), None, None), Cue::default());
        assert_eq!(c.take(Some(3), None, Some(3)), Cue::default());
        // A returning activity (older id) under a newer arrival: silent.
        assert!(c.take(Some(9), Some(9), None).attached);
        assert_eq!(c.take(Some(9), Some(3), None), Cue::default());
    }

    #[test]
    fn returning_activity_is_not_spoken_twice_but_ticks_are() {
        let mut s = Spoken::default();
        // Charging arrives alone (attached), announced.
        assert!(s.should(true, "battery", "Charging, 85%"));
        // A re-render: silent.
        assert!(!s.should(false, "battery", "Charging, 85%"));
        // Volume key: the HUD arrives, announced; a tick with new words too.
        assert!(s.should(true, "speaker", "Volume 50%"));
        assert!(s.should(false, "speaker", "Volume 56%"));
        assert!(!s.should(false, "speaker", "Volume 56%"), "same words");
        // The HUD expires, charging (an older id) comes back attached: silent.
        assert!(!s.should(false, "battery", "Charging, 85%"));
        // A later step of the returned activity is spoken (macOS: same family).
        assert!(s.should(false, "battery", "Charging, 86%"));
        // Nothing attached, then the same kind with no arrival: silent.
        s.clear();
        assert!(!s.should(false, "speaker", "Volume 60%"));
        // Empty words are never spoken.
        assert!(!s.should(true, "x", ""));
    }

    fn island() -> Rect {
        Rect::new(175.0, 6.0, 200.0, 36.0)
    }

    #[test]
    fn the_neck_is_released_soon_after_a_merge_settles() {
        use dyn_style::Spring;
        for s in [Spring::SMOOTH, Spring::SNAPPY, Spring::BOUNCY] {
            let t = settle_secs(s);
            assert!(t >= s.duration && t < 2.0, "{s:?}: {t}");
            let (pos, vel) = s.state_at(t, 0.0, 1.0, 0.0);
            assert!((pos - 1.0).abs() < 1e-2 && vel.abs() < 1e-1, "{s:?} at {t}: {pos} {vel}");
        }
    }

    #[test]
    fn hud_ticks_keep_speaking_after_an_arrival_elsewhere() {
        let mut s = Spoken::default();
        assert!(s.should(true, "speaker", "Volume 50%"));
        // Charging arrives into the bubble (the latest arrival moves on):
        // the attached HUD's ticks are still spoken.
        assert!(s.should(false, "speaker", "Volume 56%"));
        assert!(s.should(false, "speaker", "Volume 62%"));
    }

    #[test]
    fn neck_follows_the_shared_neck_width() {
        let i = island();
        for t in [-0.1, 0.0, 0.2, 0.5, 0.8, 0.9, 1.0, 1.2] {
            let b = bubble_rect(i, t);
            let n = neck_rect(i, b);
            assert_eq!(n.h, neck_width(separation(i, b), BUBBLE), "t={t}");
            // Centred on the bubble (and the island).
            assert!((n.y + n.h / 2.0 - (b.y + b.h / 2.0)).abs() < 1e-4);
            // From inside the pill's cap to the bubble's centre.
            assert_eq!(n.x, i.right() - i.h / 2.0);
            assert!((n.right() - (b.x + b.w / 2.0)).abs() < 1e-4 || n.w == 0.0);
        }
    }

    #[test]
    fn neck_is_gone_when_split_and_full_when_docked() {
        let i = island();
        let split = neck_rect(i, bubble_rect(i, 1.0));
        assert_eq!(separation(i, bubble_rect(i, 1.0)), GAP);
        assert_eq!(split.h, 0.0, "split at rest: a clean gap");
        let docked = neck_rect(i, bubble_rect(i, 0.0));
        assert_eq!(docked.h, BUBBLE);
        // Docked, the whole neck lies under the island (its right end is
        // the bubble's centre, left of the island's right edge).
        assert!(docked.right() <= i.right());
        // A short island caps the neck at its height.
        let low = Rect::new(0.0, 0.0, 120.0, 24.0);
        assert_eq!(neck_rect(low, bubble_rect(low, 0.0)).h, 24.0);
    }

    #[test]
    fn neck_never_goes_negative_or_nan_on_overshoot() {
        let i = island();
        for t in [-2.0, -0.5, 1.5, 3.0] {
            let n = neck_rect(i, bubble_rect(i, t));
            assert!(n.w >= 0.0 && n.h >= 0.0 && n.x.is_finite() && n.y.is_finite(), "t={t}");
        }
    }

    #[test]
    fn stretch_only_while_the_neck_pinches() {
        assert_eq!(stretch(-10.0), (1.0, 1.0));
        assert_eq!(stretch(0.0), (1.0, 1.0));
        assert_eq!(stretch(NECK_BREAK), (1.0, 1.0));
        assert_eq!(stretch(GAP), (1.0, 1.0), "settled split bubble is round");
        let (x, y) = stretch(NECK_BREAK / 2.0);
        assert!((x - (1.0 + STRETCH)).abs() < 1e-6 && (y - (1.0 - STRETCH / 2.0)).abs() < 1e-6);
        // Continuous: no jump as the bubble travels.
        let mut prev = stretch(-1.0);
        let mut s = -1.0;
        while s < 10.0 {
            s += 0.01;
            let now = stretch(s);
            assert!((now.0 - prev.0).abs() < 0.01 && (now.1 - prev.1).abs() < 0.01, "s={s}");
            prev = now;
        }
    }

    /// The expressions use only the two reference parameters, Composition
    /// functions and balanced parentheses, and embed the shared constants.
    #[test]
    fn expressions_are_well_formed() {
        let all = [NeckExpr::offset(), NeckExpr::size(), NeckExpr::corner(), NeckExpr::opacity(), NeckExpr::scale()];
        for e in &all {
            let mut depth = 0i32;
            for ch in e.chars() {
                depth += match ch {
                    '(' => 1,
                    ')' => -1,
                    _ => 0,
                };
                assert!(depth >= 0, "{e}");
            }
            assert_eq!(depth, 0, "{e}");
            // Identifiers: the parameters, their properties, the functions.
            let words: Vec<&str> = e.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_')).filter(|w| !w.is_empty()).collect();
            for w in words {
                if w.parse::<f32>().is_ok() {
                    continue;
                }
                let ok = [
                    "Vector2", "Vector3", "Clamp", "Min", "Max",
                    "island.Offset.X", "island.Size.X", "island.Size.Y",
                    "bubble.Offset.X", "bubble.Offset.Y", "bubble.Opacity",
                ]
                .contains(&w);
                assert!(ok, "unexpected token {w:?} in {e}");
            }
        }
        assert!(NeckExpr::size().contains(&format!("{:.4}", BUBBLE)));
        assert!(NeckExpr::offset().contains(&format!("{:.4}", NECK_BREAK)));
        assert!(NeckExpr::scale().contains(&format!("{:.4}", STRETCH)));
        assert!(NeckExpr::size().starts_with("Vector2(") && NeckExpr::scale().starts_with("Vector3("));
        assert_eq!((NeckExpr::ISLAND, NeckExpr::BUBBLE), ("island", "bubble"));
    }
}
