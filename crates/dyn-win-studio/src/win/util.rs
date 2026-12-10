//! Small Win32 helpers: strings, DPI scaling, colours, fonts, rectangles.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

/// NUL-terminated UTF-16.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

/// `0xAARRGGBB` for GDI+.
pub const fn argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
    (a as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32
}

pub use crate::layout::{scale, RectI};

pub fn make_lparam(lo: i32, hi: i32) -> LPARAM {
    LPARAM(((hi as u32 as usize) << 16 | (lo as u32 as usize & 0xFFFF)) as isize)
}

pub fn send(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> LRESULT {
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam))) }
}

// ------------------------------------------------------------------ palette

/// Dark theme colours (Windows 11 dark: layer / card / text ramps).
pub mod pal {
    use super::{rgb, COLORREF};

    pub const PANE_BG: COLORREF = rgb(0x20, 0x20, 0x20);
    pub const CARD: COLORREF = rgb(0x2B, 0x2B, 0x2B);
    pub const TEXT: COLORREF = rgb(0xF4, 0xF4, 0xF4);
    pub const TEXT_SECONDARY: COLORREF = rgb(0xB0, 0xB0, 0xB0);
    pub const TEXT_DISABLED: COLORREF = rgb(0x6A, 0x6A, 0x6A);
    /// Added to the Mica backdrop (glass areas are additive in GDI).
    pub const NAV_SELECTED: COLORREF = rgb(0x26, 0x26, 0x26);
    pub const NAV_TEXT: COLORREF = rgb(0xFF, 0xFF, 0xFF);
    pub const NAV_TEXT_DIM: COLORREF = rgb(0xB8, 0xB8, 0xB8);
    /// The search field's box on the glass strip, and its edge.
    pub const SEARCH_BG: COLORREF = rgb(0x2D, 0x2D, 0x2D);
    pub const SEARCH_EDGE: COLORREF = rgb(0x45, 0x45, 0x45);
}

// ------------------------------------------------------------------ fonts

/// Every font the window uses at one DPI. Deleted on drop.
pub struct Fonts {
    pub body: HFONT,
    pub semibold: HFONT,
    pub small: HFONT,
    pub header: HFONT,
    pub hero: HFONT,
    /// Grayscale-antialiased fonts for the glass sidebar (ClearType is wrong on glass).
    pub nav: HFONT,
    pub nav_small: HFONT,
    /// Glyphs (the setup's feature list): Segoe Fluent Icons, else Segoe MDL2 Assets.
    pub icon: HFONT,
}

fn face_available(face: &str) -> bool {
    unsafe {
        let hdc = CreateCompatibleDC(None);
        let font = make_font(face, 14, FW_NORMAL.0 as i32, 96, CLEARTYPE_QUALITY);
        let old = SelectObject(hdc, font.into());
        let mut buf = [0u16; 64];
        let n = GetTextFaceW(hdc, Some(&mut buf)) as usize;
        let got = String::from_utf16_lossy(&buf[..n.saturating_sub(1).min(buf.len())]);
        SelectObject(hdc, old);
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(hdc);
        got.eq_ignore_ascii_case(face)
    }
}

/// "Segoe UI Variable Text" on Windows 11, "Segoe UI" if it is missing.
pub fn text_face() -> &'static str {
    use std::sync::OnceLock;
    static FACE: OnceLock<&'static str> = OnceLock::new();
    FACE.get_or_init(|| if face_available("Segoe UI Variable Text") { "Segoe UI Variable Text" } else { "Segoe UI" })
}

/// "Segoe Fluent Icons" on Windows 11, "Segoe MDL2 Assets" on Windows 10 (same code points).
pub fn icon_face() -> &'static str {
    use std::sync::OnceLock;
    static FACE: OnceLock<&'static str> = OnceLock::new();
    FACE.get_or_init(|| if face_available("Segoe Fluent Icons") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" })
}

/// "Segoe UI Variable Display" for big text.
pub fn display_face() -> &'static str {
    use std::sync::OnceLock;
    static FACE: OnceLock<&'static str> = OnceLock::new();
    FACE.get_or_init(|| if face_available("Segoe UI Variable Display") { "Segoe UI Variable Display" } else { text_face() })
}

fn make_font(face: &str, px96: i32, weight: i32, dpi: u32, quality: FONT_QUALITY) -> HFONT {
    let name = wide(face);
    unsafe {
        CreateFontW(
            -scale(px96, dpi),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            quality,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            PCWSTR(name.as_ptr()),
        )
    }
}

impl Fonts {
    pub fn new(dpi: u32) -> Fonts {
        let text = text_face();
        let display = display_face();
        let w = |v: u32| v as i32;
        Fonts {
            body: make_font(text, 14, w(400), dpi, CLEARTYPE_QUALITY),
            semibold: make_font(text, 14, w(600), dpi, CLEARTYPE_QUALITY),
            small: make_font(text, 12, w(400), dpi, CLEARTYPE_QUALITY),
            header: make_font(display, 28, w(600), dpi, CLEARTYPE_QUALITY),
            hero: make_font(display, 24, w(600), dpi, CLEARTYPE_QUALITY),
            nav: make_font(text, 14, w(400), dpi, ANTIALIASED_QUALITY),
            nav_small: make_font(text, 12, w(400), dpi, ANTIALIASED_QUALITY),
            icon: make_font(icon_face(), 20, w(400), dpi, ANTIALIASED_QUALITY),
        }
    }

    /// Height of one line of `font`, in pixels.
    pub fn line_height(&self, font: HFONT) -> i32 {
        unsafe {
            let hdc = CreateCompatibleDC(None);
            let old = SelectObject(hdc, font.into());
            let mut tm = TEXTMETRICW::default();
            let _ = GetTextMetricsW(hdc, &mut tm);
            SelectObject(hdc, old);
            let _ = DeleteDC(hdc);
            tm.tmHeight + tm.tmExternalLeading
        }
    }

    /// Size of `text` set in `font`; wrapped to `wrap_w` pixels when given.
    pub fn measure(&self, font: HFONT, text: &str, wrap_w: Option<i32>) -> (i32, i32) {
        unsafe {
            let hdc = CreateCompatibleDC(None);
            let old = SelectObject(hdc, font.into());
            // NUL-terminated, then passed without it: an empty text must still hand
            // DrawTextW a real buffer (an empty Vec's pointer is dangling, and user32
            // reads it: the About page crashed while the update line was still "").
            let mut buf: Vec<u16> = text.encode_utf16().chain([0]).collect();
            let n = buf.len() - 1;
            let mut rc = RECT { left: 0, top: 0, right: wrap_w.unwrap_or(0), bottom: 0 };
            let flags = match wrap_w {
                Some(_) => DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_LEFT,
                None => DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX | DT_LEFT,
            };
            DrawTextW(hdc, &mut buf[..n], &mut rc, flags);
            SelectObject(hdc, old);
            let _ = DeleteDC(hdc);
            (rc.right - rc.left, rc.bottom - rc.top)
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for f in [self.body, self.semibold, self.small, self.header, self.hero, self.nav, self.nav_small, self.icon] {
            unsafe {
                let _ = DeleteObject(f.into());
            }
        }
    }
}

// ------------------------------------------------------------------ accent

thread_local! {
    /// The app's own accent (`config.accent`), `0xRRGGBB`; `None` for album art.
    static APP_ACCENT: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

/// Record the app's accent (on every settings sync).
pub fn set_app_accent(rgb: Option<u32>) {
    APP_ACCENT.with(|a| a.set(rgb));
}

pub fn app_accent() -> Option<u32> {
    APP_ACCENT.with(|a| a.get())
}

/// The accent the switches and sliders paint with, `0xRRGGBB`: the system's, or the app's
/// when the system's is a grey (`switch::effective_accent`).
pub fn accent() -> u32 {
    let (mut c, mut opaque) = (0u32, windows::core::BOOL(0));
    let system = match unsafe { windows::Win32::Graphics::Dwm::DwmGetColorizationColor(&mut c, &mut opaque) } {
        Ok(()) => crate::switch::from_colorization(c),
        Err(_) => crate::switch::FALLBACK_ACCENT,
    };
    crate::switch::effective_accent(system, APP_ACCENT.with(|a| a.get()))
}

/// Solid brush for a COLORREF; the caller deletes it.
pub fn solid_brush(c: COLORREF) -> HBRUSH {
    unsafe { CreateSolidBrush(c) }
}

// ------------------------------------------------------------------ DPI context

/// Restores the thread's DPI awareness context when dropped.
pub struct DpiScope(DPI_AWARENESS_CONTEXT);

impl Drop for DpiScope {
    fn drop(&mut self) {
        unsafe {
            SetThreadDpiAwarenessContext(self.0);
        }
    }
}

/// Make windows created while the guard lives per-monitor-v2 aware, even if the host
/// process is not (the Studio scales itself).
pub fn pmv2_scope() -> DpiScope {
    DpiScope(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
}
