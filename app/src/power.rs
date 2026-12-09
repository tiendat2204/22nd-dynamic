//! Low Power Mode (System Settings ▸ Battery): the motion budget's
//! `low_power` input (`dyn_style::springs_for`): no glint, no pointer
//! specular, no decorative loops, every bounce 0.
//!
//! Read once and cached; [`observe`] refreshes the cache when the system
//! switches it and lets the island re-apply at once.
//!
//! `DYN_LOW_POWER=1` forces it on (the switch can't be scripted).

use std::sync::atomic::{AtomicU8, Ordering};

use objc2_foundation::{NSNotification, NSNotificationCenter, NSOperationQueue, NSProcessInfo, NSProcessInfoPowerStateDidChangeNotification};

const KNOWN: u8 = 1;
const ON: u8 = 2;

static CACHE: AtomicU8 = AtomicU8::new(0);

/// Low Power Mode is on (or forced by `DYN_LOW_POWER`).
pub fn low_power() -> bool {
    let b = CACHE.load(Ordering::Relaxed);
    if b & KNOWN != 0 {
        return b & ON != 0;
    }
    refresh();
    CACHE.load(Ordering::Relaxed) & ON != 0
}

/// Re-read the system state; `true` if it changed.
fn refresh() -> bool {
    let system = NSProcessInfo::processInfo().isLowPowerModeEnabled();
    let forced = std::env::var("DYN_LOW_POWER").is_ok_and(|v| matches!(v.trim(), "1" | "true" | "on"));
    let now = KNOWN | if system || forced { ON } else { 0 };
    CACHE.swap(now, Ordering::Relaxed) != now
}

/// Call `on_change` (main thread) whenever Low Power Mode is switched, after
/// the cache has been refreshed. The notification is posted on an arbitrary
/// thread; the main queue hops it over.
pub fn observe(on_change: impl Fn() + 'static) {
    let block = block2::RcBlock::new(move |_n: std::ptr::NonNull<NSNotification>| {
        if refresh() {
            on_change();
        }
    });
    let token = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSProcessInfoPowerStateDidChangeNotification),
            None,
            Some(&NSOperationQueue::mainQueue()),
            &block,
        )
    };
    // Lives as long as the app.
    std::mem::forget(token);
}
