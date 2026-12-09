//! Open the Shelf when a file drag nears the island.
//!
//! Windows has no global "a drag started" signal, and a window around the
//! island would swallow other apps' clicks. So the island's hit window (the
//! OLE drop target, `pages::dnd`) grows by [`DRAG_NEAR_PT`] on every side only
//! while some other app holds the mouse with the left button down — every
//! drag (Explorer's included) starts that way. A file drag entering the
//! grown window gets `DragEnter` there and expands the island on the Shelf,
//! as a drag onto the island always did. While the button is held the other
//! app has the mouse capture, so the larger window takes no clicks; it
//! shrinks back as soon as the button is up.
//!
//! Cost: one out-of-context WinEvent per mouse capture change in other
//! processes (`EVENT_SYSTEM_CAPTURESTART` / `END`, i.e. per press), and a
//! 0.2 s re-check only while a button is held after a capture ended (a drag
//! that hands the capture to OLE's own window).

use dyn_style::gesture::DRAG_NEAR_PT;

use crate::placement::PxRect;

/// How often the button is re-checked while held without a capture (s).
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

/// What a capture change means: (grow the zone now, re-check the button later).
/// `start`: another app took the capture (else it let go); `left_down`: the
/// (logical) left button is held.
pub fn on_capture(start: bool, left_down: bool) -> (bool, bool) {
    match (start, left_down) {
        // Pressed in another app: it may become a drag.
        (true, true) => (true, false),
        // A right-button capture, or a click already over.
        (_, false) => (false, false),
        // Capture handed on with the button held (DragDetect → DoDragDrop):
        // keep the zone until the button is up.
        (false, true) => (true, true),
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
        GetSystemMetrics, EVENT_SYSTEM_CAPTUREEND, EVENT_SYSTEM_CAPTURESTART, SM_SWAPBUTTON, WINEVENT_OUTOFCONTEXT,
        WINEVENT_SKIPOWNPROCESS,
    };

    use super::{on_capture, RECHECK_S};
    use crate::ui::OneShot;

    thread_local! {
        static HOOK: Cell<Option<HWINEVENTHOOK>> = const { Cell::new(None) };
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
        event: u32,
        _hwnd: HWND,
        _object: i32,
        _child: i32,
        _thread: u32,
        _time: u32,
    ) {
        let (grow, recheck) = on_capture(event == EVENT_SYSTEM_CAPTURESTART, left_down());
        set(grow, recheck);
    }

    fn set(grow: bool, recheck: bool) {
        crate::input::set_drag_near(grow);
        RECHECK.with(|t| if recheck { t.schedule(RECHECK_S, poll) } else { t.cancel() });
    }

    /// The button was held after the capture moved on: still held?
    fn poll() {
        let down = left_down();
        set(down, down);
    }

    /// Watch other apps' mouse captures (on the UI thread, which pumps messages).
    pub fn start() {
        if HOOK.with(|h| h.get()).is_some() {
            return;
        }
        // SAFETY: an out-of-context hook; the callback runs on this thread.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_CAPTURESTART,
                EVENT_SYSTEM_CAPTUREEND,
                None,
                Some(on_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if hook.is_invalid() {
            eprintln!("22nd Dynamic: drag-approach zone unavailable");
            return;
        }
        HOOK.with(|h| h.set(Some(hook)));
    }

    /// Stop watching (shutdown).
    pub fn stop() {
        if let Some(h) = HOOK.with(|x| x.take()) {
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
    fn the_zone_lives_while_another_app_holds_the_left_button() {
        assert_eq!(on_capture(true, true), (true, false), "a press elsewhere");
        assert_eq!(on_capture(false, false), (false, false), "released");
        assert_eq!(on_capture(true, false), (false, false), "a right-button capture");
        assert_eq!(on_capture(false, true), (true, true), "handed on to the drag: keep and re-check");
    }
}
