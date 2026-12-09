//! System display accessibility options: Reduce Motion and Reduce Transparency.
//!
//! Both are read once and cached; [`observe`] refreshes the cache when the
//! user flips either switch (System Settings ▸ Accessibility ▸ Display) and
//! lets the island re-apply its state at once.
//!
//! `DYN_A11Y=motion,transparency` (either or both) forces an option on — the
//! system switches can't be scripted, so this is how the reduced paths are
//! checked by hand.

use std::sync::atomic::{AtomicU8, Ordering};

use objc2_app_kit::{NSWorkspace, NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification};
use objc2_foundation::{NSNotification, NSOperationQueue};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub reduce_motion: bool,
    pub reduce_transparency: bool,
}

const KNOWN: u8 = 1;
const MOTION: u8 = 2;
const TRANSPARENCY: u8 = 4;

/// Cached options (`KNOWN` set once read).
static CACHE: AtomicU8 = AtomicU8::new(0);

impl Options {
    fn bits(self) -> u8 {
        KNOWN | if self.reduce_motion { MOTION } else { 0 } | if self.reduce_transparency { TRANSPARENCY } else { 0 }
    }

    fn from_bits(b: u8) -> Options {
        Options { reduce_motion: b & MOTION != 0, reduce_transparency: b & TRANSPARENCY != 0 }
    }
}

/// The user prefers reduced motion: springs become short cross-fades, no glint.
pub fn reduce_motion() -> bool {
    current().reduce_motion
}

/// The user prefers reduced transparency: a solid fill instead of glass.
pub fn reduce_transparency() -> bool {
    current().reduce_transparency
}

fn current() -> Options {
    let b = CACHE.load(Ordering::Relaxed);
    if b & KNOWN != 0 {
        return Options::from_bits(b);
    }
    refresh();
    Options::from_bits(CACHE.load(Ordering::Relaxed))
}

/// Re-read the system options; `true` if they changed.
fn refresh() -> bool {
    let ws = NSWorkspace::sharedWorkspace();
    let system = Options {
        reduce_motion: ws.accessibilityDisplayShouldReduceMotion(),
        reduce_transparency: ws.accessibilityDisplayShouldReduceTransparency(),
    };
    let now = resolve(system, std::env::var("DYN_A11Y").ok().as_deref()).bits();
    CACHE.swap(now, Ordering::Relaxed) != now
}

/// System options with the `DYN_A11Y` overrides switched on.
fn resolve(system: Options, force: Option<&str>) -> Options {
    let forced = |name: &str| force.is_some_and(|f| f.split(',').any(|p| p.trim().eq_ignore_ascii_case(name)));
    Options {
        reduce_motion: system.reduce_motion || forced("motion"),
        reduce_transparency: system.reduce_transparency || forced("transparency"),
    }
}

/// Call `on_change` (main thread) whenever Reduce Motion or Reduce
/// Transparency is switched, after the cache has been refreshed.
pub fn observe(on_change: impl Fn() + 'static) {
    let block = block2::RcBlock::new(move |_n: std::ptr::NonNull<NSNotification>| {
        if refresh() {
            on_change();
        }
    });
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    let token = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
            None,
            // Main queue: the island lives in main-thread-local storage.
            Some(&NSOperationQueue::mainQueue()),
            &block,
        )
    };
    // Lives as long as the app.
    std::mem::forget(token);
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFF: Options = Options { reduce_motion: false, reduce_transparency: false };

    #[test]
    fn system_options_pass_through() {
        let on = Options { reduce_motion: true, reduce_transparency: true };
        assert_eq!(resolve(on, None), on);
        assert_eq!(resolve(OFF, None), OFF);
        assert_eq!(resolve(OFF, Some("")), OFF);
    }

    #[test]
    fn env_forces_options_on() {
        assert_eq!(resolve(OFF, Some("motion")), Options { reduce_motion: true, reduce_transparency: false });
        assert_eq!(resolve(OFF, Some("Transparency")), Options { reduce_motion: false, reduce_transparency: true });
        assert_eq!(resolve(OFF, Some("motion, transparency")), Options { reduce_motion: true, reduce_transparency: true });
        // It can't switch a system option off.
        let rm = Options { reduce_motion: true, reduce_transparency: false };
        assert!(resolve(rm, Some("transparency")).reduce_motion);
    }

    #[test]
    fn bits_round_trip() {
        for m in [false, true] {
            for t in [false, true] {
                let o = Options { reduce_motion: m, reduce_transparency: t };
                assert_eq!(Options::from_bits(o.bits()), o);
                assert_ne!(o.bits() & KNOWN, 0);
            }
        }
    }
}
