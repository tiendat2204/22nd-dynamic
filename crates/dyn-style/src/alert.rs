//! The alert card: a short capsule card (Apple's shortest expanded
//! presentation) for alert-worthy events — timer done, AirPods connected,
//! a blocked / done / error status, a shelf drop. It pops in on
//! `Springs::pop`, dwells, and collapses on `Springs::collapse`; the pointer
//! over it pauses the dwell; a click opens the relevant page. Indicators
//! (volume, brightness, charging tick) stay on the activity pill.
//!
//! Geometry is relative to the card's top-left, in DIPs.

use crate::layout::{concentric, Rect};

/// Card size: ~380 × 72, a capsule (Apple: avoid heights between a capsule
/// and the full card). 84 pt read as too tall, under a notch most of all.
pub const SIZE: (f32, f32) = (380.0, 72.0);
/// Fully round ends.
pub const RADIUS: f32 = SIZE.1 / 2.0;
/// Even margin of the leading tile from the card's edge.
pub const INSET: f32 = 10.0;
/// Leading glyph / artwork tile: the card's height less the margins, round
/// (concentric with the card's cap).
pub const TILE: f32 = SIZE.1 - 2.0 * INSET;
/// Glyph size inside the tile.
pub const GLYPH_PT: f32 = 24.0;
/// Gap between the tile and the text.
pub const GAP: f32 = 12.0;
/// Text keeps this far from the trailing end (inside the cap's curve).
pub const TRAIL: f32 = 28.0;
/// Seconds the card stays (paused while hovered).
pub const DWELL: f64 = 3.5;

/// Where the card's parts sit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlertRects {
    pub tile: Rect,
    pub tile_radius: f32,
    /// Title, or a blocked status's message.
    pub title: Rect,
    pub subtitle: Rect,
}

/// The card's parts for [`SIZE`].
pub fn rects() -> AlertRects {
    let x = INSET + TILE + GAP;
    let w = SIZE.0 - x - TRAIL;
    AlertRects {
        tile: Rect::new(INSET, INSET, TILE, TILE),
        tile_radius: concentric(RADIUS, INSET),
        // Title and subtitle (22 + 2 + 18) centred on the card.
        title: Rect::new(x, (SIZE.1 - 42.0) / 2.0, w, 22.0),
        subtitle: Rect::new(x, (SIZE.1 - 42.0) / 2.0 + 24.0, w, 18.0),
    }
}

/// The trailing slot (Apple's trailing presentation: a battery level, the
/// time): the leading tile mirrored, so it shares the trailing cap's centre.
pub const SLOT: f32 = TILE;
/// The two small capsules (Later over Mute) of a Rex card in the slot.
pub const BUTTON_W: f32 = 64.0;
pub const BUTTON_H: f32 = 20.0;
pub const BUTTON_GAP: f32 = 4.0;

/// The trailing slot's rect, `w` wide (a value's measured width, at most
/// [`SLOT`] + 8; the buttons' [`BUTTON_W`]), right-aligned on the mirrored tile.
pub fn slot(w: f32) -> Rect {
    let w = w.clamp(0.0, BUTTON_W);
    Rect::new(SIZE.0 - INSET - w, INSET, w, SLOT)
}

/// The card's parts with a trailing slot `w` wide (0: none): the text
/// stops [`GAP`] before it.
pub fn rects_with(w: f32) -> AlertRects {
    let mut r = rects();
    if w > 0.0 {
        let right = slot(w).x - GAP;
        r.title.w = (right - r.title.x).max(0.0);
        r.subtitle.w = r.title.w;
    }
    r
}

/// Later and Mute, stacked in the trailing slot.
pub fn buttons() -> [Rect; 2] {
    let s = slot(BUTTON_W);
    let top = s.y + (s.h - 2.0 * BUTTON_H - BUTTON_GAP) / 2.0;
    [Rect::new(s.x, top, BUTTON_W, BUTTON_H), Rect::new(s.x, top + BUTTON_H + BUTTON_GAP, BUTTON_W, BUTTON_H)]
}

/// The card's dwell: counts down while shown, holds while hovered. Times are
/// seconds on any monotonic clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dwell {
    /// Seconds left when the current run started (or when paused).
    left: f64,
    /// When the current run started; `None` while paused.
    since: Option<f64>,
}

impl Dwell {
    /// A dwell of `total` seconds running from `now`.
    pub fn start(now: f64, total: f64) -> Dwell {
        Dwell { left: total.max(0.0), since: Some(now) }
    }

    /// Seconds left at `now`.
    pub fn remaining(&self, now: f64) -> f64 {
        match self.since {
            Some(t) => (self.left - (now - t).max(0.0)).max(0.0),
            None => self.left,
        }
    }

    /// Pointer entered: stop the clock (no-op when already paused).
    pub fn pause(&mut self, now: f64) {
        if self.since.is_some() {
            self.left = self.remaining(now);
            self.since = None;
        }
    }

    /// Pointer left: run the rest from `now` (no-op when running).
    pub fn resume(&mut self, now: f64) {
        if self.since.is_none() {
            self.since = Some(now);
        }
    }

    pub fn paused(&self) -> bool {
        self.since.is_none()
    }

    /// When the card should go (re-arm the platform timer for it); `None`
    /// while paused.
    pub fn deadline(&self) -> Option<f64> {
        self.since.map(|t| t + self.left)
    }

    pub fn expired(&self, now: f64) -> bool {
        !self.paused() && self.remaining(now) <= 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_is_a_short_capsule() {
        assert_eq!(SIZE, (380.0, 72.0));
        assert_eq!(RADIUS, 36.0);
        assert_eq!(DWELL, 3.5);
        // Shorter than the shortest expanded page (no in-between heights)…
        const { assert!(SIZE.1 < crate::layout::page_heights::NOT_PLAYING) };
        // …and fits the panel next to the bubble.
        const { assert!(SIZE.0 + crate::position::BUBBLE_ROOM <= crate::layout::PANEL.0) };
        // The thick shadow from here up.
        assert_eq!(crate::look::thickness(SIZE), 1.0);
    }

    #[test]
    fn tile_is_concentric_and_text_clears_the_caps() {
        let r = rects();
        assert_eq!(r.tile, Rect::new(10.0, 10.0, 52.0, 52.0));
        assert_eq!(r.tile_radius, 26.0);
        // Round tile sharing the leading cap's centre.
        assert_eq!((r.tile.x + r.tile.w / 2.0, r.tile.y + r.tile.h / 2.0), (RADIUS, RADIUS));
        assert_eq!(r.tile_radius * 2.0, r.tile.w);
        assert_eq!(r.title.x, r.tile.right() + GAP);
        assert_eq!(r.title.right(), SIZE.0 - TRAIL);
        assert!(r.subtitle.y >= r.title.bottom());
        // Text corners stay inside the trailing cap.
        let (cx, cy) = (SIZE.0 - RADIUS, RADIUS);
        for (x, y) in [(r.title.right(), r.title.y), (r.subtitle.right(), r.subtitle.bottom())] {
            assert!(((x - cx).powi(2) + (y - cy).powi(2)).sqrt() < RADIUS, "({x}, {y})");
        }
        const { assert!(GLYPH_PT < TILE) };
    }

    #[test]
    fn the_trailing_slot_mirrors_the_tile_inside_the_cap() {
        let s = slot(30.0);
        assert_eq!((s.right(), s.y, s.h), (SIZE.0 - INSET, INSET, TILE));
        assert_eq!(slot(500.0).w, BUTTON_W, "never wider than the buttons");
        let r = rects_with(30.0);
        assert_eq!(r.title.right(), s.x - GAP);
        assert_eq!(rects_with(0.0), rects());
        let [later, mute] = buttons();
        assert!(later.bottom() + BUTTON_GAP <= mute.y + 0.01);
        let (cx, cy) = (SIZE.0 - RADIUS, RADIUS);
        for b in [later, mute] {
            for (x, y) in [(b.right(), b.y), (b.right(), b.bottom())] {
                assert!(((x - cx).powi(2) + (y - cy).powi(2)).sqrt() < RADIUS, "({x}, {y}) inside the cap");
            }
        }
        assert!(rects_with(BUTTON_W).title.w > 150.0, "the title keeps room");
    }

    #[test]
    fn hover_pauses_the_dwell() {
        let mut d = Dwell::start(10.0, DWELL);
        assert_eq!(d.deadline(), Some(13.5));
        assert!((d.remaining(11.0) - 2.5).abs() < 1e-12);
        d.pause(11.0);
        assert!(d.paused() && d.deadline().is_none());
        // Time while hovered doesn't count.
        assert!((d.remaining(20.0) - 2.5).abs() < 1e-12);
        assert!(!d.expired(100.0));
        d.pause(30.0);
        assert!((d.remaining(30.0) - 2.5).abs() < 1e-12, "double pause is a no-op");
        d.resume(20.0);
        assert_eq!(d.deadline(), Some(22.5));
        d.resume(21.0);
        assert_eq!(d.deadline(), Some(22.5), "double resume is a no-op");
        assert!(!d.expired(22.4));
        assert!(d.expired(22.5));
        assert_eq!(d.remaining(99.0), 0.0);
        assert_eq!(Dwell::start(0.0, -1.0).remaining(0.0), 0.0);
    }
}
