//! Anti-aliased shapes (rounded cards, swatches, the glass preview) via GDI+.
//!
//! GDI+ is started with the window and shut down with it, so a closed Studio
//! holds no GDI+ state.

use std::ptr::null_mut;

use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::Graphics::GdiPlus::*;

/// RAII GDI+ session.
pub struct GdiPlus {
    token: usize,
}

impl GdiPlus {
    pub fn start() -> Option<GdiPlus> {
        let input = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
        let mut token = 0usize;
        let status = unsafe { GdiplusStartup(&mut token, &input, null_mut()) };
        (status == Ok).then_some(GdiPlus { token })
    }
}

impl Drop for GdiPlus {
    fn drop(&mut self) {
        unsafe { GdiplusShutdown(self.token) }
    }
}

/// A GDI+ graphics context on a device context.
pub struct Gfx {
    g: *mut GpGraphics,
}

impl Gfx {
    pub fn new(hdc: HDC) -> Option<Gfx> {
        let mut g: *mut GpGraphics = null_mut();
        let status = unsafe { GdipCreateFromHDC(hdc, &mut g) };
        if status != Ok || g.is_null() {
            return None;
        }
        unsafe {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        }
        Some(Gfx { g })
    }

    fn round_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> *mut GpPath {
        let mut path: *mut GpPath = null_mut();
        unsafe {
            GdipCreatePath(FillModeAlternate, &mut path);
            let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
            if r <= 0.01 {
                GdipAddPathLine(path, x, y, x + w, y);
                GdipAddPathLine(path, x + w, y, x + w, y + h);
                GdipAddPathLine(path, x + w, y + h, x, y + h);
            } else {
                let d = r * 2.0;
                GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
                GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
                GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
                GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
            }
            GdipClosePathFigure(path);
        }
        path
    }

    pub fn fill_round_rect(&self, x: f32, y: f32, w: f32, h: f32, r: f32, color: u32) {
        unsafe {
            let path = Self::round_path(x, y, w, h, r);
            let mut brush: *mut GpSolidFill = null_mut();
            GdipCreateSolidFill(color, &mut brush);
            GdipFillPath(self.g, brush.cast(), path);
            GdipDeleteBrush(brush.cast());
            GdipDeletePath(path);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stroke_round_rect(&self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, color: u32) {
        unsafe {
            // Stroke centred on the edge of a rect inset by half the pen width.
            let path = Self::round_path(x + width / 2.0, y + width / 2.0, w - width, h - width, r - width / 2.0);
            let mut pen: *mut GpPen = null_mut();
            GdipCreatePen1(color, width, UnitWorld, &mut pen);
            GdipDrawPath(self.g, pen, path);
            GdipDeletePen(pen);
            GdipDeletePath(path);
        }
    }

    /// Fill a rounded rect with a linear gradient from `from` to `to` (points in device space).
    #[allow(clippy::too_many_arguments)]
    pub fn gradient_round_rect(&self, x: f32, y: f32, w: f32, h: f32, r: f32, from: (f32, f32), to: (f32, f32), stops: &[(f32, u32)]) {
        let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return };
        unsafe {
            let path = Self::round_path(x, y, w, h, r);
            let p1 = PointF { X: from.0, Y: from.1 };
            let p2 = PointF { X: to.0, Y: to.1 };
            let mut brush: *mut GpLineGradient = null_mut();
            GdipCreateLineBrush(&p1, &p2, first.1, last.1, WrapModeTile, &mut brush);
            if stops.len() > 2 {
                let colors: Vec<u32> = stops.iter().map(|s| s.1).collect();
                let pos: Vec<f32> = stops.iter().map(|s| s.0).collect();
                GdipSetLinePresetBlend(brush, colors.as_ptr(), pos.as_ptr(), colors.len() as i32);
            }
            GdipFillPath(self.g, brush.cast(), path);
            GdipDeleteBrush(brush.cast());
            GdipDeletePath(path);
        }
    }

    pub fn fill_ellipse(&self, x: f32, y: f32, w: f32, h: f32, color: u32) {
        unsafe {
            let mut brush: *mut GpSolidFill = null_mut();
            GdipCreateSolidFill(color, &mut brush);
            GdipFillEllipse(self.g, brush.cast(), x, y, w, h);
            GdipDeleteBrush(brush.cast());
        }
    }

    pub fn stroke_ellipse(&self, x: f32, y: f32, w: f32, h: f32, width: f32, color: u32) {
        unsafe {
            let mut pen: *mut GpPen = null_mut();
            GdipCreatePen1(color, width, UnitWorld, &mut pen);
            GdipDrawEllipse(self.g, pen, x + width / 2.0, y + width / 2.0, w - width, h - width);
            GdipDeletePen(pen);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_pie(&self, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32, color: u32) {
        unsafe {
            let mut brush: *mut GpSolidFill = null_mut();
            GdipCreateSolidFill(color, &mut brush);
            GdipFillPie(self.g, brush.cast(), x, y, w, h, start, sweep);
            GdipDeleteBrush(brush.cast());
        }
    }

    /// A polyline with round caps and joins (the drop-down chevron).
    pub fn stroke_lines(&self, points: &[(f32, f32)], width: f32, color: u32) {
        let pts: Vec<PointF> = points.iter().map(|&(x, y)| PointF { X: x, Y: y }).collect();
        unsafe {
            let mut pen: *mut GpPen = null_mut();
            GdipCreatePen1(color, width, UnitWorld, &mut pen);
            GdipSetPenLineCap197819(pen, LineCapRound, LineCapRound, DashCapRound);
            GdipSetPenLineJoin(pen, LineJoinRound);
            GdipDrawLines(self.g, pen, pts.as_ptr(), pts.len() as i32);
            GdipDeletePen(pen);
        }
    }

    pub fn fill_rect(&self, x: f32, y: f32, w: f32, h: f32, color: u32) {
        unsafe {
            let mut brush: *mut GpSolidFill = null_mut();
            GdipCreateSolidFill(color, &mut brush);
            GdipFillRectangle(self.g, brush.cast(), x, y, w, h);
            GdipDeleteBrush(brush.cast());
        }
    }

    /// Clip everything drawn next to a rounded rect.
    pub fn clip_round_rect(&self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        unsafe {
            let path = Self::round_path(x, y, w, h, r);
            GdipSetClipPath(self.g, path, CombineModeReplace);
            GdipDeletePath(path);
        }
    }

    /// Make everything drawn so far visible (before drawing on the same DC with GDI).
    pub fn flush(&self) {
        unsafe {
            GdipFlush(self.g, FlushIntentionFlush);
        }
    }

    pub fn reset_clip(&self) {
        unsafe {
            GdipResetClip(self.g);
        }
    }
}

impl Drop for Gfx {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteGraphics(self.g);
        }
    }
}
