//! The expanded lyric area and the karaoke fill (macOS; the Windows
//! `app-win/src/lyric_area.rs`).
//!
//! Previous / current / next lines under the transport
//! (`media::lyric_rows`), the neighbours dimmed. On a step forward the lines
//! spring up one row (the style's collapse spring, `position.y`) and the emphasis
//! follows (`dyn_style::lyric_scroll`).
//!
//! Karaoke (`Transition::Karaoke`): a white copy of the current line whose
//! layer mask grows from the text's left edge to its right word by word
//! (`dyn_core::karaoke`): one linear `CAKeyframeAnimation` of the mask's
//! `bounds.size.width`, scheduled when the line starts (or the clock jumps)
//! — Core Animation runs it, no CPU per frame.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use dyn_core::karaoke::LineFill;
use dyn_style::layout as tok_layout;
use dyn_style::lyric_scroll::{arrivals, emphasis, Arrive, Lines, CUR, EMPHASIS_SECS};
use dyn_style::text::TextRole;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSColor, NSTextAlignment, NSTextField, NSView};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{MainThreadMarker, NSArray, NSNumber, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{CAKeyframeAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction};

use super::{flip, layer, role_label};
use crate::motion;

const SCROLL_KEY: &str = "lyricScroll";
const FILL_KEY: &str = "karaokeFill";

/// Rows 0..4 of `media::lyric_rows` (above, previous, current, next) as
/// frames in the expanded page (`widgets::EXPANDED`, bottom-left origin).
fn row_frame(i: usize, translation: bool) -> CGRect {
    flip(tok_layout::media::lyric_rows(translation)[i], crate::widgets::EXPANDED.height)
}

fn num(v: f64) -> Retained<AnyObject> {
    Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_f64(v))))
}

pub(super) struct LyricArea {
    /// Above (the line leaving), previous, current, next.
    rows: [Retained<NSTextField>; 4],
    /// The white copy of the current line, seen through `mask`.
    fill: Retained<NSTextField>,
    mask: Retained<CALayer>,
    /// Off-screen label in the lyric font, for text widths.
    measure: Retained<NSTextField>,
    shown: RefCell<Lines>,
    shown_fill: RefCell<Option<(LineFill, bool)>>,
    translation: Cell<bool>,
}

impl LyricArea {
    /// The rows and the fill, added to `root` (the expanded media page).
    pub(super) fn new(mtm: MainThreadMarker, root: &NSView) -> LyricArea {
        let make = || {
            let t = role_label(mtm, TextRole::Lyric);
            t.setAlignment(NSTextAlignment::Center);
            t.setWantsLayer(true);
            root.addSubview(&t);
            t
        };
        let rows = [make(), make(), make(), make()];
        let fill = make();
        let mask = CALayer::new();
        mask.setAnchorPoint(CGPoint::ZERO);
        mask.setPosition(CGPoint::ZERO);
        mask.setBackgroundColor(Some(&NSColor::blackColor().CGColor()));
        // SAFETY: a plain layer, owned by this area for the fill's lifetime.
        unsafe { layer(&fill).setMask(Some(&mask)) };
        fill.setHidden(true);
        let measure = role_label(mtm, TextRole::Lyric);
        let area = LyricArea {
            rows,
            fill,
            mask,
            measure,
            shown: RefCell::new(Lines::default()),
            shown_fill: RefCell::new(None),
            translation: Cell::new(false),
        };
        area.set_frame(false);
        area
    }

    /// Rows at rest (`translation`: the next line sits below the translation line).
    pub(super) fn set_frame(&self, translation: bool) {
        self.translation.set(translation);
        motion::no_actions(|| {
            for (i, t) in self.rows.iter().enumerate() {
                t.setFrame(row_frame(i, translation));
                layer(t).setOpacity(emphasis(i).0);
            }
            self.fill.setFrame(row_frame(CUR, translation));
        });
    }

    /// Show or hide the whole area (with the lyric row).
    pub(super) fn set_hidden(&self, hidden: bool) {
        for t in &self.rows {
            t.setHidden(hidden);
        }
        if hidden {
            self.fill.setHidden(true);
        }
    }

    /// Text colours of the current line and its neighbours.
    pub(super) fn set_colors(&self, current: &NSColor, neighbour: &NSColor) {
        for (i, t) in self.rows.iter().enumerate() {
            let c = if i == CUR { current } else { neighbour };
            // Refreshes repeat the same colours: a set redraws the row.
            if t.textColor().is_none_or(|old| !old.isEqual(Some(c))) {
                t.setTextColor(Some(c));
            }
        }
    }

    /// Show `new`; a step forward scrolls the lines up when `animate`.
    pub(super) fn set_lines(&self, new: Lines, animate: bool) {
        let old = self.shown.replace(new.clone());
        if old == new {
            return;
        }
        let animate = animate && !crate::motion::fades();
        let (arrive, leaving) = arrivals(&old, &new, animate);
        let texts = [leaving.unwrap_or_default(), new.prev, new.cur, new.next];
        let tr = self.translation.get();
        for (i, text) in texts.iter().enumerate() {
            let t = &self.rows[i];
            t.setStringValue(&NSString::from_str(text));
            let l = layer(t);
            let (op, _) = emphasis(i);
            match arrive[i] {
                Arrive::Still => {
                    l.removeAnimationForKey(&NSString::from_str(SCROLL_KEY));
                    motion::no_actions(|| {
                        t.setFrame(row_frame(i, tr));
                        l.setOpacity(op);
                    });
                }
                Arrive::From(from) => {
                    motion::no_actions(|| t.setFrame(row_frame(i, tr)));
                    // AppKit's y grows upwards: the row below starts lower.
                    let dy = row_frame(from, tr).origin.y - row_frame(i, tr).origin.y;
                    let y = l.position().y;
                    motion::spring_key(&l, motion::springs().collapse, 0.0, 0.0, "position.y", SCROLL_KEY, y + dy, y);
                    motion::fade_from(&l, emphasis(from).0, op, EMPHASIS_SECS, 0.0);
                    if i == CUR {
                        let f = layer(&self.fill);
                        let fy = f.position().y;
                        motion::spring_key(&f, motion::springs().collapse, 0.0, 0.0, "position.y", SCROLL_KEY, fy + dy, fy);
                    }
                }
            }
        }
    }

    /// Width of `text` in the lyric font (the label's insets taken off).
    fn width(&self, text: &str) -> CGFloat {
        let free = NSRect::new(NSPoint::ZERO, NSSize::new(1.0e6, 1.0e6));
        let w = |s: &str| {
            self.measure.setStringValue(&NSString::from_str(s));
            self.measure.cell().map_or(0.0, |c| c.cellSizeForBounds(free).width)
        };
        (w(text) - w("")).max(0.0)
    }

    /// Karaoke over the current line: `fill` in `color` (`None` hides it).
    /// Rescheduled only when the fill or the layout changed.
    pub(super) fn set_karaoke(&self, fill: Option<&LineFill>, color: &NSColor) {
        let fill = fill.filter(|f| f.text == self.shown.borrow().cur);
        let Some(f) = fill else {
            if self.shown_fill.borrow_mut().take().is_some() {
                self.mask.removeAnimationForKey(&NSString::from_str(FILL_KEY));
            }
            self.fill.setHidden(true);
            return;
        };
        self.fill.setTextColor(Some(color));
        let next = Some((f.clone(), self.translation.get()));
        if *self.shown_fill.borrow() == next {
            return;
        }
        *self.shown_fill.borrow_mut() = next;
        self.fill.setStringValue(&NSString::from_str(&f.text));
        let frame = row_frame(CUR, self.translation.get());
        let (w, h) = (frame.size.width, frame.size.height);
        let text_w = self.width(&f.text).min(w);
        let left = (w - text_w) / 2.0;
        let mut widths: Vec<(usize, f32)> = Vec::with_capacity(f.keys.len());
        for k in &f.keys {
            if !widths.iter().any(|(u, _)| *u == k.upto) {
                let lit = f.text.get(..k.upto).map_or(text_w, |s| self.width(s).min(text_w));
                widths.push((k.upto, (left + lit) as f32));
            }
        }
        let width_of = |upto: usize| widths.iter().find(|(u, _)| *u == upto).map_or(left as f32, |(_, x)| *x);
        let sweep = f.sweep(Instant::now(), width_of);
        let key = NSString::from_str(FILL_KEY);
        self.mask.removeAnimationForKey(&key);
        let end = sweep.keys.last().map_or(sweep.from, |k| k.1);
        motion::no_actions(|| self.mask.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(CGFloat::from(end), h))));
        let keys = sweep.normalized();
        if !keys.is_empty() {
            let a = CAKeyframeAnimation::animationWithKeyPath(Some(&NSString::from_str("bounds.size.width")));
            let values: Vec<Retained<AnyObject>> = keys.iter().map(|&(_, x)| num(f64::from(x))).collect();
            // SAFETY: numbers for a scalar key path.
            unsafe { a.setValues(Some(&NSArray::from_retained_slice(&values))) };
            let times: Vec<Retained<NSNumber>> = keys.iter().map(|&(p, _)| NSNumber::new_f64(f64::from(p))).collect();
            a.setKeyTimes(Some(&NSArray::from_retained_slice(&times)));
            let linear = || unsafe { CAMediaTimingFunction::functionWithName(objc2_quartz_core::kCAMediaTimingFunctionLinear) };
            let fns: Vec<_> = (1..keys.len()).map(|_| linear()).collect();
            a.setTimingFunctions(Some(&NSArray::from_retained_slice(&fns)));
            a.setDuration(sweep.duration());
            self.mask.addAnimation_forKey(&a, Some(&key));
        }
        self.fill.setHidden(false);
    }
}
