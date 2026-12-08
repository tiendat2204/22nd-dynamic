//! Island modes and their geometry — the floating (no notch) case of
//! `app/src/island.rs`. Content (text, artwork, controls) comes later.

use std::cell::Cell;

use windows::core::Result;
use windows::Win32::Foundation::RECT;
use windows_numerics::Vector2;

use crate::compose::{self, Glass};
use crate::motion::Spring;
use crate::window::{Panel, PANEL};

/// Height of the tab row in the expanded island (macOS `TAB_ROW`).
const TAB_ROW: f32 = 28.0;
/// Gap between the screen top and the floating pill (macOS `FLOAT_GAP`).
const FLOAT_GAP: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Idle,
    Compact,
    Expanded,
    Activity,
}

impl Mode {
    /// Size in DIPs (macOS `size_for`, floating case, no lyric row yet).
    pub fn size(self) -> Vector2 {
        let (w, h) = match self {
            Mode::Idle => (110.0, 30.0),
            Mode::Compact => (250.0, 34.0),
            Mode::Activity => (290.0, 36.0),
            Mode::Expanded => (420.0, 178.0 + TAB_ROW),
        };
        Vector2 { X: w, Y: h }
    }

    /// Corner radius (macOS `radius_for`, floating case): a capsule, except
    /// the expanded card.
    pub fn radius(self) -> f32 {
        match self {
            Mode::Expanded => 36.0,
            m => m.size().Y / 2.0,
        }
    }

    /// Spring used to move *into* this mode (macOS `apply`).
    pub fn spring(self) -> Spring {
        match self {
            Mode::Expanded => Spring::SNAPPY,
            Mode::Activity => Spring::BOUNCY,
            _ => Spring::SMOOTH,
        }
    }

    /// `--demo` order: Idle → Compact → Expanded → Activity → Idle …
    pub fn next_demo(self) -> Mode {
        match self {
            Mode::Idle => Mode::Compact,
            Mode::Compact => Mode::Expanded,
            Mode::Expanded => Mode::Activity,
            Mode::Activity => Mode::Idle,
        }
    }

    /// Top-left of the island inside the panel, in DIPs: centred, 6 DIPs
    /// below the top of the screen.
    pub fn offset(self) -> Vector2 {
        Vector2 { X: (PANEL.0 - self.size().X) / 2.0, Y: FLOAT_GAP }
    }
}

/// Field order is drop order: the visual tree (and its window target) goes
/// before the windows it renders into.
pub struct Island {
    glass: Glass,
    panel: Panel,
    mode: Cell<Mode>,
}

impl Island {
    pub fn new(panel: Panel, glass: Glass) -> Result<Island> {
        let island = Island { glass, panel, mode: Cell::new(Mode::Idle) };
        island.layout()?;
        Ok(island)
    }

    pub fn panel(&self) -> &Panel {
        &self.panel
    }

    pub fn mode(&self) -> Mode {
        self.mode.get()
    }

    /// Move to `mode`, springing the shape.
    pub fn apply(&self, mode: Mode) -> Result<()> {
        self.mode.set(mode);
        self.glass.shape.set(mode.size(), mode.radius(), mode.offset(), mode.spring())?;
        self.update_hit_rect();
        Ok(())
    }

    /// After a DPI / display / work-area change: re-anchor the panel and, if
    /// that moved or resized it, lay the island out again.
    pub fn relayout(&self) -> Result<()> {
        if self.panel.anchor() {
            self.layout()?;
        }
        Ok(())
    }

    /// Rescale the visual tree and put the shape (without animating) where
    /// the mode wants it.
    fn layout(&self) -> Result<()> {
        self.glass.set_scale(self.panel.scale())?;
        let m = self.mode();
        self.glass.shape.jump(m.size(), m.radius(), m.offset())?;
        self.update_hit_rect();
        Ok(())
    }

    /// Re-check whether blur is available (transparency / Energy Saver).
    pub fn refresh_material(&self) -> Result<()> {
        self.glass.set_translucent(compose::translucency_allowed())
    }

    /// Only the island's target rect takes clicks; the rest of the panel is
    /// click-through.
    fn update_hit_rect(&self) {
        let m = self.mode();
        let (o, s, k) = (m.offset(), m.size(), self.panel.scale());
        self.panel.set_hit_rect(RECT {
            left: (o.X * k).floor() as i32,
            top: (o.Y * k).floor() as i32,
            right: ((o.X + s.X) * k).ceil() as i32,
            bottom: ((o.Y + s.Y) * k).ceil() as i32,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_match_macos_floating() {
        assert_eq!(Mode::Idle.size(), Vector2 { X: 110.0, Y: 30.0 });
        assert_eq!(Mode::Compact.size(), Vector2 { X: 250.0, Y: 34.0 });
        assert_eq!(Mode::Activity.size(), Vector2 { X: 290.0, Y: 36.0 });
        assert_eq!(Mode::Expanded.size(), Vector2 { X: 420.0, Y: 206.0 });
        assert_eq!(Mode::Idle.radius(), 15.0);
        assert_eq!(Mode::Compact.radius(), 17.0);
        assert_eq!(Mode::Activity.radius(), 18.0);
        assert_eq!(Mode::Expanded.radius(), 36.0);
    }

    #[test]
    fn springs_match_macos() {
        assert_eq!(Mode::Expanded.spring(), Spring::SNAPPY);
        assert_eq!(Mode::Activity.spring(), Spring::BOUNCY);
        assert_eq!(Mode::Idle.spring(), Spring::SMOOTH);
        assert_eq!(Mode::Compact.spring(), Spring::SMOOTH);
    }

    #[test]
    fn demo_cycle() {
        let mut m = Mode::Idle;
        let mut seen = vec![];
        for _ in 0..4 {
            m = m.next_demo();
            seen.push(m);
        }
        assert_eq!(seen, [Mode::Compact, Mode::Expanded, Mode::Activity, Mode::Idle]);
    }

    #[test]
    fn largest_state_fits_panel_at_max_scale() {
        let s = Mode::Expanded.size();
        assert!((s.X + 0.0) * 1.25 <= PANEL.0 + 0.1);
        assert!((s.Y + FLOAT_GAP) * 1.25 <= PANEL.1);
    }
}
