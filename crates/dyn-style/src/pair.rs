//! Side-by-side geometry ("two activities in one island", `dyn_core::pair`):
//! the floating pill's trailing segment and divider, the notch wings, the
//! motion tokens, and the hit test that maps a point to a side.
//!
//! Floating pill (macOS without a notch, external displays, Windows): the
//! width stays [`PILL_W`] (a lyric pill with width Auto springs to it), so a
//! pair forming is a content-only change. The trailing segment is
//! right-aligned, [`SEG_GLYPH`] wide with a glyph only, [`SEG_VALUE`] with
//! glyph + value; a hairline [`DIVIDER`] sits at its left edge. The leading
//! side keeps the compact art and its text up to [`LEAD_TEXT_GAP`] before
//! the segment (134 pt beside a value).
//!
//! Notch Mac: the wings are `notch + 2 ×` [`WING`] when either side shows a
//! value, else today's `+ 2 ×` [`WING_COMPACT`]; symmetric and mirrored,
//! `[glyph value] notch [value glyph]`: glyphs at the outer edges, values
//! hugging the notch. The notch itself divides (no hairline).
//!
//! Coordinates are top-left DIPs relative to the island, like
//! [`crate::layout`].

use crate::layout::{compact_rects, compact_size, snap, LyricPill, Rect};
use crate::timing::{Attention, ContentTransition, Roll, ATTENTION, CONTENT, REDUCED_FADE, ROLL};
use dyn_core::pair::Side;

/// The floating pill's width, paired or not (`layout::compact_size(None).0`).
pub const PILL_W: f32 = 250.0;
/// Trailing segment, glyph only: 7 + 20 + 7 (concentric with the 17 pt cap).
pub const SEG_GLYPH: f32 = 34.0;
/// Trailing segment, glyph + value: 7 + 20 + 4 + 34 + 7.
pub const SEG_VALUE: f32 = 72.0;
/// The segment's inset on both sides: (34 − 20) / 2.
pub const SEG_INSET: f32 = 7.0;
/// A slot's glyph / art / ring side.
pub const GLYPH: f32 = 20.0;
/// Between the glyph and its value.
pub const GLYPH_GAP: f32 = 4.0;
/// The widest value on the floating pill (`12:04`, monospaced digits).
pub const VALUE_W: f32 = 34.0;
/// The value text box height (12 pt semibold).
pub const VALUE_H: f32 = 14.0;
/// The leading text ends this far before the trailing segment.
pub const LEAD_TEXT_GAP: f32 = 8.0;
/// Slot artwork corner radius (20 pt art, concentric).
pub const ART_RADIUS: f32 = 5.0;
/// Paused media's art alpha in a slot.
pub const PAUSED_ART_ALPHA: f32 = 0.6;
/// The ring's stroke (timer, download).
pub const RING_STROKE: f32 = 2.0;

/// The hairline between the sides (floating only).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Divider {
    /// Device pixels wide.
    pub width_px: f32,
    /// Points tall, vertically centred.
    pub height: f32,
    /// White alpha on glass.
    pub alpha: f32,
    /// Grey alpha on the solid fill (Reduce Transparency).
    pub alpha_solid: f32,
}

pub const DIVIDER: Divider = Divider { width_px: 1.0, height: 16.0, alpha: 0.15, alpha_solid: 0.25 };

/// Notch wing, either side showing a value: outer 10 + glyph 20 + 4 +
/// value 30 + 6 from the notch edge.
pub const WING: f32 = 70.0;
/// Notch wing with glyphs only (today's compact).
pub const WING_COMPACT: f32 = 46.0;
/// The glyph's inset from the wing's outer edge.
pub const WING_OUTER: f32 = 10.0;
/// The value's width in a notch wing (`12:04` at 12 pt, monospaced digits).
pub const WING_VALUE_W: f32 = 30.0;
/// The value's distance from the notch edge.
pub const WING_NOTCH_GAP: f32 = 6.0;

/// The trailing segment's width.
pub fn segment_w(wide: bool) -> f32 {
    if wide {
        SEG_VALUE
    } else {
        SEG_GLYPH
    }
}

/// The floating pill's size while paired: [`PILL_W`] wide, the compact
/// height (34, or a lyric pill's 49 / 64).
pub fn pill_size(pill: Option<LyricPill>) -> (f32, f32) {
    (PILL_W, compact_size(pill).1)
}

/// Floating pill content while paired.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PairRects {
    /// Leading art (the compact's, unchanged).
    pub lead_art: Rect,
    pub show_art: bool,
    /// Leading title / lyric text, ending [`LEAD_TEXT_GAP`] before the segment.
    pub lead_text: Rect,
    pub lines: u8,
    /// The hairline (1 px at the given scale).
    pub divider: Rect,
    /// The trailing segment (hit area and the slot's container).
    pub segment: Rect,
    pub b_glyph: Rect,
    /// The value (or equalizer) box, when the trailing side is wide.
    pub b_value: Option<Rect>,
}

/// Pair layout on the floating pill of `size` (from [`pill_size`]); `wide` =
/// the trailing side shows a value (`SlotContent::wide`); `scale` = backing
/// scale (the divider is one device pixel, snapped).
pub fn pair_rects(size: (f32, f32), pill: Option<LyricPill>, wide: bool, scale: f32) -> PairRects {
    let (w, h) = size;
    let c = compact_rects(size, pill);
    let seg = segment_w(wide);
    let sx = w - seg;
    let glyph = Rect::new(sx + SEG_INSET, (h - GLYPH) / 2.0, GLYPH, GLYPH);
    let px = if scale > 0.0 { DIVIDER.width_px / scale } else { DIVIDER.width_px };
    PairRects {
        lead_art: c.art,
        show_art: c.show_art,
        lead_text: Rect::new(c.text.x, c.text.y, (sx - LEAD_TEXT_GAP - c.text.x).max(0.0), c.text.h),
        lines: c.lines,
        divider: Rect::new(snap(sx, scale), (h - DIVIDER.height) / 2.0, px, DIVIDER.height),
        segment: Rect::new(sx, 0.0, seg, h),
        b_glyph: glyph,
        b_value: wide.then(|| Rect::new(glyph.right() + GLYPH_GAP, (h - VALUE_H) / 2.0, VALUE_W, VALUE_H)),
    }
}

/// The notch wing for a pair: [`WING`] when either side shows a value.
pub fn notch_wing(any_wide: bool) -> f32 {
    if any_wide {
        WING
    } else {
        WING_COMPACT
    }
}

/// The notch island's width while paired: `notch + 2 × wing`.
pub fn notch_pair_width(notch_w: f32, any_wide: bool) -> f32 {
    notch_w + 2.0 * notch_wing(any_wide)
}

/// Notch pair content, mirrored about the notch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotchPairRects {
    pub lead_glyph: Rect,
    pub lead_value: Option<Rect>,
    pub trail_value: Option<Rect>,
    pub trail_glyph: Rect,
}

/// Notch pair layout: an island `notch_w` + two wings wide and `h` (the
/// notch band) high; each side's value only when that side is wide. Glyphs
/// sit [`WING_OUTER`] from the outer edges with a value on either side, else
/// centred in today's 46 pt wings.
pub fn notch_pair_rects(notch_w: f32, h: f32, lead_wide: bool, trail_wide: bool) -> NotchPairRects {
    let any = lead_wide || trail_wide;
    let wing = notch_wing(any);
    let w = notch_w + 2.0 * wing;
    let gx = if any { WING_OUTER } else { (wing - GLYPH) / 2.0 };
    let gy = (h - GLYPH) / 2.0;
    let vy = (h - VALUE_H) / 2.0;
    let vx = WING_OUTER + GLYPH + GLYPH_GAP;
    NotchPairRects {
        lead_glyph: Rect::new(gx, gy, GLYPH, GLYPH),
        lead_value: lead_wide.then(|| Rect::new(vx, vy, WING_VALUE_W, VALUE_H)),
        trail_value: trail_wide.then(|| Rect::new(w - vx - WING_VALUE_W, vy, WING_VALUE_W, VALUE_H)),
        trail_glyph: Rect::new(w - gx - GLYPH, gy, GLYPH, GLYPH),
    }
}

fn inside(size: (f32, f32), p: (f32, f32)) -> bool {
    (0.0..=size.0).contains(&p.0) && (0.0..=size.1).contains(&p.1)
}

/// The side under `p` on the floating pill: the trailing segment from the
/// divider on. `None` outside the pill.
pub fn hit_floating(size: (f32, f32), wide: bool, p: (f32, f32)) -> Option<Side> {
    if !inside(size, p) {
        return None;
    }
    Some(if p.0 >= size.0 - segment_w(wide) { Side::Trailing } else { Side::Leading })
}

/// The side under `p` on the notch island: split at the centre line (the
/// camera area is dead anyway). `None` outside the island.
pub fn hit_notch(size: (f32, f32), p: (f32, f32)) -> Option<Side> {
    if !inside(size, p) {
        return None;
    }
    Some(if p.0 >= size.0 / 2.0 { Side::Trailing } else { Side::Leading })
}

/// Motion of the pair, from the existing tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PairMotion {
    /// The leading side's trailing content (eq) out / the trailing side in
    /// about its trailing edge (with the divider); a member replaced in
    /// place cross-fades with it too.
    pub content: ContentTransition,
    /// A value change (push up / down).
    pub value: Roll,
    /// The arriving trailing member's bounce (not under Reduce Motion).
    pub attention: Attention,
    /// Reduce Motion: every change is a cross-fade of this long; width
    /// changes apply under it with no spring and no bounce.
    pub reduced_fade: f64,
}

pub const MOTION: PairMotion = PairMotion { content: CONTENT, value: ROLL, attention: ATTENTION, reduced_fade: REDUCED_FADE };

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_settings::PillWidth;

    #[test]
    fn floating_pair_keeps_the_compact_width() {
        assert_eq!(PILL_W, compact_size(None).0);
        assert_eq!(pill_size(None), compact_size(None));
        let auto = LyricPill { text_w: 60.0, lines: 2, width: PillWidth::Auto, icon: true };
        assert_eq!(pill_size(Some(auto)), (PILL_W, 49.0));
    }

    #[test]
    fn segments_add_up_and_are_concentric() {
        assert_eq!(SEG_INSET, (34.0 - GLYPH) / 2.0);
        assert_eq!(SEG_GLYPH, SEG_INSET + GLYPH + SEG_INSET);
        assert_eq!(SEG_VALUE, SEG_INSET + GLYPH + GLYPH_GAP + VALUE_W + SEG_INSET);
        let r = pair_rects((PILL_W, 34.0), None, false, 1.0);
        assert_eq!(r.b_glyph, Rect::new(250.0 - 34.0 + 7.0, 7.0, 20.0, 20.0));
        assert_eq!(r.b_value, None);
        assert_eq!(PILL_W - r.b_glyph.right(), r.b_glyph.y, "right inset = top inset");
    }

    #[test]
    fn wide_segment_text_and_divider() {
        let r = pair_rects((PILL_W, 34.0), None, true, 2.0);
        assert_eq!(r.segment, Rect::new(178.0, 0.0, 72.0, 34.0));
        assert_eq!(r.lead_art, Rect::new(6.0, 6.0, 22.0, 22.0));
        assert_eq!((r.lead_text.x, r.lead_text.w), (36.0, 134.0));
        let v = r.b_value.unwrap();
        assert_eq!(v.x, r.b_glyph.right() + GLYPH_GAP);
        assert_eq!(PILL_W - v.right(), SEG_INSET);
        assert_eq!(r.divider, Rect::new(178.0, 9.0, 0.5, 16.0));
        assert_eq!((DIVIDER.alpha, DIVIDER.alpha_solid), (0.15, 0.25));
        // Glyph only leaves the text more room.
        assert_eq!(pair_rects((PILL_W, 34.0), None, false, 1.0).lead_text.w, 172.0);
    }

    #[test]
    fn lyric_pill_centres_the_segment() {
        let pill = LyricPill { text_w: 100.0, lines: 3, width: PillWidth::Fixed(300.0), icon: false };
        let size = pill_size(Some(pill));
        let r = pair_rects(size, Some(pill), true, 1.0);
        assert_eq!(size, (250.0, 64.0));
        assert_eq!(r.b_glyph.y, 22.0);
        assert!(!r.show_art && r.lines == 3);
        assert_eq!(r.lead_text.right(), 250.0 - 72.0 - 8.0);
    }

    #[test]
    fn notch_wings_fit_glyph_and_value() {
        assert_eq!(WING, WING_OUTER + GLYPH + GLYPH_GAP + WING_VALUE_W + WING_NOTCH_GAP);
        assert_eq!(notch_pair_width(180.0, true), 320.0);
        assert_eq!(notch_pair_width(180.0, false), 272.0);
        let r = notch_pair_rects(180.0, 32.0, true, false);
        // Mirrored: glyphs outermost, the value hugging the notch.
        assert_eq!(r.lead_glyph, Rect::new(10.0, 6.0, 20.0, 20.0));
        assert_eq!(r.lead_value, Some(Rect::new(34.0, 9.0, 30.0, 14.0)));
        assert_eq!(r.trail_value, None);
        assert_eq!(r.trail_glyph, Rect::new(320.0 - 30.0, 6.0, 20.0, 20.0));
        assert_eq!(70.0 - r.lead_value.unwrap().right(), WING_NOTCH_GAP);
        let both = notch_pair_rects(180.0, 32.0, true, true);
        assert_eq!(both.trail_value.unwrap().x, 320.0 - 70.0 + WING_NOTCH_GAP);
        // Glyphs only: centred in today's wings.
        let g = notch_pair_rects(180.0, 32.0, false, false);
        assert_eq!(g.lead_glyph.x, 13.0);
        assert_eq!(272.0 - g.trail_glyph.right(), 13.0);
    }

    #[test]
    fn hit_tests_split_at_the_divider_and_the_notch_centre() {
        let size = (PILL_W, 34.0);
        assert_eq!(hit_floating(size, true, (177.9, 17.0)), Some(Side::Leading));
        assert_eq!(hit_floating(size, true, (178.0, 17.0)), Some(Side::Trailing));
        assert_eq!(hit_floating(size, false, (200.0, 17.0)), Some(Side::Leading));
        assert_eq!(hit_floating(size, false, (216.0, 0.0)), Some(Side::Trailing));
        assert_eq!(hit_floating(size, true, (251.0, 17.0)), None);
        assert_eq!(hit_floating(size, true, (10.0, -1.0)), None);
        let n = (320.0, 32.0);
        assert_eq!(hit_notch(n, (159.0, 5.0)), Some(Side::Leading));
        assert_eq!(hit_notch(n, (160.0, 5.0)), Some(Side::Trailing));
        assert_eq!(hit_notch(n, (321.0, 5.0)), None);
    }

    #[test]
    fn motion_reuses_the_content_tokens() {
        assert_eq!(MOTION.content, CONTENT);
        assert_eq!(MOTION.value, ROLL);
        assert_eq!(MOTION.reduced_fade, 0.2);
        assert_eq!(MOTION.attention, ATTENTION);
    }
}
