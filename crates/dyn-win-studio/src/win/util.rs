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

/// Scale a 96-dpi value to `dpi`, rounding.
pub fn scale(v: i32, dpi: u32) -> i32 {
    ((i64::from(v) * i64::from(dpi) + if v >= 0 { 48 } else { -48 }) / 96) as i32
}



pub fn make_lparam(lo: i32, hi: i32) -> LPARAM {
    LPARAM(((hi as u32 as usize) << 16 | (lo as u32 as usize & 0xFFFF)) as isize)
}

pub fn send(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> LRESULT {
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam))) }
}

/// Integer rectangle (x, y, width, height).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RectI {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl RectI {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> RectI {
        RectI { x, y, w, h }
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn to_rect(self) -> RECT {
        RECT { left: self.x, top: self.y, right: self.right(), bottom: self.bottom() }
    }

    pub fn offset(self, dx: i32, dy: i32) -> RectI {
        RectI { x: self.x + dx, y: self.y + dy, ..self }
    }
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
            let mut buf: Vec<u16> = text.encode_utf16().collect();
            let mut rc = RECT { left: 0, top: 0, right: wrap_w.unwrap_or(0), bottom: 0 };
            let flags = match wrap_w {
                Some(_) => DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_LEFT,
                None => DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX | DT_LEFT,
            };
            DrawTextW(hdc, &mut buf, &mut rc, flags);
            SelectObject(hdc, old);
            let _ = DeleteDC(hdc);
            (rc.right - rc.left, rc.bottom - rc.top)
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for f in [self.body, self.semibold, self.small, self.header, self.hero, self.nav, self.nav_small] {
            unsafe {
                let _ = DeleteObject(f.into());
            }
        }
    }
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
