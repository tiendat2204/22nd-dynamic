//! The compact equalizer, by `media.visualizer_style`: four bars, or a dot
//! that swells with the beat (Pulse).
//!
//! Everything moves on the compositor and only while media plays and the
//! compact pill shows:
//!
//! - **Loop**: keyframes looping forever (Classic; Bars / Pulse until sound is
//!   heard, or when the spectrum is not available).
//! - **Live** (Bars / Pulse while sound plays): each spectrum frame
//!   ([`dyn_core::visualizer::Frame`], at most ~30 a second) eases the bars /
//!   the dot to their new scale over a little more than a frame, so they glide
//!   between frames. No timer of our own: the frames drive it.
//! - **Rest**: paused, not on screen, or Off: still, low bars (the dot small).

use std::cell::Cell;

use dyn_core::visualizer::{pulse_look, Frame, PULSE_REST};
use dyn_settings::VisualizerStyle;
use dyn_style::look::{self, Label};
use windows::core::{Interface, Result, HSTRING};
use windows::UI::Color;
use windows::UI::Composition::{
    AnimationDirection, AnimationIterationBehavior, CompositionColorBrush, Compositor, ContainerVisual, SpriteVisual,
    Visual,
};
use windows_numerics::{Vector2, Vector3};

use crate::layout;
use crate::motion::{self, secs, Curve};
use crate::render::{label, Rgba};

/// One live frame eases over this long (a frame is ~34 ms): the bars glide, never step.
const LIVE_GLIDE: f64 = 0.09;
/// Live frames ease out: quick to follow, soft to land.
const LIVE_EASE: Curve = Curve((0.25, 0.1), (0.25, 1.0));
/// Settling to rest from wherever the bars are.
const REST_GLIDE: f64 = 0.25;
/// The pulse dot's breathing loop (no sound yet).
const PULSE_PERIOD: f64 = 0.9;
/// Halo and core diameters at full energy (DIPs), centred in the eq box.
const HALO: f32 = 16.0;
const CORE: f32 = 8.0;

/// Equalizer bar scale at rest: `PAUSED.eq_rest_h` of the bar height.
pub fn eq_rest_scale() -> f32 {
    (look::PAUSED.eq_rest_h as f32 / layout::eq_bar(0).h).min(1.0)
}

/// What the equalizer is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    Rest,
    Loop,
    Live,
}

/// The look for the state: still unless playing on screen in a moving style;
/// a live style keeps following the sound once it has started.
fn look_for(on: bool, style: VisualizerStyle, current: Look) -> Look {
    if !on || style == VisualizerStyle::Off {
        Look::Rest
    } else if current == Look::Live && style.is_live() {
        Look::Live
    } else {
        Look::Loop
    }
}

pub struct Equalizer {
    pub root: ContainerVisual,
    bars: Vec<SpriteVisual>,
    brushes: Vec<CompositionColorBrush>,
    halo: SpriteVisual,
    core: SpriteVisual,
    dot_brushes: [CompositionColorBrush; 2],
    style: Cell<VisualizerStyle>,
    /// Playing, compact and on screen (`Island::update_eq`).
    on: Cell<bool>,
    look: Cell<Look>,
}

fn color((r, g, b, a): Rgba) -> Color {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color { A: c(a), R: c(r), G: c(g), B: c(b) }
}

fn sprite(c: &Compositor, parent: &ContainerVisual, fill: Rgba) -> Result<(SpriteVisual, CompositionColorBrush)> {
    let brush = c.CreateColorBrushWithColor(color(fill))?;
    let s = c.CreateSpriteVisual()?;
    s.SetBrush(&brush)?;
    parent.Children()?.InsertAtTop(&s.cast::<Visual>()?)?;
    Ok((s, brush))
}

fn round(c: &Compositor, v: &SpriteVisual, (w, h): (f32, f32), radius: f32) -> Result<()> {
    let g = c.CreateRoundedRectangleGeometry()?;
    g.SetSize(Vector2 { X: w, Y: h })?;
    g.SetCornerRadius(Vector2 { X: radius, Y: radius })?;
    v.SetClip(&c.CreateGeometricClipWithGeometry(&g)?)
}

/// A dot of diameter `d` centred on `centre`, scaled about its middle.
fn dot(c: &Compositor, parent: &ContainerVisual, d: f32, centre: (f32, f32)) -> Result<(SpriteVisual, CompositionColorBrush)> {
    let (s, brush) = sprite(c, parent, label(Label::Tertiary))?;
    s.SetOffset(Vector3 { X: centre.0 - d / 2.0, Y: centre.1 - d / 2.0, Z: 0.0 })?;
    s.SetSize(Vector2 { X: d, Y: d })?;
    s.SetCenterPoint(Vector3 { X: d / 2.0, Y: d / 2.0, Z: 0.0 })?;
    round(c, &s, (d, d), d / 2.0)?;
    Ok((s, brush))
}

fn set_scale_y(v: &SpriteVisual, y: f32) -> Result<()> {
    v.SetScale(Vector3 { X: 1.0, Y: y, Z: 1.0 })
}

fn set_scale_xy(v: &SpriteVisual, k: f32) -> Result<()> {
    v.SetScale(Vector3 { X: k, Y: k, Z: 1.0 })
}

impl Equalizer {
    pub fn new(c: &Compositor, parent: &ContainerVisual) -> Result<Equalizer> {
        let root = c.CreateContainerVisual()?;
        parent.Children()?.InsertAtTop(&root.cast::<Visual>()?)?;
        let mut bars = Vec::new();
        let mut brushes = Vec::new();
        let rest = eq_rest_scale();
        for i in 0..dyn_core::visualizer::BARS {
            let r = layout::eq_bar(i);
            let (bar, brush) = sprite(c, &root, label(Label::Tertiary))?;
            bar.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0.0 })?;
            bar.SetSize(Vector2 { X: r.w, Y: r.h })?;
            // Grow from the bottom.
            bar.SetCenterPoint(Vector3 { X: r.w / 2.0, Y: r.h, Z: 0.0 })?;
            set_scale_y(&bar, rest)?;
            round(c, &bar, (r.w, r.h), r.w / 2.0)?;
            bars.push(bar);
            brushes.push(brush);
        }
        // The pulse dot, centred on the bars' box (hidden unless Pulse).
        let (first, last) = (layout::eq_bar(0), layout::eq_bar(dyn_core::visualizer::BARS - 1));
        let centre = ((first.x + last.x + last.w) / 2.0, first.y + first.h / 2.0);
        let (halo, halo_brush) = dot(c, &root, HALO, centre)?;
        let (core, core_brush) = dot(c, &root, CORE, centre)?;
        let eq = Equalizer {
            root,
            bars,
            brushes,
            halo,
            core,
            dot_brushes: [halo_brush, core_brush],
            style: Cell::new(VisualizerStyle::default()),
            on: Cell::new(false),
            look: Cell::new(Look::Rest),
        };
        eq.show_style()?;
        eq.rest_now()?;
        Ok(eq)
    }

    pub fn set_tint(&self, tint: Rgba) -> Result<()> {
        for b in self.brushes.iter().chain(self.dot_brushes.iter()) {
            b.SetColor(color(tint))?;
        }
        Ok(())
    }

    /// Playing, compact and on screen: the bars may move.
    pub fn running(&self) -> bool {
        self.on.get()
    }

    /// The style changed (`media.visualizer_style`): swap bars / dot and restart.
    pub fn set_style(&self, c: &Compositor, style: VisualizerStyle) -> Result<()> {
        if self.style.replace(style) == style {
            return Ok(());
        }
        self.stop_all()?;
        self.look.set(Look::Rest);
        self.show_style()?;
        self.rest_now()?;
        self.apply(c)
    }

    /// Moving (`true`: playing, compact, on screen) or at rest. Nothing
    /// animates (or costs DWM work) when not.
    pub fn set_running(&self, c: &Compositor, on: bool) -> Result<()> {
        if self.on.replace(on) == on {
            return Ok(());
        }
        self.apply(c)
    }

    /// A spectrum frame (`None`: silence, back to the loop). Ignored unless a
    /// live style is moving.
    pub fn set_live(&self, c: &Compositor, frame: Option<Frame>) -> Result<()> {
        let style = self.style.get();
        if !self.on.get() || !style.is_live() {
            return Ok(());
        }
        let Some(f) = frame else {
            if self.look.get() == Look::Live {
                self.look.set(Look::Loop);
                self.start_loop(c)?;
            }
            return Ok(());
        };
        self.look.set(Look::Live);
        if style == VisualizerStyle::Pulse {
            let (halo, halo_opacity, core) = pulse_look(f.pulse);
            for prop in ["Scale.X", "Scale.Y"] {
                motion::ease(c, &self.halo, prop, halo, LIVE_GLIDE, 0.0, Some(LIVE_EASE))?;
                motion::ease(c, &self.core, prop, core, LIVE_GLIDE, 0.0, Some(LIVE_EASE))?;
            }
            motion::ease(c, &self.halo, "Opacity", halo_opacity, LIVE_GLIDE, 0.0, Some(LIVE_EASE))
        } else {
            for (bar, scale) in self.bars.iter().zip(f.bars) {
                motion::ease(c, bar, "Scale.Y", scale, LIVE_GLIDE, 0.0, Some(LIVE_EASE))?;
            }
            Ok(())
        }
    }

    fn apply(&self, c: &Compositor) -> Result<()> {
        let next = look_for(self.on.get(), self.style.get(), self.look.get());
        let prev = self.look.replace(next);
        match next {
            Look::Rest if prev != Look::Rest => self.settle(c),
            Look::Loop if prev != Look::Loop => self.start_loop(c),
            _ => Ok(()),
        }
    }

    fn pulse(&self) -> bool {
        self.style.get() == VisualizerStyle::Pulse
    }

    /// Bars for every style but Pulse, the dot for Pulse.
    fn show_style(&self) -> Result<()> {
        let pulse = self.pulse();
        for bar in &self.bars {
            bar.SetIsVisible(!pulse)?;
        }
        self.halo.SetIsVisible(pulse)?;
        self.core.SetIsVisible(pulse)
    }

    fn stop_all(&self) -> Result<()> {
        for bar in &self.bars {
            motion::stop(bar, "Scale.Y")?;
        }
        for v in [&self.halo, &self.core] {
            motion::stop(v, "Scale.X")?;
            motion::stop(v, "Scale.Y")?;
            motion::stop(v, "Opacity")?;
        }
        Ok(())
    }

    /// At rest at once (no animation).
    fn rest_now(&self) -> Result<()> {
        for bar in &self.bars {
            set_scale_y(bar, eq_rest_scale())?;
        }
        let (halo, opacity, core) = pulse_look(PULSE_REST);
        set_scale_xy(&self.halo, halo)?;
        self.halo.SetOpacity(opacity)?;
        set_scale_xy(&self.core, core)
    }

    /// Glide from wherever it is to rest.
    fn settle(&self, c: &Compositor) -> Result<()> {
        if self.pulse() {
            let (halo, opacity, core) = pulse_look(PULSE_REST);
            for prop in ["Scale.X", "Scale.Y"] {
                motion::ease(c, &self.halo, prop, halo, REST_GLIDE, 0.0, None)?;
                motion::ease(c, &self.core, prop, core, REST_GLIDE, 0.0, None)?;
            }
            motion::ease(c, &self.halo, "Opacity", opacity, REST_GLIDE, 0.0, None)
        } else {
            for bar in &self.bars {
                motion::ease(c, bar, "Scale.Y", eq_rest_scale(), REST_GLIDE, 0.0, None)?;
            }
            Ok(())
        }
    }

    /// Looping keyframes: the bars bounce at their own periods, the dot breathes.
    fn start_loop(&self, c: &Compositor) -> Result<()> {
        let ease = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.42, Y: 0.0 }, Vector2 { X: 0.58, Y: 1.0 })?;
        let looping = |from: f32, to: f32, period: f64| -> Result<windows::UI::Composition::ScalarKeyFrameAnimation> {
            let a = c.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrame(0.0, from)?;
            a.InsertKeyFrameWithEasingFunction(1.0, to, &ease)?;
            a.SetDuration(secs(period))?;
            a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            a.SetDirection(AnimationDirection::Alternate)?;
            Ok(a)
        };
        if self.pulse() {
            let (h0, o0, c0) = pulse_look(0.25);
            let (h1, o1, c1) = pulse_look(0.85);
            for prop in ["Scale.X", "Scale.Y"] {
                let p = HSTRING::from(prop);
                self.halo.StartAnimation(&p, &looping(h0, h1, PULSE_PERIOD)?)?;
                self.core.StartAnimation(&p, &looping(c0, c1, PULSE_PERIOD)?)?;
            }
            self.halo.StartAnimation(&HSTRING::from("Opacity"), &looping(o0, o1, PULSE_PERIOD)?)
        } else {
            for (i, bar) in self.bars.iter().enumerate() {
                let a = looping(0.25, 1.0, layout::EQ_DURATIONS[i % layout::EQ_DURATIONS.len()])?;
                bar.StartAnimation(&HSTRING::from("Scale.Y"), &a)?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use VisualizerStyle as V;

    #[test]
    fn still_unless_playing_on_screen_in_a_moving_style() {
        for style in V::ALL {
            for current in [Look::Rest, Look::Loop, Look::Live] {
                assert_eq!(look_for(false, style, current), Look::Rest, "{style:?} off screen");
            }
            assert_eq!(look_for(true, V::Off, Look::Live), Look::Rest);
        }
    }

    #[test]
    fn live_styles_loop_until_sound_then_follow_it() {
        for style in [V::Bars, V::Pulse] {
            assert_eq!(look_for(true, style, Look::Rest), Look::Loop, "no sound yet");
            assert_eq!(look_for(true, style, Look::Live), Look::Live, "keeps following");
        }
        assert_eq!(look_for(true, V::Classic, Look::Live), Look::Loop, "Classic never listens");
    }

    #[test]
    fn eq_rests_at_three_points() {
        let h = layout::eq_bar(0).h * eq_rest_scale();
        assert!((h - 3.0).abs() < 1e-4, "{h}");
    }
}
