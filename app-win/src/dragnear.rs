//! Open the Shelf when a file drag nears the island.
//!
//! Windows has no global "a drag started" signal, and a window around the
//! island would swallow other apps' clicks (a cross-process click cannot fall
//! through a window that OLE can drop on: both use the same hit-test). So the
//! island's hit window (the OLE drop target, `pages::dnd`) grows by
//! [`DRAG_NEAR_PT`] on every side only while another app holds the left
//! button after a drag-ish signal. A file drag entering the grown window gets
//! `DragEnter` there — the real signal that a *file* drag is near — and
//! expands the island on the Shelf, as a drag onto the island always did.
//! While the button is held the other app has the mouse capture, so the larger
//! window takes no clicks; it shrinks back as soon as the button is up.
//!
//! Signals (out-of-context WinEvents from other processes, rare: per press,
//! not per move): a mouse capture starting or ending
//! (`EVENT_SYSTEM_CAPTURESTART` / `END`: every Win32 drag, Explorer's
//! included, starts with a press that captures, and OLE's `DoDragDrop` takes
//! the capture again), and the UI Automation drag events
//! (`EVENT_OBJECT_DRAGSTART` / `CANCEL` / `COMPLETE`) that drag-aware
//! controls raise. Every signal only *starts* the zone; its life is the real
//! button state, re-read every [`RECHECK_S`] while the zone is grown — a lost
//! "end" event (the capturing window destroyed, a hung app) can never leave
//! a grown window swallowing clicks.
//!
//! Auto-hide: while the pill is tucked the hit window covers nothing, so the
//! zone grows from the reveal band at the top centre instead
//! ([`dyn_style::gesture::near_base`]): a drag brought to the top centre
//! opens the Shelf (revealing the island). Hidden for a fullscreen app there
//! is no zone: the drag belongs to that app, and the hidden windows take no
//! input.

use dyn_style::gesture::{near_base, NearBase, DRAG_NEAR_PT};

use crate::placement::PxRect;

/// How often the button is re-read while the zone is grown (s).
pub const RECHECK_S: f64 = 0.2;

/// `r` grown by `by` pixels on every side (nothing to grow when empty: a
/// tucked island has no hit rect).
pub fn grow(r: PxRect, by: i32) -> PxRect {
    if r.is_empty() {
        return r;
    }
    PxRect { left: r.left - by, top: r.top - by, right: r.right + by, bottom: r.bottom + by }
}

/// The margin in device pixels at `k` pixels per DIP.
pub fn margin_px(k: f32) -> i32 {
    (DRAG_NEAR_PT as f32 * k).round() as i32
}

/// The hit window's rect and corner radius with the drag zone `by` pixels out
/// (0: no drag): grown from the island (`hit`, whose radius is `corner`), or
/// from auto-hide's reveal `band` (a plain rect, radius 0) while the pill is
/// tucked; never while `hidden` (fullscreen app, tray). A grown rect's radius
/// grows by `by` too, so the zone keeps an even margin round the corners.
pub fn reach(hit: PxRect, corner: i32, band: Option<PxRect>, hidden: bool, by: i32) -> (PxRect, i32) {
    if by == 0 {
        return (hit, corner);
    }
    let band = band.filter(|b| !b.is_empty());
    match (near_base(!hit.is_empty(), band.is_some(), hidden), band) {
        (NearBase::Island, _) => (grow(hit, by), corner + by),
        (NearBase::RevealBand, Some(b)) => (grow(b, by), by),
        _ => (hit, corner),
    }
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use std::cell::Cell;

    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, EVENT_OBJECT_DRAGCOMPLETE, EVENT_OBJECT_DRAGSTART, EVENT_SYSTEM_CAPTUREEND,
        EVENT_SYSTEM_CAPTURESTART, SM_SWAPBUTTON, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    };

    use super::RECHECK_S;
    use crate::ui::OneShot;

    thread_local! {
        /// Capture start / end, and UIA drag start / cancel / complete.
        static HOOKS: Cell<[Option<HWINEVENTHOOK>; 2]> = const { Cell::new([None, None]) };
        static RECHECK: OneShot = const { OneShot::new() };
    }

    /// The logical left button is held (the physical one Windows maps to it).
    fn left_down() -> bool {
        // SAFETY: plain state queries.
        unsafe {
            let vk = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
            GetAsyncKeyState(i32::from(vk.0)) < 0
        }
    }

    unsafe extern "system" fn on_event(
        _hook: HWINEVENTHOOK,
        _event: u32,
        _hwnd: HWND,
        _object: i32,
        _child: i32,
        _thread: u32,
        _time: u32,
    ) {
        // Any signal (a capture or UIA drag starting, handed on or ending)
        // means the same: the zone lives while the left button is held.
        recheck();
    }

    /// Grow the zone while the button is held (re-read every `RECHECK_S`),
    /// shrink it once the button is up.
    fn recheck() {
        let down = left_down();
        crate::input::set_drag_near(down);
        RECHECK.with(|t| if down { t.schedule(RECHECK_S, recheck) } else { t.cancel() });
    }

    fn hook(from: u32, to: u32) -> Option<HWINEVENTHOOK> {
        // SAFETY: an out-of-context hook; the callback runs on this thread.
        let h = unsafe {
            SetWinEventHook(from, to, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)
        };
        (!h.is_invalid()).then_some(h)
    }

    /// Watch other apps' mouse captures and drags (on the UI thread, which pumps messages).
    pub fn start() {
        if HOOKS.with(|h| h.get()).iter().any(Option::is_some) {
            return;
        }
        let hooks = [
            hook(EVENT_SYSTEM_CAPTURESTART, EVENT_SYSTEM_CAPTUREEND),
            // DRAGSTART, DRAGCANCEL, DRAGCOMPLETE.
            hook(EVENT_OBJECT_DRAGSTART, EVENT_OBJECT_DRAGCOMPLETE),
        ];
        if hooks[0].is_none() {
            eprintln!("22nd Dynamic: drag-approach zone: no capture events");
        }
        HOOKS.with(|h| h.set(hooks));
    }

    /// Stop watching (shutdown).
    pub fn stop() {
        for h in HOOKS.with(|x| x.take()).into_iter().flatten() {
            // SAFETY: our own hook.
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
        RECHECK.with(OneShot::cancel);
        crate::input::set_drag_near(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_zone_grows_by_the_drag_margin_on_every_side() {
        let r = PxRect { left: 100, top: 0, right: 350, bottom: 34 };
        assert_eq!(margin_px(1.5), (DRAG_NEAR_PT * 1.5).round() as i32);
        assert_eq!(grow(r, 60), PxRect { left: 40, top: -60, right: 410, bottom: 94 });
        assert_eq!(grow(PxRect::default(), 60), PxRect::default(), "a tucked island has none");
    }

    #[test]
    fn a_tucked_island_reaches_out_from_the_reveal_band() {
        let band = PxRect { left: 80, top: 0, right: 370, bottom: 24 };
        let tucked = PxRect::default();
        assert_eq!(reach(tucked, 17, Some(band), false, 60), (grow(band, 60), 60), "the band's own radius (0) grown");
        assert_eq!(reach(tucked, 17, Some(band), false, 0), (tucked, 17), "no drag: nothing");
        assert_eq!(reach(tucked, 17, Some(band), true, 60), (tucked, 17), "fullscreen app: no zone");
        assert_eq!(reach(tucked, 17, None, false, 60), (tucked, 17));
    }

    #[test]
    fn a_shown_island_reaches_out_from_itself() {
        let hit = PxRect { left: 100, top: 0, right: 350, bottom: 34 };
        let band = PxRect { left: 80, top: 0, right: 370, bottom: 24 };
        assert_eq!(reach(hit, 17, Some(band), false, 60), (grow(hit, 60), 77));
        assert_eq!(reach(hit, 17, None, false, 0), (hit, 17));
    }
}
