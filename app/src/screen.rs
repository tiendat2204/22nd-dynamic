//! Screen + notch geometry.

use objc2_app_kit::NSScreen;
use std::sync::atomic::{AtomicBool, Ordering};

use dyn_settings::IslandStyle;
use objc2_foundation::{MainThreadMarker, NSRect, NSSize};

/// Geometry of the display the island lives on.
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    /// Full screen frame in global AppKit coordinates (origin bottom-left).
    pub frame: NSRect,
    /// Hardware notch size, or a simulated one when `--fake-notch` is set.
    pub notch: Option<NSSize>,
    /// `notch` is the menu bar island (a display without a notch): nothing
    /// may rest below the menu bar.
    pub menu_bar: bool,
}

impl Geometry {
    pub fn has_notch(&self) -> bool {
        self.notch.is_some()
    }
}

/// Simulated notch of a 14" MacBook Pro, used for development on notch-less Macs.
const FAKE_NOTCH: NSSize = NSSize { width: 185.0, height: 32.0 };

/// Width of the menu bar island (the notch a notch-less display gets): the
/// 14" MacBook Pro's, which the notch layouts are tuned for.
const MENU_BAR_NOTCH_WIDTH: f64 = 185.0;

/// `--fake-notch` was on the command line (kept for re-detection).
static FAKE_NOTCH_ARG: AtomicBool = AtomicBool::new(false);

pub fn set_fake_notch_arg(on: bool) {
    FAKE_NOTCH_ARG.store(on, Ordering::Relaxed);
}

/// [`detect`] with the current settings and command line.
pub fn detect_current(mtm: MainThreadMarker) -> Geometry {
    let (fake, style, monitor) = crate::settings::read(|c| (c.island.fake_notch, c.island.style, c.position.monitor));
    detect(mtm, fake || FAKE_NOTCH_ARG.load(Ordering::Relaxed), style, monitor)
}

/// Pick the screen to live on: the built-in display if it has a notch,
/// otherwise the one the position setting names (`monitor`, a global point on
/// it), else the primary display (the one with the menu bar, `screens[0]`).
/// `NSScreen::mainScreen` is *not* used: it follows keyboard focus.
///
/// `style` ([`IslandStyle`]): Auto keeps the notch island to a notch display
/// and the floating pill elsewhere. Notch also gives a display without a notch
/// one as tall as its menu bar (the menu bar island), so the resting island
/// sits in the menu bar instead of over the top of app windows; no menu bar on
/// that display (hidden automatically): the pill. Dynamic is the pill
/// everywhere, a notch display included (below its menu bar).
pub fn detect(mtm: MainThreadMarker, fake_notch: bool, style: IslandStyle, monitor: Option<[i32; 2]>) -> Geometry {
    let screens = NSScreen::screens(mtm);
    let named = monitor.and_then(|[x, y]| screens.iter().find(|s| contains(s.frame(), f64::from(x), f64::from(y))));
    let notched = screens.iter().find_map(|s| notch_of(&s).map(|n| (s, n)));
    if let Some((s, n)) = &notched {
        if style != IslandStyle::Dynamic {
            return Geometry { frame: s.frame(), notch: Some(*n), menu_bar: false };
        }
    }
    // The pill: the display the position names, else the notch display, else the primary.
    let main = named
        .or_else(|| notched.map(|(s, _)| s))
        .or_else(|| screens.firstObject())
        .or_else(|| NSScreen::mainScreen(mtm))
        .expect("no screen");
    // The simulated notch stands in for a notch display: Dynamic keeps the pill there too.
    let (notch, menu_bar) = if fake_notch && style != IslandStyle::Dynamic {
        (Some(FAKE_NOTCH), false)
    } else if style == IslandStyle::Notch {
        let n = menu_bar_notch(main.frame(), main.visibleFrame());
        (n, n.is_some())
    } else {
        (None, false)
    };
    Geometry { frame: main.frame(), notch, menu_bar }
}

/// The menu bar island for a display: as tall as the menu bar (the strip
/// between the top of `frame` and the top of `visible`), or none without one.
fn menu_bar_notch(frame: NSRect, visible: NSRect) -> Option<NSSize> {
    let bar = (frame.origin.y + frame.size.height) - (visible.origin.y + visible.size.height);
    // Below 16 pt is not a menu bar (rounding, or a sliver left by auto-hide).
    (bar >= 16.0).then(|| NSSize::new(MENU_BAR_NOTCH_WIDTH.min(frame.size.width), bar.round()))
}

/// The frame of the screen under a global point, or of the nearest screen.
pub fn frame_near(mtm: MainThreadMarker, x: f64, y: f64) -> Option<NSRect> {
    let frames: Vec<NSRect> = NSScreen::screens(mtm).iter().map(|s| s.frame()).collect();
    let dist = |f: &NSRect| {
        let dx = (f.origin.x - x).max(x - (f.origin.x + f.size.width)).max(0.0);
        let dy = (f.origin.y - y).max(y - (f.origin.y + f.size.height)).max(0.0);
        dx * dx + dy * dy
    };
    frames.into_iter().min_by(|a, b| dist(a).total_cmp(&dist(b)))
}

fn contains(f: NSRect, x: f64, y: f64) -> bool {
    x >= f.origin.x && x < f.origin.x + f.size.width && y >= f.origin.y && y < f.origin.y + f.size.height
}

fn notch_of(s: &NSScreen) -> Option<NSSize> {
    let top = s.safeAreaInsets().top;
    if top <= 0.0 {
        return None;
    }
    let w = s.frame().size.width - s.auxiliaryTopLeftArea().size.width - s.auxiliaryTopRightArea().size.width;
    (w > 0.0).then_some(NSSize::new(w, top))
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_foundation::NSPoint;

    fn rect(y: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(0.0, y), NSSize::new(1920.0, h))
    }

    #[test]
    fn the_menu_bar_island_is_as_tall_as_the_menu_bar() {
        // 1080 pt display, 24 pt menu bar, Dock at the bottom (70 pt).
        let n = menu_bar_notch(rect(0.0, 1080.0), rect(70.0, 1080.0 - 70.0 - 24.0)).unwrap();
        assert_eq!((n.width, n.height), (MENU_BAR_NOTCH_WIDTH, 24.0));
    }

    #[test]
    fn no_menu_bar_no_menu_bar_island() {
        assert!(menu_bar_notch(rect(0.0, 1080.0), rect(0.0, 1080.0)).is_none());
        assert!(menu_bar_notch(rect(0.0, 1080.0), rect(0.0, 1076.0)).is_none());
    }
}
