//! Long titles: a trailing fade mask instead of "…" (compact text, lyric
//! pill), and the expanded title's Apple Music-style marquee.
//!
//! Both only exist while the text overflows its box: a title that fits has no
//! mask (no offscreen pass) and no animation. The marquee is a pair of
//! repeating Core Animation keyframe animations armed once per title (the
//! strip's translation and the mask's leading edge, same begin time and
//! period) — no timers, nothing per frame on our side.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::MainThreadOnly;
use objc2::runtime::Bool;
use objc2_app_kit::{NSColor, NSGraphicsContext, NSImage, NSLineBreakMode, NSTextAlignment, NSTextField, NSView};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{MainThreadMarker, NSArray, NSNumber, NSRect, NSString};
use objc2_quartz_core::{CAGradientLayer, CAKeyframeAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction};

use dyn_style::marquee::{fade_locations, fade_share, overflows, plan as marquee_plan, Order, Plan as MarqueePlan};
use dyn_style::timing::MARQUEE;

use crate::motion;

// ---------------------------------------------------------------- pure
// Overflow, the loop plan and the fade shares are `dyn_style::marquee`
// (one rule with Windows); what's here is macOS-only.

/// Widest title snapshot (points) the marquee scrolls; wider stays faded.
pub const MAX_TILE: f64 = 4096.0;

/// What a title update has to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// Nothing.
    Same,
    /// Only the paint (colour, backing scale) changed: redraw the snapshots
    /// in place, keep a running loop (no dwell restart).
    Refresh,
    /// Text, font, box, width or look changed: set up again (restarts).
    Rebuild,
}

/// Geometry part of a title's set-up.
#[derive(Clone, Debug, PartialEq)]
pub struct TitleLayout {
    pub text: String,
    pub font: f64,
    pub box_w: f64,
    pub text_w: f64,
    pub look: Look,
}

/// Compare a title's set-up (`layout`, paint `P`) with the previous one.
pub fn title_change<P: PartialEq>(prev: Option<&(TitleLayout, P)>, next: &(TitleLayout, P)) -> Change {
    match prev {
        Some((l, p)) if *l == next.0 => {
            if *p == next.1 { Change::Same } else { Change::Refresh }
        }
        _ => Change::Rebuild,
    }
}

/// A multi-line label fades only when leading-aligned: one mask spans every
/// line, so with Centre / Right alignment it would fade lines that fit. Those
/// pills clip the overflowing line instead.
pub fn fade_allowed(lines: usize, leading_aligned: bool) -> bool {
    lines <= 1 || leading_aligned
}

/// How a title is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// Fits: plain label, no mask.
    Fit,
    /// Overflows, but still: trailing fade (collapsed, hidden, Reduce Motion).
    Faded,
    /// Overflows and shown: marquee.
    Scroll,
}

/// Look of a `text_w` title in a `box_w` box.
pub fn look(text_w: f64, box_w: f64, shown: bool, reduce_motion: bool) -> Look {
    if !overflows(text_w, box_w) {
        Look::Fit
    } else if shown && !reduce_motion && text_w <= MAX_TILE {
        Look::Scroll
    } else {
        Look::Faded
    }
}

// ---------------------------------------------------------------- layers

fn num(v: f64) -> Retained<AnyObject> {
    Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_f64(v))))
}

fn numbers(v: &[f64]) -> Retained<NSArray<NSNumber>> {
    NSArray::from_retained_slice(&v.iter().map(|&x| NSNumber::new_f64(x)).collect::<Vec<_>>())
}

/// Opaque in the middle, clear at both ends (positions set by `locations`).
fn fade_mask() -> Retained<CAGradientLayer> {
    let m = CAGradientLayer::new();
    let c = |a: f64| unsafe { Retained::cast_unchecked::<AnyObject>(NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, a).CGColor()) };
    unsafe { m.setColors(Some(&NSArray::from_retained_slice(&[c(0.0), c(1.0), c(1.0), c(0.0)]))) };
    m.setStartPoint(CGPoint::new(0.0, 0.5));
    m.setEndPoint(CGPoint::new(1.0, 0.5));
    m
}

/// Labels that fade instead of truncating draw past their edge (clipped).
pub fn clip_text(label: &NSTextField) {
    label.setLineBreakMode(NSLineBreakMode::ByClipping);
    label.setWantsLayer(true);
}

/// Trailing fade on `label` while its text (`text_w` wide, measured the way
/// the island sizes the label) overflows its frame; no mask (no offscreen
/// pass) otherwise.
pub fn trailing_fade(label: &NSTextField, text_w: CGFloat) {
    let Some(l) = label.layer() else { return };
    let w = label.frame().size.width;
    let lines = label.stringValue().to_string().lines().count();
    let leading = label.alignment() == NSTextAlignment::Left || label.alignment() == NSTextAlignment::Natural;
    let on = fade_allowed(lines, leading) && overflows(text_w, w);
    set_mask(&l, on.then_some(fade_share(MARQUEE.fade, w, false)), 0.0);
}

/// Give `to` the same edge fade `from` has now (none → none), at `to`'s
/// size: a snapshot of a faded label fades like the label.
pub fn copy_fade(from: &CALayer, to: &CALayer) {
    let mask = from.mask().and_then(|m| m.downcast::<CAGradientLayer>().ok());
    let locations = mask.and_then(|m| m.locations());
    motion::no_actions(|| match locations {
        None => unsafe { to.setMask(None) },
        Some(loc) => {
            let m = fade_mask();
            m.setFrame(to.bounds());
            m.setLocations(Some(&loc));
            unsafe { to.setMask(Some(&m)) };
        }
    });
}

/// Mask `l` with a fade of `trailing` (share of its width; `None` = no mask)
/// and `leading`.
fn set_mask(l: &CALayer, trailing: Option<f64>, leading: f64) {
    motion::no_actions(|| match trailing {
        None => {
            if l.mask().is_some() {
                unsafe { l.setMask(None) };
            }
        }
        Some(t) => {
            let mask = l.mask().and_then(|m| m.downcast::<CAGradientLayer>().ok()).unwrap_or_else(|| {
                let m = fade_mask();
                unsafe { l.setMask(Some(&m)) };
                m
            });
            mask.setFrame(l.bounds());
            mask.setLocations(Some(&numbers(&fade_locations(leading, t))));
        }
    });
}

/// The expanded title: a clipped box holding the label and, while scrolling,
/// a strip layer with two snapshots of it (title, gap, title).
///
/// The strip is layer contents, not views: AppKit draws a view only inside
/// its ancestors' bounds, so a label wider than the box would come out blank
/// past the box's edge once it scrolls in.
pub struct TitleMarquee {
    pub boxv: Retained<NSView>,
    pub label: Retained<NSTextField>,
    /// Off-screen twin of `label`, sized to its text, drawn into the strip.
    copy: Retained<NSTextField>,
    strip: Retained<CALayer>,
    tiles: [Retained<CALayer>; 2],
    /// What is set up now.
    state: RefCell<Option<TitleState>>,
}

/// Set-up now: layout plus paint (colour by value — `NSColor` equality is
/// `isEqual:` — and backing scale).
type TitleState = (TitleLayout, (Option<Retained<NSColor>>, CGFloat));

const KEY_SCROLL: &str = "marquee";
const KEY_FADE: &str = "marqueeFade";

impl TitleMarquee {
    /// Wrap `label` in a box at `frame`; `copy` is a label styled like it.
    pub fn new(mtm: MainThreadMarker, label: Retained<NSTextField>, copy: Retained<NSTextField>, frame: NSRect) -> Self {
        let boxv = NSView::initWithFrame(NSView::alloc(mtm), frame);
        boxv.setWantsLayer(true);
        let bounds = NSRect::new(CGPoint::ZERO, frame.size);
        clip_text(&label);
        label.setFrame(bounds);
        boxv.addSubview(&label);
        clip_text(&copy);
        let strip = CALayer::new();
        strip.setAnchorPoint(CGPoint::ZERO);
        strip.setHidden(true);
        let tiles = [CALayer::new(), CALayer::new()];
        for t in &tiles {
            strip.addSublayer(t);
        }
        if let Some(l) = boxv.layer() {
            l.setMasksToBounds(true);
            l.addSublayer(&strip);
        }
        TitleMarquee { boxv, label, copy, strip, tiles, state: RefCell::new(None) }
    }

    /// Re-decide fit / fade / scroll for the label's text; `shown` = the
    /// expanded media page is on screen. A no-op when nothing changed, so a
    /// running marquee keeps going; a new title restarts it (after the dwell).
    pub fn update(&self, shown: bool) {
        let text = self.label.stringValue().to_string();
        let font = self.label.font().map_or(0.0, |f| f.pointSize());
        let color = self.label.textColor();
        let size = self.boxv.frame().size;
        // Measure only a new text (`render_content` runs on every tick).
        let known = self.state.borrow().as_ref().filter(|(l, _)| l.text == text && l.font == font).map(|(l, _)| l.text_w);
        // `label_width`, like every other mac measurement (the pill sizing,
        // the morph's title refs), so overflow and morph use one number.
        let text_w = known.unwrap_or_else(|| crate::island::label_width(&self.label));
        let look = look(text_w, size.width, shown, crate::accessibility::reduce_motion());
        let scale = self.scale();
        let next: TitleState = (TitleLayout { text, font, box_w: size.width, text_w, look }, (color, scale));
        let prev = self.state.replace(Some(next.clone()));
        match title_change(prev.as_ref(), &next) {
            Change::Same => return,
            // Pause / play recolour or a move to another display: the label
            // redraws itself; a scrolling strip gets fresh snapshots.
            Change::Refresh => {
                if look == Look::Scroll {
                    self.refresh_tiles();
                }
                return;
            }
            Change::Rebuild => {}
        }
        let Some(bl) = self.boxv.layer() else { return };
        self.strip.removeAnimationForKey(&NSString::from_str(KEY_SCROLL));
        if let Some(m) = bl.mask() {
            m.removeAnimationForKey(&NSString::from_str(KEY_FADE));
        }
        // Both ends fade while scrolling, the trailing end only otherwise.
        let fade = fade_share(MARQUEE.fade, size.width, look == Look::Scroll);
        let plan = marquee_plan(text_w, size.width, MARQUEE).filter(|_| look == Look::Scroll);
        motion::no_actions(|| {
            self.label.setFrame(NSRect::new(CGPoint::ZERO, size));
            match plan {
                None => {
                    self.strip.setHidden(true);
                    for t in &self.tiles {
                        unsafe { t.setContents(None) };
                    }
                    self.label.setHidden(false);
                }
                Some(p) => {
                    let tile = CGSize::new(text_w.ceil(), size.height);
                    let image = self.snapshot(tile);
                    let contents = image.layerContentsForContentsScale(scale);
                    let contents_scale = image.recommendedLayerContentsScale(scale);
                    for (n, t) in self.tiles.iter().enumerate() {
                        t.setFrame(CGRect::new(CGPoint::new(n as f64 * p.distance, 0.0), tile));
                        t.setContentsScale(contents_scale);
                        unsafe { t.setContents(Some(&contents)) };
                    }
                    self.strip.setFrame(CGRect::new(CGPoint::ZERO, CGSize::new(p.distance + tile.width, size.height)));
                    self.strip.setHidden(false);
                    self.label.setHidden(true);
                }
            }
        });
        set_mask(&bl, (look != Look::Fit).then_some(fade), 0.0);
        if let Some(p) = plan {
            self.run(&self.strip, &bl, p, fade);
        }
    }

    /// Redraw the strip's snapshots in place (same geometry, same animation).
    fn refresh_tiles(&self) {
        let size = self.tiles[0].bounds().size;
        let scale = self.scale();
        let image = self.snapshot(size);
        let contents = image.layerContentsForContentsScale(scale);
        let contents_scale = image.recommendedLayerContentsScale(scale);
        motion::no_actions(|| {
            for t in &self.tiles {
                t.setContentsScale(contents_scale);
                unsafe { t.setContents(Some(&contents)) };
            }
        });
    }

    /// Backing scale of the island's display (2 before it has a window).
    fn scale(&self) -> CGFloat {
        self.boxv.window().map_or(2.0, |w| w.backingScaleFactor())
    }

    /// The label's text drawn exactly as the label draws it, `size` points
    /// (resolution independent: rendered at the layer's scale).
    fn snapshot(&self, size: CGSize) -> Retained<NSImage> {
        let copy = self.copy.clone();
        copy.setStringValue(&self.label.stringValue());
        copy.setFont(self.label.font().as_deref());
        copy.setTextColor(self.label.textColor().as_deref());
        copy.setAlignment(NSTextAlignment::Left);
        copy.setFrame(NSRect::new(CGPoint::ZERO, size));
        let draw = block2::RcBlock::new(move |rect: NSRect| -> Bool {
            if let Some(ctx) = NSGraphicsContext::currentContext() {
                copy.displayRectIgnoringOpacity_inContext(rect, &ctx);
            }
            Bool::YES
        });
        NSImage::imageWithSize_flipped_drawingHandler(size, false, &draw)
    }

    /// Arm the loop: the strip scrolls `distance` after `dwell` (linear), the
    /// mask's leading edge fades in and out with it; same begin and period.
    fn run(&self, strip: &CALayer, boxl: &CALayer, p: MarqueePlan, fade: f64) {
        let Some(mask) = boxl.mask() else { return };
        let begin = objc2_quartz_core::CACurrentMediaTime();
        let period = motion::secs(p.period());
        let linear = || unsafe { CAMediaTimingFunction::functionWithName(objc2_quartz_core::kCAMediaTimingFunctionLinear) };
        let keyed = |path: &str, values: Vec<Retained<AnyObject>>, times: &[f64]| {
            let a = CAKeyframeAnimation::animationWithKeyPath(Some(&NSString::from_str(path)));
            // SAFETY: values match the key path (numbers / number arrays).
            unsafe { a.setValues(Some(&NSArray::from_retained_slice(&values))) };
            a.setKeyTimes(Some(&numbers(times)));
            let fns: Vec<_> = (1..times.len()).map(|_| linear()).collect();
            a.setTimingFunctions(Some(&NSArray::from_retained_slice(&fns)));
            a.setDuration(period);
            a.setRepeatCount(f32::INFINITY);
            a.setBeginTime(begin);
            a
        };
        let dx = -p.distance;
        let (start, end) = p.scroll_span(Order::DwellFirst);
        let scroll = keyed("transform.translation.x", vec![num(0.0), num(0.0), num(dx)], &[0.0, start, end]);
        strip.addAnimation_forKey(&scroll, Some(&NSString::from_str(KEY_SCROLL)));
        let keys = p.leading_keys(Order::DwellFirst);
        let values = keys
            .iter()
            .map(|&(_, on)| Retained::into_super(Retained::into_super(numbers(&fade_locations(on * fade, fade)))))
            .collect();
        let times: Vec<f64> = keys.iter().map(|&(t, _)| t).collect();
        let edge = keyed("locations", values, &times);
        mask.addAnimation_forKey(&edge, Some(&NSString::from_str(KEY_FADE)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks() {
        assert_eq!(look(100.0, 290.0, true, false), Look::Fit);
        assert_eq!(look(400.0, 290.0, true, false), Look::Scroll);
        // Collapsed / hidden or Reduce Motion: still, with the fade.
        assert_eq!(look(400.0, 290.0, false, false), Look::Faded);
        assert_eq!(look(400.0, 290.0, true, true), Look::Faded);
    }

    #[test]
    fn huge_titles_stay_faded() {
        assert_eq!(look(MAX_TILE, 290.0, true, false), Look::Scroll);
        assert_eq!(look(MAX_TILE + 1.0, 290.0, true, false), Look::Faded);
    }

    #[test]
    fn restart_only_on_layout_refresh_on_paint() {
        let l = |text: &str, box_w: f64| TitleLayout { text: text.into(), font: 15.0, box_w, text_w: 400.0, look: Look::Scroll };
        let a = (l("A", 290.0), (1u32, 2.0));
        assert_eq!(title_change(None, &a), Change::Rebuild);
        assert_eq!(title_change(Some(&a), &a.clone()), Change::Same);
        // Colour change (pause / play) or scale change (other display): refresh.
        assert_eq!(title_change(Some(&a), &(l("A", 290.0), (2, 2.0))), Change::Refresh);
        assert_eq!(title_change(Some(&a), &(l("A", 290.0), (1, 1.0))), Change::Refresh);
        // New text or frame: restart (dwell again).
        assert_eq!(title_change(Some(&a), &(l("B", 290.0), (1, 2.0))), Change::Rebuild);
        assert_eq!(title_change(Some(&a), &(l("A", 300.0), (1, 2.0))), Change::Rebuild);
        let mut still = l("A", 290.0);
        still.look = Look::Faded;
        assert_eq!(title_change(Some(&a), &(still, (1, 2.0))), Change::Rebuild);
    }

    #[test]
    fn multi_line_centre_or_right_pills_never_fade() {
        assert!(fade_allowed(1, false));
        assert!(fade_allowed(1, true));
        assert!(fade_allowed(3, true));
        assert!(!fade_allowed(2, false));
    }
}
