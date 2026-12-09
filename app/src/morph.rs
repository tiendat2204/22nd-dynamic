//! W4 shared-element morph (round 2): on Compact ↔ Expanded the artwork and
//! the title are *shared* — they move from their compact rects to their
//! expanded rects on the shape spring instead of fading out and back in
//! (Apple: "expanded is an enlarged compact", animate existing elements, no
//! remove-and-re-add). Pure: the decisions live here, `island.rs` runs them
//! on Core Animation. The Windows twin is `app-win/src/morph.rs`.
//!
//! ## Structure (per shared element)
//!
//! ```text
//! morph layer (sublayer of the content clip, host coordinates; springs in
//! │            the shape's group so it holds still on screen)
//! └── wrap     position = the element's anchor, uniform scale about it (FLIP)
//!     ├── slot[Compact]   the compact view's picture at its native size
//!     └── slot[Expanded]  the expanded view's picture at its native size
//! ```
//!
//! AppKit draws a view only inside its ancestors' bounds, so the views
//! themselves can't travel between the compact and expanded roots. The
//! slots hold layer snapshots of them instead (as the R5 marquee tiles do),
//! taken when a morph starts; the real views are hidden while it runs and
//! shown again, pixel for pixel where the snapshots rest, once it settles.
//!
//! The wrap's position springs from anchor A to anchor B and its scale from
//! `ref_A / ref_B` to 1 (FLIP: first, last, invert, play) on one spring, so
//! the rect the element covers interpolates A → B. Each slot rests at
//! `ref_cfg / ref_slot`: both pictures cover the same rect at every instant,
//! so mid-flight duplicates are impossible by construction. An interrupted
//! morph re-bases the wrap's scale ([`rebase`]) and retargets its position
//! with the carried velocity, so it reverses smoothly.
//!
//! ## Switching pictures
//!
//! - Artwork: the incoming picture shows at once *underneath*, the outgoing
//!   one fades out on top (no alpha dip; they coincide). Both share the
//!   corner-to-side ratio of the reference, which springs, so the on-screen
//!   corner eases 7 → 14.
//! - Title: 12 pt ↔ 15 pt cross-fade at the moving position.
//! - Not shared (a lyric line instead of the title, the timer glyph, the
//!   Shelf / Timer page, the notch pill's hidden text, no media): no ghost —
//!   the real views keep the round-1 in-place transition of their roots.
//!
//! Container leads: the shape starts now, a morph from rest follows
//! `timing::MORPH_CONTENT_LAG` later (Rex: 1–2 frames); a reversal starts at
//! once. Reduce Motion: no morph — the roots cross-fade in place.
//! Marquee: stopped at once on a collapse; an expand restarts it, and its
//! first `MARQUEE.dwell` outlasts the morph ([`settle`], tested).

use dyn_style::timing;

use crate::island::{Mode, Page};

/// One opacity change: go to `to` over `duration` after `delay` (seconds;
/// duration 0 = at once).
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

/// Which view of a shared element: the compact or the expanded one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Compact = 0,
    Expanded = 1,
}

impl Slot {
    pub fn other(self) -> Slot {
        match self {
            Slot::Compact => Slot::Expanded,
            Slot::Expanded => Slot::Compact,
        }
    }
}

/// The shared elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element {
    Art,
    Title,
}

impl Element {
    pub const ALL: [Element; 2] = [Element::Art, Element::Title];
}

/// The slot `mode` shows the shared elements in; `None` = no morph there.
pub fn slot_for(mode: Mode) -> Option<Slot> {
    match mode {
        Mode::Compact => Some(Slot::Compact),
        Mode::Expanded => Some(Slot::Expanded),
        Mode::Idle | Mode::Activity => None,
    }
}

/// What the island shows in the shared places right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shows {
    /// Media is playing (a timer-only pill has an empty title and a glyph).
    pub media: bool,
    /// The expanded island is on its Media page.
    pub page: Page,
    /// The compact pill shows its artwork tile (a lyric pill without icon
    /// hides it).
    pub art_tile: bool,
    /// The compact pill shows the title as its text (floating pill, not a
    /// lyric line; the notch hides the centre).
    pub title_text: bool,
}

/// The element is the same thing in both modes, so it morphs.
pub fn shared(el: Element, s: Shows) -> bool {
    s.media
        && s.page == Page::Media
        && match el {
            Element::Art => s.art_tile,
            Element::Title => s.title_text,
        }
}

/// How a move from `prev` to `mode` concerns the morph.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// Into Idle / Activity: the content fades out with its root.
    Hold,
    /// A jump (`animate == false`), or coming in from Idle / Activity.
    AtOnce,
    /// Same mode, new layout (lyric pill width, lyric row, page switch).
    Relayout,
    /// Compact ↔ Expanded on the spring: the shared-element morph.
    Morph,
    /// Compact ↔ Expanded under Reduce Motion: the roots cross-fade in place.
    CrossFade,
}

pub fn change(prev: Mode, mode: Mode, animate: bool, reduce_motion: bool) -> Change {
    match (slot_for(prev), slot_for(mode)) {
        _ if !animate => Change::AtOnce,
        (_, None) => Change::Hold,
        (None, Some(_)) => Change::AtOnce,
        (Some(a), Some(b)) if a == b => Change::Relayout,
        _ if reduce_motion => Change::CrossFade,
        _ => Change::Morph,
    }
}

/// What to do with one element's ghost.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// Nothing (no ghost, real views keep their round-1 transition).
    None,
    /// Snapshot both views and fly from the outgoing rect to the incoming one.
    Start,
    /// A ghost is flying: send it to the (new) target from where it is.
    Retarget,
    /// A ghost is flying but the element is no longer shared: fade it out
    /// over `fade` seconds (0 = drop it now) and give the views back.
    Abort { fade: f64 },
}

/// `active`: a ghost of this element is flying. `from_visible`: the view a
/// new morph would leave is on screen (not still fading in from Idle /
/// Activity) — a ghost must not pop up out of nothing; a flying one goes on.
pub fn action(change: Change, active: bool, shared: bool, from_visible: bool) -> Action {
    match (change, active) {
        (Change::Morph, false) if shared && from_visible => Action::Start,
        (Change::Morph | Change::Relayout, true) if shared => Action::Retarget,
        (_, false) => Action::None,
        (Change::Hold | Change::Morph, true) => Action::Abort { fade: timing::CONTENT.out_duration },
        (Change::Relayout, true) => Action::Abort { fade: timing::PAGE_OUT },
        (Change::AtOnce | Change::CrossFade, true) => Action::Abort { fade: 0.0 },
    }
}

/// Cross-fade of the title sizes, fade-out of the outgoing artwork: the bulk
/// of the spring's travel.
pub const SHARED_FADE: f64 = timing::CONTENT.in_duration;

/// Content follows the container by `MORPH_CONTENT_LAG` when it starts from
/// rest; a reversal mid-flight starts at once (a delay would freeze it).
pub fn lag(moving: bool) -> f64 {
    if moving {
        0.0
    } else {
        timing::MORPH_CONTENT_LAG
    }
}

/// Opacity step of a slot's picture in a morph towards `cfg`.
pub fn slot_fade(el: Element, slot: Slot, cfg: Slot, lag: f64) -> Step {
    let incoming = slot == cfg;
    match (el, incoming) {
        // The incoming artwork shows at once under the outgoing one.
        (Element::Art, true) => Step::now(1.0),
        (_, true) => Step { to: 1.0, duration: SHARED_FADE, delay: lag },
        (_, false) => Step { to: 0.0, duration: SHARED_FADE, delay: lag },
    }
}

/// The picture going out stays on top while it fades.
pub fn z(slot: Slot, cfg: Slot) -> f64 {
    if slot == cfg {
        0.0
    } else {
        1.0
    }
}

/// A rect, y-up (AppKit host coordinates).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// The point of an element's box that stays put relative to its content
/// while it scales: the artwork's top-left corner; the title's left edge at
/// mid-height (one line, vertically centred, so 12 pt and 15 pt glyphs share
/// it). As a unit point of the box (y-up) — a layer's `anchorPoint`.
pub fn unit_anchor(el: Element) -> (f64, f64) {
    match el {
        Element::Art => (0.0, 1.0),
        Element::Title => (0.0, 0.5),
    }
}

/// The anchor of `r` (see [`unit_anchor`]).
pub fn anchor(el: Element, r: Rect) -> (f64, f64) {
    let (ux, uy) = unit_anchor(el);
    (r.x + ux * r.w, r.y + uy * r.h)
}

/// Resting scale of each slot when `cfg`'s view is the reference (`refs` =
/// native size of each: artwork side / font size): both then cover the same
/// rect.
pub fn slot_scales(refs: [f64; 2], cfg: Slot) -> [f64; 2] {
    let r = refs[cfg as usize];
    let k = |v: f64| if v > 0.0 { r / v } else { 1.0 };
    [k(refs[0]), k(refs[1])]
}

/// Reference sizes of the title in each slot: the widths of the same text
/// (so both ends of the run meet mid cross-fade), or the font sizes when
/// either is empty.
pub fn title_refs(text_w: [f64; 2], font_pt: [f64; 2]) -> [f64; 2] {
    if text_w.iter().all(|&w| w > 1.0) {
        text_w
    } else {
        font_pt
    }
}

/// Wrap scale that shows the element `size` big (in reference units of
/// `ref_new`) — the FLIP re-base on a retarget; same on-screen size.
pub fn rebase(size: f64, ref_new: f64) -> f64 {
    if ref_new > 0.0 {
        size / ref_new
    } else {
        1.0
    }
}

/// Corner of each slot's picture (its own units) for an on-screen corner
/// `rho` × the wrap scale: `rho / slot scale`, so coinciding pictures have
/// coinciding corners.
pub fn slot_corners(rho: f64, scales: [f64; 2]) -> [f64; 2] {
    let c = |s: f64| if s > 0.0 { rho / s } else { rho };
    [c(scales[0]), c(scales[1])]
}

/// The rect slot `slot` covers on screen with the wrap at `anchor`, scale
/// `k`, the slot at scale `s` and its picture `native` (w, h) big.
#[cfg(test)]
pub fn covered(el: Element, anchor: (f64, f64), k: f64, s: f64, native: (f64, f64)) -> Rect {
    let (ux, uy) = unit_anchor(el);
    let (w, h) = (native.0 * k * s, native.1 * k * s);
    Rect { x: anchor.0 - ux * w, y: anchor.1 - uy * h, w, h }
}

/// Inner scale both artwork tiles start a morph at (they coincide): the
/// outgoing view's (the paused expanded art rests at 0.92); each then springs
/// to its own view's scale with the morph, so no ring of the incoming tile
/// shows around the outgoing one at the start. Titles have none.
pub fn start_inner(el: Element, outgoing: f64) -> [f64; 2] {
    match el {
        Element::Art => [outgoing, outgoing],
        Element::Title => [1.0, 1.0],
    }
}

/// When the pending finish (real views back, ghosts parked) should run, in
/// absolute seconds, after an `apply`: never earlier than one already
/// pending (an aborting ghost's fade must not be cut short), and not
/// re-planned at all when no element acted (`None` = keep the pending one).
pub fn finish_at(pending: Option<f64>, now: f64, finish: f64, acted: bool) -> Option<f64> {
    if !acted && pending.is_some() {
        return None;
    }
    let end = now + finish.max(0.0);
    Some(pending.map_or(end, |p| p.max(end)))
}

/// ζω·t for which a spring of damping ζ ≤ 1 has settled (≤ 1 % left).
#[cfg(test)]
const SETTLE_RADIANS: f64 = 7.0;

/// Seconds until a morph on `spring` has settled (lag included); the
/// marquee's dwell must outlast it.
#[cfg(test)]
fn settle(spring: dyn_style::Spring) -> f64 {
    timing::MORPH_CONTENT_LAG + SETTLE_RADIANS / (spring.omega() * spring.zeta().min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_style::Spring;

    const SHOWS: Shows = Shows { media: true, page: Page::Media, art_tile: true, title_text: true };

    #[test]
    fn only_compact_and_expanded_morph() {
        assert_eq!(slot_for(Mode::Compact), Some(Slot::Compact));
        assert_eq!(slot_for(Mode::Expanded), Some(Slot::Expanded));
        assert_eq!(slot_for(Mode::Idle), None);
        assert_eq!(slot_for(Mode::Activity), None);
        assert_eq!(Slot::Compact.other(), Slot::Expanded);
    }

    #[test]
    fn springs_morph_and_reduce_motion_cross_fades() {
        assert_eq!(change(Mode::Compact, Mode::Expanded, true, false), Change::Morph);
        assert_eq!(change(Mode::Expanded, Mode::Compact, true, false), Change::Morph);
        assert_eq!(change(Mode::Compact, Mode::Expanded, true, true), Change::CrossFade);
        assert_eq!(change(Mode::Compact, Mode::Expanded, false, false), Change::AtOnce);
        assert_eq!(change(Mode::Expanded, Mode::Idle, false, false), Change::AtOnce);
        // Activity / Idle keep the round-1 transitions.
        assert_eq!(change(Mode::Expanded, Mode::Activity, true, false), Change::Hold);
        assert_eq!(change(Mode::Compact, Mode::Idle, true, false), Change::Hold);
        assert_eq!(change(Mode::Idle, Mode::Compact, true, false), Change::AtOnce);
        assert_eq!(change(Mode::Activity, Mode::Expanded, true, false), Change::AtOnce);
        assert_eq!(change(Mode::Expanded, Mode::Expanded, true, false), Change::Relayout);
        assert_eq!(change(Mode::Compact, Mode::Compact, true, true), Change::Relayout);
    }

    #[test]
    fn shared_only_when_both_modes_show_the_same_thing() {
        assert!(shared(Element::Art, SHOWS));
        assert!(shared(Element::Title, SHOWS));
        // Expanded on Shelf / Timer shows neither.
        assert!(!shared(Element::Art, Shows { page: Page::Shelf, ..SHOWS }));
        assert!(!shared(Element::Title, Shows { page: Page::Timer, ..SHOWS }));
        // A lyric line (or the notch's hidden text) is not the title; the art still morphs.
        let lyric = Shows { title_text: false, ..SHOWS };
        assert!(!shared(Element::Title, lyric) && shared(Element::Art, lyric));
        // Lyric pill without icon: no tile.
        assert!(!shared(Element::Art, Shows { art_tile: false, ..SHOWS }));
        // Timer only: glyph and empty title must not turn into art / "Not playing".
        let timer = Shows { media: false, ..SHOWS };
        assert!(!shared(Element::Art, timer) && !shared(Element::Title, timer));
    }

    #[test]
    fn actions_per_change() {
        let out = timing::CONTENT.out_duration;
        assert_eq!(action(Change::Morph, false, true, true), Action::Start);
        assert_eq!(action(Change::Morph, false, false, true), Action::None);
        // Leaving a view that isn't on screen yet: no ghost out of nothing…
        assert_eq!(action(Change::Morph, false, true, false), Action::None);
        // …but a flying one reverses even though its source is still fading.
        assert_eq!(action(Change::Morph, true, true, false), Action::Retarget);
        // Reversal / relayout in flight: retarget.
        assert_eq!(action(Change::Morph, true, true, true), Action::Retarget);
        assert_eq!(action(Change::Relayout, true, true, true), Action::Retarget);
        // At rest a relayout is the views' own business.
        assert_eq!(action(Change::Relayout, false, true, true), Action::None);
        // No longer shared in flight: the ghost fades like the content.
        assert_eq!(action(Change::Morph, true, false, true), Action::Abort { fade: out });
        assert_eq!(action(Change::Hold, true, true, true), Action::Abort { fade: out });
        assert_eq!(action(Change::Relayout, true, false, true), Action::Abort { fade: timing::PAGE_OUT });
        // Jumps and Reduce Motion: dropped at once, the roots take over.
        assert_eq!(action(Change::AtOnce, true, true, true), Action::Abort { fade: 0.0 });
        assert_eq!(action(Change::CrossFade, true, true, true), Action::Abort { fade: 0.0 });
        for c in [Change::Hold, Change::AtOnce, Change::CrossFade] {
            assert_eq!(action(c, false, true, true), Action::None);
        }
    }

    #[test]
    fn art_switches_under_cover_and_title_cross_fades() {
        let lag = timing::MORPH_CONTENT_LAG;
        let cfg = Slot::Expanded;
        assert_eq!(slot_fade(Element::Art, Slot::Expanded, cfg, lag), Step::now(1.0));
        assert_eq!(slot_fade(Element::Art, Slot::Compact, cfg, lag), Step { to: 0.0, duration: SHARED_FADE, delay: lag });
        assert_eq!(slot_fade(Element::Title, Slot::Expanded, cfg, lag), Step { to: 1.0, duration: SHARED_FADE, delay: lag });
        assert_eq!(slot_fade(Element::Title, Slot::Compact, cfg, lag), Step { to: 0.0, duration: SHARED_FADE, delay: lag });
        // Outgoing on top.
        assert!(z(Slot::Compact, cfg) > z(Slot::Expanded, cfg));
    }

    #[test]
    fn content_lags_only_from_rest() {
        assert_eq!(lag(false), timing::MORPH_CONTENT_LAG);
        assert_eq!(lag(true), 0.0);
        assert!((timing::MORPH_CONTENT_LAG - 0.025).abs() < 1e-12);
    }

    #[test]
    fn slots_cover_the_same_rect() {
        let refs = [22.0, 64.0];
        assert_eq!(slot_scales(refs, Slot::Compact), [1.0, 22.0 / 64.0]);
        assert_eq!(slot_scales(refs, Slot::Expanded), [64.0 / 22.0, 1.0]);
        for cfg in [Slot::Compact, Slot::Expanded] {
            let s = slot_scales(refs, cfg);
            let a = covered(Element::Art, (10.0, 50.0), 0.7, s[0], (22.0, 22.0));
            let b = covered(Element::Art, (10.0, 50.0), 0.7, s[1], (64.0, 64.0));
            assert!((a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9 && (a.w - b.w).abs() < 1e-9, "{a:?} {b:?}");
        }
        assert_eq!(slot_scales([0.0, 15.0], Slot::Expanded), [1.0, 1.0]);
    }

    #[test]
    fn rect_goes_from_a_to_b_including_the_y_flip() {
        // AppKit y-up: compact art high up (small), expanded art lower down.
        let a = Rect { x: 106.0, y: 230.0, w: 22.0, h: 22.0 };
        let b = Rect { x: 92.0, y: 120.0, w: 64.0, h: 64.0 };
        let refs = [a.w, b.w];
        let cfg = Slot::Expanded;
        let s = slot_scales(refs, cfg);
        let (from, to) = (anchor(Element::Art, a), anchor(Element::Art, b));
        // Top-left anchor in y-up coordinates is (x, y + h).
        assert_eq!(from, (106.0, 252.0));
        let k0 = refs[0] / refs[1];
        for p in [0.0, 0.3, 1.0] {
            let at = (from.0 + p * (to.0 - from.0), from.1 + p * (to.1 - from.1));
            let k = k0 + p * (1.0 - k0);
            let r = covered(Element::Art, at, k, s[1], (64.0, 64.0));
            let lerp = |u: f64, v: f64| u + p * (v - u);
            let want = Rect { x: lerp(a.x, b.x), y: lerp(a.y, b.y), w: lerp(a.w, b.w), h: lerp(a.h, b.h) };
            for (g, w) in [(r.x, want.x), (r.y, want.y), (r.w, want.w), (r.h, want.h)] {
                assert!((g - w).abs() < 1e-9, "p={p}: {r:?} vs {want:?}");
            }
        }
        // Title: left edge at mid-height.
        let t = Rect { x: 140.0, y: 60.0, w: 290.0, h: 20.0 };
        assert_eq!(anchor(Element::Title, t), (140.0, 70.0));
    }

    #[test]
    fn title_scales_by_its_run_width() {
        assert_eq!(title_refs([150.0, 196.0], [12.0, 15.0]), [150.0, 196.0]);
        // An empty label (nothing measured): the point sizes.
        assert_eq!(title_refs([0.0, 196.0], [12.0, 15.0]), [12.0, 15.0]);
    }

    #[test]
    fn art_tiles_start_together_at_the_outgoing_scale() {
        // Collapse from paused: both at 0.92, the compact tile then grows to 1.
        assert_eq!(start_inner(Element::Art, 0.92), [0.92, 0.92]);
        assert_eq!(start_inner(Element::Title, 0.92), [1.0, 1.0]);
    }

    #[test]
    fn finish_never_cuts_a_pending_one_short() {
        // Nothing acted: keep the pending finish.
        assert_eq!(finish_at(Some(10.3), 10.0, 0.5, false), None);
        // Acted: the later of the two.
        assert_eq!(finish_at(Some(10.3), 10.0, 0.1, true), Some(10.3));
        assert_eq!(finish_at(Some(10.3), 10.0, 0.5, true), Some(10.5));
        // Nothing pending: from now (also when nothing acted, e.g. a holding
        // ghost whose finish was never planned).
        assert_eq!(finish_at(None, 10.0, 0.5, true), Some(10.5));
        assert_eq!(finish_at(None, 10.0, 0.5, false), Some(10.5));
    }

    #[test]
    fn rebase_keeps_the_on_screen_size() {
        // Expanded (64) at 60 %: 38.4 pt on screen; reversed towards compact (22).
        let size = 0.6 * 64.0;
        let k = rebase(size, 22.0);
        assert!((k * 22.0 - size).abs() < 1e-9);
        assert_eq!(rebase(10.0, 0.0), 1.0);
        // Slots are re-based with it: wrap × slot scale stays the same per slot.
        let refs = [22.0, 64.0];
        let (old, new) = (slot_scales(refs, Slot::Expanded), slot_scales(refs, Slot::Compact));
        for i in 0..2 {
            assert!((0.6 * old[i] - k * new[i]).abs() < 1e-9);
        }
    }

    #[test]
    fn corners_coincide_and_ease_from_7_to_14() {
        let refs = [22.0, 64.0];
        let s = slot_scales(refs, Slot::Expanded);
        // From rest in compact: wrap at 22/64, the compact picture's corner is 7 on screen.
        let k0 = 22.0 / 64.0;
        let rho0 = 7.0 / k0;
        let c = slot_corners(rho0, s);
        assert!((k0 * s[0] * c[0] - 7.0).abs() < 1e-9);
        assert!((k0 * s[1] * c[1] - 7.0).abs() < 1e-9);
        // At rest in expanded: 14.
        let c = slot_corners(14.0, s);
        assert!((s[1] * c[1] - 14.0).abs() < 1e-9 && (s[0] * c[0] - 14.0).abs() < 1e-9);
    }

    #[test]
    fn delayed_start_reads_as_not_started() {
        // A reversal inside the lag: the track hasn't begun — no velocity, no travel.
        let s = Spring::SNAPPY;
        let t = dyn_style::SpringTrack { spring: s, start: 10.0 + timing::MORPH_CONTENT_LAG, from: 0.0, to: 100.0, v0: 0.0 };
        assert_eq!(t.state(10.01), (0.0, 0.0));
        let (p, v) = t.state(10.0 + timing::MORPH_CONTENT_LAG + 0.05);
        assert!(p > 0.0 && v > 0.0);
    }

    #[test]
    fn marquee_waits_for_the_spring_to_settle() {
        for s in [Spring::SMOOTH, Spring::SNAPPY] {
            let t = settle(s);
            assert!(t < 1.0, "{s:?} {t}");
            let (pos, _) = s.state_at(t - timing::MORPH_CONTENT_LAG, 0.0, 1.0, 0.0);
            assert!((1.0 - pos).abs() < 0.01, "{s:?} {pos}");
            // The restarted marquee is still dwelling then.
            assert!(t < timing::MARQUEE.dwell, "{s:?} {t}");
        }
    }
}
