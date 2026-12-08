//! Small Composition helpers for building the page visuals (the island keeps
//! its own copies private; these are the few the pages need).

use windows::core::{Interface, Result, HSTRING};
use windows::Foundation::TimeSpan;
use windows::UI::Color;
use windows::UI::Composition::{
    CompositionColorBrush, CompositionRoundedRectangleGeometry, Compositor, ContainerVisual, SpriteVisual, Visual,
};
use windows_numerics::{Vector2, Vector3};

use crate::layout::{snap, Rect};
use crate::motion;
use crate::render::Rgba;

pub fn color((r, g, b, a): Rgba) -> Color {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color { A: c(a), R: c(r), G: c(g), B: c(b) }
}

pub fn white(a: f32) -> Rgba {
    (1.0, 1.0, 1.0, a)
}

pub fn secs(s: f64) -> TimeSpan {
    TimeSpan { Duration: (s.max(0.0) * 1e7).round() as i64 }
}

/// A new container on top of `parent`'s children.
pub fn container(c: &Compositor, parent: &ContainerVisual) -> Result<ContainerVisual> {
    let v = c.CreateContainerVisual()?;
    parent.Children()?.InsertAtTop(&v)?;
    Ok(v)
}

pub fn add(parent: &ContainerVisual, child: &impl Interface) -> Result<()> {
    parent.Children()?.InsertAtTop(&child.cast::<Visual>()?)
}

/// Offset (snapped to whole pixels) and size of a visual.
pub fn frame(v: &impl Interface, r: Rect, scale: f32) -> Result<()> {
    let v: Visual = v.cast()?;
    v.SetOffset(Vector3 { X: snap(r.x, scale), Y: snap(r.y, scale), Z: 0.0 })?;
    v.SetSize(Vector2 { X: r.w, Y: r.h })
}

/// A filled rounded rectangle: a sprite with a colour brush and a rounded
/// geometric clip. `set_fill` recolours it without redrawing anything.
pub struct Rounded {
    pub sprite: SpriteVisual,
    brush: CompositionColorBrush,
    clip: CompositionRoundedRectangleGeometry,
}

impl Rounded {
    pub fn new(c: &Compositor, parent: &ContainerVisual, r: Rect, radius: f32, fill: Rgba, scale: f32) -> Result<Rounded> {
        let brush = c.CreateColorBrushWithColor(color(fill))?;
        let sprite = c.CreateSpriteVisual()?;
        sprite.SetBrush(&brush)?;
        let clip = c.CreateRoundedRectangleGeometry()?;
        sprite.SetClip(&c.CreateGeometricClipWithGeometry(&clip)?)?;
        add(parent, &sprite)?;
        let rounded = Rounded { sprite, brush, clip };
        rounded.set_frame(r, radius, scale)?;
        Ok(rounded)
    }

    pub fn set_frame(&self, r: Rect, radius: f32, scale: f32) -> Result<()> {
        frame(&self.sprite, r, scale)?;
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        self.clip.SetSize(Vector2 { X: r.w, Y: r.h })?;
        self.clip.SetCornerRadius(Vector2 { X: radius, Y: radius })
    }

    pub fn set_fill(&self, fill: Rgba) -> Result<()> {
        self.brush.SetColor(color(fill))
    }
}

/// Fade `v`'s opacity to `to` (immediately when `duration` is 0).
pub fn fade(c: &Compositor, v: &impl Interface, to: f32, duration: f64) -> Result<()> {
    let v: Visual = v.cast()?;
    if duration <= 0.0 {
        motion::stop(&v, "Opacity")?;
        return v.SetOpacity(to);
    }
    let a = c.CreateScalarKeyFrameAnimation()?;
    a.InsertExpressionKeyFrame(0.0, &HSTRING::from("this.StartingValue"))?;
    a.InsertKeyFrame(1.0, to)?;
    a.SetDuration(secs(duration))?;
    v.StartAnimation(&HSTRING::from("Opacity"), &a)
}
