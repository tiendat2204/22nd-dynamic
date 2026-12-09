//! Screen + notch geometry.

use objc2_app_kit::NSScreen;
use objc2_foundation::{MainThreadMarker, NSRect, NSSize};

/// Geometry of the display the island lives on.
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    /// Full screen frame in global AppKit coordinates (origin bottom-left).
    pub frame: NSRect,
    /// Hardware notch size, or a simulated one when `--fake-notch` is set.
    pub notch: Option<NSSize>,
}

impl Geometry {
    pub fn has_notch(&self) -> bool {
        self.notch.is_some()
    }
}

/// Simulated notch of a 14" MacBook Pro, used for development on notch-less Macs.
const FAKE_NOTCH: NSSize = NSSize { width: 185.0, height: 32.0 };

/// Pick the screen to live on: the built-in display if it has a notch,
/// otherwise the one the position setting names (`monitor`, a global point on
/// it), else the primary display (the one with the menu bar, `screens[0]`).
/// `NSScreen::mainScreen` is *not* used: it follows keyboard focus.
pub fn detect(mtm: MainThreadMarker, fake_notch: bool, monitor: Option<[i32; 2]>) -> Geometry {
    let screens = NSScreen::screens(mtm);
    for s in screens.iter() {
        if let Some(n) = notch_of(&s) {
            return Geometry { frame: s.frame(), notch: Some(n) };
        }
    }
    let named = monitor.and_then(|[x, y]| screens.iter().find(|s| contains(s.frame(), f64::from(x), f64::from(y))));
    let main = named.or_else(|| screens.firstObject()).or_else(|| NSScreen::mainScreen(mtm)).expect("no screen");
    Geometry {
        frame: main.frame(),
        notch: fake_notch.then_some(FAKE_NOTCH),
    }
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
