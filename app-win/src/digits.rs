//! Per-digit number roll (SwiftUI `numericText`, `dyn_style::roll`): a row
//! of one text surface per character, so only the characters that change
//! move. A changed slot's old glyph leaves vertically (up while the value
//! rises) shrinking to `DIGIT_ROLL.scale` and fading, the new one comes in
//! from the other side, staggered from the least significant digit. All of
//! it is compositor springs / key frames started on the change: no CPU per
//! frame, and a glyph is drawn only when its character changes. Each glyph
//! sits at its pen position in one DirectWrite layout of the whole string,
//! so the row spaces (kerning, tabular figures) exactly like the text drawn
//! in one piece.
//!
//! Used for the idle clock (and its battery / CPU text), the compact timer
//! countdown and the activity's level value.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Instant;

use dyn_style::roll::{self, RollDir, DIGIT_ROLL};
use windows::core::{Interface, Result};
use windows::UI::Composition::{Compositor, ContainerVisual, Visual};
use windows_numerics::{Vector2, Vector3};

use crate::layout::{snap, Rect};
use crate::motion::{self, Spring};
use crate::render::{HAlign, Renderer, TextStyle, TextSurface};

/// How a change shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// Set at once (off screen, first value).
    Jump,
    /// Swap the changed glyphs in place, leaving running rolls alone (a
    /// coalesced burst).
    InPlace,
    /// Cross-fade the changed glyphs over the seconds given (the fade path).
    Fade(f64),
    /// Roll the changed glyphs on `spring`, travelling `dir`.
    Roll { spring: Spring, dir: RollDir },
}

/// Left edge of each character box for boxes `widths` wide laid side by
/// side in a frame `frame_w` wide, aligned at `anchor` (0 left, 0.5 centre,
/// 1 right).
pub fn slot_xs(widths: &[f32], frame_w: f32, anchor: f32) -> Vec<f32> {
    let total: f32 = widths.iter().sum();
    let start = if frame_w.is_finite() && total.is_finite() { (frame_w - total) * anchor.clamp(0.0, 1.0) } else { 0.0 };
    let mut x = start;
    widths
        .iter()
        .map(|w| {
            let at = x;
            x += w;
            at
        })
        .collect()
}

/// The roll's change for a value moving from `old` to `new`, on screen
/// (`on_screen`), under the motion `springs`: a jump off screen or for the
/// first value, a cross-fade on the fade path, else a roll whose direction
/// follows the value (`dir` overrides it: a clock always counts up).
pub fn change_for(old: &str, new: &str, on_screen: bool, springs: &dyn_style::Springs, dir: Option<RollDir>) -> Change {
    if !on_screen || old.is_empty() {
        Change::Jump
    } else if springs.fade || !springs.elastic {
        Change::Fade(springs.fade_duration())
    } else {
        Change::Roll { spring: roll::roll_spring(springs), dir: dir.unwrap_or_else(|| roll::direction(old, new)) }
    }
}

fn anchor_of(a: HAlign) -> f32 {
    match a {
        HAlign::Left => 0.0,
        HAlign::Center => 0.5,
        HAlign::Right => 1.0,
    }
}

/// One character position: two faces (old / new glyph) that swap on a roll.
struct Slot {
    faces: [ContainerVisual; 2],
    labels: [TextSurface; 2],
    front: Cell<usize>,
}

/// A row of rolling characters (see the module doc).
pub struct DigitRow {
    root: ContainerVisual,
    renderer: Renderer,
    /// Indexed from the right (slot 0 = the last character).
    slots: RefCell<Vec<Slot>>,
    style: Cell<TextStyle>,
    text: RefCell<String>,
    frame: Cell<Rect>,
    /// Advance of each character drawn alone in the current style (its box).
    widths: RefCell<HashMap<char, f32>>,
    rolled: Cell<Option<Instant>>,
}

const CHANNELS: [&str; 4] = ["Offset.Y", "Opacity", "Scale.X", "Scale.Y"];

impl DigitRow {
    pub fn new(r: &Renderer, parent: &ContainerVisual, style: TextStyle) -> Result<DigitRow> {
        let root = r.compositor().CreateContainerVisual()?;
        // Rolling glyphs leave through the box's edge, not over the pill.
        root.SetClip(&r.compositor().CreateInsetClip()?)?;
        parent.Children()?.InsertAtTop(&root)?;
        Ok(DigitRow {
            root,
            renderer: r.clone(),
            slots: RefCell::new(Vec::new()),
            style: Cell::new(style),
            text: RefCell::new(String::new()),
            frame: Cell::new(Rect::default()),
            widths: RefCell::new(HashMap::new()),
            rolled: Cell::new(None),
        })
    }

    pub fn root(&self) -> &ContainerVisual {
        &self.root
    }

    pub fn text(&self) -> String {
        self.text.borrow().clone()
    }

    fn width(&self, ch: char) -> Result<f32> {
        if let Some(w) = self.widths.borrow().get(&ch) {
            return Ok(*w);
        }
        let w = self.renderer.advance(&ch.to_string(), &self.style.get())?;
        self.widths.borrow_mut().insert(ch, w);
        Ok(w)
    }

    /// The row's box (DIPs in the parent); the characters re-align in it.
    pub fn set_frame(&self, r: Rect) -> Result<()> {
        let k = self.renderer.scale();
        self.root.SetOffset(Vector3 { X: snap(r.x, k), Y: snap(r.y, k), Z: 0.0 })?;
        self.root.SetSize(Vector2 { X: r.w + 2.0, Y: r.h })?;
        if self.frame.replace(r) != r {
            self.layout()?;
        }
        Ok(())
    }

    fn ensure(&self, n: usize) -> Result<()> {
        let c = self.renderer.compositor();
        let mut slots = self.slots.borrow_mut();
        while slots.len() < n {
            let face = || -> Result<(ContainerVisual, TextSurface)> {
                let f = c.CreateContainerVisual()?;
                self.root.Children()?.InsertAtTop(&f)?;
                let l = TextSurface::new(&self.renderer, self.style.get())?;
                f.Children()?.InsertAtTop(l.visual())?;
                Ok((f, l))
            };
            let (f0, l0) = face()?;
            let (f1, l1) = face()?;
            f1.SetOpacity(0.0)?;
            slots.push(Slot { faces: [f0, f1], labels: [l0, l1], front: Cell::new(0) });
        }
        Ok(())
    }

    /// Box of each character of the current text, right-indexed like the
    /// slots: each starts at the character's pen position in one layout of
    /// the whole string ([`Renderer::advances`]: kerning between digits and
    /// ':' kept, tabular figures as styled), as wide as the glyph drawn alone.
    fn boxes(&self, text: &str) -> Result<Vec<Rect>> {
        let chars: Vec<char> = text.chars().collect();
        let widths = chars.iter().map(|&c| self.width(c)).collect::<Result<Vec<f32>>>()?;
        let style = self.style.get();
        let steps = self.renderer.advances(text, &style)?.filter(|a| a.len() == widths.len()).unwrap_or_else(|| widths.clone());
        let f = self.frame.get();
        let xs = slot_xs(&steps, f.w, anchor_of(style.align));
        // A little slack so pixel snapping never clips a glyph.
        Ok(xs.iter().zip(&widths).rev().map(|(&x, &w)| Rect::new(x, 0.0, w + 1.0, f.h)).collect())
    }

    /// Re-place every glyph for the current text, frame and style (at once).
    fn layout(&self) -> Result<()> {
        let text = self.text.borrow().clone();
        let boxes = self.boxes(&text)?;
        self.ensure(boxes.len())?;
        // Each glyph's pen at its box's left edge (see `boxes`).
        let mut style = self.style.get();
        style.align = HAlign::Left;
        let chars: Vec<char> = text.chars().rev().collect();
        for (i, s) in self.slots.borrow().iter().enumerate() {
            let front = s.front.get();
            match (boxes.get(i), chars.get(i)) {
                (Some(b), Some(ch)) => {
                    s.labels[front].set_content(&ch.to_string(), style, *b)?;
                    s.labels[1 - front].set_content("", style, *b)?;
                    for f in &s.faces {
                        f.SetCenterPoint(Vector3 { X: b.x + b.w / 2.0, Y: b.h / 2.0, Z: 0.0 })?;
                    }
                }
                _ => {
                    for l in &s.labels {
                        l.set_text("")?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Show `text`, changing as `how` says (only the characters that differ
    /// move; a length change re-aligns the rest at once).
    pub fn set_text(&self, c: &Compositor, text: &str, how: Change) -> Result<()> {
        let old = self.text.replace(text.to_string());
        if old == text {
            return Ok(());
        }
        let how = match how {
            Change::Roll { .. } if self.rolled.get().is_some_and(|t| t.elapsed().as_secs_f64() < DIGIT_ROLL.coalesce) => {
                Change::InPlace
            }
            h => h,
        };
        if matches!(how, Change::Roll { .. } | Change::Fade(_)) {
            self.rolled.set(Some(Instant::now()));
        }
        let plan = roll::slots(&old, text);
        let boxes = self.boxes(text)?;
        self.ensure(plan.len().max(boxes.len()))?;
        // Each glyph's pen at its box's left edge (see `boxes`).
        let mut style = self.style.get();
        style.align = HAlign::Left;
        let h = self.frame.get().h;
        let slots = self.slots.borrow();
        for (i, slot) in slots.iter().enumerate() {
            // `plan` is left to right; slots count from the right.
            let p = plan.len().checked_sub(i + 1).map(|j| plan[j]);
            let b = boxes.get(i).copied();
            let front = slot.front.get();
            let Some(p) = p else {
                for l in &slot.labels {
                    l.set_text("")?;
                }
                continue;
            };
            let new = p.new.map(|ch| ch.to_string()).unwrap_or_default();
            let place = |l: &TextSurface, s: &str| -> Result<()> {
                match b {
                    Some(b) => l.set_content(s, style, b),
                    None => l.set_text(s),
                }
            };
            if let Some(b) = b {
                for f in &slot.faces {
                    f.SetCenterPoint(Vector3 { X: b.x + b.w / 2.0, Y: b.h / 2.0, Z: 0.0 })?;
                }
            }
            if !p.changed {
                place(&slot.labels[front], &new)?;
                continue;
            }
            match how {
                Change::Jump => {
                    for f in &slot.faces {
                        for ch in CHANNELS {
                            motion::stop(f, ch)?;
                        }
                        f.SetOffset(Vector3::default())?;
                        f.SetScale(Vector3 { X: 1.0, Y: 1.0, Z: 1.0 })?;
                    }
                    slot.faces[front].SetOpacity(1.0)?;
                    slot.faces[1 - front].SetOpacity(0.0)?;
                    place(&slot.labels[front], &new)?;
                    slot.labels[1 - front].set_text("")?;
                }
                Change::InPlace => place(&slot.labels[front], &new)?,
                Change::Fade(d) => {
                    let back = 1 - front;
                    place(&slot.labels[back], &new)?;
                    slot.front.set(back);
                    motion::ease(c, &slot.faces[front], "Opacity", 0.0, d, 0.0, None)?;
                    motion::ease(c, &slot.faces[back], "Opacity", 1.0, d, 0.0, None)?;
                }
                Change::Roll { spring, dir } => {
                    let back = 1 - front;
                    place(&slot.labels[back], &new)?;
                    slot.front.set(back);
                    roll_face(c, &slot.faces[front], false, dir, h, spring, p.delay)?;
                    roll_face(c, &slot.faces[back], true, dir, h, spring, p.delay)?;
                }
            }
        }
        Ok(())
    }
}

/// One face of a rolling slot: the incoming one (`incoming`) springs from
/// the far end to rest, the outgoing one to the other end; both scale and
/// fade at the ends.
fn roll_face(c: &Compositor, f: &ContainerVisual, incoming: bool, dir: RollDir, h: f32, spring: Spring, delay: f64) -> Result<()> {
    let v: Visual = f.cast()?;
    let small = DIGIT_ROLL.scale as f32;
    let fade = spring.duration * 0.6;
    if incoming {
        let from = dir.incoming_from(h);
        motion::spring_from(c, &v, "Offset.Y", from, 0.0, 0.0, spring, delay)?;
        for p in ["Scale.X", "Scale.Y"] {
            motion::spring_from(c, &v, p, small, 0.0, 1.0, spring, delay)?;
        }
        v.SetOpacity(0.0)?;
        motion::ease(c, &v, "Opacity", 1.0, fade, delay, Some(motion::CONTENT_EASE))
    } else {
        let to = dir.outgoing_to(h);
        let (y, vy) = motion::state(&v, "Offset.Y")?.unwrap_or((0.0, 0.0));
        motion::spring_from(c, &v, "Offset.Y", y as f32, vy as f32, to, spring, delay)?;
        for p in ["Scale.X", "Scale.Y"] {
            let (s, vs) = motion::state(&v, p)?.unwrap_or((1.0, 0.0));
            motion::spring_from(c, &v, p, s as f32, vs as f32, small, spring, delay)?;
        }
        motion::ease(c, &v, "Opacity", 0.0, fade, delay, Some(motion::CONTENT_EASE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_style::{springs_for, MotionStyle, Springs};

    #[test]
    fn slots_line_up_at_the_anchor() {
        let w = [8.0, 8.0, 4.0, 8.0, 8.0];
        assert_eq!(slot_xs(&w, 100.0, 0.0), vec![0.0, 8.0, 16.0, 20.0, 28.0]);
        assert_eq!(slot_xs(&w, 100.0, 1.0), vec![64.0, 72.0, 80.0, 84.0, 92.0]);
        assert_eq!(slot_xs(&w, 100.0, 0.5)[0], 32.0);
        assert_eq!(slot_xs(&[], 100.0, 0.5), Vec::<f32>::new());
        assert_eq!(slot_xs(&w, f32::NAN, 0.5)[0], 0.0);
    }

    #[test]
    fn changes_roll_on_screen_fade_on_the_fade_path() {
        let n = Springs::NATURAL;
        assert_eq!(change_for("", "12:04", true, &n, None), Change::Jump);
        assert_eq!(change_for("12:04", "12:05", false, &n, None), Change::Jump);
        let spring = roll::roll_spring(&n);
        assert_eq!(change_for("12:04", "12:05", true, &n, None), Change::Roll { spring, dir: RollDir::Up });
        assert_eq!(change_for("24:59", "24:58", true, &n, None), Change::Roll { spring, dir: RollDir::Down });
        assert_eq!(change_for("12:59", "1:00", true, &n, Some(RollDir::Up)), Change::Roll { spring, dir: RollDir::Up });
        let off = springs_for(MotionStyle::Off, false, false);
        assert_eq!(change_for("1", "2", true, &off, None), Change::Fade(off.fade_duration()));
        // Natural roll: 0.35 s, within Apple's numeric-text feel.
        assert!((spring.duration - 0.35).abs() < 1e-9 && spring.duration <= DIGIT_ROLL.max_duration);
    }
}
