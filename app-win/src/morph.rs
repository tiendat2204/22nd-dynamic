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
//! Shape first, content last: incoming content that doesn't travel (a mode
//! root, an unshared view, the next face of an activity) waits for the shape
//! ([`content_hold`]). On a collapse it comes in once the height is within
//! [`SETTLE_RATIO`] of the compact height — earlier, the compact lyric sat at
//! its final spot while the shape was still ~150 pt tall and overlapped the
//! shrinking art; at 1.3× the pill stood empty for ≈ 200 ms. Apple
//! cross-fades the compact content in while the shape is still landing. On
//! an expand it comes in once the shape has covered [`GROW_SHARE`] of its
//! travel, so the content isn't cut by a shape that is still small. A text
//! that needs a wider pill waits for the width the same way ([`reach`]).
//!
//! Marquee: the expanded title's scroll is off whenever the island isn't
//! expanded on the Media page, so a collapse stops it at once; an expand
//! (re)starts it, and its first `MARQUEE.dwell` (1.5 s, `DelayTime` on the
//! compositor) outlasts the morph (`dyn_style::morph::settle`, tested), so it only moves
//! once the title is at rest — no timer needed.

use dyn_style::layout::{media, CompactRects, Mode, Page, Rect, TAB_ROW};
use dyn_style::{timing, Motion, Spring};

// The scalar decisions shared with macOS (slots, FLIP scales and corners,
// the content lag, the shared fade, the settle time) are `dyn_style::morph`.
pub use dyn_style::morph::{flip, lag, slot_corners, slot_for, slot_scales, Element, Slot, Step, SHARED_FADE};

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

/// Collapsing: incoming content waits until the height is within this
/// factor of where it is going (≈ 70 pt for the 36 pt pill, ≈ 200 ms into
/// a collapse: the art has FLIPped nearly to its compact rect, so nothing
/// overlaps, and the text's eased fade shows it as the shape lands).
pub const SETTLE_RATIO: f32 = 2.0;
/// Widening: incoming text waits until the width has covered this share of
/// its travel ([`reach`]), so its line isn't cut by the pill's end.
pub const WIDEN_SHARE: f32 = 0.9;
/// Expanding: incoming content waits until the shape has covered this
/// share of its height travel.
pub const GROW_SHARE: f32 = 0.5;
/// Longest a hold can be (a slow spring still shows its content).
const HOLD_MAX: f64 = 0.6;

/// Seconds after the shape starts until incoming content may fade in: its
/// height springs `from` → `to` on `spring` after `delay` (the axis plan's
/// height leg). Growing, it also waits until the height reaches `clear`
/// (capped at `to`): the bottom of the content's always-visible controls,
/// so the shape's edge doesn't cut them as they appear. 0 when the height
/// doesn't change.
pub fn content_hold(spring: Spring, delay: f64, from: f32, to: f32, clear: f32) -> f64 {
    let (from, to) = (f64::from(from), f64::from(to));
    let clear = if clear.is_finite() { f64::from(clear).min(to) } else { 0.0 };
    if !(from.is_finite() && to.is_finite()) || (to - from).abs() < 1.0 {
        return 0.0;
    }
    let ready = |h: f64| {
        if to < from {
            h <= to * f64::from(SETTLE_RATIO)
        } else {
            (h - from) / (to - from) >= f64::from(GROW_SHARE) && h >= clear
        }
    };
    const STEP: f64 = 1.0 / 240.0;
    let mut t = 0.0;
    while t < HOLD_MAX {
        if ready(spring.state_at(t, from, to, 0.0).0) {
            break;
        }
        t += STEP;
    }
    (delay.max(0.0) + t).min(HOLD_MAX)
}

/// Seconds until a dimension springing `from` → `to` on `spring` (after
/// `delay`) has covered `share` of its travel. 0 when it doesn't grow: a
/// narrower box never cuts its content.
pub fn reach(spring: Spring, delay: f64, from: f32, to: f32, share: f32) -> f64 {
    let (from, to) = (f64::from(from), f64::from(to));
    if !(from.is_finite() && to.is_finite()) || to - from < 1.0 {
        return 0.0;
    }
    const STEP: f64 = 1.0 / 240.0;
    let mut t = 0.0;
    while t < HOLD_MAX {
        if (spring.state_at(t, from, to, 0.0).0 - from) / (to - from) >= f64::from(share) {
            break;
        }
        t += STEP;
    }
    (delay.max(0.0) + t).min(HOLD_MAX)
}

/// `step` (an incoming view's fade) held until `hold`: its delay is at
/// least that. Outgoing steps are left alone.
pub fn held(step: Step, hold: f64) -> Step {
    if step.to > 0.0 && hold > step.delay {
        Step { delay: hold, ..step }
    } else {
        step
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

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_style::layout::{compact_rects, pages_rect, size_for, SizeInput};

    fn size(mode: Mode) -> (f32, f32) {
        size_for(mode, &SizeInput::default())
    }

    const SHOWS: CompactShows = CompactShows { art_tile: true, media_art: true, title: true };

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
    fn collapse_holds_content_until_the_height_has_nearly_settled() {
        let compact = size(Mode::Compact).1;
        let expanded = 220.0;
        for s in [Spring::SMOOTH, Spring { duration: 0.45, bounce: 0.0 }] {
            let hold = content_hold(s, 0.0, expanded, compact, 0.0);
            let (h, _) = s.state_at(hold, f64::from(expanded), f64::from(compact), 0.0);
            assert!(h <= f64::from(compact * SETTLE_RATIO) + 0.5, "{s:?}: h {h} at {hold}");
            // Not much earlier: the shape was still tall just before.
            let (before, _) = s.state_at(hold - 0.03, f64::from(expanded), f64::from(compact), 0.0);
            assert!(before > f64::from(compact) * 1.2, "{s:?}");
            // Well after the old 0.08 s in-delay, still under the budget.
            assert!(hold > timing::CONTENT.in_delay + 0.08 && hold < HOLD_MAX, "{s:?} {hold}");
        }
    }

    #[test]
    fn expand_holds_content_until_half_the_travel() {
        let s = Spring::SNAPPY;
        let hold = content_hold(s, 0.02, 36.0, 220.0, 0.0);
        let (h, _) = s.state_at(hold - 0.02, 36.0, 220.0, 0.0);
        assert!(h >= 36.0 + 0.5 * 184.0 - 0.5);
        assert!(hold < 0.2, "{hold}");
    }

    #[test]
    fn expand_waits_until_the_controls_clear_the_edge() {
        let s = Spring { duration: 0.5 * 1.04, bounce: 0.15 };
        let clear = 184.0;
        let hold = content_hold(s, 0.02, 36.0, 214.0, clear);
        let (h, _) = s.state_at(hold - 0.02, 36.0, 214.0, 0.0);
        assert!(h >= f64::from(clear) - 0.5, "h {h}");
        assert!(hold > content_hold(s, 0.02, 36.0, 214.0, 0.0) && hold < HOLD_MAX, "{hold}");
        // A clear past the target never waits for more than the target.
        assert!(content_hold(s, 0.0, 36.0, 214.0, 900.0) < HOLD_MAX);
    }

    #[test]
    fn collapse_releases_the_content_while_the_shape_lands() {
        // The audit: ≈ 200 ms of empty pill at 1.3×. Now well before the
        // height settles, yet only once the shape is under 2× the pill.
        let s = Spring::SMOOTH;
        let compact = size(Mode::Compact).1;
        let hold = content_hold(s, 0.0, 220.0, compact, 0.0);
        let (h, _) = s.state_at(hold, 220.0, f64::from(compact), 0.0);
        assert!(h <= f64::from(compact * SETTLE_RATIO) + 0.5 && h > f64::from(compact) * 1.3, "h {h}");
        let old = {
            let mut t = 0.0;
            while s.state_at(t, 220.0, f64::from(compact), 0.0).0 > f64::from(compact) * 1.3 {
                t += 1.0 / 240.0;
            }
            t
        };
        assert!(old - hold > 0.03, "earlier than at 1.3x: {hold} vs {old}");
    }

    #[test]
    fn widening_text_waits_for_most_of_the_width() {
        let s = Spring::SNAPPY;
        let t = reach(s, 0.0, 150.0, 260.0, WIDEN_SHARE);
        let (w, _) = s.state_at(t, 150.0, 260.0, 0.0);
        assert!(w >= 150.0 + 0.9 * 110.0 - 0.5, "w {w}");
        assert!(t > 0.05 && t < HOLD_MAX, "{t}");
        assert_eq!(reach(s, 0.0, 260.0, 150.0, WIDEN_SHARE), 0.0, "narrowing never waits");
        assert_eq!(reach(s, 0.0, 200.0, 200.5, WIDEN_SHARE), 0.0);
        assert!((reach(s, 0.05, 150.0, 260.0, WIDEN_SHARE) - t - 0.05).abs() < 1e-9);
    }

    #[test]
    fn no_height_change_no_hold() {
        assert_eq!(content_hold(Spring::SMOOTH, 0.0, 36.0, 36.0, 0.0), 0.0);
        assert_eq!(content_hold(Spring::SMOOTH, 0.0, f32::NAN, 36.0, 0.0), 0.0);
    }

    #[test]
    fn held_delays_only_incoming_fades() {
        let inn = Step { to: 1.0, duration: 0.3, delay: 0.08 };
        assert_eq!(held(inn, 0.25), Step { delay: 0.25, ..inn });
        assert_eq!(held(inn, 0.02), inn);
        let out = Step { to: 0.0, duration: 0.12, delay: 0.0 };
        assert_eq!(held(out, 0.25), out);
    }

    #[test]
    fn text_sits_centred_on_its_anchor() {
        let l = text_local(Rect::new(40.0, 10.0, 200.0, 16.0));
        assert_eq!(l, Rect::new(0.0, -8.0, 200.0, 16.0));
    }
}
