//! The accent picker: a row of colour dots (the eight named accents plus
//! "album art"), keyboard- and mouse-operable, as a small custom control.

use std::sync::Once;

use dyn_settings::config::Accent;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled, SetFocus, VK_DOWN, VK_LEFT, VK_RIGHT, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::gfx::Gfx;
use super::util::{argb, scale, wide};
use crate::layout;

const CLASS: PCWSTR = w!("DynStudioSwatch");
/// `WM_COMMAND` notification code: the user picked another accent.
pub const SWN_CHANGED: u32 = 0x100;

const DOT: i32 = 24;
const GAP: i32 = 6;

fn accents() -> Vec<Accent> {
    Accent::NAMED.iter().copied().chain([Accent::AlbumArt]).collect()
}

/// Dot size and gap in pixels for a control `width` px wide: nominal when it fits, smaller
/// when the row had to squeeze it (see `layout::swatch_metrics`).
fn metrics(width: i32, dpi: u32) -> (i32, i32) {
    layout::swatch_metrics(width, accents().len() as i32, scale(DOT, dpi), scale(GAP, dpi))
}

/// Natural control width at `dpi`.
pub fn width(dpi: u32) -> i32 {
    let n = accents().len() as i32;
    n * scale(DOT, dpi) + (n - 1) * scale(GAP, dpi)
}

fn register() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let hinst = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

/// Create the control (named `name` for assistive technology).
pub fn create(parent: HWND, name: &str) -> HWND {
    register();
    let hinst = unsafe { GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default() };
    let t = wide(name);
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            PCWSTR(t.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0),
            0,
            0,
            10,
            10,
            Some(parent),
            None,
            Some(hinst),
            None,
        )
        .unwrap_or_default()
    }
}

fn index_of(accent: Accent) -> isize {
    accents().iter().position(|a| *a == accent).unwrap_or(0) as isize
}

pub fn set_selected(hwnd: HWND, accent: Accent) {
    let i = index_of(accent);
    unsafe {
        if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != i + 1 {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, i + 1);
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

pub fn selected(hwnd: HWND) -> Accent {
    let i = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } - 1;
    accents().get(i.max(0) as usize).copied().unwrap_or_default()
}

fn notify(hwnd: HWND) {
    unsafe {
        if let Ok(parent) = GetParent(hwnd) {
            let id = GetDlgCtrlID(hwnd) as usize & 0xFFFF;
            SendMessageW(parent, WM_COMMAND, Some(WPARAM(id | (SWN_CHANGED as usize) << 16)), Some(LPARAM(hwnd.0 as isize)));
        }
    }
}

fn choose(hwnd: HWND, i: isize) {
    let n = accents().len() as isize;
    let i = i.clamp(0, n - 1);
    unsafe {
        if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != i + 1 {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, i + 1);
            let _ = InvalidateRect(Some(hwnd), None, false);
            notify(hwnd);
        }
    }
}

fn paint(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let (w, h) = (rc.right, rc.bottom);
        let mem = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, w.max(1), h.max(1));
        let old = SelectObject(mem, bmp.into());
        let bg = CreateSolidBrush(super::util::pal::CARD);
        FillRect(mem, &rc, bg);
        let _ = DeleteObject(bg.into());
        if let Some(gfx) = Gfx::new(mem) {
            let dpi = GetDpiForWindow(hwnd).max(96);
            let (d, gap) = metrics(w, dpi);
            let (d, gap) = (d as f32, gap as f32);
            let inset = d / 6.0;
            let top = (h as f32 - d) / 2.0;
            let sel = GetWindowLongPtrW(hwnd, GWLP_USERDATA) - 1;
            let focused = GetFocus() == hwnd;
            let enabled = IsWindowEnabled(hwnd).as_bool();
            let fade = |a: u8| if enabled { a } else { a / 3 };
            for (i, accent) in accents().into_iter().enumerate() {
                let x = i as f32 * (d + gap);
                let dot = d - 2.0 * inset;
                let color = match accent.rgb() {
                    Some((r, g, b)) => {
                        let c = argb(fade(255), (r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8);
                        g_dot(&gfx, x + inset, top + inset, dot, c);
                        c
                    }
                    None => {
                        // "Album art": a four-colour wheel.
                        let (px, py) = (x + inset, top + inset);
                        for (k, (r, gr, b)) in [(255u8, 69u8, 58u8), (255, 214, 10), (48, 209, 88), (10, 132, 255)].into_iter().enumerate() {
                            gfx.fill_pie(px, py, dot, dot, 270.0 + 90.0 * k as f32, 90.0, argb(fade(255), r, gr, b));
                        }
                        argb(fade(255), 200, 200, 205)
                    }
                };
                if sel == i as isize {
                    gfx.stroke_ellipse(x, top, d, d, 2.0, color);
                    if focused {
                        gfx.stroke_ellipse(x - 2.0, top - 2.0, d + 4.0, d + 4.0, 1.0, argb(255, 255, 255, 255));
                    }
                }
            }
        }
        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        let _ = EndPaint(hwnd, &ps);
    }
}

fn g_dot(g: &Gfx, x: f32, y: f32, d: f32, color: u32) {
    g.fill_ellipse(x, y, d, d, color);
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_GETDLGCODE => LRESULT(DLGC_WANTARROWS as isize),
        WM_LBUTTONDOWN => {
            unsafe {
                let _ = SetFocus(Some(hwnd));
                if !IsWindowEnabled(hwnd).as_bool() {
                    return LRESULT(0);
                }
                let x = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
                let dpi = GetDpiForWindow(hwnd).max(96);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let (d, gap) = metrics(rc.right, dpi);
                choose(hwnd, (x / (d + gap).max(1)) as isize);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let cur = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } - 1;
            let key = wparam.0 as u16;
            if key == VK_LEFT.0 || key == VK_UP.0 {
                choose(hwnd, cur - 1);
            } else if key == VK_RIGHT.0 || key == VK_DOWN.0 {
                choose(hwnd, cur + 1);
            }
            LRESULT(0)
        }
        WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE => {
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
