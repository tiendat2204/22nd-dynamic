//! W4 shared-element morph (round 2): on Compact ↔ Expanded the artwork and
//! the title are *shared* — the same element moves from its compact rect to
//! its expanded rect on the shape spring (Apple: "expanded is an enlarged
//! compact", animate existing elements, no remove-and-re-add). Pure: the
//! decisions live here, `island.rs` runs them on the compositor.
//!
//! ## Structure (per shared element)
//!
//! ```text
//! morph layer (island DIPs; fades/scales like a mode root when neither
//! │            Compact nor Expanded shows)
//! └── wrapper  Offset = the element's anchor, uniform Scale about it (FLIP)
//!     ├── slot[Compact]   the compact view at its native size
//!     └── slot[Expanded]  the expanded view at its native size
//! ```
//!
//! Both views are laid out at their own native size at once (crisp at rest:
//! the artwork is drawn 22 / 64 DIPs, the title at 12 / 15 pt). The wrapper
//! carries the motion, so the two views can never part mid-flight: the
//! wrapper's Offset springs from anchor A to anchor B, and its Scale springs
//! from `ref_A / ref_B` to 1 (FLIP: first, last, invert, play), so the rect
//! the element covers interpolates A → B. Each slot rests at
//! `ref_cfg / ref_slot`, which makes both views cover the same rect at every
//! instant: the hidden one is always exactly under the visible one. An
//! interrupted morph re-bases the wrapper's Scale (position × velocity × the
//! ref ratio) and retargets its Offset with the carried velocity, so it
//! reverses smoothly with nothing duplicated.
//!
//! Anchors: the artwork's top-left; the title's left edge at mid-height (text
//! is vertically centred in its box, so 12 pt and 15 pt glyphs share it).
//!
//! ## Switching views
//!
//! - Artwork, shared: the incoming view shows at once *underneath*, the
//!   outgoing one fades out on top (no alpha dip; the two coincide, so the
//!   switch is invisible apart from the corner radius easing 7 → 14).
//! - Title, shared: 12 pt ↔ 15 pt cross-fade at the moving position (both
//!   glyph runs are scaled to the same size, so the text reads as one label
//!   that grows); at rest only the native-size label is opaque → crisp.
//! - Not shared (a lyric line in the compact pill instead of the title, the
//!   timer glyph instead of artwork, the expanded Shelf / Timer page): the
//!   round-1 transition in place — the wrapper jumps to the new anchor, the
//!   outgoing view fades out where it was (counter-offset in its slot, old
//!   scale and corner) and the incoming one fades in at its rest rect after
//!   `CONTENT.in_delay` — so different content neither travels nor overlaps.
//!   Decided per element: shared artwork can travel while the title doesn't.
//!
//! Container leads: the shape starts now, the shared content follows
//! `timing::MORPH_CONTENT_LAG` later (Rex: 1–2 frames) when it starts from
//! rest; an interrupt reverses at once (a delay would freeze it mid-flight).
//! Reduce motion: no move — the outgoing view stays where it was (counter
//! offset in its slot) and fades out while the incoming one fades in at its
//! rest rect.
//!
//! Marquee: the expanded title's scroll is off whenever the island isn't
//! expanded on the Media page, so a collapse stops it at once; an expand
//! (re)starts it, and its first `MARQUEE.dwell` (1.5 s, `DelayTime` on the
//! compositor) outlasts the morph ([`settle`], tested), so it only moves
//! once the title is at rest — no timer needed.

use dyn_style::layout::{media, CompactRects, Mode, Page, Rect, TAB_ROW};
use dyn_style::{timing, Motion};
#[cfg(test)]
use dyn_style::Spring;

/// One channel of a content transition: go to `to` over `duration` after
/// `delay` (seconds). Duration 0 = set at once (after `delay`, if any).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub to: f32,
    pub duration: f64,
    pub delay: f64,
}

impl Step {
    pub const fn now(to: f32) -> Step {
        Step { to, duration: 0.0, delay: 0.0 }
    }
}

/// Which view of a shared element: the compact or the expanded one (slot index).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Compact = 0,
    Expanded = 1,
}

/// The shared elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element {
    Art,
    Title,
}

/// The slot `mode` lays the shared elements out for; `None` = the morph
/// layer is off (Idle, Activity).
pub fn slot_for(mode: Mode) -> Option<Slot> {
    match mode {
        Mode::Compact => Some(Slot::Compact),
        Mode::Expanded => Some(Slot::Expanded),
        Mode::Idle | Mode::Activity => None,
    }
}

/// What the compact pill shows in the shared places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompactShows {
    /// The artwork tile is shown (a lyric pill without icon hides it).
    pub art_tile: bool,
    /// The tile is the playing media's artwork (not the timer glyph).
    pub media_art: bool,
    /// The compact text is the title (not a lyric line).
    pub title: bool,
}

/// Which views are visible at rest in `mode` / `page`: `[compact, expanded]`.
pub fn visible(el: Element, mode: Mode, page: Page, compact: CompactShows) -> [bool; 2] {
    let expanded = mode == Mode::Expanded && page == Page::Media;
    let compact_on = mode == Mode::Compact && (el == Element::Title || compact.art_tile);
    [compact_on, expanded]
}

/// The element is the same thing in both views, so it morphs: the compact
/// pill shows it (the media artwork, the title) and the expanded island shows
/// its Media page.
pub fn shared(el: Element, page: Page, compact: CompactShows) -> bool {
    page == Page::Media
        && match el {
            Element::Art => compact.art_tile && compact.media_art,
            // A timer-only pill's empty text is not the "Not playing" title.
            Element::Title => compact.title && compact.media_art,
        }
}

/// How the morph layer reacts to a move from `prev` to `mode`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// The layer goes (or stays) off: leave the views as they are while it
    /// fades out with the mode content.
    Hold,
    /// The layer comes on, or nothing animates: place everything at once.
    AtOnce,
    /// Same mode, new layout (lyric pill width, lyric row, page switch).
    Relayout,
    /// Compact ↔ Expanded on the spring: the shared-element morph.
    Morph,
    /// Compact ↔ Expanded under reduce motion: cross-fade in place, no move.
    CrossFade(f64),
}

/// `how` is the motion of the move (`None` = a jump).
pub fn change(prev: Mode, mode: Mode, how: Option<Motion>) -> Change {
    match (slot_for(prev), slot_for(mode), how) {
        (_, None, _) => Change::Hold,
        (None, Some(_), _) | (_, _, None) => Change::AtOnce,
        (Some(a), Some(b), _) if a == b => Change::Relayout,
        (_, _, Some(Motion::Spring(_))) => Change::Morph,
        (_, _, Some(Motion::Fade { duration })) => Change::CrossFade(duration),
    }
}

/// Cross-fade of the two title sizes and fade-out of the outgoing artwork
/// during a shared morph: the bulk of the spring's travel.
pub const SHARED_FADE: f64 = timing::CONTENT.in_duration;

/// Content follows the container by `MORPH_CONTENT_LAG` when it starts from
/// rest; a reversal mid-flight starts at once.
pub fn lag(moving: bool) -> f64 {
    if moving {
        0.0
    } else {
        timing::MORPH_CONTENT_LAG
    }
}

/// Opacity step for one view whose visibility goes `was_on` → `on` (`None`:
/// leave it). `expanded`: the island stays expanded (a page switch fades
/// with the page timings).
pub fn fade(change: Change, el: Element, shared: bool, was_on: bool, on: bool, lag: f64, expanded: bool) -> Option<Step> {
    let to = if on { 1.0 } else { 0.0 };
    if change == Change::AtOnce {
        return Some(Step::now(to));
    }
    if was_on == on {
        return None;
    }
    let t = timing::CONTENT;
    Some(match change {
        Change::Hold | Change::AtOnce => return None,
        Change::Relayout if expanded => {
            if on {
                Step { to, duration: timing::PAGE_IN, delay: timing::PAGE_IN_DELAY }
            } else {
                Step { to, duration: timing::PAGE_OUT, delay: 0.0 }
            }
        }
        Change::Relayout => Step::now(to),
        Change::Morph if shared => match (el, on) {
            // The incoming artwork shows at once under the outgoing one.
            (Element::Art, true) => Step::now(1.0),
            _ => Step { to, duration: SHARED_FADE, delay: lag },
        },
        // Round 1: out first, then in.
        Change::Morph if on => Step { to, duration: t.in_duration, delay: t.in_delay },
        Change::Morph => Step { to, duration: t.out_duration, delay: 0.0 },
        Change::CrossFade(d) => Step { to, duration: d, delay: 0.0 },
    })
}

/// The wrapper springs to the new anchor (the element travels): a shared
/// morph, or a relayout on the spring. Otherwise it is set at once.
pub fn travels(change: Change, shared: bool) -> bool {
    match change {
        Change::Morph => shared,
        Change::Relayout => true,
        Change::Hold | Change::AtOnce | Change::CrossFade(_) => false,
    }
}

/// A view going out that must not move: it fades out where it was (its slot
/// counter-offset against the wrapper's jump, at its old scale and corner)
/// and rests after this many seconds. Under reduce motion, and for unshared
/// content, which keeps round 1's fade in place.
pub fn stays(change: Change, shared: bool, leaving: bool) -> Option<f64> {
    if !leaving {
        return None;
    }
    match change {
        Change::CrossFade(d) => Some(d),
        Change::Morph if !shared => Some(timing::CONTENT.out_duration),
        _ => None,
    }
}

/// Where a leaving view shows now, re-expressed in its slot after the
/// wrapper jumps to `anchor` at scale 1: the wrapper was at `at` with scale
/// `scale` and reference `ref_old`; the view's native size is `own`.
/// Returns (slot offset, slot scale).
pub fn stay_transform(at: (f32, f32), scale: f32, ref_old: f32, own: f32, anchor: (f32, f32)) -> ((f32, f32), f32) {
    let s = if ref_old > 0.0 && own > 0.0 { scale * ref_old / own } else { 1.0 };
    (stay_offset(at, anchor), s)
}

/// The view going out stays on top while it fades (so the incoming artwork
/// can sit at full opacity underneath).
pub fn outgoing_on_top(change: Change) -> bool {
    matches!(change, Change::Morph | Change::CrossFade(_))
}

/// Resting scale of each slot when `cfg`'s view is the reference: both views
/// then cover the same rect. `refs` = native size of each view (artwork side,
/// font size).
pub fn slot_scales(refs: [f32; 2], cfg: Slot) -> [f32; 2] {
    let r = refs[cfg as usize];
    let k = |v: f32| if v > 0.0 { r / v } else { 1.0 };
    [k(refs[0]), k(refs[1])]
}

/// Corner radius of view `slot` (in its own units) when `cfg`'s view, of
/// radius `radius`, is the reference: the same corner-to-side ratio, so
/// coinciding tiles have coinciding corners.
pub fn corner(radius: f32, refs: [f32; 2], cfg: Slot, slot: usize) -> f32 {
    let r = refs[cfg as usize];
    if r > 0.0 {
        radius / r * refs[slot]
    } else {
        radius
    }
}

/// FLIP re-base of the wrapper's Scale when its reference changes from
/// `ref_old` to `ref_new`: the same on-screen size and growth rate, in the
/// new reference. `(scale, velocity)` → `(scale, velocity)`.
pub fn flip(scale: f64, velocity: f64, ref_old: f32, ref_new: f32) -> (f32, f32) {
    if ref_old <= 0.0 || ref_new <= 0.0 {
        return (1.0, 0.0);
    }
    let k = f64::from(ref_old) / f64::from(ref_new);
    ((scale * k) as f32, (velocity * k) as f32)
}

/// Where a view is (and how big) per slot, in island DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Places {
    /// Wrapper anchor per slot.
    pub anchor: [(f32, f32); 2],
    /// Native size per slot (artwork side / font size).
    pub refs: [f32; 2],
}

/// The expanded media page's origin in island DIPs (`pages` = the pages rect).
fn media_origin(pages: Rect) -> (f32, f32) {
    (pages.x, pages.y + TAB_ROW)
}

/// Artwork: anchored at its top-left, sized by its side.
pub fn art_places(compact: &CompactRects, pages: Rect) -> Places {
    let (mx, my) = media_origin(pages);
    Places {
        anchor: [(compact.art.x, compact.art.y), (mx + media::ART.x, my + media::ART.y)],
        refs: [compact.art.w, media::ART.w],
    }
}

/// Left edge at mid-height of a text box.
fn left_mid(r: Rect) -> (f32, f32) {
    (r.x, r.y + r.h / 2.0)
}

/// Title: anchored at the left edge, mid-height; sized by font size.
pub fn title_places(compact: &CompactRects, pages: Rect, compact_pt: f32, expanded_pt: f32) -> Places {
    let (mx, my) = media_origin(pages);
    let t = media::TITLE;
    Places {
        anchor: [left_mid(compact.text), left_mid(Rect::new(mx + t.x, my + t.y, t.w, t.h))],
        refs: [compact_pt, expanded_pt],
    }
}

/// A text view's box inside its slot (the slot's origin is the anchor).
pub fn text_local(r: Rect) -> Rect {
    Rect::new(0.0, -r.h / 2.0, r.w, r.h)
}

/// The outgoing view stays put (reduce motion, unshared content): its slot is offset by
/// the old anchor minus the new one (the wrapper jumped to the new anchor).
pub fn stay_offset(old: (f32, f32), new: (f32, f32)) -> (f32, f32) {
    (old.0 - new.0, old.1 - new.1)
}

/// ζω·t for which a spring of damping ζ ≤ 1 has settled (≤ 1 % left,
/// critical damping needs ~6.6).
#[cfg(test)]
const SETTLE_RADIANS: f64 = 7.0;

/// Seconds until a morph on `spring` has settled (lag included); the
/// marquee's dwell must outlast it (checked by the tests).
#[cfg(test)]
fn settle(spring: Spring) -> f64 {
    timing::MORPH_CONTENT_LAG + SETTLE_RADIANS / (spring.omega() * spring.zeta().min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_style::layout::{compact_rects, pages_rect, size_for, SizeInput};

    fn size(mode: Mode) -> (f32, f32) {
        size_for(mode, &SizeInput::default())
    }

    const SHOWS: CompactShows = CompactShows { art_tile: true, media_art: true, title: true };

    #[test]
    fn only_compact_and_expanded_use_the_layer() {
        assert_eq!(slot_for(Mode::Compact), Some(Slot::Compact));
        assert_eq!(slot_for(Mode::Expanded), Some(Slot::Expanded));
        assert_eq!(slot_for(Mode::Idle), None);
        assert_eq!(slot_for(Mode::Activity), None);
    }

    #[test]
    fn compact_expanded_springs_morph_and_reduce_motion_cross_fades() {
        let spring = Some(Motion::Spring(Spring::SNAPPY));
        let fade = Some(Motion::Fade { duration: timing::REDUCED_FADE });
        assert_eq!(change(Mode::Compact, Mode::Expanded, spring), Change::Morph);
        assert_eq!(change(Mode::Expanded, Mode::Compact, spring), Change::Morph);
        assert_eq!(change(Mode::Compact, Mode::Expanded, fade), Change::CrossFade(timing::REDUCED_FADE));
        assert_eq!(change(Mode::Compact, Mode::Expanded, None), Change::AtOnce);
        // Activity / Idle transitions are untouched (the layer fades like a mode root).
        assert_eq!(change(Mode::Expanded, Mode::Activity, spring), Change::Hold);
        assert_eq!(change(Mode::Compact, Mode::Idle, spring), Change::Hold);
        assert_eq!(change(Mode::Idle, Mode::Compact, spring), Change::AtOnce);
        assert_eq!(change(Mode::Activity, Mode::Expanded, spring), Change::AtOnce);
        assert_eq!(change(Mode::Expanded, Mode::Expanded, spring), Change::Relayout);
        assert_eq!(change(Mode::Compact, Mode::Compact, fade), Change::Relayout);
    }

    #[test]
    fn art_and_title_are_shared_only_when_both_views_show_them() {
        assert!(shared(Element::Art, Page::Media, SHOWS));
        assert!(shared(Element::Title, Page::Media, SHOWS));
        // Expanded on the Shelf / Timer page shows neither.
        assert!(!shared(Element::Art, Page::Shelf, SHOWS));
        assert!(!shared(Element::Title, Page::Timer, SHOWS));
        // A lyric line in the pill is not the title.
        assert!(!shared(Element::Title, Page::Media, CompactShows { title: false, ..SHOWS }));
        assert!(shared(Element::Art, Page::Media, CompactShows { title: false, ..SHOWS }));
        // Timer-only pill: neither its empty text nor its glyph morphs.
        let timer = CompactShows { media_art: false, ..SHOWS };
        assert!(!shared(Element::Title, Page::Media, timer));
        // Timer glyph / no tile: the artwork isn't shared.
        assert!(!shared(Element::Art, Page::Media, CompactShows { media_art: false, ..SHOWS }));
        assert!(!shared(Element::Art, Page::Media, CompactShows { art_tile: false, ..SHOWS }));
    }

    #[test]
    fn one_view_visible_at_rest() {
        assert_eq!(visible(Element::Art, Mode::Compact, Page::Media, SHOWS), [true, false]);
        assert_eq!(visible(Element::Art, Mode::Expanded, Page::Media, SHOWS), [false, true]);
        assert_eq!(visible(Element::Title, Mode::Expanded, Page::Shelf, SHOWS), [false, false]);
        assert_eq!(visible(Element::Art, Mode::Compact, Page::Media, CompactShows { art_tile: false, ..SHOWS }), [false, false]);
        assert_eq!(visible(Element::Title, Mode::Idle, Page::Media, SHOWS), [false, false]);
    }

    #[test]
    fn shared_art_switches_under_cover_and_title_cross_fades() {
        let lag = timing::MORPH_CONTENT_LAG;
        // Artwork: incoming at once (underneath), outgoing fades after the lag.
        assert_eq!(fade(Change::Morph, Element::Art, true, false, true, lag, false), Some(Step::now(1.0)));
        assert_eq!(
            fade(Change::Morph, Element::Art, true, true, false, lag, false),
            Some(Step { to: 0.0, duration: SHARED_FADE, delay: lag })
        );
        // Title: both legs together, after the lag.
        assert_eq!(
            fade(Change::Morph, Element::Title, true, false, true, lag, false),
            Some(Step { to: 1.0, duration: SHARED_FADE, delay: lag })
        );
        assert_eq!(
            fade(Change::Morph, Element::Title, true, true, false, lag, false),
            Some(Step { to: 0.0, duration: SHARED_FADE, delay: lag })
        );
        assert!(outgoing_on_top(Change::Morph));
    }

    #[test]
    fn unshared_content_goes_out_then_in_like_round_one() {
        let t = timing::CONTENT;
        let out = fade(Change::Morph, Element::Title, false, true, false, 0.0, false).unwrap();
        let inn = fade(Change::Morph, Element::Title, false, false, true, 0.0, false).unwrap();
        assert_eq!(out, Step { to: 0.0, duration: t.out_duration, delay: 0.0 });
        assert_eq!(inn, Step { to: 1.0, duration: t.in_duration, delay: t.in_delay });
        // Never overlapping by much: the in leg starts as the out leg ends.
        assert!(inn.delay >= out.duration * 0.6);
    }

    #[test]
    fn reduce_motion_cross_fades_in_place() {
        let d = timing::REDUCED_FADE;
        let c = Change::CrossFade(d);
        assert_eq!(fade(c, Element::Art, true, true, false, 0.0, false), Some(Step { to: 0.0, duration: d, delay: 0.0 }));
        assert_eq!(fade(c, Element::Art, true, false, true, 0.0, false), Some(Step { to: 1.0, duration: d, delay: 0.0 }));
        assert_eq!(stay_offset((10.0, 6.0), (40.0, 60.0)), (-30.0, -54.0));
        assert!(outgoing_on_top(c));
    }

    #[test]
    fn unshared_content_does_not_travel_and_fades_in_place() {
        // Shared art and unshared title can mix in one morph.
        assert!(travels(Change::Morph, true));
        assert!(!travels(Change::Morph, false));
        assert!(travels(Change::Relayout, false));
        assert!(!travels(Change::CrossFade(0.2), true));
        assert!(!travels(Change::AtOnce, true));
        let out = timing::CONTENT.out_duration;
        assert_eq!(stays(Change::Morph, false, true), Some(out));
        assert_eq!(stays(Change::Morph, false, false), None, "incoming rests in place");
        assert_eq!(stays(Change::Morph, true, true), None, "shared travels");
        assert_eq!(stays(Change::CrossFade(0.2), true, true), Some(0.2));
        assert_eq!(stays(Change::Relayout, false, true), None);
        // Its fade-out ends before it is reset.
        let f = fade(Change::Morph, Element::Title, false, true, false, 0.0, false).unwrap();
        assert!(f.duration + f.delay <= stays(Change::Morph, false, true).unwrap());
    }

    #[test]
    fn staying_view_keeps_its_rect() {
        // Settled compact title (12 pt ref) at (40, 17); wrapper jumps to (100, 76).
        let ((dx, dy), s) = stay_transform((40.0, 17.0), 1.0, 12.0, 12.0, (100.0, 76.0));
        assert_eq!((dx, dy, s), (-60.0, -59.0, 1.0));
        // Mid-flight: the wrapper was at scale 0.5 of a 64 reference; a 22 view.
        let (_, s) = stay_transform((0.0, 0.0), 0.5, 64.0, 22.0, (0.0, 0.0));
        assert!((s * 22.0 - 0.5 * 64.0).abs() < 1e-4);
        assert_eq!(stay_transform((0.0, 0.0), 0.5, 0.0, 22.0, (0.0, 0.0)).1, 1.0);
    }

    #[test]
    fn unchanged_views_are_left_alone_and_jumps_set_everything() {
        assert_eq!(fade(Change::Morph, Element::Art, true, false, false, 0.0, false), None);
        assert_eq!(fade(Change::Relayout, Element::Art, true, true, true, 0.0, true), None);
        assert_eq!(fade(Change::AtOnce, Element::Art, true, true, true, 0.0, false), Some(Step::now(1.0)));
        assert_eq!(fade(Change::AtOnce, Element::Title, true, true, false, 0.0, false), Some(Step::now(0.0)));
        // Page switch while expanded: page timings.
        assert_eq!(
            fade(Change::Relayout, Element::Title, true, false, true, 0.0, true),
            Some(Step { to: 1.0, duration: timing::PAGE_IN, delay: timing::PAGE_IN_DELAY })
        );
        assert_eq!(
            fade(Change::Relayout, Element::Title, true, true, false, 0.0, true),
            Some(Step { to: 0.0, duration: timing::PAGE_OUT, delay: 0.0 })
        );
    }

    #[test]
    fn content_lags_only_from_rest() {
        assert_eq!(lag(false), timing::MORPH_CONTENT_LAG);
        assert_eq!(lag(true), 0.0);
    }

    #[test]
    fn slots_cover_the_same_rect() {
        let refs = [22.0, 64.0];
        assert_eq!(slot_scales(refs, Slot::Compact), [1.0, 22.0 / 64.0]);
        assert_eq!(slot_scales(refs, Slot::Expanded), [64.0 / 22.0, 1.0]);
        for cfg in [Slot::Compact, Slot::Expanded] {
            let s = slot_scales(refs, cfg);
            assert!((s[0] * refs[0] - s[1] * refs[1]).abs() < 1e-4);
        }
        assert_eq!(slot_scales([0.0, 15.0], Slot::Expanded), [1.0, 1.0]);
    }

    #[test]
    fn tiles_share_the_corner_ratio_of_the_reference() {
        let refs = [22.0, 64.0];
        assert_eq!(corner(7.0, refs, Slot::Compact, 0), 7.0);
        assert!((corner(7.0, refs, Slot::Compact, 1) - 7.0 * 64.0 / 22.0).abs() < 1e-4);
        assert_eq!(corner(14.0, refs, Slot::Expanded, 1), 14.0);
        assert!((corner(14.0, refs, Slot::Expanded, 0) - 14.0 * 22.0 / 64.0).abs() < 1e-4);
        // On screen (slot scale x own corner) both tiles show the same corner.
        for cfg in [Slot::Compact, Slot::Expanded] {
            let s = slot_scales(refs, cfg);
            let r = if cfg == Slot::Compact { 7.0 } else { 14.0 };
            assert!((s[0] * corner(r, refs, cfg, 0) - s[1] * corner(r, refs, cfg, 1)).abs() < 1e-4);
        }
    }

    #[test]
    fn flip_keeps_the_on_screen_size_and_rate() {
        // Compact (22) → expanded (64): the wrapper starts at 22/64 and grows to 1.
        let (s, v) = flip(1.0, 0.0, 22.0, 64.0);
        assert!((s - 22.0 / 64.0).abs() < 1e-6 && v == 0.0);
        // Interrupted at 60 % growing at 2/s (expanded reference) → compact reference.
        let (s, v) = flip(0.6, 2.0, 64.0, 22.0);
        assert!((s * 22.0 - 0.6 * 64.0).abs() < 1e-4);
        assert!((v * 22.0 - 2.0 * 64.0).abs() < 1e-3);
        // Same reference: unchanged.
        assert_eq!(flip(0.8, -1.0, 15.0, 15.0), (0.8, -1.0));
        assert_eq!(flip(0.8, -1.0, 0.0, 15.0), (1.0, 0.0));
    }

    #[test]
    fn places_go_from_the_compact_rects_to_the_media_page() {
        let compact_size = size(Mode::Compact);
        let expanded_size = size(Mode::Expanded);
        let r = compact_rects(compact_size, None);
        let pages = pages_rect(expanded_size, false);
        let art = art_places(&r, pages);
        assert_eq!(art.anchor[0], (r.art.x, r.art.y));
        assert_eq!(art.anchor[1], (pages.x + media::ART.x, pages.y + TAB_ROW + media::ART.y));
        assert_eq!(art.refs, [r.art.w, media::ART.w]);
        let title = title_places(&r, pages, 12.0, 15.0);
        assert_eq!(title.anchor[0], (r.text.x, r.text.y + r.text.h / 2.0));
        assert_eq!(
            title.anchor[1],
            (pages.x + media::TITLE.x, pages.y + TAB_ROW + media::TITLE.y + media::TITLE.h / 2.0)
        );
        assert_eq!(title.refs, [12.0, 15.0]);
        // Expanded is an enlarged compact: the art stays leading, the title follows it.
        assert!(art.anchor[0].0 < title.anchor[0].0 && art.anchor[1].0 < title.anchor[1].0);
    }

    #[test]
    fn text_sits_centred_on_its_anchor() {
        let l = text_local(Rect::new(40.0, 10.0, 200.0, 16.0));
        assert_eq!(l, Rect::new(0.0, -8.0, 200.0, 16.0));
    }

    #[test]
    fn marquee_waits_for_the_spring_to_settle() {
        for s in [Spring::SMOOTH, Spring::SNAPPY] {
            let t = settle(s);
            assert!(t > timing::MORPH_CONTENT_LAG + s.duration * 0.8, "{s:?} {t}");
            assert!(t < 1.0, "{s:?} {t}");
            // Within 1 % of the travel by then.
            let (pos, _) = s.state_at(t - timing::MORPH_CONTENT_LAG, 0.0, 1.0, 0.0);
            assert!((1.0 - pos).abs() < 0.01, "{s:?} {pos}");
            // The restarted marquee is still dwelling then.
            assert!(t < timing::MARQUEE.dwell, "{s:?} {t}");
        }
    }
}
