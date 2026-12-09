//! Composition visual tree for the island.
//!
//! ```text
//! root (ContainerVisual, Scale = DPI factor, so everything below is in DIPs)
//! └── island (ContainerVisual; Offset + Size spring; Clip = rounded-rect geometry)
//!     ├── backdrop (SpriteVisual: host backdrop brush = system acrylic blur,
//!     │             or a solid fill when there is no blur)
//!     ├── tint     (SpriteVisual: preset tint colour)
//!     ├── dim      (SpriteVisual: black, Opacity = glass dim)
//!     ├── content  (ContainerVisual: the island's per-mode content, see island.rs)
//!     ├── rim      (ShapeVisual: the same geometry stroked with a white
//!     │             gradient, brighter at the top)
//!     └── glint    (ShapeVisual: the same stroke with a narrow highlight that
//!                   sweeps across once on expand)
//! overlay (ContainerVisual above the island, unclipped: minimal bubble, privacy dots)
//! ```
//!
//! The children size themselves to the island (`RelativeSizeAdjustment` 1,1),
//! and the island clips them to its rounded rect, so a morph is just springs
//! on the geometry's `Size` / `CornerRadius` and the island's `Offset` / `Size`
//! — all run by DWM, no CPU per frame.

use std::cell::Cell;

use windows::core::{Interface, Result, HSTRING};
use windows::Foundation::TimeSpan;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    AnimationDelayBehavior, CompositionBrush, CompositionLinearGradientBrush, CompositionMappingMode,
    CompositionColorBrush, CompositionRoundedRectangleGeometry, Compositor, ContainerVisual, ShapeVisual,
    SpriteVisual,
};
use windows_numerics::{Vector2, Vector3};

use dyn_style::look::{GLINT, RIM};
use dyn_style::GlassLook;

use crate::motion::{self, Spring};

fn color(r: f32, g: f32, b: f32, a: f32) -> Color {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color { A: c(a), R: c(r), G: c(g), B: c(b) }
}

/// The island's outline: a rounded rect that springs between modes.
pub struct Shape {
    geometry: CompositionRoundedRectangleGeometry,
    island: ContainerVisual,
    compositor: Compositor,
}

impl Shape {
    /// Spring to `size` / `radius` at `offset` (top-left, DIPs inside the
    /// panel). Interruptible: each channel starts from its on-screen value.
    pub fn set(&self, size: Vector2, radius: f32, offset: Vector2, spring: Spring) -> Result<()> {
        let r = radius.min(size.X / 2.0).min(size.Y / 2.0).max(0.0);
        let anim = motion::natural_motion(&self.compositor, spring)?;
        let g = &self.geometry;
        let v = &self.island;
        motion::spring_to(g, "Size.X", size.X, &anim)?;
        motion::spring_to(g, "Size.Y", size.Y, &anim)?;
        motion::spring_to(g, "CornerRadius.X", r, &anim)?;
        motion::spring_to(g, "CornerRadius.Y", r, &anim)?;
        motion::spring_to(v, "Size.X", size.X, &anim)?;
        motion::spring_to(v, "Size.Y", size.Y, &anim)?;
        motion::spring_to(v, "Offset.X", offset.X, &anim)?;
        motion::spring_to(v, "Offset.Y", offset.Y, &anim)?;
        Ok(())
    }

    /// Jump to the shape without animating (first layout, DPI change).
    pub fn jump(&self, size: Vector2, radius: f32, offset: Vector2) -> Result<()> {
        let r = radius.min(size.X / 2.0).min(size.Y / 2.0).max(0.0);
        let g = &self.geometry;
        let v = &self.island;
        for p in ["Size.X", "Size.Y", "CornerRadius.X", "CornerRadius.Y"] {
            motion::stop(g, p)?;
        }
        for p in ["Size.X", "Size.Y", "Offset.X", "Offset.Y"] {
            motion::stop(v, p)?;
        }
        g.SetSize(size)?;
        g.SetCornerRadius(Vector2 { X: r, Y: r })?;
        v.SetSize(size)?;
        v.SetOffset(Vector3 { X: offset.X, Y: offset.Y, Z: 0.0 })?;
        Ok(())
    }
}

/// Is a blurred backdrop available right now? No when the user turned
/// transparency effects off, or Energy Saver is on (Windows drops blur then).
pub fn translucency_allowed() -> bool {
    unsafe {
        let mut value: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        let err = RegGetValueW(
            HKEY_CURRENT_USER,
            windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            windows::core::w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        );
        let transparency = err.is_err() || value != 0;
        let mut power = SYSTEM_POWER_STATUS::default();
        let saver = GetSystemPowerStatus(&mut power).is_ok() && power.SystemStatusFlag == 1;
        transparency && !saver
    }
}

/// The composition side of the island window.
///
/// Field order is drop order: visuals and brushes first, then the window
/// target, then the compositor.
pub struct Glass {
    pub shape: Shape,
    /// Island content goes here (between the dim layer and the rim).
    pub content: ContainerVisual,
    /// Above the island, not clipped by it (bubble, privacy dots).
    pub overlay: ContainerVisual,
    glint: ShapeVisual,
    glint_brush: CompositionLinearGradientBrush,
    rim: ShapeVisual,
    backdrop: SpriteVisual,
    tint: SpriteVisual,
    tint_brush: CompositionColorBrush,
    dim: SpriteVisual,
    host: Option<CompositionBrush>,
    solid: CompositionBrush,
    root: ContainerVisual,
    /// Material currently shown (`None` before the first `set_translucent`).
    translucent: Cell<Option<bool>>,
    _target: DesktopWindowTarget,
    _compositor: Compositor,
}

impl Glass {
    pub fn new(hwnd: HWND, look: &GlassLook) -> Result<Glass> {
        let compositor = Compositor::new()?;
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, true)? };

        let root = compositor.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        target.SetRoot(&root)?;

        let geometry = compositor.CreateRoundedRectangleGeometry()?;
        let island = compositor.CreateContainerVisual()?;
        island.SetClip(&compositor.CreateGeometricClipWithGeometry(&geometry)?)?;
        root.Children()?.InsertAtTop(&island)?;

        let fill = |brush: &CompositionBrush| -> Result<SpriteVisual> {
            let s = compositor.CreateSpriteVisual()?;
            s.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
            s.SetBrush(brush)?;
            island.Children()?.InsertAtTop(&s)?;
            Ok(s)
        };

        let host: Option<CompositionBrush> = compositor.CreateHostBackdropBrush().ok().and_then(|b| b.cast().ok());
        let (sr, sg, sb) = dyn_style::look::SOLID_FALLBACK;
        let solid: CompositionBrush = compositor.CreateColorBrushWithColor(color(sr, sg, sb, 1.0))?.cast()?;
        let backdrop = fill(host.as_ref().unwrap_or(&solid))?;

        let (tr, tg, tb, ta) = look.tint;
        let tint_brush = compositor.CreateColorBrushWithColor(color(tr, tg, tb, ta))?;
        let tint = fill(&tint_brush.cast()?)?;
        let dim = fill(&compositor.CreateColorBrushWithColor(color(0.0, 0.0, 0.0, 1.0))?.cast()?)?;
        dim.SetOpacity(look.dim.clamp(0.0, 1.0))?;

        let content = compositor.CreateContainerVisual()?;
        content.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        island.Children()?.InsertAtTop(&content)?;

        // Rim (after app/src/island.rs `Rim`): hairline edge light, bright top
        // edge fading down the sides, faint bottom lip. The stroke is 2 DIPs
        // centred on the outline; the island clip keeps the inner 1 DIP.
        let rim: ShapeVisual = compositor.CreateShapeVisual()?;
        rim.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let gradient = compositor.CreateLinearGradientBrush()?;
        gradient.SetStartPoint(Vector2 { X: 0.5, Y: 0.0 })?;
        gradient.SetEndPoint(Vector2 { X: 0.5, Y: 1.0 })?;
        for (offset, alpha) in RIM.stops {
            let stop = compositor.CreateColorGradientStopWithOffsetAndColor(offset as f32, color(1.0, 1.0, 1.0, alpha as f32))?;
            gradient.ColorStops()?.Append(&stop)?;
        }
        let stroke = compositor.CreateSpriteShapeWithGeometry(&geometry)?;
        stroke.SetStrokeBrush(&gradient)?;
        stroke.SetStrokeThickness(2.0)?;
        rim.Shapes()?.Append(&stroke)?;
        rim.SetOpacity(look.rim_intensity.clamp(0.0, 1.0))?;
        rim.SetIsVisible(look.rim_light)?;
        island.Children()?.InsertAtTop(&rim)?;

        // Glint (after the macOS `Rim::sweep`): the same hairline stroke,
        // painted with a narrow white band (absolute gradient, transparent
        // outside it) whose brush offset sweeps across; the visual fades
        // 0 → 1 → 0 meanwhile.
        let glint: ShapeVisual = compositor.CreateShapeVisual()?;
        glint.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let glint_brush = compositor.CreateLinearGradientBrush()?;
        glint_brush.SetMappingMode(CompositionMappingMode::Absolute)?;
        for (offset, alpha) in [(0.0, 0.0), (0.5, GLINT.peak as f32), (1.0, 0.0)] {
            let stop = compositor.CreateColorGradientStopWithOffsetAndColor(offset, color(1.0, 1.0, 1.0, alpha))?;
            glint_brush.ColorStops()?.Append(&stop)?;
        }
        let glint_stroke = compositor.CreateSpriteShapeWithGeometry(&geometry)?;
        glint_stroke.SetStrokeBrush(&glint_brush)?;
        glint_stroke.SetStrokeThickness(2.0)?;
        glint.Shapes()?.Append(&glint_stroke)?;
        glint.SetOpacity(0.0)?;
        island.Children()?.InsertAtTop(&glint)?;

        let overlay = compositor.CreateContainerVisual()?;
        overlay.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        root.Children()?.InsertAtTop(&overlay)?;

        let glass = Glass {
            shape: Shape { geometry, island, compositor: compositor.clone() },
            content,
            overlay,
            glint,
            glint_brush,
            rim,
            backdrop,
            tint,
            tint_brush,
            dim,
            host,
            solid,
            root,
            translucent: Cell::new(None),
            _target: target,
            _compositor: compositor,
        };
        glass.set_translucent(translucency_allowed())?;
        Ok(glass)
    }

    /// DIP → pixel factor of the window's monitor.
    pub fn set_scale(&self, scale: f32) -> Result<()> {
        self.root.SetScale(Vector3 { X: scale, Y: scale, Z: 1.0 })
    }

    /// The whole visual tree (island and overlay), e.g. to fade everything out.
    pub fn root(&self) -> &ContainerVisual {
        &self.root
    }

    pub fn compositor(&self) -> &Compositor {
        &self._compositor
    }

    /// The rim's edge light is on (the glint rides on it).
    pub fn rim_on(&self) -> bool {
        self.rim.IsVisible().unwrap_or(false)
    }

    /// Sweep the glint across an island `width` DIPs wide, once (macOS
    /// `Rim::sweep`: a band `max(35 %, 60)` wide, 0.9 s ease-in-out after
    /// 0.12 s, fading in and out).
    pub fn sweep(&self, width: f32) -> Result<()> {
        let c = &self._compositor;
        let band = (width * GLINT.band_ratio as f32).max(GLINT.band_min as f32);
        let b = &self.glint_brush;
        b.SetStartPoint(Vector2 { X: 0.0, Y: 0.0 })?;
        b.SetEndPoint(Vector2 { X: band, Y: 0.0 })?;
        let delay = TimeSpan { Duration: (GLINT.delay * 1e7).round() as i64 }; // 0.12 s
        let duration = TimeSpan { Duration: (GLINT.duration * 1e7).round() as i64 }; // 0.9 s
        let ease = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.42, Y: 0.0 }, Vector2 { X: 0.58, Y: 1.0 })?;
        let travel = c.CreateScalarKeyFrameAnimation()?;
        travel.InsertKeyFrame(0.0, -band)?;
        travel.InsertKeyFrameWithEasingFunction(1.0, width, &ease)?;
        travel.SetDuration(duration)?;
        travel.SetDelayTime(delay)?;
        travel.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
        b.StartAnimation(&HSTRING::from("Offset.X"), &travel)?;
        let fade = c.CreateScalarKeyFrameAnimation()?;
        fade.InsertKeyFrame(0.0, 0.0)?;
        fade.InsertKeyFrame(0.5, 1.0)?;
        fade.InsertKeyFrame(1.0, 0.0)?;
        fade.SetDuration(duration)?;
        fade.SetDelayTime(delay)?;
        fade.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
        self.glint.StartAnimation(&HSTRING::from("Opacity"), &fade)?;
        Ok(())
    }

    /// New glass settings (preset tint, dim, rim light). The glint is read
    /// by the island when it expands.
    pub fn set_look(&self, look: &GlassLook) -> Result<()> {
        let (r, g, b, a) = look.tint;
        self.tint_brush.SetColor(color(r, g, b, a))?;
        self.dim.SetOpacity(look.dim.clamp(0.0, 1.0))?;
        self.rim.SetOpacity(look.rim_intensity.clamp(0.0, 1.0))?;
        self.rim.SetIsVisible(look.rim_light)
    }

    /// Blurred glass + tint + dim, or (no blur available) a solid pill.
    pub fn set_translucent(&self, on: bool) -> Result<()> {
        let glass = on && self.host.is_some();
        if self.translucent.replace(Some(glass)) == Some(glass) {
            return Ok(());
        }
        let brush = if glass { self.host.as_ref().unwrap_or(&self.solid) } else { &self.solid };
        self.backdrop.SetBrush(brush)?;
        self.tint.SetIsVisible(glass)?;
        self.dim.SetIsVisible(glass)?;
        Ok(())
    }
}
