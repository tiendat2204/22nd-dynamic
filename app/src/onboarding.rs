//! First-run setup and What's New on macOS (`dyn_onboard` holds the rules;
//! the Windows twin is `app-win/src/onboarding.rs`).
//!
//! - [`probe`] before `settings::load`, [`launch`] right after it (before the
//!   backends start): decide, remember the version, and on the first run turn
//!   off "Replace system HUD" so Accessibility is explained before macOS asks.
//! - The card ("Updated to 0.3.3 · What's new", See What's New / Later)
//!   opens the What's New window: the notes cached when the updater found or
//!   downloaded the release ([`cache`]), Release Notes, "Show What's New after
//!   updates". No network at launch.
//! - The setup: a Studio-styled window, one step at a time (Welcome →
//!   Permissions → Layout → Done), Skip on every step. A permission row's
//!   button is the only thing that asks: Accessibility turns "Replace system
//!   HUD" on (macOS shows its prompt), Calendar turns the calendar on
//!   (EventKit asks), Automation opens System Settings (macOS asks on first
//!   use). Re-opened from Studio › About › Getting started.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use dyn_core::activity::Kind;
use dyn_onboard::flow::{self, Flow, Layout, Permission, Platform, Step};
use dyn_onboard::{launch as rules, notes, Notes};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{define_class, msg_send, sel, MainThreadOnly};
use objc2_app_kit::{NSAccessibility, NSImage, NSImageSymbolConfiguration, NSImageView};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSBezelStyle, NSButton, NSColor, NSControlStateValueOff, NSControlStateValueOn, NSFont,
    NSFontWeightBold, NSFontWeightRegular, NSFontWeightSemibold, NSPopUpButton, NSTextField, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindow, NSWindowStyleMask, NSWindowTitleVisibility,
    NSWorkspace,
};
use objc2_core_foundation::CGFloat;
use objc2_foundation::{MainThreadMarker, NSArray, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL};

use crate::controller;
use crate::island::{self, Activity, CardButtons};
use crate::settings::{self, t};

const WIN_W: CGFloat = 540.0;
const WIN_H: CGFloat = 520.0;
const MARGIN: CGFloat = 32.0;
/// Width kept for a row's control.
const CONTROL_W: CGFloat = 150.0;
/// Seconds after launch before the setup opens / the card shows.
const SETUP_DELAY: f64 = 1.2;
const CARD_DELAY: f64 = 2.5;
/// System Settings › Privacy & Security › Automation.
const AUTOMATION_URL: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Automation";
/// System Settings › Privacy & Security › Accessibility.
const ACCESSIBILITY_URL: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";

/// What the window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Setup,
    WhatsNew,
}

thread_local! {
    static FIRST_RUN: Cell<bool> = const { Cell::new(false) };
    static FLOW: RefCell<Flow> = RefCell::new(Flow::new());
    static MODE: Cell<Mode> = const { Cell::new(Mode::Setup) };
    static WINDOW: RefCell<Option<Retained<NSWindow>>> = const { RefCell::new(None) };
    static TARGET: RefCell<Option<Retained<Target>>> = const { RefCell::new(None) };
    /// The What's New card's arbiter entry.
    static CARD: Cell<Option<u64>> = const { Cell::new(None) };
}

fn current() -> dyn_update::Version {
    dyn_update::current_version()
}

fn data_dir() -> Option<PathBuf> {
    dyn_settings::config::default_path().and_then(|p| p.parent().map(PathBuf::from))
}

/// Before `settings::load`: no `config.json` yet means the first run.
pub fn probe() {
    let first = dyn_settings::config::default_path().is_some_and(|p| p.symlink_metadata().is_err());
    FIRST_RUN.with(|f| f.set(first));
}

/// Right after `settings::load` (pass its result; the possibly changed
/// settings come back). The demo modes show and remember nothing.
pub fn launch(cfg: settings::Config) -> settings::Config {
    let demo = std::env::args().any(|a| a.starts_with("--demo") || a.starts_with("--widget-preview"));
    if demo {
        return cfg;
    }
    let first_run = FIRST_RUN.with(Cell::get);
    let v = current();
    let plan = rules::plan(first_run, &cfg.welcome, &v);
    settings::update(|c| {
        rules::record(c, &plan, &v);
        if plan.first_run {
            flow::defer(c, Platform::Mac);
        }
    });
    if plan.onboarding {
        island::dispatch_after(SETUP_DELAY, || open(Mode::Setup, true));
    } else if plan.whats_new {
        island::dispatch_after(CARD_DELAY, show_card);
    }
    settings::current()
}

/// The updater found or is downloading `r`: keep its notes for What's New.
pub fn cache(r: &dyn_update::Release) {
    let Some(dir) = data_dir() else { return };
    if let Err(e) = notes::save(&dir, &Notes::of(r)) {
        eprintln!("22nd Dynamic: could not cache the release notes: {e}");
    }
}

fn cached() -> Option<Notes> {
    let v = current().to_string();
    data_dir().and_then(|d| notes::load(&d)).filter(|n| n.version == v)
}

// ---------------------------------------------------------------- card

fn show_card() {
    let (title, subtitle) = dyn_onboard::card_texts(settings::language(), &current().to_string());
    let status = dyn_style::update::CARD_STATUS;
    let (r, g, b, _) = status.tint();
    let id = controller::push_activity(
        Kind::Notice,
        Activity {
            icon: dyn_onboard::CARD_GLYPH.into(),
            text: title.clone(),
            tint: (r, g, b),
            status: Some(status),
            detail: Some(subtitle),
            buttons: Some(CardButtons {
                primary: Some(t("whatsnew.open").into()),
                glyph: None,
                fill: None,
                on_primary: "whats-new-open".into(),
                close_label: t("whatsnew.later").into(),
                on_close: "whats-new-later".into(),
            }),
            dwell: Some(dyn_onboard::CARD_SECS),
            speech: Some(title),
            ..Default::default()
        },
        dyn_onboard::CARD_SECS,
    );
    CARD.with(|c| c.set(Some(id)));
}

fn take_card() {
    if let Some(id) = CARD.with(Cell::take) {
        controller::remove_activity(id);
        island::with(|i| i.close_card(Some(id)));
    }
}

/// Card buttons, Studio's About buttons and scripts: `whats-new-open` /
/// `-later` / `-demo`, `onboard-open`. `true` when `name` was one.
pub fn action(name: &str) -> bool {
    match name {
        "whats-new-open" => {
            take_card();
            open(Mode::WhatsNew, false);
        }
        "whats-new-later" => take_card(),
        "whats-new-demo" => show_card(),
        "onboard-open" => open(Mode::Setup, true),
        _ => return false,
    }
    true
}

// ---------------------------------------------------------------- window

define_class!(
    /// The window's buttons and pop-ups.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "DynOnboardTarget"]
    struct Target;

    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        #[unsafe(method(onboardNext:))]
        fn next(&self, _s: Option<&AnyObject>) {
            step(Flow::next);
        }

        #[unsafe(method(onboardBack:))]
        fn back(&self, _s: Option<&AnyObject>) {
            step(Flow::back);
        }

        #[unsafe(method(onboardSkip:))]
        fn skip(&self, _s: Option<&AnyObject>) {
            step(Flow::skip);
        }

        /// A permission row's button (`tag`: its index in the list).
        #[unsafe(method(onboardGrant:))]
        fn grant(&self, sender: Option<&AnyObject>) {
            let Some(&p) = Permission::list(Platform::Mac).get(tag(sender)) else { return };
            grant(p);
        }

        /// A layout pop-up (`tag`: 0 layout, 1 glass, 2 animation).
        #[unsafe(method(onboardChoose:))]
        fn choose(&self, sender: Option<&AnyObject>) {
            let Some(pop) = sender.and_then(|s| s.downcast_ref::<NSPopUpButton>()) else { return };
            let i = pop.indexOfSelectedItem().max(0) as usize;
            match pop.tag() {
                0 => settings::update(|c| Layout::ALL[i.min(Layout::ALL.len() - 1)].apply(c)),
                1 => settings::update(|c| flow::set_glass(c, i)),
                _ => settings::update(|c| flow::set_motion(c, i)),
            }
        }

        #[unsafe(method(whatsNewNotes:))]
        fn notes(&self, _s: Option<&AnyObject>) {
            let page = cached().map_or_else(|| notes::page_for(&current().to_string()), |n| n.page_or_default());
            open_url(&page);
        }

        #[unsafe(method(whatsNewShow:))]
        fn show_toggle(&self, sender: Option<&AnyObject>) {
            let Some(b) = sender.and_then(|s| s.downcast_ref::<NSButton>()) else { return };
            let on = b.state() == NSControlStateValueOn;
            settings::update(|c| c.welcome.whats_new = on);
        }

        #[unsafe(method(windowDone:))]
        fn done(&self, _s: Option<&AnyObject>) {
            close();
        }

        /// Studio › About › Getting started › Welcome tour.
        #[unsafe(method(openTour:))]
        fn open_tour(&self, _s: Option<&AnyObject>) {
            open(Mode::Setup, true);
        }

        /// Studio › About › Getting started › What's New.
        #[unsafe(method(openWhatsNew:))]
        fn open_whats_new(&self, _s: Option<&AnyObject>) {
            open(Mode::WhatsNew, false);
        }
    }
);

fn tag(sender: Option<&AnyObject>) -> usize {
    sender.map_or(0, |s| {
        let t: isize = unsafe { msg_send![s, tag] };
        t.max(0) as usize
    })
}

fn target(mtm: MainThreadMarker) -> Retained<Target> {
    TARGET.with(|t| {
        t.borrow_mut()
            .get_or_insert_with(|| unsafe { msg_send![Target::alloc(mtm), init] })
            .clone()
    })
}

fn open_url(url: &str) {
    if let Some(u) = NSURL::URLWithString(&NSString::from_str(url)) {
        NSWorkspace::sharedWorkspace().openURL(&u);
    }
}

/// Move the setup; finished or skipped: remembered, the window closes.
fn step(f: fn(&mut Flow)) {
    let finished = FLOW.with(|fl| {
        let mut fl = fl.borrow_mut();
        f(&mut fl);
        fl.finished()
    });
    if finished {
        settings::update(|c| c.welcome.onboarded = true);
        close();
    } else {
        render();
    }
}

/// A permission's button (the only place the setup asks).
fn grant(p: Permission) {
    match p {
        Permission::Automation => open_url(AUTOMATION_URL),
        Permission::Accessibility => {
            settings::update(|c| flow::grant(c, p));
            // Already asked once and refused: macOS does not ask again; show the pane.
            if !dyn_mac_hud::accessibility_trusted(false) {
                island::dispatch_after(1.5, || {
                    if !dyn_mac_hud::accessibility_trusted(false) {
                        open_url(ACCESSIBILITY_URL);
                    }
                });
            }
        }
        _ => settings::update(|c| flow::grant(c, p)),
    }
    // The answer comes later: re-read the rows a few times.
    for secs in [0.5, 2.0, 6.0] {
        island::dispatch_after(secs, render);
    }
}

/// Where a permission stands, for its row.
fn state_key(p: Permission) -> &'static str {
    let on = match p {
        Permission::Accessibility => dyn_mac_hud::accessibility_trusted(false),
        Permission::Automation => return "onboard.perm.off",
        _ => p.setting_on(&settings::current()).unwrap_or(false),
    };
    if on {
        "onboard.perm.on"
    } else {
        "onboard.perm.off"
    }
}

fn open(mode: Mode, restart: bool) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    if restart {
        FLOW.with(|f| f.borrow_mut().restart());
    }
    MODE.with(|m| m.set(mode));
    let window = WINDOW.with(|w| w.borrow().clone()).unwrap_or_else(|| {
        let w = make_window(mtm);
        WINDOW.with(|slot| *slot.borrow_mut() = Some(w.clone()));
        w
    });
    render();
    window.center();
    NSApplication::sharedApplication(mtm).activate();
    window.makeKeyAndOrderFront(None);
    window.orderFrontRegardless();
}

fn close() {
    if let Some(w) = WINDOW.with(|w| w.borrow().clone()) {
        w.close();
    }
}

fn make_window(mtm: MainThreadMarker) -> Retained<NSWindow> {
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::FullSizeContentView;
    let frame = NSRect::new(NSPoint::ZERO, NSSize::new(WIN_W, WIN_H));
    let window: Retained<NSWindow> = unsafe {
        msg_send![NSWindow::alloc(mtm), initWithContentRect: frame, styleMask: style,
            backing: NSBackingStoreType::Buffered, defer: false]
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&NSString::from_str("22nd Dynamic"));
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    window.setTitlebarAppearsTransparent(true);
    window
}

/// Lays views out from the top of a non-flipped container.
struct Column {
    view: Retained<NSView>,
    top: CGFloat,
}

impl Column {
    fn y(&self, top: CGFloat, h: CGFloat) -> CGFloat {
        (WIN_H - top - h).round()
    }

    /// `view` at the next line, `width` wide, its natural height; then `gap`.
    fn add(&mut self, view: &NSView, x: CGFloat, width: CGFloat, gap: CGFloat) -> CGFloat {
        let h = view.fittingSize().height;
        view.setFrame(NSRect::new(NSPoint::new(x, self.y(self.top, h)), NSSize::new(width, h)));
        self.view.addSubview(view);
        let top = self.top;
        self.top += h + gap;
        top
    }
}

fn label(mtm: MainThreadMarker, text: &str, size: CGFloat, weight: CGFloat, color: &NSColor, wrap: Option<CGFloat>) -> Retained<NSTextField> {
    let s = NSString::from_str(text);
    let l = match wrap {
        Some(_) => NSTextField::wrappingLabelWithString(&s, mtm),
        None => NSTextField::labelWithString(&s, mtm),
    };
    l.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
    l.setTextColor(Some(color));
    if let Some(w) = wrap {
        l.setPreferredMaxLayoutWidth(w);
    }
    l
}

fn button(mtm: MainThreadMarker, title: &str, action: Sel, tag: isize) -> Retained<NSButton> {
    let t = target(mtm);
    let b = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(title), Some(&t), Some(action), mtm) };
    b.setBezelStyle(NSBezelStyle::Push);
    b.setTag(tag);
    b.setFrameSize(b.fittingSize());
    b
}

/// The Welcome step's feature list: an SF Symbol in the accent before each line.
fn feature_row(col: &mut Column, mtm: MainThreadMarker, symbol: &str, title: &str, desc: &str) {
    const GLYPH: CGFloat = 28.0;
    let indent = GLYPH + 14.0;
    let text_w = WIN_W - 2.0 * MARGIN - indent;
    let top = col.add(&label(mtm, title, 13.0, unsafe { NSFontWeightSemibold }, &NSColor::labelColor(), None), MARGIN + indent, text_w, 2.0);
    col.add(&label(mtm, desc, 12.0, unsafe { NSFontWeightRegular }, &NSColor::secondaryLabelColor(), Some(text_w)), MARGIN + indent, text_w, 0.0);
    let block = col.top - top;
    col.top += 16.0;
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(symbol), None);
    if let Some(image) = image {
        let config = NSImageSymbolConfiguration::configurationWithPointSize_weight(20.0, unsafe { NSFontWeightRegular });
        let image = image.imageWithSymbolConfiguration(&config).unwrap_or(image);
        let view = NSImageView::imageViewWithImage(&image, mtm);
        view.setContentTintColor(Some(&NSColor::controlAccentColor()));
        view.setFrame(NSRect::new(NSPoint::new(MARGIN, col.y(top + (block - GLYPH) / 2.0, GLYPH)), NSSize::new(GLYPH, GLYPH)));
        col.view.addSubview(&view);
    }
}

/// The setup's step dots, centred in the bottom bar: this step in the accent.
/// VoiceOver reads them as "Step 2 of 4".
fn step_dots(col: &Column, mtm: MainThreadMarker, step: usize, steps: usize, spoken: &str) {
    const D: CGFloat = 7.0;
    const GAP: CGFloat = 9.0;
    let total = steps as CGFloat * D + (steps.max(1) - 1) as CGFloat * GAP;
    let bar = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::new(((WIN_W - total) / 2.0).round(), 22.0 + 7.0), NSSize::new(total, D)));
    for i in 0..steps {
        let dot = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::new(i as CGFloat * (D + GAP), 0.0), NSSize::new(D, D)));
        dot.setWantsLayer(true);
        if let Some(layer) = dot.layer() {
            let color = if i == step { NSColor::controlAccentColor() } else { NSColor::tertiaryLabelColor() };
            layer.setBackgroundColor(Some(&color.CGColor()));
            layer.setCornerRadius(D / 2.0);
        }
        bar.addSubview(&dot);
    }
    bar.setAccessibilityElement(true);
    bar.setAccessibilityLabel(Some(&NSString::from_str(spoken)));
    col.view.addSubview(&bar);
}

/// A row: title and explanation on the left, `control` on the right.
fn row(col: &mut Column, mtm: MainThreadMarker, title: &str, desc: &str, control: Option<&NSView>) {
    let text_w = WIN_W - 2.0 * MARGIN - CONTROL_W - 12.0;
    let top = col.add(&label(mtm, title, 13.0, unsafe { NSFontWeightSemibold }, &NSColor::labelColor(), None), MARGIN, text_w, 2.0);
    if !desc.is_empty() {
        col.add(&label(mtm, desc, 12.0, unsafe { NSFontWeightRegular }, &NSColor::secondaryLabelColor(), Some(text_w)), MARGIN, text_w, 0.0);
    }
    col.top += 14.0;
    if let Some(c) = control {
        let size = c.fittingSize();
        let w = size.width.min(CONTROL_W);
        c.setFrame(NSRect::new(NSPoint::new(WIN_W - MARGIN - w, col.y(top, size.height)), NSSize::new(w, size.height)));
        col.view.addSubview(c);
    }
}

fn popup(mtm: MainThreadMarker, items: &[&str], selected: usize, tag: isize) -> Retained<NSView> {
    let pop = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, false);
    let strings: Vec<Retained<NSString>> = items.iter().map(|l| NSString::from_str(l)).collect();
    pop.addItemsWithTitles(&NSArray::from_retained_slice(&strings));
    pop.selectItemAtIndex(selected as isize);
    pop.setTag(tag);
    let t = target(mtm);
    unsafe {
        pop.setTarget(Some(&t));
        pop.setAction(Some(sel!(onboardChoose:)));
    }
    pop.sizeToFit();
    Retained::into_super(Retained::into_super(Retained::into_super(pop)))
}

/// (Re)build the window's contents for the mode / step.
fn render() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some(window) = WINDOW.with(|w| w.borrow().clone()) else { return };
    let fx = NSVisualEffectView::new(mtm);
    fx.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(WIN_W, WIN_H)));
    fx.setMaterial(NSVisualEffectMaterial::UnderWindowBackground);
    fx.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    fx.setState(NSVisualEffectState::Active);
    let mut col = Column { view: Retained::into_super(fx), top: 44.0 };
    let width = WIN_W - 2.0 * MARGIN;
    let cfg = settings::current();
    match MODE.with(Cell::get) {
        Mode::WhatsNew => {
            col.add(&label(mtm, t("section.whatsnew"), 26.0, unsafe { NSFontWeightBold }, &NSColor::labelColor(), None), MARGIN, width, 4.0);
            let version = t("about.version").replace("{n}", &current().to_string());
            col.add(&label(mtm, &version, 13.0, unsafe { NSFontWeightRegular }, &NSColor::secondaryLabelColor(), None), MARGIN, width, 18.0);
            let body = dyn_onboard::notes_text(settings::language(), cached().as_ref(), &current().to_string());
            col.add(&label(mtm, &body, 13.0, unsafe { NSFontWeightRegular }, &NSColor::labelColor(), Some(width)), MARGIN, width, 18.0);
            let notes = button(mtm, t("whatsnew.notes_button"), sel!(whatsNewNotes:), 0);
            col.add(&notes, MARGIN, notes.frame().size.width, 18.0);
            let t2 = target(mtm);
            let show = unsafe {
                NSButton::checkboxWithTitle_target_action(&NSString::from_str(t("whatsnew.show")), Some(&t2), Some(sel!(whatsNewShow:)), mtm)
            };
            show.setState(if cfg.welcome.whats_new { NSControlStateValueOn } else { NSControlStateValueOff });
            col.add(&show, MARGIN, width, 0.0);
            footer(&col, mtm, None, None, Some((t("onboard.finish"), sel!(windowDone:))));
        }
        Mode::Setup => {
            let fl = FLOW.with(|f| *f.borrow());
            let s = fl.step();
            col.top += 10.0;
            col.add(&label(mtm, t(s.title_key()), 26.0, unsafe { NSFontWeightBold }, &NSColor::labelColor(), None), MARGIN, width, 6.0);
            col.add(&label(mtm, t(s.body_key()), 13.0, unsafe { NSFontWeightRegular }, &NSColor::secondaryLabelColor(), Some(width)), MARGIN, width, 22.0);
            match s {
                Step::Welcome => {
                    for (symbol, k, d) in [
                        ("music.note", "onboard.feature.media", "onboard.feature.media.desc"),
                        ("speaker.wave.2.fill", "onboard.feature.system", "onboard.feature.system.desc"),
                        ("bell.badge.fill", "onboard.feature.alerts", "onboard.feature.alerts.desc"),
                    ] {
                        feature_row(&mut col, mtm, symbol, t(k), t(d));
                    }
                }
                Step::Permissions => {
                    for (i, p) in Permission::list(Platform::Mac).iter().enumerate() {
                        let desc = format!("{}\n{}", t(p.why_key()), t(state_key(*p)));
                        let b = button(mtm, t(p.button_key()), sel!(onboardGrant:), i as isize);
                        if let Some(on) = p.setting_on(&cfg) {
                            b.setEnabled(!on);
                        }
                        row(&mut col, mtm, t(p.title_key()), &desc, Some(&b));
                    }
                }
                Step::Layout => {
                    let layouts: Vec<&str> = Layout::ALL.iter().map(|l| t(l.key())).collect();
                    let glass: Vec<&str> = flow::GLASS_KEYS.iter().map(|k| t(k)).collect();
                    let motion: Vec<&str> = dyn_settings::MotionStyle::ALL.iter().map(|m| t(m.key())).collect();
                    row(&mut col, mtm, t("onboard.layout"), t("onboard.layout.desc"), Some(&popup(mtm, &layouts, Layout::of(&cfg).index(), 0)));
                    row(&mut col, mtm, t("glass.preset"), t("glass.preset.desc"), Some(&popup(mtm, &glass, flow::glass_index(&cfg), 1)));
                    row(&mut col, mtm, t("motion.style"), t("motion.style.desc"), Some(&popup(mtm, &motion, flow::motion_index(&cfg), 2)));
                }
                Step::Done => {}
            }
            let skip = (s != Step::Done).then(|| (t("onboard.skip.row"), sel!(onboardSkip:)));
            let back = fl.can_back().then(|| (t("onboard.back"), sel!(onboardBack:)));
            footer(&col, mtm, skip, back, Some((t(s.next_key()), sel!(onboardNext:))));
            let index = Step::ALL.iter().position(|x| *x == s).unwrap_or(0);
            step_dots(&col, mtm, index, Step::ALL.len(), t(s.progress_key()));
        }
    }
    window.setContentView(Some(&col.view));
}

/// The bottom bar: Skip on the left; Back and the default button on the right.
fn footer(col: &Column, mtm: MainThreadMarker, left: Option<(&str, Sel)>, back: Option<(&str, Sel)>, main: Option<(&str, Sel)>) {
    let y = 22.0;
    if let Some((title, action)) = left {
        let b = button(mtm, title, action, 0);
        b.setBezelStyle(NSBezelStyle::AccessoryBarAction);
        b.setFrameOrigin(NSPoint::new(MARGIN - 6.0, y));
        col.view.addSubview(&b);
    }
    let mut right = WIN_W - MARGIN + 6.0;
    if let Some((title, action)) = main {
        let b = button(mtm, title, action, 0);
        b.setKeyEquivalent(&NSString::from_str("\r"));
        right -= b.frame().size.width;
        b.setFrameOrigin(NSPoint::new(right, y));
        col.view.addSubview(&b);
    }
    if let Some((title, action)) = back {
        let b = button(mtm, title, action, 0);
        right -= b.frame().size.width + 4.0;
        b.setFrameOrigin(NSPoint::new(right, y));
        col.view.addSubview(&b);
    }
}

/// Studio › About › Getting started: the tour and What's New buttons, side
/// by side (targets owned here).
pub fn about_controls(mtm: MainThreadMarker) -> Retained<NSView> {
    let tour = button(mtm, t("onboard.about.open"), sel!(openTour:), 0);
    let news = button(mtm, t("section.whatsnew"), sel!(openWhatsNew:), 0);
    for b in [&tour, &news] {
        b.setControlSize(objc2_app_kit::NSControlSize::Small);
        b.setFrameSize(b.fittingSize());
    }
    let (a, b) = (tour.frame().size, news.frame().size);
    let h = a.height.max(b.height);
    let v = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::ZERO, NSSize::new(a.width + 8.0 + b.width, h)));
    news.setFrameOrigin(NSPoint::new(0.0, 0.0));
    tour.setFrameOrigin(NSPoint::new(b.width + 8.0, 0.0));
    v.addSubview(&news);
    v.addSubview(&tour);
    v
}
