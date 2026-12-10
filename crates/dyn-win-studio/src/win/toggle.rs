//! The Windows 11 toggle switch: a pill track with a round knob, accent fill when on.
//!
//! # How it is built (and why)
//!
//! The control stays a native `BUTTON` created with `BS_AUTOCHECKBOX` and is merely
//! *subclassed* (`SetWindowSubclass`) so that `WM_PAINT` draws the switch instead of a
//! check box. Everything else is the system's own button:
//!
//! * `BM_GETCHECK` / `BM_SETCHECK` / `BM_CLICK` / `BM_GETSTATE` and `BN_CLICKED` work as
//!   for any check box, so the host code is unchanged;
//! * Microsoft Active Accessibility and UI Automation see a check box named after the
//!   window text (the row title) with a checked / unchecked state, so screen readers
//!   announce "Glow, check box, checked" exactly as before. A custom window class (or an
//!   owner-drawn button, which cannot hold a check state) would lose that, or need a
//!   hand-written `IAccessible`;
//! * Space toggles natively; Enter toggles too (see [`proc`], `WM_GETDLGCODE`);
//! * the title and description texts next to the switch are separate statics; the pane
//!   forwards clicks on that label to this button (see `pane::label_click`).
//!
//! Hover is tracked with `TrackMouseEvent`, "pressed" is `BST_PUSHED`, the focus ring is
//! shown while the control has focus and the window's keyboard cues are on (so a mouse
//! click does not leave a ring, Tab does). The knob slides for [`switch::ANIM_MS`] driven
//! by a timer that exists only while it slides.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_RETURN};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::gfx::Gfx;
use super::util::{pal, solid_brush};
use crate::switch::{self, Geometry, Interaction};

const SUBCLASS_ID: usize = 0x5453_5731; // "TSW1"
const TIMER_ID: usize = 1;
const FRAME_MS: u32 = 15;

/// Per-control state, shared by the subclass (its reference dropped at `WM_NCDESTROY`) and
/// every callback still running (a click can rebuild the page and destroy the switch under it).
struct State {
    /// `WM_NCDESTROY` ran: touch nothing after the default call.
    gone: Cell<bool>,
    /// The pointer is over the track.
    hot: Cell<bool>,
    /// Knob slide position now / where the slide started / where it ends (`-1` = not yet painted).
    pos: Cell<f32>,
    from: Cell<f32>,
    target: Cell<f32>,
    started: Cell<Option<Instant>>,
    /// What was last painted (check, pushed, focus, enabled, hot, cues), to repaint only on change.
    shown: Cell<u32>,
}

/// Turn a freshly created `BS_AUTOCHECKBOX` button into a switch.
pub fn attach(hwnd: HWND) {
    let state = Rc::into_raw(Rc::new(State {
        gone: Cell::new(false),
        hot: Cell::new(false),
        pos: Cell::new(0.0),
        from: Cell::new(0.0),
        target: Cell::new(-1.0),
        started: Cell::new(None),
        shown: Cell::new(u32::MAX),
    }));
    let ok = unsafe { SetWindowSubclass(hwnd, Some(proc), SUBCLASS_ID, state as usize) };
    if !ok.as_bool() {
        // SAFETY: the subclass did not take the pointer.
        drop(unsafe { Rc::from_raw(state) });
    }
}

fn dpi(hwnd: HWND) -> u32 {
    unsafe { GetDpiForWindow(hwnd) }.max(96)
}

fn checked(hwnd: HWND) -> bool {
    unsafe { SendMessageW(hwnd, BM_GETCHECK, None, None) }.0 == 1
}

fn pushed(hwnd: HWND) -> bool {
    unsafe { SendMessageW(hwnd, BM_GETSTATE, None, None) }.0 as u32 & BST_PUSHED != 0
}

/// Keyboard cues on: focus indicators are visible (the user has used the keyboard).
fn cues(hwnd: HWND) -> bool {
    unsafe { SendMessageW(hwnd, WM_QUERYUISTATE, None, None) }.0 as u32 & UISF_HIDEFOCUS == 0
}

fn invalidate(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

/// Repaint if anything the picture depends on changed since it was drawn.
fn refresh(hwnd: HWND, st: &State) {
    let enabled = unsafe { IsWindowEnabled(hwnd) }.as_bool();
    let focused = unsafe { GetFocus() } == hwnd;
    let bits = u32::from(checked(hwnd))
        | u32::from(pushed(hwnd)) << 1
        | u32::from(focused) << 2
        | u32::from(enabled) << 3
        | u32::from(st.hot.get()) << 4
        | u32::from(cues(hwnd)) << 5;
    if st.shown.replace(bits) != bits {
        invalidate(hwnd);
    }
}

fn start_slide(hwnd: HWND, st: &State, to: f32) {
    st.from.set(st.pos.get());
    st.target.set(to);
    st.started.set(Some(Instant::now()));
    unsafe {
        SetTimer(Some(hwnd), TIMER_ID, FRAME_MS, None);
    }
}

fn step_slide(hwnd: HWND, st: &State) {
    let Some(t0) = st.started.get() else {
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_ID);
        }
        return;
    };
    let (pos, done) = switch::slide(st.from.get(), st.target.get(), t0.elapsed().as_millis() as u32);
    st.pos.set(pos);
    if done {
        st.started.set(None);
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_ID);
        }
    }
    invalidate(hwnd);
}

// ------------------------------------------------------------------ painting

fn paint(hwnd: HWND, st: &State, given: Option<HDC>) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = match given {
            Some(d) => d,
            None => BeginPaint(hwnd, &mut ps),
        };
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let (w, h) = (rc.right.max(1), rc.bottom.max(1));
        let mem = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old = SelectObject(mem, bmp.into());
        draw(hwnd, st, mem, w, h);
        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        if given.is_none() {
            let _ = EndPaint(hwnd, &ps);
        }
    }
}

fn draw(hwnd: HWND, st: &State, hdc: HDC, w: i32, h: i32) {
    let enabled = unsafe { IsWindowEnabled(hwnd) }.as_bool();
    let on = checked(hwnd);
    // A change of state since the last picture: slide, unless this is the first picture
    // (the control was just built from the settings).
    let want = if on { 1.0 } else { 0.0 };
    if st.target.get() != want {
        if st.target.get() < 0.0 {
            st.pos.set(want);
            st.from.set(want);
            st.target.set(want);
        } else {
            start_slide(hwnd, st, want);
        }
    }
    let state = if !enabled {
        Interaction::Rest
    } else if pushed(hwnd) {
        Interaction::Pressed
    } else if st.hot.get() {
        Interaction::Hover
    } else {
        Interaction::Rest
    };
    let focused = enabled && unsafe { GetFocus() } == hwnd && cues(hwnd);
    let geo = Geometry::new(dpi(hwnd));
    let colors = switch::colors(on, enabled, state, super::util::accent());

    unsafe {
        let card = solid_brush(pal::CARD);
        FillRect(hdc, &RECT { left: 0, top: 0, right: w, bottom: h }, card);
        let _ = DeleteObject(card.into());
    }
    let Some(g) = Gfx::new(hdc) else { return };
    let s = geo.scale();
    let t = geo.track();
    let hair = s.max(1.0);
    if colors.fill >> 24 != 0 {
        g.fill_round_rect(t.x, t.y, t.w, t.h, t.h / 2.0, colors.fill);
    }
    if colors.stroke >> 24 != 0 {
        g.stroke_round_rect(t.x, t.y, t.w, t.h, t.h / 2.0, hair, colors.stroke);
    }
    let k = geo.knob(st.pos.get(), state);
    g.fill_round_rect(k.x, k.y, k.w, k.h, k.h / 2.0, colors.knob);
    if focused {
        let r = geo.focus_ring();
        g.stroke_round_rect(r.x, r.y, r.w, r.h, r.h / 2.0, 2.0 * s, 0xFF_FF_FF_FF);
    }
}

// ------------------------------------------------------------------ subclass procedure

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, data: usize) -> LRESULT {
    // SAFETY: `data` is the subclass's `Rc` from `attach`, alive until WM_NCDESTROY drops
    // it; this callback takes its own reference first, so `st` outlives a nested destroy.
    let st: Rc<State> = unsafe {
        Rc::increment_strong_count(data as *const State);
        Rc::from_raw(data as *const State)
    };
    let st = &*st;
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            paint(hwnd, st, None);
            LRESULT(0)
        }
        WM_PRINTCLIENT => {
            paint(hwnd, st, Some(HDC(wparam.0 as *mut std::ffi::c_void)));
            LRESULT(0)
        }
        WM_NCHITTEST => {
            // Only the track itself is clickable; the ring margin around it is the pane's.
            let (x, y) = (lparam.0 as u16 as i16 as i32, (lparam.0 >> 16) as u16 as i16 as i32);
            let mut pt = POINT { x, y };
            let _ = unsafe { ScreenToClient(hwnd, &mut pt) };
            if Geometry::new(dpi(hwnd)).hit_track(pt.x as f32, pt.y as f32) {
                unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
            } else {
                LRESULT(HTTRANSPARENT as isize)
            }
        }
        WM_GETDLGCODE => {
            // Dialog navigation would swallow Enter (default button); ask for it so that
            // Enter toggles like Space does.
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            let m = lparam.0 as *const MSG;
            // SAFETY: for WM_GETDLGCODE `lparam` is null or the MSG being translated.
            if !m.is_null() && unsafe { (*m).message == WM_KEYDOWN && (*m).wParam.0 == usize::from(VK_RETURN.0) } {
                LRESULT(r.0 | DLGC_WANTMESSAGE as isize)
            } else {
                r
            }
        }
        WM_KEYDOWN if wparam.0 == usize::from(VK_RETURN.0) => {
            // Bit 30: the key was already down (auto-repeat), do not flip again.
            if (lparam.0 >> 30) & 1 == 0 {
                unsafe {
                    SendMessageW(hwnd, BM_CLICK, None, None);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !st.hot.replace(true) {
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
            }
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            if !st.gone.get() {
                refresh(hwnd, st);
            }
            r
        }
        WM_MOUSELEAVE => {
            st.hot.set(false);
            // Let the native button clear its own hot state too.
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            if !st.gone.get() {
                refresh(hwnd, st);
            }
            r
        }
        WM_TIMER if wparam.0 == TIMER_ID => {
            step_slide(hwnd, st);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            unsafe {
                st.gone.set(true);
                let _ = KillTimer(Some(hwnd), TIMER_ID);
                let _ = RemoveWindowSubclass(hwnd, Some(proc), SUBCLASS_ID);
                // SAFETY: the subclass is gone: drop its reference (callbacks still on the
                // stack keep their own).
                drop(Rc::from_raw(data as *const State));
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
        }
        _ => {
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            // Anything that can change the picture: the button's own state machine ran
            // (unless that destroyed the switch).
            if !st.gone.get() && matches!(
                msg,
                WM_LBUTTONDOWN
                    | WM_LBUTTONUP
                    | WM_LBUTTONDBLCLK
                    | WM_CAPTURECHANGED
                    | WM_KEYDOWN
                    | WM_KEYUP
                    | WM_SETFOCUS
                    | WM_KILLFOCUS
                    | WM_ENABLE
                    | WM_UPDATEUISTATE
                    | BM_SETCHECK
                    | BM_SETSTATE
                    | BM_CLICK
            ) {
                refresh(hwnd, st);
            }
            r
        }
    }
}
