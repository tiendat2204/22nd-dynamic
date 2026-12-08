//! The Glass page's live preview (a mock island over a colourful wallpaper) and
//! the About page's app icon. Painted by the pane; no controls involved.

use dyn_settings::config::Config;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::*;

use super::gfx::Gfx;
use super::util::{argb, rgb, Fonts, RectI};

fn a8(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Draw the preview into `rc` (device pixels).
pub fn draw(g: &Gfx, hdc: HDC, fonts: &Fonts, cfg: &Config, rc: RectI, dpi: u32) {
    let q = |v: f32| v * dpi as f32 / 96.0;
    let (x, y, w, h) = (rc.x as f32, rc.y as f32, rc.w as f32, rc.h as f32);

    // Wallpaper.
    g.clip_round_rect(x, y, w, h, q(12.0));
    g.gradient_round_rect(
        x,
        y,
        w,
        h,
        0.0,
        (x, y),
        (x + w, y + h),
        &[(0.0, argb(255, 250, 140, 92)), (0.5, argb(255, 196, 77, 158)), (1.0, argb(255, 59, 77, 199))],
    );
    for (bx, by, r, a) in [(0.18f32, 0.30f32, 70.0f32, 0.35f64), (0.78, 0.65, 90.0, 0.25), (0.55, 0.18, 50.0, 0.30)] {
        let r = q(r);
        g.fill_ellipse(x + w * bx - r, y + h * by - r, r * 2.0, r * 2.0, argb(a8(a), 255, 242, 217));
    }
    g.fill_rect(x, y, w, q(22.0), argb(a8(0.18), 255, 255, 255));
    g.reset_clip();

    // The island.
    let (pw, ph) = (q(300.0), q(52.0));
    let (px, py) = (x + ((w - pw) / 2.0).round(), y + q(30.0));
    if cfg.glass.shadow {
        for i in 0..7 {
            let e = i as f32 * q(2.2);
            g.fill_round_rect(px - e, py + q(6.0) - e * 0.6, pw + 2.0 * e, ph + 2.0 * e, ph / 2.0 + e, argb(12, 0, 0, 0));
        }
    }
    g.fill_round_rect(px, py, pw, ph, ph / 2.0, argb(a8(0.16), 255, 255, 255));
    let (tr, tg, tb, ta) = cfg.glass.preset.tint();
    g.fill_round_rect(px, py, pw, ph, ph / 2.0, argb(a8(ta), a8(tr), a8(tg), a8(tb)));
    g.fill_round_rect(px, py, pw, ph, ph / 2.0, argb(a8(cfg.glass.dim * 0.9), 0, 0, 0));
    if cfg.glass.rim_light {
        g.stroke_round_rect(px, py, pw, ph, ph / 2.0, q(1.0).max(1.0), argb(a8(0.12 + 0.6 * cfg.glass.rim_intensity), 255, 255, 255));
    }
    g.gradient_round_rect(
        px + q(10.0),
        py + q(10.0),
        q(32.0),
        q(32.0),
        q(8.0),
        (px + q(10.0), py + q(10.0)),
        (px + q(42.0), py + q(42.0)),
        &[(0.0, argb(255, 252, 92, 133)), (1.0, argb(255, 115, 51, 217))],
    );
    let (ar, ag, ab) = cfg.accent.rgb().unwrap_or((0.99, 0.36, 0.52));
    for (i, bh) in [10.0f32, 18.0, 13.0, 20.0].into_iter().enumerate() {
        let bh = q(bh);
        g.fill_round_rect(
            px + pw - q(46.0) + i as f32 * q(6.0),
            py + ph / 2.0 - bh / 2.0,
            q(3.0),
            bh,
            q(1.5),
            argb(255, a8(ar), a8(ag), a8(ab)),
        );
    }
    g.flush();

    // Text (GDI, ClearType on the opaque pane).
    unsafe {
        let old_mode = SetBkMode(hdc, TRANSPARENT);
        let old_font = SelectObject(hdc, fonts.semibold.into());
        SetTextColor(hdc, rgb(0xF2, 0xF2, 0xF2));
        let mut title: Vec<u16> = "Midnight City".encode_utf16().collect();
        let mut r = RECT { left: (px + q(52.0)) as i32, top: (py + q(8.0)) as i32, right: (px + pw - q(54.0)) as i32, bottom: (py + q(28.0)) as i32 };
        DrawTextW(hdc, &mut title, &mut r, DT_LEFT | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
        SelectObject(hdc, fonts.small.into());
        SetTextColor(hdc, rgb(0xA0, 0xA0, 0xA0));
        let mut artist: Vec<u16> = "M83".encode_utf16().collect();
        let mut r = RECT { left: (px + q(52.0)) as i32, top: (py + q(27.0)) as i32, right: (px + pw - q(54.0)) as i32, bottom: (py + q(45.0)) as i32 };
        DrawTextW(hdc, &mut artist, &mut r, DT_LEFT | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
        SelectObject(hdc, old_font);
        SetBkMode(hdc, windows::Win32::Graphics::Gdi::BACKGROUND_MODE(old_mode as u32));
    }
}

/// The app icon on the About page: a dark tile with a white capsule.
pub fn draw_icon(g: &Gfx, rc: RectI, _dpi: u32) {
    let (x, y, s) = (rc.x as f32, rc.y as f32, rc.w as f32);
    g.gradient_round_rect(
        x,
        y,
        s,
        s,
        s * 0.225,
        (x + s / 2.0, y),
        (x + s / 2.0, y + s),
        &[(0.0, argb(255, 0x38, 0x38, 0x40)), (1.0, argb(255, 0x05, 0x05, 0x08))],
    );
    g.stroke_round_rect(x, y, s, s, s * 0.225, 1.0, argb(60, 255, 255, 255));
    let (cw, ch) = (s * 0.56, s * 0.2);
    g.fill_round_rect(x + (s - cw) / 2.0, y + (s - ch) / 2.0, cw, ch, ch / 2.0, argb(235, 255, 255, 255));
}
