//! Composition visual tree for the island.
//!
//! ```text
//! root (ContainerVisual, Scale = DPI factor, so everything below is in DIPs)
//! ├── shadow (ContainerVisual; Offset bound to the island's; faded by
//! │   │       `glass.shadow`)
//! │   ├── thin  (ShapeVisual: nested black rounded rects a little larger
//! │   └── thick  than the island, stacking to a Gaussian falloff —
//! │              `look::SHADOW_THIN` / `SHADOW_THICK`, see [`shadow_rings`];
//! │              each ring's size / corner and both sets' opacities are
//! │              expressions over the island, so the shadow deepens as the
//! │              shape grows, on the shape's own springs)
//! └── island (ContainerVisual; Offset + Size spring; Clip = rounded-rect geometry)
//!     ├── backdrop (SpriteVisual: host backdrop brush = system acrylic blur,
//!     │             or a solid fill when there is no blur)
//!     ├── tint     (SpriteVisual: preset tint colour)
//!     ├── dim      (SpriteVisual: black at the glass dim alpha)
//!     ├── content  (ContainerVisual: the island's per-mode content, see island.rs)
//!     ├── rim gain (ContainerVisual: opacity bound to the island's height,
//!     │   │         `look::rim_for`: 10 % brighter on a card)
//!     │   └── rim  (ShapeVisual: the same geometry stroked with a gradient,
//!     │             `look::RIM` stops top → bottom, colour `look::rim_color`)
//!     ├── specular (ShapeVisual: the same stroke with a radial spot whose
//!     │             centre follows the pointer, `look::SPECULAR`: a property
//!     │             set sprung per mouse event, ≤ 30 Hz)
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
//! (per axis: width leads, height drips, [`crate::polish::axis_plan`]) — all
//! run by DWM, no CPU per frame. The shadow rings are expressions over those
//! channels (grown by their outsets), bound once at build, so the shadow
//! never lags the shape and costs nothing per change. Settings
//! changes (tint, dim, rim on/off and intensity, rim colour, shadow) fade over
//! `timing::RIM_FADE` (`SHADOW_THIN.fade` for the shadow) instead of jumping.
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
    CompositionLinearGradientBrush, CompositionMappingMode, CompositionObject, CompositionPropertySet,
    CompositionRadialGradientBrush, CompositionRoundedRectangleGeometry, Compositor, ContainerVisual,
    ExpressionAnimation, ScalarKeyFrameAnimation, ShapeVisual, SpriteVisual,
};
use windows_numerics::{Vector2, Vector3};

use dyn_style::look::{self, ShadowSpec, GLINT, HC, RIM, SHADOW_THICK, SHADOW_THIN, SPECULAR};
use dyn_style::{timing, GlassLook};

use crate::motion::{self, Spring};
use crate::polish::AxisPlan;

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
/// shadow rings that follow it (by expression).
pub struct Shape {
    geometry: CompositionRoundedRectangleGeometry,
    island: ContainerVisual,
    /// Holds the thin and thick ring sets; its `Offset` is bound to the island's.
    shadow: ContainerVisual,
    compositor: Compositor,
}

/// Rings per shadow set (thin: one per DIP of its spread; thick: 2 DIPs each).
const THIN_RINGS: usize = 9;
const THICK_RINGS: usize = 18;

/// How far a shadow reaches past the island's edge (DIPs): 3 σ of the
/// Gaussian, σ = `radius` / 2 (Core Animation's `shadowRadius` is about 2 σ).
pub(crate) fn spread(spec: &ShadowSpec) -> f32 {
    1.5 * spec.radius as f32
}

/// Standard normal CDF (Abramowitz–Stegun 7.1.26, |error| < 1.5e-7).
fn phi(x: f32) -> f32 {
    let z = f64::from(x) / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * z.abs());
    let poly = t * (0.254_829_592 + t * (-0.284_496_736 + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let erf = 1.0 - poly * (-z * z).exp();
    (0.5 * (1.0 + erf.copysign(z))) as f32
}

/// Shadow alpha `d` DIPs outside the edge of a large shape blurred with σ:
/// `opacity` × (1 − Φ(d / σ)) (half the opacity at the edge).
fn glow(d: f32, sigma: f32, opacity: f32) -> f32 {
    opacity * (1.0 - phi(d / sigma))
}

/// A shadow as `n` nested rounded rects: (outset, alpha) per ring, smallest
/// first. A ring is the island's shape grown by its outset; the rings
/// stack (over the band between two outsets, every larger ring covers it),
/// so each alpha is picked for the stack to match [`glow`] at the band's
/// middle: 1 − Π(1 − aⱼ) = glow. Composition has no blur that follows a
/// springing shape under a DPI scale (a `LayerVisual` `DropShadow` is cast
/// and clipped in unscaled pixels: it sat off to the left), so the blur is
/// built from shapes: plain fills, no seams between rings.
pub(crate) fn shadow_rings(spec: &ShadowSpec, n: usize) -> Vec<(f32, f32)> {
    let sigma = spec.radius as f32 / 2.0;
    let step = spread(spec) / n as f32;
    let target: Vec<f32> = (0..n).map(|i| glow((i as f32 + 0.5) * step, sigma, spec.opacity as f32)).collect();
    (0..n)
        .map(|i| {
            let outer = target.get(i + 1).copied().unwrap_or(0.0);
            (step * (i + 1) as f32, 1.0 - (1.0 - target[i]) / (1.0 - outer))
        })
        .collect()
}

/// `look::thickness` of the island as an expression (0 capsule … 1 card):
/// the shadow sets cross-fade and the rim brightens on the shape's springs.
fn thickness_expr() -> String {
    format!("Clamp((isl.Size.Y - {:.3}) / {:.3}, 0, 1)", look::THIN_H, look::THICK_H - look::THIN_H)
}

/// Rim gain over the card's rim alphas: 1 / gain on a capsule (the base
/// `RIM`), 1 on a card (`rim_for`'s +10 %).
fn rim_gain_expr() -> String {
    let base = 1.0 / look::RIM_THICK_GAIN;
    format!("{base:.5} + {:.5} * {}", 1.0 - base, thickness_expr())
}

/// Bind `property` of `target` to `expression` with the template `e`.
fn bind(e: &ExpressionAnimation, target: &impl Interface, property: &str, expression: &str) -> Result<()> {
    e.SetExpression(&HSTRING::from(expression))?;
    target.cast::<CompositionObject>()?.StartAnimation(&HSTRING::from(property), e)
}

impl Shape {
    /// Spring to `size` / `radius` at `offset` (top-left, DIPs inside the
    /// panel), each axis on its own spring of `plan` (the corner follows the
    /// height). Interruptible: each channel starts from its on-screen value
    /// and keeps its velocity. The shadow follows by expression.
    pub fn set(&self, size: Vector2, radius: f32, offset: Vector2, plan: AxisPlan) -> Result<()> {
        let r = radius.min(size.X / 2.0).min(size.Y / 2.0).max(0.0);
        let c = &self.compositor;
        let g = &self.geometry;
        let (w, wd, h, hd) = (plan.w, plan.w_delay, plan.h, plan.h_delay);
        motion::spring_after(c, g, "Size.X", size.X, w, wd)?;
        motion::spring_after(c, g, "Size.Y", size.Y, h, hd)?;
        motion::spring_after(c, g, "CornerRadius.X", r, h, hd)?;
        motion::spring_after(c, g, "CornerRadius.Y", r, h, hd)?;
        let i = &self.island;
        motion::spring_after(c, i, "Size.X", size.X, w, wd)?;
        motion::spring_after(c, i, "Offset.X", offset.X, w, wd)?;
        motion::spring_after(c, i, "Size.Y", size.Y, h, hd)?;
        motion::spring_after(c, i, "Offset.Y", offset.Y, h, hd)
    }

    /// Scale the island (and its shadow) by `sx` / `sy` about its centre
    /// and move it `tx` sideways (the transform matrix's x translation, apart
    /// from the `Offset` the shape springs), `size` being the island's target size:
    /// the press swell, the hover peek and a swipe's stretch. Springs on
    /// `spring`; jumps without one.
    pub fn deform(&self, sx: f32, sy: f32, tx: f32, size: Vector2, spring: Option<Spring>) -> Result<()> {
        let centre = Vector3 { X: size.X / 2.0, Y: size.Y / 2.0, Z: 0.0 };
        let shadow: ContainerVisual = self.shadow.clone();
        for v in [&self.island, &shadow] {
            v.SetCenterPoint(centre)?;
            match spring {
                Some(s) => {
                    let anim = motion::natural_motion(&self.compositor, s)?;
                    motion::spring_to(v, "Scale.X", sx, &anim)?;
                    motion::spring_to(v, "Scale.Y", sy, &anim)?;
                    motion::spring_to(v, "TransformMatrix._41", tx, &anim)?;
                }
                None => {
                    motion::rest(v, "Scale.X", sx)?;
                    motion::rest(v, "Scale.Y", sy)?;
                    motion::rest(v, "TransformMatrix._41", tx)?;
                    v.SetScale(Vector3 { X: sx, Y: sy, Z: 1.0 })?;
                    let mut m = v.TransformMatrix()?;
                    m.M41 = tx;
                    v.SetTransformMatrix(m)?;
                }
            }
        }
        Ok(())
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
        jump_frame(&self.island, size, offset)
    }

    /// One ring set for `spec` (`n` rings) in the shadow container: every
    /// ring bound to the island's size and corner, the set's opacity bound
    /// to `opacity` (an expression).
    fn ring_set(&self, e: &ExpressionAnimation, spec: &ShadowSpec, n: usize, opacity: &str) -> Result<()> {
        let c = &self.compositor;
        let sp = spread(spec);
        let v = c.CreateShapeVisual()?;
        v.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        v.SetOffset(Vector3 { X: -sp, Y: -sp, Z: 0.0 })?;
        for (o, alpha) in shadow_rings(spec, n) {
            let g = c.CreateRoundedRectangleGeometry()?;
            g.SetOffset(Vector2 { X: sp - o, Y: sp - o + spec.offset_y as f32 })?;
            bind(e, &g, "Size", &format!("Vector2(isl.Size.X + {:.3}, isl.Size.Y + {:.3})", 2.0 * o, 2.0 * o))?;
            bind(e, &g, "CornerRadius", &format!("Vector2(geo.CornerRadius.X + {o:.3}, geo.CornerRadius.Y + {o:.3})"))?;
            let fill = c.CreateSpriteShapeWithGeometry(&g)?;
            fill.SetFillBrush(&c.CreateColorBrushWithColor(color(0.0, 0.0, 0.0, alpha))?)?;
            v.Shapes()?.Append(&fill)?;
        }
        bind(e, &v, "Opacity", opacity)?;
        self.shadow.Children()?.InsertAtTop(&v)
    }
}

/// Energy Saver (battery saver) is on: blur goes, and the motion budget
/// drops the glint, the pointer specular, bounces and decorative loops.
pub fn energy_saver() -> bool {
    let mut power = SYSTEM_POWER_STATUS::default();
    // SAFETY: `power` is a valid out-parameter.
    unsafe { GetSystemPowerStatus(&mut power) }.is_ok() && power.SystemStatusFlag == 1
}

/// Is a blurred backdrop available right now? No when the user turned
/// transparency effects off (`accessibility::transparency_enabled`), or
/// Energy Saver is on (Windows drops blur then).
pub fn translucency_allowed() -> bool {
    material_is_glass(crate::accessibility::transparency_enabled(), energy_saver())
}
// Blurred glass only with transparency effects on and Energy Saver off.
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

/// One copy of the island's material: backdrop, tint and dim fills (and,
/// on the island only, the card density over the dim).
struct MaterialLayers {
    backdrop: SpriteVisual,
    tint: SpriteVisual,
    dim: SpriteVisual,
    density: Option<SpriteVisual>,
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
    /// One per `RIM.stops` entry, top first (at the card's alphas,
    /// [`rim_alphas`]; the gain container takes them down on a capsule).
    rim_stops: Vec<CompositionColorGradientStop>,
    /// Pointer-following spot on the rim ([`Glass::set_specular`]).
    specular: ShapeVisual,
    specular_brush: CompositionRadialGradientBrush,
    /// `x`: the spot's centre (island DIPs); `tx`: where the pointer is
    /// (written per pointer event), which `x` glides to.
    spot: CompositionPropertySet,
    spot_keys: SpotKeys,
    /// `x` from where it shows to `spot.tx` (built once per spring, then
    /// restarted per pointer event: no Composition object or string per move).
    spot_follow: RefCell<Option<(Spring, ScalarKeyFrameAnimation)>>,
    /// The spot's fade in and out (built once).
    spot_fades: (ScalarKeyFrameAnimation, ScalarKeyFrameAnimation),
    /// The spot radius set on the brush.
    spot_radius: Cell<f32>,
    specular_shown: Cell<bool>,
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
    /// Black at `glass::card_extra`: the extra dim a card carries over the
    /// capsule's (its visual's opacity follows the island's height).
    density_brush: CompositionColorBrush,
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

/// The rim's stop alphas at full thickness (`look::rim_for` of a card); the
/// gain container scales them back to `RIM` on a capsule.
fn rim_alphas() -> [(f64, f64); 4] {
    look::rim_for((0.0, look::THICK_H)).stops
}

/// Specular spot fade in / out (seconds).
const SPECULAR_FADE_IN: f64 = 0.15;
const SPECULAR_FADE_OUT: f64 = 0.3;

/// The property names the specular path uses, made once.
struct SpotKeys {
    x: HSTRING,
    tx: HSTRING,
    opacity: HSTRING,
}

impl SpotKeys {
    fn new() -> SpotKeys {
        SpotKeys { x: HSTRING::from("x"), tx: HSTRING::from("tx"), opacity: HSTRING::from("Opacity") }
    }
}

/// A scalar from the value it shows now to `to` over `secs` (Composition's
/// default easing), reusable: `StartAnimation` copies it.
fn fade_to(c: &Compositor, to: f32, secs: f64) -> Result<ScalarKeyFrameAnimation> {
    let a = c.CreateScalarKeyFrameAnimation()?;
    a.InsertExpressionKeyFrame(0.0, &HSTRING::from("this.StartingValue"))?;
    a.InsertKeyFrame(1.0, to)?;
    a.SetDuration(motion::secs(secs))?;
    Ok(a)
}

/// The spot's glide: `x` from where it shows to `spot.tx` over the spring's
/// duration on the content ease-out, which, restarted at every pointer
/// event (≤ `SPECULAR.max_hz`), follows the pointer like the
/// critically damped `Springs::interactive` without a new spring per move.
fn spot_follow(c: &Compositor, spot: &CompositionPropertySet, spring: Spring) -> Result<ScalarKeyFrameAnimation> {
    let a = c.CreateScalarKeyFrameAnimation()?;
    a.InsertExpressionKeyFrame(0.0, &HSTRING::from("this.StartingValue"))?;
    let motion::Curve((x1, y1), (x2, y2)) = motion::CONTENT_EASE;
    let ease = c.CreateCubicBezierEasingFunction(Vector2 { X: x1, Y: y1 }, Vector2 { X: x2, Y: y2 })?;
    a.InsertExpressionKeyFrameWithEasingFunction(1.0, &HSTRING::from("spot.tx"), &ease)?;
    a.SetReferenceParameter(&HSTRING::from("spot"), &spot.cast::<CompositionObject>()?)?;
    a.SetDuration(motion::secs(spring.duration))?;
    Ok(a)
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
/// carry the shadow's opacity).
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

        // Drop shadow (after the macOS shadow path): the thin set (r 6, 2 DIP
        // down, 0.18) on a capsule, the thick one (r 24, 10 down, 0.35) on a
        // card, cross-faded by the island's height (`look::shadow_for`). Each
        // ring is the island's shape grown 1..spread DIPs, shifted down,
        // stacked to a Gaussian edge (see `shadow_rings`), bound by
        // expression to the island (below); the island's opaque material
        // covers their inner part, so only the soft edge shows.
        let shadow_visual = compositor.CreateContainerVisual()?;
        shadow_visual.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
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
        // Shape density (`glass` floors): more black on a card than on the
        // capsule, cross-faded by the island's height by expression (below),
        // so a morph carries it on the compositor.
        let density_brush = compositor.CreateColorBrushWithColor(dim_color(dyn_style::glass::card_extra(look)))?;
        let density = fill(&density_brush.cast()?)?;

        let content = compositor.CreateContainerVisual()?;
        content.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        island.Children()?.InsertAtTop(&content)?;

        // Rim (after app/src/island.rs `Rim`): hairline edge light, bright top
        // edge fading down the sides, faint bottom lip (`RIM` stops, at the
        // card's +10 %; the gain container above it brings a capsule back to
        // `RIM`). The stroke is 2 × `RIM.width` centred on the outline; the
        // island clip keeps the inner half. White until the island shows
        // media (`set_rim_color`).
        let rim_gain = compositor.CreateContainerVisual()?;
        rim_gain.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        island.Children()?.InsertAtTop(&rim_gain)?;
        let rim: ShapeVisual = compositor.CreateShapeVisual()?;
        rim.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let gradient = compositor.CreateLinearGradientBrush()?;
        gradient.SetStartPoint(Vector2 { X: 0.5, Y: 0.0 })?;
        gradient.SetEndPoint(Vector2 { X: 0.5, Y: 1.0 })?;
        let mut rim_stops = Vec::with_capacity(RIM.stops.len());
        for (offset, alpha) in rim_alphas() {
            let stop = compositor.CreateColorGradientStopWithOffsetAndColor(offset as f32, color(1.0, 1.0, 1.0, alpha as f32))?;
            gradient.ColorStops()?.Append(&stop)?;
            rim_stops.push(stop);
        }
        let stroke = compositor.CreateSpriteShapeWithGeometry(&geometry)?;
        stroke.SetStrokeBrush(&gradient)?;
        stroke.SetStrokeThickness((2.0 * RIM.width) as f32)?;
        rim.Shapes()?.Append(&stroke)?;
        rim.SetOpacity(rim_opacity(look))?;
        rim_gain.Children()?.InsertAtTop(&rim)?;

        // Specular spot (Rex "Specular highlights", `look::SPECULAR`): the
        // rim's stroke painted with a white radial spot whose centre is bound
        // to `spot.x` on the top edge; shown while the pointer is over the
        // island, the spot springing after it.
        let spot = compositor.CreatePropertySet()?;
        let spot_keys = SpotKeys::new();
        spot.InsertScalar(&spot_keys.x, 0.0)?;
        spot.InsertScalar(&spot_keys.tx, 0.0)?;
        let specular_brush = compositor.CreateRadialGradientBrush()?;
        specular_brush.SetMappingMode(CompositionMappingMode::Absolute)?;
        for (offset, share) in SPECULAR.falloff {
            let a = (SPECULAR.alpha * share) as f32;
            let stop = compositor.CreateColorGradientStopWithOffsetAndColor(offset as f32, color(1.0, 1.0, 1.0, a))?;
            specular_brush.ColorStops()?.Append(&stop)?;
        }
        let r0 = SPECULAR.min_radius;
        specular_brush.SetEllipseRadius(Vector2 { X: r0, Y: r0 })?;
        let specular: ShapeVisual = compositor.CreateShapeVisual()?;
        specular.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let spec_stroke = compositor.CreateSpriteShapeWithGeometry(&geometry)?;
        spec_stroke.SetStrokeBrush(&specular_brush)?;
        spec_stroke.SetStrokeThickness((4.0 * RIM.width) as f32)?;
        specular.Shapes()?.Append(&spec_stroke)?;
        specular.SetOpacity(0.0)?;
        island.Children()?.InsertAtTop(&specular)?;
        let spot_fades = (fade_to(&compositor, 1.0, SPECULAR_FADE_IN)?, fade_to(&compositor, 0.0, SPECULAR_FADE_OUT)?);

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

        let shape = Shape { geometry, island, shadow: shadow_visual, compositor: compositor.clone() };
        // Bound once, then left to DWM: the shadow sets (size, corner,
        // cross-fade), the rim gain and the specular centre.
        let e = compositor.CreateExpressionAnimation()?;
        e.SetReferenceParameter(&HSTRING::from("isl"), &shape.island.cast::<CompositionObject>()?)?;
        e.SetReferenceParameter(&HSTRING::from("geo"), &shape.geometry.cast::<CompositionObject>()?)?;
        e.SetReferenceParameter(&HSTRING::from("spot"), &spot.cast::<CompositionObject>()?)?;
        bind(&e, &shape.shadow, "Offset", "Vector3(isl.Offset.X, isl.Offset.Y, 0)")?;
        let t = thickness_expr();
        shape.ring_set(&e, &SHADOW_THIN, THIN_RINGS, &format!("1 - {t}"))?;
        shape.ring_set(&e, &SHADOW_THICK, THICK_RINGS, &t)?;
        bind(&e, &rim_gain, "Opacity", &rim_gain_expr())?;
        bind(&e, &density, "Opacity", &t)?;
        bind(&e, &specular_brush, "EllipseCenter", "Vector2(spot.x, 0)")?;

        let glass = Glass {
            shape,
            content,
            overlay,
            glint,
            glint_brush,
            rim,
            rim_stops,
            specular,
            specular_brush,
            spot,
            spot_keys,
            spot_follow: RefCell::new(None),
            spot_fades,
            spot_radius: Cell::new(r0),
            specular_shown: Cell::new(false),
            rim_rgb: Cell::new((1.0, 1.0, 1.0)),
            rim_light: Cell::new(look.rim_light),
            outline,
            outline_brush,
            materials: RefCell::new(vec![MaterialLayers { backdrop, tint, dim, density: Some(density) }]),
            tint_brush,
            dim_brush,
            density_brush,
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

    /// The pointer-following rim light (`look::SPECULAR`): `Some(x)` = the
    /// pointer is over the island at `x` (island DIPs, clamped and
    /// throttled by the caller): the spot fades in (placed there at once
    /// when it was hidden) and springs to `x` on `spring` (`None`: jumps);
    /// `None` = it left (or the feature is off): the spot fades out.
    /// `width` (the island's) sizes the spot.
    ///
    /// Per pointer event this writes `spot.tx` and restarts one prebuilt
    /// glide ([`spot_follow`]): no Composition object or string is made.
    pub fn set_specular(&self, x: Option<f32>, width: f32, spring: Option<Spring>) -> Result<()> {
        let k = &self.spot_keys;
        let Some(x) = x else {
            if self.specular_shown.replace(false) {
                self.specular.StartAnimation(&k.opacity, &self.spot_fades.1)?;
            }
            return Ok(());
        };
        let r = SPECULAR.radius(width);
        if self.spot_radius.replace(r) != r {
            self.specular_brush.SetEllipseRadius(Vector2 { X: r, Y: r })?;
        }
        self.spot.InsertScalar(&k.tx, x)?;
        let shown = self.specular_shown.replace(true);
        match spring.filter(|_| shown) {
            Some(s) => {
                let mut follow = self.spot_follow.borrow_mut();
                if follow.as_ref().is_none_or(|(had, _)| *had != s) {
                    *follow = Some((s, spot_follow(&self._compositor, &self.spot, s)?));
                }
                if let Some((_, a)) = follow.as_ref() {
                    self.spot.StartAnimation(&k.x, a)?;
                }
            }
            // Placed at once: when it fades in, or without a spring.
            None => {
                self.spot.StopAnimation(&k.x)?;
                self.spot.InsertScalar(&k.x, x)?;
            }
        }
        if !shown {
            self.specular.StartAnimation(&k.opacity, &self.spot_fades.0)?;
        }
        Ok(())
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
        let density = dim_color(dyn_style::glass::card_extra(look));
        self.rim_wanted.set(rim_opacity(look));
        let rim = if self.high_contrast.get() { 0.0 } else { rim_opacity(look) };
        let switched_on = look.rim_light && !self.rim_light.replace(look.rim_light);
        if !animate {
            motion::stop(&self.tint_brush, "Color")?;
            self.tint_brush.SetColor(tint)?;
            motion::stop(&self.dim_brush, "Color")?;
            self.dim_brush.SetColor(dim)?;
            motion::stop(&self.density_brush, "Color")?;
            self.density_brush.SetColor(density)?;
            motion::stop(&self.rim, "Opacity")?;
            return self.rim.SetOpacity(rim);
        }
        let c = &self._compositor;
        ease_color(c, &self.tint_brush, "Color", tint, timing::RIM_FADE)?;
        ease_color(c, &self.dim_brush, "Color", dim, timing::RIM_FADE)?;
        ease_color(c, &self.density_brush, "Color", density, timing::RIM_FADE)?;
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
        for (stop, (_, alpha)) in self.rim_stops.iter().zip(rim_alphas()) {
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
            motion::ease(&self._compositor, &self.shape.shadow, "Opacity", to, SHADOW_THIN.fade, 0.0, None)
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
        if let Some(d) = &layers.density {
            d.SetIsVisible(m == Material::Glass)?;
        }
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
            density: None,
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
            self.set_specular(None, 0.0, None)?;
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
        let on = GlassLook { tint: (0.0, 0.0, 0.0, 0.1), dim: 0.4, dim_card: 0.5, rim_light: true, rim_intensity: 0.6, glint: true };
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
        for (spec, n) in [(SHADOW_THIN, THIN_RINGS), (SHADOW_THICK, THICK_RINGS)] {
            let rings = shadow_rings(&spec, n);
            let (op, sp) = (spec.opacity as f32, spread(&spec));
            assert_eq!(rings.len(), n);
            // Outsets ascend to the spread, alphas stay small.
            assert!(rings.windows(2).all(|w| w[0].0 < w[1].0));
            assert!((rings.last().unwrap().0 - sp).abs() < 1e-4);
            assert!(rings.iter().all(|&(_, a)| a > 0.0 && a < op));
            // Stacked: just outside the edge about half the opacity (a blurred
            // edge), fading monotonically to almost nothing at the spread.
            let step = sp / n as f32;
            let edge = stacked(&rings, step / 2.0);
            assert!((edge - 0.5 * op).abs() < 0.05, "{edge}");
            let mut last = edge;
            for d in 1..=sp as usize {
                let v = stacked(&rings, d as f32 - 0.5);
                assert!(v <= last + 1e-6, "{d}: {v} > {last}");
                last = v;
            }
            assert!(last < 0.01, "{last}");
            // Mid-way it matches the Gaussian profile.
            let sigma = spec.radius as f32 / 2.0;
            let mid = ((n / 2) as f32 + 0.5) * step;
            assert!((stacked(&rings, mid) - glow(mid, sigma, op)).abs() < 1e-3);
        }
        // The thick shadow reaches further and is darker at the edge.
        assert!(spread(&SHADOW_THICK) > 3.0 * spread(&SHADOW_THIN));
    }

    #[test]
    fn thickness_and_rim_gain_expressions_track_look() {
        let span = look::THICK_H - look::THIN_H;
        assert_eq!(thickness_expr(), format!("Clamp((isl.Size.Y - 36.000) / {span:.3}, 0, 1)"));
        assert!(rim_gain_expr().starts_with("0.90909 + 0.09091 * Clamp("), "{}", rim_gain_expr());
        // The card alphas over the gain at a capsule give back `RIM`.
        for ((_, card), (_, base)) in rim_alphas().iter().zip(RIM.stops) {
            assert!((card / look::RIM_THICK_GAIN - base).abs() < 1e-9);
        }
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
