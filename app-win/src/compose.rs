//! Composition visual tree for the island.
//!
//! ```text
//! root (ContainerVisual, Scale = DPI factor, so everything below is in DIPs)
//! ├── shadow (ShapeVisual; Offset springs with the island; faded by
//! │           `glass.shadow`): nested black rounded rects a little larger
//! │           than the island, each springing with it, stacking to a
//! │           Gaussian falloff (`look::SHADOW`; see [`shadow_rings`])
//! └── island (ContainerVisual; Offset + Size spring; Clip = rounded-rect geometry)
//!     ├── backdrop (SpriteVisual: host backdrop brush = system acrylic blur,
//!     │             or a solid fill when there is no blur)
//!     ├── tint     (SpriteVisual: preset tint colour)
//!     ├── dim      (SpriteVisual: black at the glass dim alpha)
//!     ├── content  (ContainerVisual: the island's per-mode content, see island.rs)
//!     ├── rim      (ShapeVisual: the same geometry stroked with a gradient,
//!     │             `look::RIM` stops top → bottom, colour `look::rim_color`)
//!     ├── glint    (ShapeVisual clipped to the top edge: the same stroke with
//!     │             a narrow tilted highlight that sweeps across once on expand
//!     │             and when an activity pops in)
//!     └── outline  (ShapeVisual: the same geometry stroked in a solid system
//!                   colour, only under High Contrast — see `contrast`)
//! overlay (ContainerVisual above the island, unclipped: privacy dots)
//! ```
//!
//! The split bubble and its neck sit in `root` under the island and wear the
//! island's material ([`Glass::add_material`]: the same backdrop, tint and
//! dim brushes), so island, neck and bubble read as one piece of glass.
//!
//! The children size themselves to the island (`RelativeSizeAdjustment` 1,1),
//! and the island clips them to its rounded rect, so a morph is just springs
//! on the geometry's `Size` / `CornerRadius` and the island's `Offset` / `Size`
//! — all run by DWM, no CPU per frame. The shadow rings spring the same
//! channels (grown by their outsets) with the same spring, so the shadow
//! never lags the shape: the spring is linear, a constant outset stays
//! constant. Settings
//! changes (tint, dim, rim on/off and intensity, rim colour, shadow) fade over
//! `timing::RIM_FADE` (`SHADOW.fade` for the shadow) instead of jumping.
//!
//! High Contrast ([`Glass::set_high_contrast`], see `crate::contrast`)
//! overrides the settings without forgetting them: solid black fill, no
//! tint / dim / rim / glint / shadow, the outline on. Switching it off
//! brings the configured look back.

use std::cell::{Cell, RefCell};

use windows::core::{Interface, Result, HSTRING};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    AnimationDelayBehavior, CompositionBrush, CompositionColorBrush, CompositionColorGradientStop,
    CompositionLinearGradientBrush, CompositionMappingMode, CompositionObject, CompositionRoundedRectangleGeometry,
    Compositor, ContainerVisual, ShapeVisual, SpriteVisual,
};
use windows_numerics::{Vector2, Vector3};

use dyn_style::look::{GLINT, HC, RIM, SHADOW};
use dyn_style::{timing, GlassLook};

use crate::motion::{self, Spring};

fn color(r: f32, g: f32, b: f32, a: f32) -> Color {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color { A: c(a), R: c(r), G: c(g), B: c(b) }
}

/// Ease colour `property` of `target` to `to` over `duration`, from the
/// colour it shows now.
fn ease_color(c: &Compositor, target: &impl Interface, property: &str, to: Color, duration: f64) -> Result<()> {
    let a = c.CreateColorKeyFrameAnimation()?;
    a.InsertExpressionKeyFrame(0.0, &HSTRING::from("this.StartingValue"))?;
    a.InsertKeyFrame(1.0, to)?;
    a.SetDuration(motion::secs(duration))?;
    target.cast::<CompositionObject>()?.StartAnimation(&HSTRING::from(property), &a)
}

/// Spring a visual's `Offset` / `Size` channels.
fn spring_frame(v: &impl Interface, size: Vector2, offset: Vector2, anim: &motion::Natural) -> Result<()> {
    motion::spring_to(v, "Size.X", size.X, anim)?;
    motion::spring_to(v, "Size.Y", size.Y, anim)?;
    motion::spring_to(v, "Offset.X", offset.X, anim)?;
    motion::spring_to(v, "Offset.Y", offset.Y, anim)
}

/// Set a visual's `Offset` / `Size` at once (stopping their springs).
fn jump_frame(v: &impl Interface, size: Vector2, offset: Vector2) -> Result<()> {
    motion::rest(v, "Size.X", size.X)?;
    motion::rest(v, "Size.Y", size.Y)?;
    motion::rest(v, "Offset.X", offset.X)?;
    motion::rest(v, "Offset.Y", offset.Y)?;
    let v: windows::UI::Composition::Visual = v.cast()?;
    v.SetSize(size)?;
    v.SetOffset(Vector3 { X: offset.X, Y: offset.Y, Z: 0.0 })
}

/// The island's outline: a rounded rect that springs between modes, and the
/// shadow rings that follow it.
pub struct Shape {
    geometry: CompositionRoundedRectangleGeometry,
    island: ContainerVisual,
    /// Holds the rings; its `Offset` is the island's less `SHADOW_SPREAD`.
    shadow: ShapeVisual,
    /// Ring geometries and their outsets (DIPs), see [`shadow_rings`].
    rings: Vec<(CompositionRoundedRectangleGeometry, f32)>,
    compositor: Compositor,
}

/// Number of rings in the shadow (one per DIP of `SHADOW_SPREAD`).
const SHADOW_RINGS: usize = 12;
/// How far the shadow reaches past the island's edge (DIPs): 3 σ of the
/// Gaussian, σ = `SHADOW.radius` / 2 (Core Animation's `shadowRadius` is
/// about 2 σ).
const SHADOW_SPREAD: f32 = 1.5 * SHADOW.radius as f32;

/// Standard normal CDF (Abramowitz–Stegun 7.1.26, |error| < 1.5e-7).
fn phi(x: f32) -> f32 {
    let z = f64::from(x) / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * z.abs());
    let poly = t * (0.254_829_592 + t * (-0.284_496_736 + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let erf = 1.0 - poly * (-z * z).exp();
    (0.5 * (1.0 + erf.copysign(z))) as f32
}

/// Shadow alpha `d` DIPs outside the edge of a large shape blurred with σ:
/// `SHADOW.opacity` × (1 − Φ(d / σ)) (half the opacity at the edge).
fn glow(d: f32, sigma: f32) -> f32 {
    SHADOW.opacity as f32 * (1.0 - phi(d / sigma))
}

/// The shadow as nested rounded rects: (outset, alpha) per ring, smallest
/// first. A ring is the island's shape grown by its outset; the rings
/// stack (over the band between two outsets, every larger ring covers it),
/// so each alpha is picked for the stack to match [`glow`] at the band's
/// middle: 1 − Π(1 − aⱼ) = glow. Composition has no blur that follows a
/// springing shape under a DPI scale (a `LayerVisual` `DropShadow` is cast
/// and clipped in unscaled pixels: it sat off to the left), so the blur is
/// built from shapes: plain fills, no seams between rings.
fn shadow_rings() -> Vec<(f32, f32)> {
    let sigma = SHADOW.radius as f32 / 2.0;
    let step = SHADOW_SPREAD / SHADOW_RINGS as f32;
    let target: Vec<f32> = (0..SHADOW_RINGS).map(|i| glow((i as f32 + 0.5) * step, sigma)).collect();
    (0..SHADOW_RINGS)
        .map(|i| {
            let outer = target.get(i + 1).copied().unwrap_or(0.0);
            (step * (i + 1) as f32, 1.0 - (1.0 - target[i]) / (1.0 - outer))
        })
        .collect()
}

impl Shape {
    /// Spring to `size` / `radius` at `offset` (top-left, DIPs inside the
    /// panel). Interruptible: each channel starts from its on-screen value
    /// and keeps its velocity.
    pub fn set(&self, size: Vector2, radius: f32, offset: Vector2, spring: Spring) -> Result<()> {
        let r = radius.min(size.X / 2.0).min(size.Y / 2.0).max(0.0);
        let anim = motion::natural_motion(&self.compositor, spring)?;
        let g = &self.geometry;
        motion::spring_to(g, "Size.X", size.X, &anim)?;
        motion::spring_to(g, "Size.Y", size.Y, &anim)?;
        motion::spring_to(g, "CornerRadius.X", r, &anim)?;
        motion::spring_to(g, "CornerRadius.Y", r, &anim)?;
        spring_frame(&self.island, size, offset, &anim)?;
        for (g, o) in &self.rings {
            motion::spring_to(g, "Size.X", size.X + 2.0 * o, &anim)?;
            motion::spring_to(g, "Size.Y", size.Y + 2.0 * o, &anim)?;
            motion::spring_to(g, "CornerRadius.X", r + o, &anim)?;
            motion::spring_to(g, "CornerRadius.Y", r + o, &anim)?;
        }
        motion::spring_to(&self.shadow, "Offset.X", offset.X - SHADOW_SPREAD, &anim)?;
        motion::spring_to(&self.shadow, "Offset.Y", offset.Y - SHADOW_SPREAD, &anim)
    }

    /// The island's container (its `Offset` / `Size` spring with the shape):
    /// a reference for expressions that follow the island (the split neck).
    pub fn island(&self) -> &ContainerVisual {
        &self.island
    }

    /// Jump to the shape without animating (first layout, DPI change).
    pub fn jump(&self, size: Vector2, radius: f32, offset: Vector2) -> Result<()> {
        let r = radius.min(size.X / 2.0).min(size.Y / 2.0).max(0.0);
        let g = &self.geometry;
        motion::rest(g, "Size.X", size.X)?;
        motion::rest(g, "Size.Y", size.Y)?;
        motion::rest(g, "CornerRadius.X", r)?;
        motion::rest(g, "CornerRadius.Y", r)?;
        g.SetSize(size)?;
        g.SetCornerRadius(Vector2 { X: r, Y: r })?;
        jump_frame(&self.island, size, offset)?;
        for (g, o) in &self.rings {
            let (w, h, rr) = (size.X + 2.0 * o, size.Y + 2.0 * o, r + o);
            for (p, v) in [("Size.X", w), ("Size.Y", h), ("CornerRadius.X", rr), ("CornerRadius.Y", rr)] {
                motion::rest(g, p, v)?;
            }
            g.SetSize(Vector2 { X: w, Y: h })?;
            g.SetCornerRadius(Vector2 { X: rr, Y: rr })?;
        }
        let (x, y) = (offset.X - SHADOW_SPREAD, offset.Y - SHADOW_SPREAD);
        motion::rest(&self.shadow, "Offset.X", x)?;
        motion::rest(&self.shadow, "Offset.Y", y)?;
        self.shadow.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })
    }
}

/// Is a blurred backdrop available right now? No when the user turned
/// transparency effects off (`accessibility::transparency_enabled`), or
/// Energy Saver is on (Windows drops blur then).
pub fn translucency_allowed() -> bool {
    let mut power = SYSTEM_POWER_STATUS::default();
    // SAFETY: `power` is a valid out-parameter.
    let saver = unsafe { GetSystemPowerStatus(&mut power) }.is_ok() && power.SystemStatusFlag == 1;
    material_is_glass(crate::accessibility::transparency_enabled(), saver)
}

/// Blurred glass only with transparency effects on and Energy Saver off.
fn material_is_glass(transparency: bool, energy_saver: bool) -> bool {
    transparency && !energy_saver
}

/// The island's fill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Material {
    /// Host backdrop (acrylic blur) + tint + dim.
    Glass,
    /// `look::SOLID_FALLBACK`, no blur.
    Solid,
    /// High Contrast: opaque black (`HC.glass_alpha`).
    Contrast,
}

/// The fill for: blur wanted and available (`glass`), High Contrast on.
fn material(glass: bool, high_contrast: bool) -> Material {
    match (high_contrast, glass) {
        (true, _) => Material::Contrast,
        (false, true) => Material::Glass,
        (false, false) => Material::Solid,
    }
}

/// One copy of the island's material: backdrop, tint and dim fills.
struct MaterialLayers {
    backdrop: SpriteVisual,
    tint: SpriteVisual,
    dim: SpriteVisual,
}

/// The dim layer's colour: black at the glass dim alpha.
fn dim_color(dim: f32) -> Color {
    color(0.0, 0.0, 0.0, dim)
}

/// The composition side of the island window.
///
/// Field order is drop order: visuals and brushes first, then the window
/// target, then the compositor.
pub struct Glass {
    pub shape: Shape,
    /// Island content goes here (between the dim layer and the rim).
    pub content: ContainerVisual,
    /// Above the island, not clipped by it (privacy dots).
    pub overlay: ContainerVisual,
    glint: ShapeVisual,
    glint_brush: CompositionLinearGradientBrush,
    rim: ShapeVisual,
    /// One per `RIM.stops` entry, top first.
    rim_stops: Vec<CompositionColorGradientStop>,
    /// Rim colour shown (sRGB, before the stop alphas).
    rim_rgb: Cell<(f64, f64, f64)>,
    /// Edge light switched on (its opacity fades, the visual stays).
    rim_light: Cell<bool>,
    /// High Contrast outline (hidden otherwise) and its colour.
    outline: ShapeVisual,
    outline_brush: CompositionColorBrush,
    /// The island's material layers, then those of [`Glass::add_material`].
    materials: RefCell<Vec<MaterialLayers>>,
    tint_brush: CompositionColorBrush,
    /// Black at the glass dim alpha (shared by every material copy).
    dim_brush: CompositionColorBrush,
    host: Option<CompositionBrush>,
    solid: CompositionBrush,
    /// Opaque black, under High Contrast.
    contrast_fill: CompositionBrush,
    root: ContainerVisual,
    /// Material currently shown (`None` before the first `set_translucent`).
    material: Cell<Option<Material>>,
    /// Blur allowed (`set_translucent`), kept while High Contrast overrides it.
    translucent_wanted: Cell<bool>,
    /// Settings values kept while High Contrast hides them: rim opacity
    /// (`rim_opacity`), drop shadow on.
    rim_wanted: Cell<f32>,
    shadow_wanted: Cell<bool>,
    high_contrast: Cell<bool>,
    _target: DesktopWindowTarget,
    _compositor: Compositor,
}

/// Rim opacity for the settings: the intensity, or 0 with the rim off.
fn rim_opacity(look: &GlassLook) -> f32 {
    if look.rim_light {
        look.rim_intensity.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Opacity of the whole shadow with `glass.shadow` on / off (the rings
/// carry `SHADOW.opacity`).
fn shadow_opacity(on: bool) -> f32 {
    if on {
        1.0
    } else {
        0.0
    }
}

/// Glint gradient end point: a band `band` DIPs wide, tilted `tilt` radians
/// from vertical (the gradient runs across the band).
fn glint_axis(band: f32, tilt: f32) -> Vector2 {
    let (s, c) = tilt.sin_cos();
    Vector2 { X: band * c, Y: band * s }
}

/// Glint brush `Offset.X` from just before the left edge to just past the
/// right one, for an island `width` wide whose glint shows `height` DIPs of
/// the top edge (a tilted band reaches further right lower down).
fn glint_travel(width: f32, height: f32, band: f32, tilt: f32) -> (f32, f32) {
    // At depth y the band sits `y · tan(tilt)` further left (right for a
    // negative tilt) than at the top edge.
    let lean = height * tilt.tan();
    let across = band / tilt.cos();
    (-across - (-lean).max(0.0), width + lean.max(0.0))
}

impl Glass {
    /// The visual tree for `look`, with the drop shadow on or off (`glass.shadow`).
    pub fn new(hwnd: HWND, look: &GlassLook, shadow: bool) -> Result<Glass> {
        let compositor = Compositor::new()?;
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, true)? };

        let root = compositor.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        target.SetRoot(&root)?;

        let geometry = compositor.CreateRoundedRectangleGeometry()?;

        // Drop shadow (after the macOS shadow path: radius 8, 2 DIP down,
        // 0.3): rings of the island's shape grown 1..`SHADOW_SPREAD` DIPs,
        // shifted `SHADOW.offset_y` down, stacked to a Gaussian edge (see
        // `shadow_rings`). They spring with the island; the island's opaque
        // material covers their inner part, so only the soft edge shows. The
        // visual is the panel's size from `SHADOW_SPREAD` up-left of the
        // island, so every ring lies inside it.
        let shadow_visual = compositor.CreateShapeVisual()?;
        shadow_visual.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let mut rings = Vec::with_capacity(SHADOW_RINGS);
        for (outset, alpha) in shadow_rings() {
            let g = compositor.CreateRoundedRectangleGeometry()?;
            g.SetOffset(Vector2 { X: SHADOW_SPREAD - outset, Y: SHADOW_SPREAD - outset + SHADOW.offset_y as f32 })?;
            let fill = compositor.CreateSpriteShapeWithGeometry(&g)?;
            fill.SetFillBrush(&compositor.CreateColorBrushWithColor(color(0.0, 0.0, 0.0, alpha))?)?;
            shadow_visual.Shapes()?.Append(&fill)?;
            rings.push((g, outset));
        }
        shadow_visual.SetOpacity(shadow_opacity(shadow))?;
        root.Children()?.InsertAtTop(&shadow_visual)?;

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
        let dim_brush = compositor.CreateColorBrushWithColor(dim_color(look.dim))?;
        let dim = fill(&dim_brush.cast()?)?;

        let content = compositor.CreateContainerVisual()?;
        content.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        island.Children()?.InsertAtTop(&content)?;

        // Rim (after app/src/island.rs `Rim`): hairline edge light, bright top
        // edge fading down the sides, faint bottom lip (`RIM` stops). The
        // stroke is 2 × `RIM.width` centred on the outline; the island clip
        // keeps the inner half. White until the island shows media
        // (`set_rim_color`).
        let rim: ShapeVisual = compositor.CreateShapeVisual()?;
        rim.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let gradient = compositor.CreateLinearGradientBrush()?;
        gradient.SetStartPoint(Vector2 { X: 0.5, Y: 0.0 })?;
        gradient.SetEndPoint(Vector2 { X: 0.5, Y: 1.0 })?;
        let mut rim_stops = Vec::with_capacity(RIM.stops.len());
        for (offset, alpha) in RIM.stops {
            let stop = compositor.CreateColorGradientStopWithOffsetAndColor(offset as f32, color(1.0, 1.0, 1.0, alpha as f32))?;
            gradient.ColorStops()?.Append(&stop)?;
            rim_stops.push(stop);
        }
        let stroke = compositor.CreateSpriteShapeWithGeometry(&geometry)?;
        stroke.SetStrokeBrush(&gradient)?;
        stroke.SetStrokeThickness((2.0 * RIM.width) as f32)?;
        rim.Shapes()?.Append(&stroke)?;
        rim.SetOpacity(rim_opacity(look))?;
        island.Children()?.InsertAtTop(&rim)?;

        // Glint (after the macOS `Rim::sweep`): the same hairline stroke,
        // painted with a narrow white band (absolute gradient, transparent
        // outside it) tilted by `GLINT.tilt`, whose brush offset sweeps
        // across; the visual fades 0 → 1 → 0 meanwhile. The visual spans the
        // island's width but only the top edge's height (set per sweep) and
        // clips to it, so the light runs along the top edge only.
        let glint: ShapeVisual = compositor.CreateShapeVisual()?;
        glint.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 0.0 })?;
        glint.SetClip(&compositor.CreateInsetClip()?)?;
        let glint_brush = compositor.CreateLinearGradientBrush()?;
        glint_brush.SetMappingMode(CompositionMappingMode::Absolute)?;
        for (offset, alpha) in [(0.0, 0.0), (0.5, GLINT.peak as f32), (1.0, 0.0)] {
            let stop = compositor.CreateColorGradientStopWithOffsetAndColor(offset, color(1.0, 1.0, 1.0, alpha))?;
            glint_brush.ColorStops()?.Append(&stop)?;
        }
        let glint_stroke = compositor.CreateSpriteShapeWithGeometry(&geometry)?;
        glint_stroke.SetStrokeBrush(&glint_brush)?;
        glint_stroke.SetStrokeThickness((2.0 * RIM.width) as f32)?;
        glint.Shapes()?.Append(&glint_stroke)?;
        glint.SetOpacity(0.0)?;
        island.Children()?.InsertAtTop(&glint)?;

        // High Contrast outline: a solid stroke on the island's geometry,
        // `HC.stroke_width` inside the edge (the clip keeps the inner half).
        let outline: ShapeVisual = compositor.CreateShapeVisual()?;
        outline.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let outline_brush = compositor.CreateColorBrushWithColor(color(1.0, 1.0, 1.0, 1.0))?;
        let outline_stroke = compositor.CreateSpriteShapeWithGeometry(&geometry)?;
        outline_stroke.SetStrokeBrush(&outline_brush)?;
        outline_stroke.SetStrokeThickness((2.0 * HC.stroke_width) as f32)?;
        outline.Shapes()?.Append(&outline_stroke)?;
        outline.SetIsVisible(false)?;
        island.Children()?.InsertAtTop(&outline)?;
        let contrast_fill: CompositionBrush =
            compositor.CreateColorBrushWithColor(color(0.0, 0.0, 0.0, HC.glass_alpha as f32))?.cast()?;

        let overlay = compositor.CreateContainerVisual()?;
        overlay.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        root.Children()?.InsertAtTop(&overlay)?;

        let glass = Glass {
            shape: Shape { geometry, island, shadow: shadow_visual, rings, compositor: compositor.clone() },
            content,
            overlay,
            glint,
            glint_brush,
            rim,
            rim_stops,
            rim_rgb: Cell::new((1.0, 1.0, 1.0)),
            rim_light: Cell::new(look.rim_light),
            outline,
            outline_brush,
            materials: RefCell::new(vec![MaterialLayers { backdrop, tint, dim }]),
            tint_brush,
            dim_brush,
            host,
            solid,
            contrast_fill,
            root,
            material: Cell::new(None),
            translucent_wanted: Cell::new(true),
            rim_wanted: Cell::new(rim_opacity(look)),
            shadow_wanted: Cell::new(shadow),
            high_contrast: Cell::new(false),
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

    /// The rim's edge light is on (the glint rides on it). Never under
    /// High Contrast.
    pub fn rim_on(&self) -> bool {
        self.rim_light.get() && !self.high_contrast.get()
    }

    /// Sweep the glint once along the top edge of an island `width` DIPs wide
    /// with corner `radius` (macOS `Rim::sweep`: a band `max(35 %, 60)` wide,
    /// tilted `GLINT.tilt`, 0.9 s ease-in-out after 0.12 s, fading in and
    /// out). The glint shows the top `radius` DIPs: the top edge and the
    /// upper halves of its corners.
    pub fn sweep(&self, width: f32, radius: f32) -> Result<()> {
        if self.high_contrast.get() {
            return Ok(());
        }
        let c = &self._compositor;
        let band = (width * GLINT.band_ratio as f32).max(GLINT.band_min as f32);
        let tilt = GLINT.tilt as f32;
        let height = radius.max(2.0 * RIM.width as f32);
        self.glint.SetSize(Vector2 { X: 0.0, Y: height })?;
        let b = &self.glint_brush;
        b.SetStartPoint(Vector2 { X: 0.0, Y: 0.0 })?;
        b.SetEndPoint(glint_axis(band, tilt))?;
        let (from, to) = glint_travel(width, height, band, tilt);
        let delay = motion::secs(GLINT.delay);
        let duration = motion::secs(GLINT.duration);
        let ease = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.42, Y: 0.0 }, Vector2 { X: 0.58, Y: 1.0 })?;
        let travel = c.CreateScalarKeyFrameAnimation()?;
        travel.InsertKeyFrame(0.0, from)?;
        travel.InsertKeyFrameWithEasingFunction(1.0, to, &ease)?;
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

    /// New glass settings (preset tint, dim, rim light on/off and intensity),
    /// faded over `RIM_FADE` when `animate` (a rim switched on waits
    /// `RIM_FADE_DELAY`). The glint is read by the island when it expands.
    pub fn set_look(&self, look: &GlassLook, animate: bool) -> Result<()> {
        let (r, g, b, a) = look.tint;
        let tint = color(r, g, b, a);
        let dim = dim_color(look.dim);
        self.rim_wanted.set(rim_opacity(look));
        let rim = if self.high_contrast.get() { 0.0 } else { rim_opacity(look) };
        let switched_on = look.rim_light && !self.rim_light.replace(look.rim_light);
        if !animate {
            motion::stop(&self.tint_brush, "Color")?;
            self.tint_brush.SetColor(tint)?;
            motion::stop(&self.dim_brush, "Color")?;
            self.dim_brush.SetColor(dim)?;
            motion::stop(&self.rim, "Opacity")?;
            return self.rim.SetOpacity(rim);
        }
        let c = &self._compositor;
        ease_color(c, &self.tint_brush, "Color", tint, timing::RIM_FADE)?;
        ease_color(c, &self.dim_brush, "Color", dim, timing::RIM_FADE)?;
        let delay = if switched_on { timing::RIM_FADE_DELAY } else { 0.0 };
        motion::ease(c, &self.rim, "Opacity", rim, timing::RIM_FADE, delay, None)
    }

    /// Rim colour (sRGB 0..1, `look::rim_color`), faded over `RIM_FADE`
    /// when `animate`. The `RIM` stop alphas are kept.
    pub fn set_rim_color(&self, rgb: (f64, f64, f64), animate: bool) -> Result<()> {
        if self.rim_rgb.replace(rgb) == rgb {
            return Ok(());
        }
        let (r, g, b) = (rgb.0 as f32, rgb.1 as f32, rgb.2 as f32);
        for (stop, (_, alpha)) in self.rim_stops.iter().zip(RIM.stops) {
            let to = color(r, g, b, alpha as f32);
            if animate {
                ease_color(&self._compositor, stop, "Color", to, timing::RIM_FADE)?;
            } else {
                motion::stop(stop, "Color")?;
                stop.SetColor(to)?;
            }
        }
        Ok(())
    }

    /// Drop shadow on or off (`glass.shadow`), faded over `SHADOW.fade` when
    /// `animate`.
    pub fn set_shadow(&self, on: bool, animate: bool) -> Result<()> {
        self.shadow_wanted.set(on);
        let to = shadow_opacity(on && !self.high_contrast.get());
        if animate {
            motion::ease(&self._compositor, &self.shape.shadow, "Opacity", to, SHADOW.fade, 0.0, None)
        } else {
            motion::stop(&self.shape.shadow, "Opacity")?;
            self.shape.shadow.SetOpacity(to)
        }
    }

    /// Blurred glass + tint + dim, or (no blur available) a solid pill;
    /// opaque black under High Contrast whatever `on` says.
    pub fn set_translucent(&self, on: bool) -> Result<()> {
        self.translucent_wanted.set(on);
        let m = material(on && self.host.is_some(), self.high_contrast.get());
        if self.material.replace(Some(m)) == Some(m) {
            return Ok(());
        }
        for layers in self.materials.borrow().iter() {
            self.paint(layers, m)?;
        }
        Ok(())
    }

    /// Show material `m` on one copy of the material layers.
    fn paint(&self, layers: &MaterialLayers, m: Material) -> Result<()> {
        let brush = match m {
            Material::Glass => self.host.as_ref().unwrap_or(&self.solid),
            Material::Solid => &self.solid,
            Material::Contrast => &self.contrast_fill,
        };
        layers.backdrop.SetBrush(brush)?;
        layers.tint.SetIsVisible(m == Material::Glass)?;
        layers.dim.SetIsVisible(m == Material::Glass)
    }

    /// Give `parent` the island's material (at the bottom of its children,
    /// sized to it): the same backdrop, tint and dim brushes, following
    /// every later material, look or High Contrast change. Where it meets
    /// the island the two show the same colour (the backdrop samples the
    /// same screen), so nothing reads as a seam or a darker band.
    pub fn add_material(&self, parent: &ContainerVisual) -> Result<()> {
        let c = &self._compositor;
        let fill = |brush: &CompositionBrush| -> Result<SpriteVisual> {
            let s = c.CreateSpriteVisual()?;
            s.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
            s.SetBrush(brush)?;
            Ok(s)
        };
        let layers = MaterialLayers {
            backdrop: fill(&self.solid)?,
            tint: fill(&self.tint_brush.cast()?)?,
            dim: fill(&self.dim_brush.cast()?)?,
        };
        let children = parent.Children()?;
        children.InsertAtBottom(&layers.dim)?;
        children.InsertAtBottom(&layers.tint)?;
        children.InsertAtBottom(&layers.backdrop)?;
        self.paint(&layers, self.material.get().unwrap_or(Material::Solid))?;
        self.materials.borrow_mut().push(layers);
        Ok(())
    }

    /// High Contrast on or off (at once: it is a system switch): the
    /// opaque fill, the `outline` colour (sRGB, `contrast::outline`) and no
    /// rim, glint or shadow; off restores the configured look.
    pub fn set_high_contrast(&self, on: bool, outline: (f32, f32, f32)) -> Result<()> {
        let (r, g, b) = outline;
        self.outline_brush.SetColor(color(r, g, b, 1.0))?;
        if self.high_contrast.replace(on) == on {
            return Ok(());
        }
        self.outline.SetIsVisible(on)?;
        motion::stop(&self.rim, "Opacity")?;
        self.rim.SetOpacity(if on { 0.0 } else { self.rim_wanted.get() })?;
        if on {
            motion::stop(&self.glint, "Opacity")?;
            self.glint.SetOpacity(0.0)?;
        }
        motion::stop(&self.shape.shadow, "Opacity")?;
        self.shape.shadow.SetOpacity(shadow_opacity(self.shadow_wanted.get() && !on))?;
        self.set_translucent(self.translucent_wanted.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rim_fades_to_zero_when_off() {
        let on = GlassLook { tint: (0.0, 0.0, 0.0, 0.1), dim: 0.4, rim_light: true, rim_intensity: 0.6, glint: true };
        assert!((rim_opacity(&on) - 0.6).abs() < 1e-6);
        assert_eq!(rim_opacity(&GlassLook { rim_light: false, ..on }), 0.0);
        assert_eq!(rim_opacity(&GlassLook { rim_intensity: 3.0, ..on }), 1.0);
    }

    #[test]
    fn solid_without_transparency_or_on_energy_saver() {
        assert!(material_is_glass(true, false));
        assert!(!material_is_glass(false, false));
        assert!(!material_is_glass(true, true));
    }

    #[test]
    fn high_contrast_is_always_the_opaque_fill() {
        assert_eq!(material(true, false), Material::Glass);
        assert_eq!(material(false, false), Material::Solid);
        assert_eq!(material(true, true), Material::Contrast);
        assert_eq!(material(false, true), Material::Contrast);
    }

    #[test]
    fn shadow_toggles_the_whole_glow() {
        assert_eq!(shadow_opacity(true), 1.0);
        assert_eq!(shadow_opacity(false), 0.0);
    }

    /// Alpha the stacked rings give at `d` DIPs outside the (unshifted) edge.
    fn stacked(rings: &[(f32, f32)], d: f32) -> f32 {
        1.0 - rings.iter().filter(|(o, _)| *o >= d).map(|(_, a)| 1.0 - a).product::<f32>()
    }

    #[test]
    fn shadow_rings_follow_a_gaussian_falloff() {
        let rings = shadow_rings();
        assert_eq!(rings.len(), SHADOW_RINGS);
        // Outsets ascend to the spread, alphas stay small.
        assert!(rings.windows(2).all(|w| w[0].0 < w[1].0));
        assert!((rings.last().unwrap().0 - SHADOW_SPREAD).abs() < 1e-4);
        assert!(rings.iter().all(|&(_, a)| a > 0.0 && a < SHADOW.opacity as f32));
        // Stacked: just outside the edge about half the opacity (a blurred
        // edge), fading monotonically to almost nothing at the spread.
        let edge = stacked(&rings, 0.5);
        assert!((edge - 0.5 * SHADOW.opacity as f32).abs() < 0.03, "{edge}");
        let mut last = edge;
        for d in 1..=SHADOW_SPREAD as usize {
            let v = stacked(&rings, d as f32 - 0.5);
            assert!(v <= last + 1e-6, "{d}: {v} > {last}");
            last = v;
        }
        assert!(last < 0.01, "{last}");
        // Mid-way it matches the Gaussian profile.
        let sigma = SHADOW.radius as f32 / 2.0;
        assert!((stacked(&rings, 3.5) - glow(3.5, sigma)).abs() < 1e-3);
    }

    #[test]
    fn normal_cdf_is_sane() {
        assert!((phi(0.0) - 0.5).abs() < 1e-4);
        assert!((phi(1.0) - 0.8413).abs() < 1e-3);
        assert!((phi(-2.0) - 0.0228).abs() < 1e-3);
    }

    #[test]
    fn untilted_glint_is_horizontal() {
        let v = glint_axis(60.0, 0.0);
        assert_eq!((v.X, v.Y), (60.0, 0.0));
        assert_eq!(glint_travel(200.0, 18.0, 60.0, 0.0), (-60.0, 200.0));
    }

    #[test]
    fn tilted_glint_clears_both_edges() {
        let (tilt, band, h, w) = (GLINT.tilt as f32, 70.0, 36.0, 400.0);
        let (from, to) = glint_travel(w, h, band, tilt);
        // Band fully left of x = 0 at the start, past x = w at the bottom of
        // the glint strip at the end.
        assert!(from <= -band / tilt.cos());
        assert!(to >= w + h * tilt.tan());
        // Mirrored tilt: the lower end of the band trails on the left.
        let (from, to) = glint_travel(w, h, band, -tilt);
        assert!(from <= -band / tilt.cos() - h * tilt.tan() + 1e-3);
        assert!(to >= w);
    }
}
