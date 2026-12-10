//! Fullscreen detection via the CoreGraphics window list (no polling; call on demand).

use crate::cf;
use crate::ffi::*;
use objc2::msg_send;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyClass, AnyObject};

#[link(name = "AppKit", kind = "framework")]
extern "C" {}

/// Tolerance in points when comparing window and display rectangles.
const EPS: f64 = 1.0;

/// True if `w` covers all of one of `displays` (within a point).
pub(crate) fn covers_display(w: CGRect, displays: &[CGRect]) -> bool {
    displays.iter().any(|d| {
        d.size.width > 0.0
            && d.size.height > 0.0
            && w.origin.x <= d.origin.x + EPS
            && w.origin.y <= d.origin.y + EPS
            && w.origin.x + w.size.width >= d.origin.x + d.size.width - EPS
            && w.origin.y + w.size.height >= d.origin.y + d.size.height - EPS
    })
}

/// Minimal view of a `CGWindowListCopyWindowInfo` entry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WindowInfo {
    pub pid: i32,
    pub layer: i64,
    pub alpha: f64,
    pub bounds: CGRect,
}

/// Pure decision: does `pid` (or, if `None`, the owner of the frontmost normal window)
/// have a visible layer-0 window covering a whole display?
/// `windows` is ordered front-to-back as CoreGraphics returns it.
pub(crate) fn fullscreen_in(windows: &[WindowInfo], displays: &[CGRect], pid: Option<i32>) -> bool {
    let normal = |w: &&WindowInfo| {
        w.layer == 0
            && w.alpha > 0.0
            && w.bounds.size.width >= 100.0
            && w.bounds.size.height >= 100.0
    };
    let Some(pid) = pid.or_else(|| windows.iter().find(normal).map(|w| w.pid)) else {
        return false;
    };
    windows
        .iter()
        .filter(normal)
        .filter(|w| w.pid == pid)
        .any(|w| covers_display(w.bounds, displays))
}

fn displays() -> Vec<CGRect> {
    let mut ids = [0u32; 16];
    let mut n = 0u32;
    // SAFETY: buffer of 16 display ids.
    if unsafe { CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut n) } != 0 {
        return Vec::new();
    }
    // SAFETY: valid display ids from the active list.
    ids[..n as usize]
        .iter()
        .map(|&d| unsafe { CGDisplayBounds(d) })
        .collect()
}

fn windows() -> Vec<WindowInfo> {
    // SAFETY: Copy result owned by `Owned`; entries are borrowed CFDictionaries.
    unsafe {
        let Some(list) = cf::Owned::new(CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID,
        )) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for i in 0..CFArrayGetCount(list.0) {
            let d = CFArrayGetValueAtIndex(list.0, i);
            if d.is_null() {
                continue;
            }
            let mut bounds = CGRect::default();
            let b = CFDictionaryGetValue(d, kCGWindowBounds);
            if b.is_null() || !CGRectMakeWithDictionaryRepresentation(b, &mut bounds) {
                continue;
            }
            out.push(WindowInfo {
                pid: cf::as_i64(CFDictionaryGetValue(d, kCGWindowOwnerPID)).unwrap_or(-1) as i32,
                layer: cf::as_i64(CFDictionaryGetValue(d, kCGWindowLayer)).unwrap_or(-1),
                alpha: cf::as_f64(CFDictionaryGetValue(d, kCGWindowAlpha)).unwrap_or(1.0),
                bounds,
            });
        }
        out
    }
}

/// pid of `NSWorkspace.sharedWorkspace.frontmostApplication`, if available.
fn frontmost_pid() -> Option<i32> {
    autoreleasepool(|_| {
        let cls = AnyClass::get(c"NSWorkspace")?;
        // SAFETY: NSWorkspace is usable from any thread; standard getters.
        unsafe {
            let ws: Option<Retained<AnyObject>> = msg_send![cls, sharedWorkspace];
            let app: Option<Retained<AnyObject>> = msg_send![&*ws?, frontmostApplication];
            let pid: i32 = msg_send![&*app?, processIdentifier];
            Some(pid)
        }
    })
}

/// Whether the frontmost application has a window covering an entire display at the
/// normal window layer (i.e. it is in native fullscreen, or a borderless fullscreen
/// game / video). Cheap enough to call on every active-app-change notification.
/// Needs no permissions (bounds / layer / pid don't require Screen Recording).
pub fn is_fullscreen_app_active() -> bool {
    fullscreen_in(&windows(), &displays(), frontmost_pid())
}

/// The on-screen windows of `pid`, front to back: `(layer, x, y, w, h)` in
/// global points with the origin at the top left (CoreGraphics). No
/// permissions needed (no titles). Call per event, never on a timer.
pub fn windows_of(pid: i32) -> Vec<(i64, f64, f64, f64, f64)> {
    windows()
        .into_iter()
        .filter(|w| w.pid == pid && w.alpha > 0.0)
        .map(|w| (w.layer, w.bounds.origin.x, w.bounds.origin.y, w.bounds.size.width, w.bounds.size.height))
        .collect()
}

/// The active displays' bounds `(x, y, w, h)` in the same coordinates.
pub fn display_bounds() -> Vec<(f64, f64, f64, f64)> {
    displays().into_iter().map(|d| (d.origin.x, d.origin.y, d.size.width, d.size.height)).collect()
}

/// Same as [`is_fullscreen_app_active`] for an explicit process id.
pub fn is_fullscreen_for_pid(pid: i32) -> bool {
    fullscreen_in(&windows(), &displays(), Some(pid))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f64, y: f64, w: f64, h: f64) -> CGRect {
        CGRect {
            origin: CGPoint { x, y },
            size: CGSize {
                width: w,
                height: h,
            },
        }
    }
    fn win(pid: i32, layer: i64, b: CGRect) -> WindowInfo {
        WindowInfo {
            pid,
            layer,
            alpha: 1.0,
            bounds: b,
        }
    }

    #[test]
    fn covers_exact_and_secondary_display() {
        let ds = [r(0.0, 0.0, 1920.0, 1080.0), r(1920.0, 0.0, 2560.0, 1440.0)];
        assert!(covers_display(r(0.0, 0.0, 1920.0, 1080.0), &ds));
        assert!(covers_display(r(1920.0, 0.0, 2560.0, 1440.0), &ds));
        // Maximized (below 25pt menu bar) is not fullscreen.
        assert!(!covers_display(r(0.0, 25.0, 1920.0, 1055.0), &ds));
    }

    #[test]
    fn frontmost_window_owner_decides() {
        let ds = [r(0.0, 0.0, 1920.0, 1080.0)];
        let ws = [
            win(1, 25, r(0.0, 0.0, 1920.0, 1080.0)),
            win(2, 0, r(100.0, 100.0, 800.0, 600.0)),
            win(3, 0, r(0.0, 0.0, 1920.0, 1080.0)),
        ];
        // pid 2 is frontmost (layer 25 overlay is ignored) and is windowed.
        assert!(!fullscreen_in(&ws, &ds, None));
        assert!(fullscreen_in(&ws, &ds, Some(3)));
        assert!(!fullscreen_in(&ws, &ds, Some(1)));
    }

    #[test]
    fn transparent_windows_ignored() {
        let ds = [r(0.0, 0.0, 1920.0, 1080.0)];
        let mut w = win(4, 0, r(0.0, 0.0, 1920.0, 1080.0));
        w.alpha = 0.0;
        assert!(!fullscreen_in(&[w], &ds, Some(4)));
    }

    #[test]
    fn live_call_does_not_panic() {
        let _ = is_fullscreen_app_active();
    }
}
