#![allow(dead_code)] // Part of the widget API is reserved for the Studio and AppleScript hooks.
//! Island widgets that live in the expanded island (420 × 178 points).
//!
//! - [`shelf`]: file drop shelf + AirDrop, and the [`shelf::DropCatcherView`]
//!   the island lays over itself to accept file drags.
//! - [`timer`]: focus timer (model, engine and view).
//! - [`system`]: the System Monitor page (CPU, RAM, battery).
//!
//! Each widget is a self-contained `NSView` subclass sized for the expanded
//! layout (origin bottom-left, white content on dark glass). The island only
//! has to add the view to its expanded content and forward a few callbacks.

// Public API for the island integrator; not every item is wired yet.

pub mod shelf;
pub mod strings;
pub mod system;
pub mod timer;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::MainThreadOnly;
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSFont, NSFontAttributeName, NSFontWeightMedium,
    NSFontWeightSemibold, NSForegroundColorAttributeName, NSImage, NSKernAttributeName, NSImageSymbolConfiguration,
    NSLineBreakMode, NSScreen, NSTextField, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_core_foundation::CGFloat;
use objc2_foundation::{
    MainThreadMarker, NSAttributedString, NSDictionary, NSNumber, NSPoint, NSRect, NSSize, NSString,
};
use objc2_quartz_core::{kCACornerCurveContinuous, CALayer};

/// Size of the expanded island content every widget is laid out for.
pub const EXPANDED: NSSize = NSSize {
    width: dyn_style::layout::EXPANDED.0 as f64,
    height: dyn_style::layout::EXPANDED.1 as f64,
};

// ---------------------------------------------------------------- helpers
// Small equivalents of the private helpers in `island.rs`.

pub(crate) fn color(r: f64, g: f64, b: f64, a: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a)
}

pub(crate) fn white(a: f64) -> Retained<NSColor> {
    color(1.0, 1.0, 1.0, a)
}

/// White at a level of the shared label ramp (`dyn_style::look::Label`;
/// the high-contrast ramp under Increase Contrast).
pub(crate) fn label_white(level: dyn_style::look::Label) -> Retained<NSColor> {
    white(level.alpha_for(crate::accessibility::increase_contrast()))
}

/// `text` in `font` / `fg` with `tracking` points of letter spacing (kern),
/// for `dyn_style::text::TextStyle::tracking`.
pub(crate) fn tracked(text: &str, font: &NSFont, fg: &NSColor, tracking: f64) -> Retained<NSAttributedString> {
    let keys = [unsafe { NSFontAttributeName }, unsafe { NSForegroundColorAttributeName }, unsafe { NSKernAttributeName }];
    let kern = NSNumber::new_f64(tracking);
    let values: [&AnyObject; 3] = [font, fg, &kern];
    let attrs = NSDictionary::from_slices(&keys, &values);
    unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(text), &attrs) }
}

pub(crate) fn rect(x: CGFloat, y: CGFloat, w: CGFloat, h: CGFloat) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

/// A page rect given from the page's **top** (`top` points below it), as the
/// bottom-up frame in the `EXPANDED`-high page coordinates. The island pins
/// that top under the tab row and shows `layout::page_height` of it, so a
/// page laid out top-down never clips when its height shrinks.
pub(crate) fn top_rect(x: CGFloat, top: CGFloat, w: CGFloat, h: CGFloat) -> NSRect {
    rect(x, EXPANDED.height - top - h, w, h)
}

pub(crate) fn layer_view(mtm: MainThreadMarker, frame: NSRect) -> Retained<NSView> {
    let v = NSView::initWithFrame(NSView::alloc(mtm), frame);
    v.setWantsLayer(true);
    v
}

pub(crate) fn layer(v: &NSView) -> Retained<CALayer> {
    v.setWantsLayer(true);
    v.layer().expect("layer-backed view")
}

/// Continuous-corner rounded background on a layer-backed view.
pub(crate) fn round(v: &NSView, radius: CGFloat, bg: Option<&NSColor>) {
    let l = layer(v);
    l.setCornerRadius(radius);
    l.setCornerCurve(unsafe { kCACornerCurveContinuous });
    l.setBackgroundColor(bg.map(|c| c.CGColor()).as_deref());
}

pub(crate) fn label(mtm: MainThreadMarker, size: CGFloat, weight: CGFloat, alpha: f64) -> Retained<NSTextField> {
    let t = NSTextField::labelWithString(&NSString::from_str(""), mtm);
    t.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
    t.setTextColor(Some(&white(alpha)));
    t.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    t
}

pub(crate) fn mono_label(mtm: MainThreadMarker, size: CGFloat, weight: CGFloat, alpha: f64) -> Retained<NSTextField> {
    let t = label(mtm, size, weight, alpha);
    t.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(size, weight)));
    t
}

pub(crate) fn symbol(name: &str, points: CGFloat) -> Option<Retained<NSImage>> {
    symbol_weighted(name, points, unsafe { NSFontWeightSemibold })
}

/// A glyph: the vector mark a name resolves to (`dyn_style::mark`, the
/// island's cache; `weight` is the mark's own), else the SF Symbol.
pub(crate) fn symbol_weighted(name: &str, points: CGFloat, weight: CGFloat) -> Option<Retained<NSImage>> {
    if dyn_style::mark::Mark::resolve(name).is_some() {
        return crate::island::symbol(name, points);
    }
    let img = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)?;
    let cfg = NSImageSymbolConfiguration::configurationWithPointSize_weight(points, weight);
    img.imageWithSymbolConfiguration(&cfg)
}

/// Attributed string in the given font and colour (for button titles).
pub(crate) fn styled(text: &str, font: &NSFont, fg: &NSColor) -> Retained<NSAttributedString> {
    let keys = [unsafe { NSFontAttributeName }, unsafe { NSForegroundColorAttributeName }];
    let font_obj: &AnyObject = font;
    let fg_obj: &AnyObject = fg;
    let attrs = NSDictionary::from_slices(&keys, &[font_obj, fg_obj]);
    unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(text), &attrs) }
}

pub(crate) fn medium_font(size: CGFloat) -> Retained<NSFont> {
    NSFont::systemFontOfSize_weight(size, unsafe { NSFontWeightMedium })
}

/// Run `f` on the main queue after `secs` (monotonic clock).
pub(crate) fn dispatch_after(secs: f64, f: impl FnOnce() + 'static) {
    dispatch_at(dispatch2::DispatchTime::NOW, secs, f)
}

/// Run `f` on the main queue after `secs` of *wall-clock* time — keeps
/// counting while the Mac sleeps, unlike [`dispatch_after`].
pub(crate) fn dispatch_after_wall(secs: f64, f: impl FnOnce() + 'static) {
    dispatch_at(dispatch2::DispatchTime::WALLTIME_NOW, secs, f)
}

fn dispatch_at(base: dispatch2::DispatchTime, secs: f64, f: impl FnOnce() + 'static) {
    // The main queue only runs closures on the main thread, so a non-Send
    // closure is sound here; wrap it to satisfy the `Send` bound.
    struct MainOnly<F>(F);
    unsafe impl<F> Send for MainOnly<F> {}
    let f = MainOnly(f);
    let when = base.time((secs.max(0.0) * 1e9) as i64);
    let _ = dispatch2::DispatchQueue::main().after(when, move || {
        let f = f;
        (f.0)()
    });
}

// ---------------------------------------------------------------- dev preview

/// Which widget `--widget-preview=` shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preview {
    Shelf,
    /// Shelf with an empty store (shows the empty state).
    ShelfEmpty,
    Timer,
}

impl Preview {
    /// Parse the value of `--widget-preview=<kind>` from the process args.
    pub fn from_args(args: &[String]) -> Option<Preview> {
        args.iter().find_map(|a| match a.strip_prefix("--widget-preview=")? {
            "shelf" => Some(Preview::Shelf),
            "shelf-empty" => Some(Preview::ShelfEmpty),
            "timer" => Some(Preview::Timer),
            _ => None,
        })
    }
}

/// Dev aid: a plain borderless dark window (420 × 178, continuous corners)
/// hosting one widget, centred on the main screen. Prints the window rect in
/// `screencapture -R` coordinates (top-left origin).
pub fn open_preview(mtm: MainThreadMarker, kind: Preview) -> Retained<NSWindow> {
    let screen = NSScreen::mainScreen(mtm).map(|s| s.frame()).unwrap_or(rect(0.0, 0.0, 1440.0, 900.0));
    let origin = NSPoint::new(
        (screen.size.width - EXPANDED.width) / 2.0,
        (screen.size.height - EXPANDED.height) / 2.0,
    );
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(origin, EXPANDED),
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(true);
    window.setLevel(3); // floating

    let root = layer_view(mtm, NSRect::new(NSPoint::ZERO, EXPANDED));
    round(&root, 36.0, Some(&color(0.07, 0.07, 0.08, 1.0)));
    layer(&root).setMasksToBounds(true);
    window.setContentView(Some(&root));

    let frame = NSRect::new(NSPoint::ZERO, EXPANDED);
    match kind {
        Preview::Shelf | Preview::ShelfEmpty => {
            let empty = kind == Preview::ShelfEmpty;
            let store = std::env::temp_dir().join(if empty {
                "22nd-dynamic-preview-shelf-empty.json"
            } else {
                "22nd-dynamic-preview-shelf.json"
            });
            if empty {
                let _ = std::fs::remove_file(&store);
            }
            let mut model = shelf::Shelf::load(store);
            if model.is_empty() && !empty {
                model.add([
                    "/System/Applications/Calculator.app",
                    "/System/Applications/Notes.app",
                    "/System/Applications/Music.app",
                    "/System/Applications/Maps.app",
                    "/System/Applications/Photos.app",
                    "/System/Applications/Utilities/Terminal.app",
                    "/System/Library/Desktop Pictures",
                ]
                .map(std::path::PathBuf::from));
                let _ = model.save();
            }
            let view = shelf::ShelfView::new(mtm, frame, std::rc::Rc::new(std::cell::RefCell::new(model)));
            root.addSubview(&view);
            let catcher = shelf::DropCatcherView::new(mtm, frame);
            let weak = objc2::rc::Weak::from_retained(&view);
            catcher.set_on_drag_hover({
                let weak = weak.clone();
                move |on| {
                    if let Some(v) = weak.load() {
                        v.set_drop_highlight(on);
                    }
                }
            });
            catcher.set_on_drop(move |paths| {
                if let Some(v) = weak.load() {
                    v.add_paths(paths);
                }
            });
            root.addSubview(&catcher);
        }
        Preview::Timer => {
            timer::set_on_finish(timer::play_finish_sound);
            if !timer::is_active() {
                timer::set_minutes(25);
                timer::start();
                // Show a partly used ring in the preview.
                timer::debug_skip(7.0 * 60.0 + 23.0);
            }
            let view = timer::TimerView::new(mtm, frame);
            root.addSubview(&view);
        }
    }

    window.orderFrontRegardless();
    let f = window.frame();
    println!(
        "widget-preview window: -R {},{},{},{}",
        f.origin.x,
        screen.size.height - f.origin.y - f.size.height,
        f.size.width,
        f.size.height
    );
    window
}
