//! Windows 11 push buttons, drop-down boxes and sliders: native `BUTTON`, `COMBOBOX`
//! (`CBS_DROPDOWNLIST`) and trackbar controls, subclassed so `WM_PAINT` draws the rounded
//! Windows 11 look instead of the square classic one (`crate::controls` has the colours and
//! the slider geometry). As with [`super::toggle`], everything else stays the system's:
//! keyboard, focus, notifications, the drop-down list and accessibility.
//!
//! Hover is tracked with `TrackMouseEvent`; a slider repaints whole when its position
//! changes (the native control would only repaint the thumb, leaving the accent fill
//! behind). Nothing runs between events.

use std::cell::Cell;
use std::rc::Rc;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::{TBM_GETCHANNELRECT, TBM_GETTHUMBRECT, TBM_SETPOS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, GetFocus, IsWindowEnabled, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::gfx::Gfx;
use super::util::{pal, rgb, solid_brush};
use crate::controls::{self as look, ButtonColors};
use crate::switch::Interaction;

const SUBCLASS_ID: usize = 0x5743_544C; // "WCTL"
const TBM_GETPOS: u32 = 0x0400;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Button,
    /// The accent button (the setup's Continue).
    Primary,
    /// A text button (the setup's Skip).
    Subtle,
    Combo,
    Slider,
}

struct State {
    kind: Kind,
    hot: Cell<bool>,
    /// Slider: the position last painted (a change repaints the whole control).
    pos: Cell<isize>,
    /// `WM_NCDESTROY` ran (inside a nested dispatch, say a page rebuild from a
    /// confirmation dialog): the window is gone, touch nothing after the default call.
    gone: Cell<bool>,
}

/// Paint a push button as a Windows 11 button.
pub fn button(hwnd: HWND) {
    attach(hwnd, Kind::Button);
}

/// Paint a push button as the Windows 11 accent button (the one primary action).
pub fn primary_button(hwnd: HWND) {
    attach(hwnd, Kind::Primary);
}

/// Paint a push button as a text button (no box until hovered).
pub fn subtle_button(hwnd: HWND) {
    attach(hwnd, Kind::Subtle);
}

/// Paint a drop-down list combo box as a Windows 11 drop-down box.
pub fn combo(hwnd: HWND) {
    attach(hwnd, Kind::Combo);
}

/// Paint a horizontal trackbar as a Windows 11 slider in the accent colour.
pub fn slider(hwnd: HWND) {
    attach(hwnd, Kind::Slider);
}

fn attach(hwnd: HWND, kind: Kind) {
    // The subclass owns one reference; each callback holds another while it runs, so a
    // nested destroy cannot free the state under a callback still on the stack.
    let state = Rc::into_raw(Rc::new(State { kind, hot: Cell::new(false), pos: Cell::new(isize::MIN), gone: Cell::new(false) }));
    let ok = unsafe { SetWindowSubclass(hwnd, Some(proc), SUBCLASS_ID, state as usize) };
    if !ok.as_bool() {
        // SAFETY: the subclass did not take the pointer.
        drop(unsafe { Rc::from_raw(state) });
    }
}

fn scale(hwnd: HWND) -> f32 {
    unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0
}

fn enabled(hwnd: HWND) -> bool {
    unsafe { IsWindowEnabled(hwnd) }.as_bool()
}

fn focused(hwnd: HWND) -> bool {
    unsafe { GetFocus() == hwnd && SendMessageW(hwnd, WM_QUERYUISTATE, None, None).0 as u32 & UISF_HIDEFOCUS == 0 }
}

fn invalidate(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn interaction(hwnd: HWND, st: &State) -> Interaction {
    if !enabled(hwnd) {
        return Interaction::Rest;
    }
    let pressed = match st.kind {
        Kind::Button | Kind::Primary | Kind::Subtle => unsafe { SendMessageW(hwnd, BM_GETSTATE, None, None) }.0 as u32 & BST_PUSHED != 0,
        Kind::Combo => unsafe { SendMessageW(hwnd, CB_GETDROPPEDSTATE, None, None) }.0 != 0,
        Kind::Slider => (unsafe { GetCapture() }) == hwnd,
    };
    if pressed {
        Interaction::Pressed
    } else if st.hot.get() {
        Interaction::Hover
    } else {
        Interaction::Rest
    }
}

fn window_text(hwnd: HWND) -> Vec<u16> {
    unsafe {
        let n = GetWindowTextLengthW(hwnd).max(0) as usize;
        let mut buf = vec![0u16; n + 1];
        let got = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
        buf.truncate(got);
        buf
    }
}

/// The combo box's shown item.
fn combo_text(hwnd: HWND) -> Vec<u16> {
    unsafe {
        let i = SendMessageW(hwnd, CB_GETCURSEL, None, None).0;
        if i < 0 {
            return Vec::new();
        }
        let n = SendMessageW(hwnd, CB_GETLBTEXTLEN, Some(WPARAM(i as usize)), None).0.max(0) as usize;
        let mut buf = vec![0u16; n + 1];
        let got = SendMessageW(hwnd, CB_GETLBTEXT, Some(WPARAM(i as usize)), Some(LPARAM(buf.as_mut_ptr() as isize))).0.max(0) as usize;
        buf.truncate(got.min(n));
        buf
    }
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
        let card = solid_brush(pal::CARD);
        FillRect(mem, &RECT { left: 0, top: 0, right: w, bottom: h }, card);
        let _ = DeleteObject(card.into());
        match st.kind {
            Kind::Button | Kind::Primary | Kind::Subtle => draw_box(hwnd, st, mem, w, h, &window_text(hwnd), false),
            Kind::Combo => draw_box(hwnd, st, mem, w, h, &combo_text(hwnd), true),
            Kind::Slider => draw_slider(hwnd, st, mem),
        }
        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        if given.is_none() {
            let _ = EndPaint(hwnd, &ps);
        }
    }
}

/// A button or drop-down box: rounded fill and outline, the text (centred, or leading
/// with a chevron at the end for a drop-down box), the focus ring.
fn draw_box(hwnd: HWND, st: &State, hdc: HDC, w: i32, h: i32, text: &[u16], combo: bool) {
    let s = scale(hwnd);
    let on = enabled(hwnd);
    let state = interaction(hwnd, st);
    let ButtonColors { fill, stroke, text: ink } = match st.kind {
        Kind::Primary => look::primary_colors(on, state, super::util::accent()),
        Kind::Subtle => look::subtle_colors(on, state),
        _ => look::button_colors(on, state),
    };
    let r = look::CORNER * s;
    let (wf, hf) = (w as f32, h as f32);
    {
        let Some(g) = Gfx::new(hdc) else { return };
        g.fill_round_rect(0.5, 0.5, wf - 1.0, hf - 1.0, r, fill);
        if focused(hwnd) {
            g.stroke_round_rect(0.0, 0.0, wf, hf, r + s, 2.0 * s, 0xFF_FF_FF_FF);
        } else {
            g.stroke_round_rect(0.0, 0.0, wf, hf, r, s.max(1.0), stroke);
        }
        if combo {
            let c = look::CHEVRON * s;
            let cx = wf - look::COMBO_PAD * s - c / 2.0;
            let cy = hf / 2.0;
            let argb = 0xFF00_0000 | if on { 0xC5_C5_C5 } else { 0x6A_6A_6A };
            g.stroke_lines(&[(cx - c / 2.0, cy - c / 4.0), (cx, cy + c / 4.0), (cx + c / 2.0, cy - c / 4.0)], 1.2 * s, argb);
        }
    }
    unsafe {
        let font = HFONT(SendMessageW(hwnd, WM_GETFONT, None, None).0 as *mut core::ffi::c_void);
        let old = (!font.is_invalid()).then(|| SelectObject(hdc, font.into()));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, rgb((ink >> 16) as u8, (ink >> 8) as u8, ink as u8));
        let pad = (look::COMBO_PAD * s) as i32;
        let (mut rc, flags) = if combo {
            (RECT { left: pad, top: 0, right: w - pad - ((look::CHEVRON + 8.0) * s) as i32, bottom: h }, DT_LEFT)
        } else {
            (RECT { left: pad / 2, top: 0, right: w - pad / 2, bottom: h }, DT_CENTER)
        };
        // Nothing to draw for an empty text (and DrawTextW must not get an empty
        // Vec's dangling pointer).
        let mut t = text.to_vec();
        if !t.is_empty() {
            DrawTextW(hdc, &mut t, &mut rc, flags | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | if combo { DT_NOPREFIX } else { DRAW_TEXT_FORMAT(0) });
        }
        if let Some(o) = old {
            SelectObject(hdc, o);
        }
    }
}

fn draw_slider(hwnd: HWND, st: &State, hdc: HDC) {
    let s = scale(hwnd);
    let mut ch = RECT::default();
    let mut th = RECT::default();
    let pos = unsafe {
        SendMessageW(hwnd, TBM_GETCHANNELRECT, None, Some(LPARAM(&mut ch as *mut RECT as isize)));
        SendMessageW(hwnd, TBM_GETTHUMBRECT, None, Some(LPARAM(&mut th as *mut RECT as isize)));
        SendMessageW(hwnd, TBM_GETPOS, None, None).0
    };
    st.pos.set(pos);
    let thumb_w = (th.right - th.left) as f32;
    let cx = (th.left + th.right) as f32 / 2.0;
    let cy = (th.top + th.bottom) as f32 / 2.0;
    let on = enabled(hwnd);
    let p = look::slider_parts(ch.left as f32 + thumb_w / 2.0, ch.right as f32 - thumb_w / 2.0, cx, cy, s, interaction(hwnd, st));
    let (rail, fill, disc, outline, dot) = look::slider_colors(on, super::util::accent());
    let Some(g) = Gfx::new(hdc) else { return };
    let (x, y, w, h) = p.rail;
    g.fill_round_rect(x, y, w, h, h / 2.0, rail);
    if p.fill_w > 0.0 {
        g.fill_round_rect(x, y, p.fill_w + h / 2.0, h, h / 2.0, fill);
    }
    let (tx, ty, d) = p.thumb;
    g.fill_ellipse(tx - d / 2.0, ty - d / 2.0, d, d, disc);
    g.stroke_ellipse(tx - d / 2.0, ty - d / 2.0, d, d, s.max(1.0), outline);
    g.fill_ellipse(tx - p.dot / 2.0, ty - p.dot / 2.0, p.dot, p.dot, dot);
    if focused(hwnd) {
        let f = d + 4.0 * s;
        g.stroke_ellipse(tx - f / 2.0, ty - f / 2.0, f, f, 2.0 * s, 0xFF_FF_FF_FF);
    }
}

// ------------------------------------------------------------------ subclass procedure

/// Over the slider's thumb (the only part that grows under the pointer).
fn over_thumb(hwnd: HWND, lparam: LPARAM) -> bool {
    let mut th = RECT::default();
    unsafe { SendMessageW(hwnd, TBM_GETTHUMBRECT, None, Some(LPARAM(&mut th as *mut RECT as isize))) };
    let (x, y) = (lparam.0 as u16 as i16 as i32, (lparam.0 >> 16) as u16 as i16 as i32);
    let r = look::THUMB * scale(hwnd) / 2.0;
    let (cx, cy) = ((th.left + th.right) as f32 / 2.0, (th.top + th.bottom) as f32 / 2.0);
    (x as f32 - cx).hypot(y as f32 - cy) <= r
}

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
            paint(hwnd, st, Some(HDC(wparam.0 as *mut core::ffi::c_void)));
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let hot = st.kind != Kind::Slider || over_thumb(hwnd, lparam);
            if !st.hot.get() {
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
            }
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            if st.gone.get() {
                return r;
            }
            if st.hot.replace(hot) != hot {
                invalidate(hwnd);
            }
            after(hwnd, st);
            r
        }
        WM_MOUSELEAVE => {
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            if !st.gone.get() && st.hot.replace(false) {
                invalidate(hwnd);
            }
            r
        }
        WM_NCDESTROY => unsafe {
            st.gone.set(true);
            let _ = RemoveWindowSubclass(hwnd, Some(proc), SUBCLASS_ID);
            // SAFETY: the subclass is gone: drop its reference (callbacks still on the
            // stack keep their own).
            drop(Rc::from_raw(data as *const State));
            DefSubclassProc(hwnd, msg, wparam, lparam)
        },
        _ => {
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            if st.gone.get() {
                return r;
            }
            if matches!(
                msg,
                WM_LBUTTONDOWN | WM_LBUTTONUP | WM_CAPTURECHANGED | WM_KEYDOWN | WM_KEYUP | WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE | WM_UPDATEUISTATE | WM_SETTEXT
            ) || (st.kind == Kind::Combo && matches!(msg, CB_SETCURSEL | CB_SHOWDROPDOWN))
                || (st.kind == Kind::Slider && msg == TBM_SETPOS)
            {
                invalidate_for(hwnd, st, msg);
            }
            r
        }
    }
}

/// A message that may change the picture went through: buttons and boxes repaint;
/// a slider repaints only when its position moved (or its state changed).
fn invalidate_for(hwnd: HWND, st: &State, msg: u32) {
    if st.kind == Kind::Slider && !matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_CAPTURECHANGED | WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE | WM_UPDATEUISTATE) {
        after(hwnd, st);
    } else {
        invalidate(hwnd);
    }
}

/// Slider: repaint everything if the position moved since the last picture.
fn after(hwnd: HWND, st: &State) {
    if st.kind == Kind::Slider {
        let pos = unsafe { SendMessageW(hwnd, TBM_GETPOS, None, None) }.0;
        if st.pos.get() != pos {
            invalidate(hwnd);
        }
    }
}
