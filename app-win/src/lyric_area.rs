//! The expanded lyric area and the karaoke fill.
//!
//! [`LyricArea`]: the previous, current and next lyric lines under the media
//! transport (`media::LYRIC_PREV` / `LYRIC` / `LYRIC_NEXT`); the current one
//! emphasised, its neighbours dimmed and a little smaller. When the lyrics
//! move on by a line every line springs up one row (`Spring::SMOOTH`) while
//! the emphasis follows the current line — one spring per row, started on
//! the line change and run by the compositor.
//!
//! [`KaraokeFill`] (`Transition::Karaoke`): an accent copy of a line over the
//! dimmed line, seen through an inset clip whose right edge sweeps across
//! the text word by word (`dyn_core::karaoke`): one linear keyframe
//! animation scheduled when the line starts (or the clock jumps), so the fill
//! costs no CPU per frame.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use dyn_core::karaoke::LineFill;
use windows::core::{Interface, Result, HSTRING};
use windows::UI::Composition::{CompositionObject, Compositor, ContainerVisual, InsetClip, Visual};
use windows_numerics::{Vector2, Vector3};

use crate::layout::{media, snap, Rect};
use crate::motion::{self, Curve, Spring, CONTENT_EASE};
use crate::render::{HAlign, Renderer, Rgba, TextStyle, TextSurface};

/// The line scroll.
const SCROLL: Spring = Spring::SMOOTH;
/// Emphasis (opacity / scale) follows the scroll over its settle time.
const EMPHASIS: (f64, Curve) = (EMPHASIS_SECS, CONTENT_EASE);

fn child(c: &Compositor, parent: &ContainerVisual) -> Result<ContainerVisual> {
    let v = c.CreateContainerVisual()?;
    parent.Children()?.InsertAtTop(&v)?;
    Ok(v)
}

// ---------------------------------------------------------------- karaoke fill

/// An accent copy of a line, lit up to the fill's edge (see module docs).
pub struct KaraokeFill {
    root: ContainerVisual,
    clip: InsetClip,
    label: TextSurface,
    renderer: Renderer,
    /// What runs (fill, box, style): a repeat does not restart it.
    shown: RefCell<Option<(LineFill, Rect, TextStyle)>>,
}

impl KaraokeFill {
    pub fn new(r: &Renderer, parent: &ContainerVisual, style: TextStyle) -> Result<KaraokeFill> {
        let c = r.compositor();
        let root = child(c, parent)?;
        let clip = c.CreateInsetClip()?;
        root.SetClip(&clip)?;
        let label = TextSurface::new(r, style)?;
        root.Children()?.InsertAtTop(&label.visual().cast::<Visual>()?)?;
        root.SetIsVisible(false)?;
        Ok(KaraokeFill { root, clip, label, renderer: r.clone(), shown: RefCell::new(None) })
    }

    /// Show `fill` in `style` (its colour is the fill's) over `frame` (in
    /// the parent), or hide it (`None`). The sweep is (re)scheduled only
    /// when the fill, box or style changed.
    pub fn show(&self, fill: Option<&LineFill>, style: TextStyle, frame: Rect) -> Result<()> {
        let Some(f) = fill.filter(|_| frame.w > 0.0 && frame.h > 0.0) else {
            if self.shown.borrow_mut().take().is_some() {
                self.clip.cast::<CompositionObject>()?.StopAnimation(&HSTRING::from("RightInset"))?;
            }
            return self.root.SetIsVisible(false);
        };
        let next = Some((f.clone(), frame, style));
        if *self.shown.borrow() == next {
            return Ok(());
        }
        *self.shown.borrow_mut() = next;
        let (w, h) = (frame.w, frame.h);
        self.root.SetOffset(Vector3 { X: frame.x, Y: frame.y, Z: 0.0 })?;
        self.root.SetSize(Vector2 { X: w, Y: h })?;
        self.label.set_content(&f.text, style, Rect::new(0.0, 0.0, w, h))?;
        // Where the text starts in the box, and the width of each lit prefix.
        let r = &self.renderer;
        let text_w = r.measure(&f.text, &style)?.min(w);
        let left = match style.align {
            HAlign::Left => 0.0,
            HAlign::Center => (w - text_w) / 2.0,
            HAlign::Right => w - text_w,
        };
        let mut widths: Vec<(usize, f32)> = Vec::with_capacity(f.keys.len());
        for k in &f.keys {
            if !widths.iter().any(|(u, _)| *u == k.upto) {
                let lit = f.text.get(..k.upto).map_or(Ok(text_w), |s| r.measure(s, &style))?;
                widths.push((k.upto, left + lit.min(text_w)));
            }
        }
        let width_of = |upto: usize| widths.iter().find(|(u, _)| *u == upto).map_or(left, |(_, x)| *x);
        let sweep = f.sweep(Instant::now(), width_of);
        let clip = self.clip.cast::<CompositionObject>()?;
        let right = HSTRING::from("RightInset");
        clip.StopAnimation(&right)?;
        self.clip.SetLeftInset(0.0)?;
        self.clip.SetTopInset(0.0)?;
        self.clip.SetBottomInset(0.0)?;
        self.clip.SetRightInset(w - sweep.from)?;
        let keys = sweep.normalized();
        if !keys.is_empty() {
            let c = r.compositor();
            let linear = c.CreateLinearEasingFunction()?;
            let a = c.CreateScalarKeyFrameAnimation()?;
            for (progress, x) in keys {
                a.InsertKeyFrameWithEasingFunction(progress, w - x, &linear)?;
            }
            a.SetDuration(motion::secs(sweep.duration()))?;
            clip.StartAnimation(&right, &a)?;
        }
        self.root.SetIsVisible(true)
    }
}

// ---------------------------------------------------------------- lyric area

use dyn_style::lyric_scroll::{arrivals, emphasis, Arrive, CUR, EMPHASIS_SECS};
pub use dyn_style::lyric_scroll::Lines;

struct Row {
    v: ContainerVisual,
    label: TextSurface,
}

/// Previous / current / next lyric lines (see module docs).
pub struct LyricArea {
    /// At `media::lyric_area`, clipped to it.
    pub root: ContainerVisual,
    rows: [Row; 5],
    /// The karaoke fill over the current line.
    pub fill: KaraokeFill,
    shown: RefCell<Lines>,
    translation: Cell<bool>,
    scale: Cell<f32>,
    style: Cell<TextStyle>,
}

impl LyricArea {
    pub fn new(r: &Renderer, parent: &ContainerVisual, style: TextStyle) -> Result<LyricArea> {
        let c = r.compositor();
        let root = child(c, parent)?;
        root.SetClip(&c.CreateInsetClip()?)?;
        let row = || -> Result<Row> {
            let v = child(c, &root)?;
            let label = TextSurface::new(r, style)?;
            v.Children()?.InsertAtTop(&label.visual().cast::<Visual>()?)?;
            Ok(Row { v, label })
        };
        let rows = [row()?, row()?, row()?, row()?, row()?];
        let fill = KaraokeFill::new(r, &rows[CUR].v, style)?;
        let area = LyricArea {
            root,
            rows,
            fill,
            shown: RefCell::new(Lines::default()),
            translation: Cell::new(false),
            scale: Cell::new(1.0),
            style: Cell::new(style),
        };
        area.set_frame(false, 1.0)?;
        Ok(area)
    }

    /// Rect of row `i` inside the area.
    fn row_rect(&self, i: usize) -> Rect {
        let tr = self.translation.get();
        let a = media::lyric_area(tr);
        let r = media::lyric_rows(tr)[i];
        Rect::new(r.x - a.x, r.y - a.y, r.w, r.h)
    }

    /// Place the area (`translation`: the next line sits below the
    /// translation line) at UI scale `k`; rows go to rest.
    pub fn set_frame(&self, translation: bool, k: f32) -> Result<()> {
        self.translation.set(translation);
        self.scale.set(k);
        let a = media::lyric_area(translation);
        self.root.SetOffset(Vector3 { X: snap(a.x, k), Y: snap(a.y, k), Z: 0.0 })?;
        self.root.SetSize(Vector2 { X: a.w, Y: a.h })?;
        for (i, row) in self.rows.iter().enumerate() {
            let r = self.row_rect(i);
            row.v.SetSize(Vector2 { X: r.w, Y: r.h })?;
            row.v.SetCenterPoint(Vector3 { X: r.w / 2.0, Y: r.h / 2.0, Z: 0.0 })?;
            row.label.set_frame(Rect::new(0.0, 0.0, r.w, r.h))?;
            // A running scroll keeps going (it ends where the row rests).
            if !motion::moving(&row.v, &["Offset.Y"])? {
                motion::rest(&row.v, "Offset.Y", snap(r.y, k))?;
                row.v.SetOffset(Vector3 { X: snap(r.x, k), Y: snap(r.y, k), Z: 0.0 })?;
            }
        }
        Ok(())
    }

    /// Text colours: the current line and its neighbours (dimmed by their
    /// rows' opacity).
    pub fn set_colors(&self, current: Rgba, neighbour: Rgba) -> Result<()> {
        for (i, row) in self.rows.iter().enumerate() {
            row.label.set_color(if i == CUR { current } else { neighbour })?;
        }
        Ok(())
    }

    /// Show `new`; a step forward scrolls the lines up when `animate`.
    pub fn set_lines(&self, c: &Compositor, new: Lines, animate: bool) -> Result<()> {
        let old = self.shown.replace(new.clone());
        if old == new {
            return Ok(());
        }
        let (arrive, leaving) = arrivals(&old, &new, animate);
        let texts = [leaving.unwrap_or_default(), new.prev, new.cur, new.next];
        for (i, text) in texts.iter().enumerate() {
            self.rows[i].label.set_text(text)?;
            self.arrive(c, i, arrive[i])?;
        }
        Ok(())
    }

    /// Bring row `i` to its place and emphasis (see [`Arrive`]).
    fn arrive(&self, c: &Compositor, i: usize, how: Arrive) -> Result<()> {
        let k = self.scale.get();
        let v = &self.rows[i].v;
        let to_y = snap(self.row_rect(i).y, k);
        let (op, sc) = emphasis(i);
        match how {
            Arrive::Still => {
                motion::rest(v, "Offset.Y", to_y)?;
                v.SetOffset(Vector3 { X: snap(self.row_rect(i).x, k), Y: to_y, Z: 0.0 })?;
                for p in ["Opacity", "Scale.X", "Scale.Y"] {
                    motion::stop(v, p)?;
                }
                v.SetOpacity(op)?;
                v.SetScale(Vector3 { X: sc, Y: sc, Z: 1.0 })
            }
            Arrive::From(from) => {
                let from_y = snap(media::lyric_scroll_from(self.translation.get())[i] - media::lyric_area(self.translation.get()).y, k);
                debug_assert!(from == i + 1, "rows move up one");
                let (op0, sc0) = emphasis(from);
                motion::spring_from(c, v, "Offset.Y", from_y, 0.0, to_y, SCROLL, 0.0)?;
                v.SetOpacity(op0)?;
                v.SetScale(Vector3 { X: sc0, Y: sc0, Z: 1.0 })?;
                let (secs, curve) = EMPHASIS;
                motion::ease(c, v, "Opacity", op, secs, 0.0, Some(curve))?;
                motion::ease(c, v, "Scale.X", sc, secs, 0.0, Some(curve))?;
                motion::ease(c, v, "Scale.Y", sc, secs, 0.0, Some(curve))
            }
        }
    }

    /// Karaoke over the current line: `fill` in `fill_color` (`None` hides it).
    pub fn set_karaoke(&self, fill: Option<&LineFill>, fill_color: Rgba) -> Result<()> {
        let mut style = self.style.get();
        style.color = fill_color;
        let r = self.row_rect(CUR);
        // Only over the line it belongs to.
        let fill = fill.filter(|f| f.text == self.shown.borrow().cur);
        self.fill.show(fill, style, Rect::new(0.0, 0.0, r.w, r.h))
    }
}
