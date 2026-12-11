//! Studio — the settings window.
//!
//! ```text
//! StudioWindow (titled, transparent full-size titlebar, fixed size)
//! └─ root FillView
//!    ├─ sidebar  NSVisualEffectView(.sidebar) → search field, then section rows (icon tile +
//!    │           label) or, while the field holds text, the rows it found
//!    └─ pane     NSScrollView → document FillView: header, preview, grouped cards of rows
//! ```
//!
//! Every control is described by a [`Binding`] (getter + setter on [`Config`]).
//! Control actions write through `settings::update`; a settings subscription
//! pushes the new config back into every control (so a slider and its text
//! field, or a preset and its dim level, always agree). A language change
//! rebuilds the window contents.
//!
//! Search (`dyn_settings::search`): every page's rows are listed once per
//! language by building the pages off screen (their controls are thrown
//! away); picking a result opens its page and tints the row for a moment.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication,
    NSAutoresizingMaskOptions, NSBackingStoreType, NSBezelStyle, NSBox, NSBoxType, NSButton,
    NSColor, NSControl, NSControlSize, NSControlStateValueOff, NSControlStateValueOn, NSEvent,
    NSEventModifierFlags, NSFont, NSFontWeightBold, NSFontWeightMedium, NSFontWeightRegular,
    NSFontWeightSemibold, NSGlassEffectView, NSImage, NSImageSymbolConfiguration, NSImageView,
    NSLineBreakMode, NSMenu, NSMenuDelegate, NSMenuItem, NSPopUpButton, NSScrollView, NSSegmentSwitchTracking, NSSlider, NSSwitch,
    NSTextAlignment, NSTextField, NSTextFieldBezelStyle, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindow, NSWindowStyleMask,
    NSWindowTitleVisibility, NSWorkspace,
};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSModalResponseOK, NSOpenPanel, NSSavePanel, NSSearchField,
    NSWindowOrderingMode,
};
use dyn_settings::portable;
use dyn_settings::search::{Entry, Index};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize,
    NSString, NSURL,
};
use objc2_quartz_core::{kCACornerCurveContinuous, CAGradientLayer, CALayer};

use super::config::{
    Accent, Align, Config, Dock, GlassPreset, HudStyle, IslandStyle, Language, MotionStyle, MultiActivity, PillWidth, Position, Transition,
    VisualizerStyle,
};
use super::t;
use super::login;

const GITHUB_URL: &str = "https://github.com/tiendat2204/22nd-dynamic";

const WIN_W: CGFloat = 780.0;
const WIN_H: CGFloat = 580.0;
const SIDEBAR_W: CGFloat = 212.0;
const PANE_W: CGFloat = WIN_W - SIDEBAR_W;
/// Horizontal margin of the content pane.
const MARGIN: CGFloat = 28.0;
/// Inner padding of a card row.
const PAD: CGFloat = 14.0;
const CARD_W: CGFloat = PANE_W - 2.0 * MARGIN;

// ================================================================== sections

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Glass,
    Island,
    Lyrics,
    Media,
    System,
    Agents,
    About,
}

impl Section {
    const ALL: [Section; 7] = [Self::Glass, Self::Island, Self::Lyrics, Self::Media, Self::System, Self::Agents, Self::About];

    fn title(self) -> &'static str {
        t(match self {
            Self::Glass => "section.glass",
            Self::Island => "section.island",
            Self::Lyrics => "section.lyrics",
            Self::Media => "section.media",
            Self::System => "section.system",
            Self::Agents => "section.agents",
            Self::About => "section.about",
        })
    }

    fn symbol(self) -> &'static str {
        match self {
            Self::Glass => "drop.halffull",
            Self::Island => "capsule.fill",
            Self::Lyrics => "quote.bubble.fill",
            Self::Media => "play.fill",
            Self::System => "gearshape.fill",
            Self::Agents => "sparkles",
            Self::About => "info",
        }
    }

    /// Icon tile colour (top, bottom) — System Settings style.
    fn tile(self) -> ((f64, f64, f64), (f64, f64, f64)) {
        match self {
            Self::Glass => ((0.36, 0.80, 1.00), (0.10, 0.55, 0.95)),
            Self::Island => ((0.30, 0.30, 0.33), (0.08, 0.08, 0.09)),
            Self::Lyrics => ((1.00, 0.42, 0.62), (0.93, 0.17, 0.42)),
            Self::Media => ((1.00, 0.55, 0.30), (0.98, 0.30, 0.22)),
            Self::System => ((0.66, 0.67, 0.71), (0.44, 0.45, 0.49)),
            Self::Agents => ((0.78, 0.52, 1.00), (0.55, 0.28, 0.92)),
            Self::About => ((0.35, 0.62, 1.00), (0.10, 0.42, 0.96)),
        }
    }
}

// ================================================================== views

/// How a [`FillView`] paints itself. Resolved in `updateLayer`, so it follows
/// light / dark appearance changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fill {
    Clear,
    /// A grouped-settings card.
    Card,
    /// Selected sidebar row.
    Selection,
    /// A search hit's row, tinted for a moment (clicks pass through).
    Highlight,
}

pub struct FillIvars {
    fill: Cell<Fill>,
    on_click: RefCell<Option<Rc<dyn Fn()>>>,
}

define_class!(
    /// Flipped, layer-backed container that paints an appearance-aware fill and
    /// optionally reacts to clicks.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "DynStudioFillView"]
    #[ivars = FillIvars]
    pub struct FillView;

    unsafe impl NSObjectProtocol for FillView {}

    impl FillView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(wantsUpdateLayer))]
        fn wants_update_layer(&self) -> bool {
            true
        }

        #[unsafe(method(updateLayer))]
        fn update_layer(&self) {
            self.paint();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            let cb = self.ivars().on_click.borrow().clone();
            match cb {
                Some(cb) => cb(),
                None => unsafe { msg_send![super(self), mouseDown: e] },
            }
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        /// The search tint lies over a row: clicks reach the row's controls.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            if self.ivars().fill.get() == Fill::Highlight {
                return std::ptr::null_mut();
            }
            unsafe { msg_send![super(self), hitTest: point] }
        }
    }
);

impl FillView {
    fn new(mtm: MainThreadMarker, frame: NSRect, fill: Fill) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(FillIvars { fill: Cell::new(fill), on_click: RefCell::new(None) });
        let v: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        v.setWantsLayer(true);
        v
    }

    fn on_click(&self, f: impl Fn() + 'static) {
        *self.ivars().on_click.borrow_mut() = Some(Rc::new(f));
    }

    fn is_dark(&self) -> bool {
        is_dark(&self.effectiveAppearance())
    }

    fn paint(&self) {
        let fill = self.ivars().fill.get();
        // Clear views own their layer styling (preview, tiles).
        if fill == Fill::Clear {
            return;
        }
        let Some(layer) = self.layer() else { return };
        let dark = self.is_dark();
        let (bg, border) = match fill {
            Fill::Clear => (None, None),
            Fill::Card if dark => (Some(rgba(1.0, 1.0, 1.0, 0.045)), Some(rgba(1.0, 1.0, 1.0, 0.07))),
            Fill::Card => (Some(rgba(1.0, 1.0, 1.0, 0.72)), Some(rgba(0.0, 0.0, 0.0, 0.07))),
            Fill::Selection if dark => (Some(rgba(1.0, 1.0, 1.0, 0.11)), None),
            Fill::Selection => (Some(rgba(0.0, 0.0, 0.0, 0.08)), None),
            Fill::Highlight => {
                let accent = NSColor::controlAccentColor();
                (Some(accent.colorWithAlphaComponent(if dark { 0.24 } else { 0.16 })), Some(accent.colorWithAlphaComponent(0.55)))
            }
        };
        layer.setBackgroundColor(bg.map(|c| c.CGColor()).as_deref());
        layer.setBorderColor(border.as_ref().map(|c| c.CGColor()).as_deref());
        layer.setBorderWidth(if border.is_some() { 1.0 } else { 0.0 });
        let radius = match self.ivars().fill.get() {
            Fill::Clear => 0.0,
            Fill::Card => 12.0,
            Fill::Selection | Fill::Highlight => 8.0,
        };
        layer.setCornerRadius(radius);
        layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
    }
}

fn is_dark(appearance: &objc2_app_kit::NSAppearance) -> bool {
    let names = unsafe { NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]) };
    appearance
        .bestMatchFromAppearancesWithNames(&names)
        .is_some_and(|n| &*n == unsafe { NSAppearanceNameDarkAqua })
}

define_class!(
    /// The Studio window: adds ⌘W and the standard editing shortcuts, which an
    /// accessory app (no visible main menu) does not get for free.
    #[unsafe(super = NSWindow)]
    #[thread_kind = MainThreadOnly]
    #[name = "DynStudioWindow"]
    pub struct StudioWindow;

    unsafe impl NSObjectProtocol for StudioWindow {}

    impl StudioWindow {
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, e: &NSEvent) -> bool {
            self.handle_shortcut(e) || unsafe { msg_send![super(self), performKeyEquivalent: e] }
        }

        /// The shortcut recorder listens only while the Studio has the keys.
        #[unsafe(method(resignKeyWindow))]
        fn resign_key_window(&self) {
            let _: () = unsafe { msg_send![super(self), resignKeyWindow] };
            end_recording();
        }

        #[unsafe(method(close))]
        fn close_window(&self) {
            end_recording();
            let _: () = unsafe { msg_send![super(self), close] };
        }
    }
);

define_class!(
    /// Target for every control action; the control's `tag` indexes `Studio::bindings`.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "DynStudioTarget"]
    pub struct Target;

    unsafe impl NSObjectProtocol for Target {}

    /// System › Calendar › Calendars: the pull-down lists the store's calendars as it opens.
    unsafe impl NSMenuDelegate for Target {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            fill_calendar_menu(menu, self);
        }
    }

    impl Target {
        /// System › Calendar › Calendars: a calendar picked (by its name, the
        /// item's title: the list may have changed since the menu opened).
        #[unsafe(method(calendarPick:))]
        fn calendar_pick(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender.and_then(|s| s.downcast_ref::<NSMenuItem>()) else { return };
            let name = item.title().to_string();
            let all = crate::meeting::calendars();
            if all.contains(&name) {
                super::update(|c| c.calendar.toggle(&name, &all));
            }
            refresh_live();
        }

        #[unsafe(method(controlChanged:))]
        fn control_changed(&self, sender: Option<&AnyObject>) {
            let Some(sender) = sender else { return };
            let tag: isize = unsafe { msg_send![sender, tag] };
            on_control(tag as usize, Some(sender));
        }

        #[unsafe(method(openGitHub:))]
        fn open_github(&self, _sender: Option<&AnyObject>) {
            if let Some(url) = NSURL::URLWithString(&NSString::from_str(GITHUB_URL)) {
                NSWorkspace::sharedWorkspace().openURL(&url);
            }
        }

        /// About › Software Update: Update to <version> when one was found,
        /// else Check Now.
        #[unsafe(method(updateMain:))]
        fn update_main(&self, _sender: Option<&AnyObject>) {
            let name = if crate::update::offered().is_some() { "update-install" } else { "update-check" };
            crate::controller::action(name);
            refresh_live();
        }

        /// About › Software Update › Skip This Version.
        #[unsafe(method(updateSkip:))]
        fn update_skip(&self, _sender: Option<&AnyObject>) {
            crate::controller::action("update-skip");
            refresh_live();
        }

        /// System › Weather › Look up: take the typed city and fetch now.
        #[unsafe(method(weatherLookup:))]
        fn weather_lookup(&self, _sender: Option<&AnyObject>) {
            if let Some(field) = CITY_FIELD.with(|f| f.borrow().clone()) {
                let text = field.stringValue().to_string();
                super::update(|c| set_city(c, text));
            }
            crate::controller::action("weather-refresh");
            refresh_live();
        }

        /// System › AI usage › Refresh: read again now (and ask the login store again after a
        /// refused read).
        #[unsafe(method(quotaRefresh:))]
        fn quota_refresh(&self, _sender: Option<&AnyObject>) {
            crate::controller::action("quota-refresh");
            refresh_live();
        }

        /// System › Developer › Shell integration: copy the snippet (tag = shell).
        #[unsafe(method(copySnippet:))]
        fn copy_snippet(&self, sender: Option<&AnyObject>) {
            let Some(sender) = sender else { return };
            let tag: isize = unsafe { msg_send![sender, tag] };
            if let Some(shell) = crate::dev::Shell::ALL.get(tag as usize).copied() {
                let copied = crate::dev::copy_snippet(shell);
                let set_title = |b: &AnyObject, text: &str| {
                    let title = NSString::from_str(text);
                    let _: () = unsafe { msg_send![b, setTitle: &*title] };
                };
                // Run from App Translocation: nothing copied, say why.
                set_title(sender, t(if copied { "dev.snippet.copied" } else { "dev.snippet.moved" }));
                // Back to the shell's name after a moment.
                let button: Option<Retained<AnyObject>> = unsafe { Retained::retain(sender as *const AnyObject as *mut AnyObject) };
                if let Some(button) = button {
                    crate::island::dispatch_after(1.5, move || set_title(&button, shell.name()));
                }
            }
        }

        /// System › Developer › Remote hosts: a host's checkbox (tag = its
        /// index in the list shown).
        #[unsafe(method(toggleRexHost:))]
        fn toggle_rex_host(&self, sender: Option<&AnyObject>) {
            let Some(sender) = sender else { return };
            let tag: isize = unsafe { msg_send![sender, tag] };
            let state: isize = unsafe { msg_send![sender, state] };
            if let Some(label) = STUDIO_HOSTS.with(|h| h.borrow().get(tag as usize).cloned()) {
                super::update(|c| set_host(c, &label, state != 0));
            }
        }

        /// Island › Keyboard shortcut: start (or stop) listening for a combination.
        #[unsafe(method(recordHotkey:))]
        fn record_hotkey(&self, _sender: Option<&AnyObject>) {
            toggle_recording();
        }

        /// System › Keep awake › For 1 hour.
        #[unsafe(method(keepAwakeHour:))]
        fn keep_awake_hour(&self, _sender: Option<&AnyObject>) {
            crate::controller::action("keep-awake:60");
            refresh_live();
        }

        /// Media › Per-app volume › Reset all.
        #[unsafe(method(resetAppLevels:))]
        fn reset_app_levels(&self, _sender: Option<&AnyObject>) {
            crate::backends::reset_mixer_levels();
        }

        #[unsafe(method(clearOffsets:))]
        fn clear_offsets(&self, _sender: Option<&AnyObject>) {
            super::update(|c| c.lyrics.per_track_offsets.clear());
        }

        /// Agents › Install hooks…: preview the change, apply on confirm.
        #[unsafe(method(agentsInstall:))]
        fn agents_install(&self, _sender: Option<&AnyObject>) {
            agents_hooks(self.mtm(), true);
            refresh_live();
        }

        /// Agents › Uninstall hooks…: preview the removal, apply on confirm.
        #[unsafe(method(agentsUninstall:))]
        fn agents_uninstall(&self, _sender: Option<&AnyObject>) {
            agents_hooks(self.mtm(), false);
            refresh_live();
        }

        /// The sidebar's search field: typed (search), or Return on the same
        /// text (open the first / picked result).
        #[unsafe(method(searchChanged:))]
        fn search_changed(&self, sender: Option<&AnyObject>) {
            let Some(field) = sender.and_then(|s| s.downcast_ref::<NSSearchField>()) else { return };
            let text = field.stringValue().to_string();
            if let Some(s) = studio() {
                s.on_search(text);
            }
        }

        /// About › Settings file › Export….
        #[unsafe(method(exportSettings:))]
        fn export_settings(&self, _sender: Option<&AnyObject>) {
            export_settings(self.mtm());
            refresh_live();
        }

        /// About › Settings file › Import….
        #[unsafe(method(importSettings:))]
        fn import_settings(&self, _sender: Option<&AnyObject>) {
            import_settings(self.mtm());
            refresh_live();
        }

        /// System › Reset to defaults: confirm, then every setting but the
        /// language goes back to its default.
        #[unsafe(method(resetDefaults:))]
        fn reset_defaults(&self, _sender: Option<&AnyObject>) {
            if confirm_reset(self.mtm()) {
                reset_to_defaults();
            }
        }
    }
);

impl StudioWindow {
    /// ⌘W closes; ⌘A/C/V/X/Z go to the first responder (text fields).
    fn handle_shortcut(&self, e: &NSEvent) -> bool {
        let flags = e.modifierFlags();
        if !flags.contains(NSEventModifierFlags::Command) {
            return false;
        }
        let key = e.charactersIgnoringModifiers().map(|s| s.to_string().to_lowercase()).unwrap_or_default();
        let shift = flags.contains(NSEventModifierFlags::Shift);
        let action = match key.as_str() {
            "w" => {
                self.performClose(None);
                return true;
            }
            // ⌘F: the sidebar's search field.
            "f" => {
                if let Some(field) = studio().and_then(|s| s.search.borrow().clone()) {
                    self.makeFirstResponder(Some(&field));
                }
                return true;
            }
            "a" => sel!(selectAll:),
            "c" => sel!(copy:),
            "v" => sel!(paste:),
            "x" => sel!(cut:),
            "z" if shift => sel!(redo:),
            "z" => sel!(undo:),
            _ => return false,
        };
        let app = NSApplication::sharedApplication(self.mtm());
        unsafe { app.sendAction_to_from(action, None, Some(self)) }
    }
}

impl Target {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

// ================================================================== bindings

type GetB = fn(&Config) -> bool;
type SetB = fn(&mut Config, bool);
type GetF = fn(&Config) -> f64;
type SetF = fn(&mut Config, f64);
type GetI = fn(&Config) -> usize;
type SetI = fn(&mut Config, usize);

#[derive(Clone, Copy)]
enum Unit {
    Percent,
    Times,
    Key(&'static str),
}

/// Range and display format of a numeric setting. Display value = value × `scale`.
#[derive(Clone, Copy)]
struct NumSpec {
    min: f64,
    max: f64,
    decimals: usize,
    scale: f64,
    unit: Unit,
}

impl NumSpec {
    fn display(&self, v: f64) -> f64 {
        round_to(v * self.scale, self.decimals)
    }

    fn format(&self, v: f64) -> String {
        let d = self.display(v);
        let s = format!("{d:.*}", self.decimals);
        // Avoid "-0.0".
        if d == 0.0 { s.trim_start_matches('-').to_string() } else { s }
    }

    /// Display value → stored value, snapped to the displayed precision and clamped.
    fn store(&self, display: f64) -> f64 {
        let lo = self.min * self.scale;
        let hi = self.max * self.scale;
        round_to(display.clamp(lo, hi), self.decimals) / self.scale
    }

    fn parse(&self, text: &str) -> Option<f64> {
        let cleaned: String = text
            .trim()
            .replace(',', ".")
            .replace('−', "-")
            .chars()
            .filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))
            .collect();
        cleaned.parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| self.store(v))
    }
}

fn round_to(v: f64, decimals: usize) -> f64 {
    let p = 10f64.powi(decimals as i32);
    (v * p).round() / p
}

enum Choice {
    Segmented(Retained<objc2_app_kit::NSSegmentedControl>),
    Popup(Retained<NSPopUpButton>),
}

enum Binding {
    Toggle { get: GetB, set: SetB, after: Option<fn(bool)>, view: Retained<NSSwitch> },
    Number { get: GetF, set: SetF, spec: NumSpec, slider: Retained<NSSlider>, field: Retained<NSTextField> },
    Choice { get: GetI, set: SetI, view: Choice },
    Swatch { accent: Accent, ring: Retained<CALayer> },
    Enabled { when: GetB, views: Vec<Retained<NSControl>> },
    Text { get: fn(&Config) -> String, view: Retained<NSTextField> },
    /// An editable text setting (the weather city).
    Field { get: fn(&Config) -> String, set: fn(&mut Config, String), view: Retained<NSTextField> },
    /// A button whose title is live (the shortcut recorder).
    Title { get: fn(&Config) -> String, view: Retained<NSButton> },
}

// ================================================================== studio

struct Preview {
    pill: Retained<NSView>,
    glass: Retained<NSView>,
    dim: Retained<CALayer>,
    rim: Retained<CALayer>,
    bars: Vec<Retained<CALayer>>,
}

struct Studio {
    mtm: MainThreadMarker,
    window: Retained<StudioWindow>,
    target: Retained<Target>,
    root: Retained<FillView>,
    scroll: Retained<NSScrollView>,
    sidebar: RefCell<Option<Retained<NSView>>>,
    section: Cell<Section>,
    lang: Cell<Language>,
    bindings: RefCell<Vec<Binding>>,
    preview: RefCell<Option<Preview>>,
    rebuild_pending: Cell<bool>,
    /// The sidebar's search field and the list under it (sections or results).
    search: RefCell<Option<Retained<NSSearchField>>>,
    sidebar_list: RefCell<Option<Retained<FillView>>>,
    /// The language the sidebar was built in (rebuilt only when it changes).
    sidebar_lang: Cell<Option<Language>>,
    /// What the search field holds, and what it found.
    query: RefCell<String>,
    hits: RefCell<Vec<Hit>>,
    /// The result last opened (drawn selected).
    picked: Cell<Option<usize>>,
    /// Every page's rows in one language (built on the first search).
    index: RefCell<Option<(Language, Rc<Index<HitTarget>>)>>,
    /// Where the open page's rows are (a search hit's tint goes there).
    row_frames: RefCell<Vec<RowFrame>>,
    /// Tint this row (group, title) once its page is built.
    pending_flash: RefCell<Option<HitTarget>>,
    /// The Developer card shows the Rex Remote Control hint.
    rex_hint: Cell<bool>,
    /// The next pane build keeps the scroll position (a live row came or went).
    keep_scroll: Cell<bool>,
}

/// Where a search hit leads: its page, its card's heading and its title.
#[derive(Clone, Debug, PartialEq)]
struct HitTarget {
    section: Section,
    group: Option<String>,
    title: String,
}

/// A search result as the sidebar lists it.
struct Hit {
    target: HitTarget,
    /// "Island › Show".
    path: String,
}

/// A row of the open page: its card, and its top and height in the card.
struct RowFrame {
    group: Option<String>,
    title: String,
    card: Retained<FillView>,
    y: CGFloat,
    h: CGFloat,
}

/// Most results the sidebar lists (it does not scroll).
const MAX_HITS: usize = 10;
/// Where the sidebar's list starts (under the brand and the search field).
const LIST_TOP: CGFloat = 108.0;

thread_local! {
    static STUDIO: RefCell<Option<Rc<Studio>>> = const { RefCell::new(None) };
    /// Last launch-at-login error, shown under the switch until the next change.
    static LOGIN_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The last hook install / uninstall's outcome (Agents page).
    static HOOKS_RESULT: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Section shown when the window is first built.
    static INITIAL: Cell<Section> = const { Cell::new(Section::Glass) };
    /// The System page's city field (Look up reads it before it is committed).
    static CITY_FIELD: RefCell<Option<Retained<NSTextField>>> = const { RefCell::new(None) };
    /// The Rex hosts Developer › Remote hosts lists (a checkbox's tag indexes it).
    static STUDIO_HOSTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The shortcut recorder's key monitor while it listens.
    static RECORDER: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    /// Why the last recorded combination was refused (an i18n key).
    static HOTKEY_ERROR: Cell<Option<&'static str>> = const { Cell::new(None) };
    /// About › Settings file: the last export's / import's outcome.
    static PORT_STATUS: RefCell<[Option<String>; 2]> = const { RefCell::new([None, None]) };
}

fn studio() -> Option<Rc<Studio>> {
    STUDIO.with(|s| s.borrow().clone())
}

/// Open on a given section: "glass", "island", "lyrics", "media", "system" or "about".
pub fn open_section(mtm: MainThreadMarker, name: &str) {
    if let Some(section) = Section::ALL.iter().copied().find(|s| format!("{s:?}").eq_ignore_ascii_case(name)) {
        if let Some(s) = studio() {
            s.select(section);
        } else {
            INITIAL.with(|i| i.set(section));
        }
    }
    open(mtm);
}

/// Live state changed (Keep Awake, the weather, Rex's Remote Control): re-sync the
/// open window. The Developer card's Remote Control hint comes and goes with Rex's
/// answer: the System page is rebuilt then, where it was scrolled.
pub fn refresh_live() {
    if let Some(s) = studio() {
        s.sync(&super::current());
        let refused = dyn_rex::remote_control() == Some(false);
        if s.section.get() == Section::System && s.rex_hint.get() != refused {
            s.keep_scroll.set(true);
            s.schedule_rebuild();
        }
    }
}

pub fn open(mtm: MainThreadMarker) {
    let s = match studio() {
        Some(s) => s,
        None => {
            let s = Rc::new(Studio::build(mtm));
            STUDIO.with(|slot| *slot.borrow_mut() = Some(s.clone()));
            super::subscribe(Box::new(|cfg| {
                if let Some(s) = studio() {
                    s.on_settings(cfg);
                }
            }));
            s.window.center();
            s
        }
    };
    // Refresh state that may have changed outside the app (login item approval).
    s.sync(&super::current());
    let app = NSApplication::sharedApplication(mtm);
    app.activate();
    s.window.makeKeyAndOrderFront(None);
    s.window.orderFrontRegardless();
    // Don't start with a numeric field focused (and its text selected).
    s.window.makeFirstResponder(None);
}

impl Studio {
    fn build(mtm: MainThreadMarker) -> Studio {
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::FullSizeContentView;
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(WIN_W, WIN_H));
        let window: Retained<StudioWindow> = unsafe {
            msg_send![StudioWindow::alloc(mtm), initWithContentRect: frame, styleMask: style,
                backing: NSBackingStoreType::Buffered, defer: false]
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str("22nd Dynamic Studio"));
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitlebarAppearsTransparent(true);

        let root = FillView::new(mtm, frame, Fill::Clear);
        window.setContentView(Some(&root));

        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(mtm),
            NSRect::new(NSPoint::new(SIDEBAR_W, 0.0), NSSize::new(PANE_W, WIN_H)),
        );
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setAutomaticallyAdjustsContentInsets(false);
        scroll.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        root.addSubview(&scroll);

        let studio = Studio {
            mtm,
            window,
            target: Target::new(mtm),
            root,
            scroll,
            sidebar: RefCell::new(None),
            section: Cell::new(INITIAL.with(Cell::get)),
            lang: Cell::new(super::language()),
            bindings: RefCell::new(Vec::new()),
            preview: RefCell::new(None),
            rebuild_pending: Cell::new(false),
            search: RefCell::new(None),
            sidebar_list: RefCell::new(None),
            sidebar_lang: Cell::new(None),
            query: RefCell::new(String::new()),
            hits: RefCell::new(Vec::new()),
            picked: Cell::new(None),
            index: RefCell::new(None),
            row_frames: RefCell::new(Vec::new()),
            pending_flash: RefCell::new(None),
            rex_hint: Cell::new(false),
            keep_scroll: Cell::new(false),
        };
        studio.rebuild();
        studio
    }

    fn on_settings(&self, cfg: &Config) {
        if cfg.system.language != self.lang.get() {
            self.lang.set(cfg.system.language);
            self.schedule_rebuild();
        } else {
            self.sync(cfg);
        }
    }

    /// Rebuild on the next run-loop turn: never tear down a control inside its own action.
    fn schedule_rebuild(&self) {
        if self.rebuild_pending.replace(true) {
            return;
        }
        super::dispatch_after(0.0, || {
            if let Some(s) = studio() {
                s.rebuild_pending.set(false);
                s.rebuild();
            }
        });
    }

    fn select(&self, section: Section) {
        if self.section.get() != section {
            self.section.set(section);
            self.schedule_rebuild();
        }
    }

    fn rebuild(&self) {
        // The sidebar (and its search field, with the keyboard in it) stays unless
        // the language changed.
        if self.sidebar_lang.get() != Some(self.lang.get()) {
            self.build_sidebar();
            self.run_search();
        }
        self.fill_sidebar_list();
        self.build_pane();
        self.sync(&super::current());
        if let Some(target) = self.pending_flash.take() {
            self.flash(&target);
        }
    }

    // ------------------------------------------------------------ sidebar

    fn build_sidebar(&self) {
        let mtm = self.mtm;
        if let Some(old) = self.sidebar.borrow_mut().take() {
            old.removeFromSuperview();
        }
        let fx = NSVisualEffectView::initWithFrame(
            NSVisualEffectView::alloc(mtm),
            NSRect::new(NSPoint::ZERO, NSSize::new(SIDEBAR_W, WIN_H)),
        );
        fx.setMaterial(NSVisualEffectMaterial::Sidebar);
        fx.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        fx.setState(NSVisualEffectState::FollowsWindowActiveState);
        fx.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);

        let list = FillView::new(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(SIDEBAR_W, WIN_H)), Fill::Clear);
        list.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        fx.addSubview(&list);

        // Brand line under the traffic lights.
        let brand = label(mtm, t("app.name"), 11.0, unsafe { NSFontWeightSemibold }, &NSColor::tertiaryLabelColor());
        place(&list, &brand, 22.0, 50.0, SIDEBAR_W - 40.0);

        // Search: every keystroke lists the matching rows below; Return opens the first.
        let field = NSSearchField::initWithFrame(NSSearchField::alloc(mtm), NSRect::new(NSPoint::new(12.0, 70.0), NSSize::new(SIDEBAR_W - 24.0, 28.0)));
        field.setPlaceholderString(Some(&NSString::from_str(t("studio.search"))));
        field.setSendsSearchStringImmediately(true);
        field.setStringValue(&NSString::from_str(&self.query.borrow()));
        let target: &AnyObject = &self.target;
        unsafe {
            field.setTarget(Some(target));
            field.setAction(Some(sel!(searchChanged:)));
        }
        list.addSubview(&field);
        *self.search.borrow_mut() = Some(field);

        // Sections or results (`fill_sidebar_list`).
        let rows = FillView::new(mtm, NSRect::new(NSPoint::new(0.0, LIST_TOP), NSSize::new(SIDEBAR_W, WIN_H - LIST_TOP - 40.0)), Fill::Clear);
        list.addSubview(&rows);
        *self.sidebar_list.borrow_mut() = Some(rows);
        self.sidebar_lang.set(Some(self.lang.get()));

        let version = label(
            mtm,
            &format!("v{}", env!("CARGO_PKG_VERSION")),
            11.0,
            unsafe { NSFontWeightRegular },
            &NSColor::tertiaryLabelColor(),
        );
        place(&list, &version, 22.0, WIN_H - 30.0, SIDEBAR_W - 40.0);

        let sep = NSBox::initWithFrame(NSBox::alloc(mtm), NSRect::new(NSPoint::new(SIDEBAR_W - 1.0, 0.0), NSSize::new(1.0, WIN_H)));
        sep.setBoxType(NSBoxType::Separator);
        sep.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        fx.addSubview(&sep);

        self.root.addSubview(&fx);
        *self.sidebar.borrow_mut() = Some(Retained::into_super(fx));
    }

    /// The list under the search field: the sections, or (while the field holds
    /// text) the rows found, each "Title" over "Page › Group".
    fn fill_sidebar_list(&self) {
        let mtm = self.mtm;
        let Some(list) = self.sidebar_list.borrow().clone() else { return };
        for v in list.subviews().iter() {
            v.removeFromSuperview();
        }
        let w = SIDEBAR_W - 20.0;
        if self.query.borrow().trim().is_empty() {
            let mut y = 0.0;
            for section in Section::ALL {
                let selected = section == self.section.get();
                let row = FillView::new(mtm, NSRect::new(NSPoint::new(10.0, y), NSSize::new(w, 32.0)), if selected { Fill::Selection } else { Fill::Clear });
                row.on_click(move || {
                    if let Some(s) = studio() {
                        s.select(section);
                    }
                });
                let tile = icon_tile(mtm, section.symbol(), section.tile(), 22.0, 12.0);
                tile.setFrameOrigin(NSPoint::new(8.0, 5.0));
                row.addSubview(&tile);
                let weight = if selected { unsafe { NSFontWeightSemibold } } else { unsafe { NSFontWeightRegular } };
                let name = label(mtm, section.title(), 13.0, weight, &NSColor::labelColor());
                place_v_center(&row, &name, 38.0, 32.0, w - 46.0);
                list.addSubview(&row);
                y += 34.0;
            }
            return;
        }
        let hits = self.hits.borrow();
        if hits.is_empty() {
            let none = label(mtm, t("studio.search.none"), 13.0, unsafe { NSFontWeightRegular }, &NSColor::secondaryLabelColor());
            place(&list, &none, 22.0, 8.0, w - 12.0);
            return;
        }
        let mut y = 0.0;
        for (i, hit) in hits.iter().enumerate() {
            let selected = self.picked.get() == Some(i);
            let row = FillView::new(mtm, NSRect::new(NSPoint::new(10.0, y), NSSize::new(w, 40.0)), if selected { Fill::Selection } else { Fill::Clear });
            // Opened on the next turn: the list is redrawn, and never under its own click.
            row.on_click(move || {
                super::dispatch_after(0.0, move || {
                    if let Some(s) = studio() {
                        s.jump(i);
                    }
                })
            });
            let title = label(mtm, &hit.target.title, 13.0, unsafe { NSFontWeightRegular }, &NSColor::labelColor());
            title.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            place(&row, &title, 10.0, 4.0, w - 16.0);
            let path = label(mtm, &hit.path, 11.0, unsafe { NSFontWeightRegular }, &NSColor::secondaryLabelColor());
            path.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            place(&row, &path, 10.0, 21.0, w - 16.0);
            list.addSubview(&row);
            y += 42.0;
        }
    }

    // ------------------------------------------------------------ search

    /// The search field's action: new text searches; the same text again is Return.
    fn on_search(&self, text: String) {
        if *self.query.borrow() == text {
            if !text.trim().is_empty() {
                self.jump(self.picked.get().unwrap_or(0));
            }
            return;
        }
        *self.query.borrow_mut() = text;
        self.picked.set(None);
        self.run_search();
        self.fill_sidebar_list();
    }

    /// Search the current text in the current language.
    fn run_search(&self) {
        let q = self.query.borrow().clone();
        if q.trim().is_empty() {
            self.hits.borrow_mut().clear();
            return;
        }
        let index = self.index();
        let hits = index
            .search(&q, MAX_HITS)
            .into_iter()
            .map(|e| Hit { target: e.target.clone(), path: e.path() })
            .collect();
        *self.hits.borrow_mut() = hits;
    }

    /// Every page's rows in the current language (built once per language).
    fn index(&self) -> Rc<Index<HitTarget>> {
        let lang = self.lang.get();
        if let Some((l, index)) = self.index.borrow().as_ref() {
            if *l == lang {
                return index.clone();
            }
        }
        let index = Rc::new(self.build_index());
        *self.index.borrow_mut() = Some((lang, index.clone()));
        index
    }

    /// Build each page off screen and keep only its rows' text. What a build
    /// leaves behind (bindings, the preview, the city field, the host list, the
    /// Remote Control flag) is put back as it was.
    fn build_index(&self) -> Index<HitTarget> {
        let bindings = std::mem::take(&mut *self.bindings.borrow_mut());
        let preview = self.preview.borrow_mut().take();
        let city = CITY_FIELD.with(|f| f.borrow().clone());
        let hosts = STUDIO_HOSTS.with(|h| h.borrow().clone());
        let rex_hint = self.rex_hint.get();
        let cfg = super::current();
        let mut entries = Vec::new();
        for section in Section::ALL {
            let mut page = Page::new(self);
            build_section(&mut page, section, &cfg);
            for (group, title, desc) in std::mem::take(&mut page.entries) {
                entries.push(Entry {
                    target: HitTarget { section, group: group.clone(), title: title.clone() },
                    section: section.title().to_string(),
                    group,
                    title,
                    desc,
                });
            }
            self.bindings.borrow_mut().clear();
        }
        *self.bindings.borrow_mut() = bindings;
        *self.preview.borrow_mut() = preview;
        CITY_FIELD.with(|f| *f.borrow_mut() = city);
        STUDIO_HOSTS.with(|h| *h.borrow_mut() = hosts);
        self.rex_hint.set(rex_hint);
        Index::new(entries)
    }

    /// Open result `i`: its page, then tint its row.
    fn jump(&self, i: usize) {
        let Some(target) = self.hits.borrow().get(i).map(|h| h.target.clone()) else { return };
        self.picked.set(Some(i));
        self.fill_sidebar_list();
        if self.section.get() == target.section {
            self.flash(&target);
        } else {
            *self.pending_flash.borrow_mut() = Some(target.clone());
            self.section.set(target.section);
            self.schedule_rebuild();
        }
    }

    /// Scroll `target`'s row into view and tint it for a moment (a Core Animation
    /// fade; nothing runs after it).
    fn flash(&self, target: &HitTarget) {
        let mtm = self.mtm;
        let frames = self.row_frames.borrow();
        let found = frames
            .iter()
            .find(|f| f.title == target.title && f.group == target.group)
            .or_else(|| frames.iter().find(|f| f.title == target.title));
        let Some(f) = found else { return };
        let row_y = f.card.frame().origin.y + f.y;
        if let Some(doc) = self.scroll.documentView() {
            let visible = self.scroll.contentView().bounds();
            if row_y < visible.origin.y + 24.0 || row_y + f.h > visible.origin.y + visible.size.height - 24.0 {
                doc.scrollPoint(NSPoint::new(0.0, (row_y - WIN_H / 3.0).max(0.0)));
            }
        }
        let tint = FillView::new(mtm, NSRect::new(NSPoint::new(4.0, f.y + 2.0), NSSize::new(CARD_W - 8.0, (f.h - 4.0).max(1.0))), Fill::Highlight);
        // Under the row's labels and controls.
        f.card.addSubview_positioned_relativeTo(&tint, NSWindowOrderingMode::Below, None);
        let fade = tint.clone();
        super::dispatch_after(1.1, move || {
            NSAnimationContext::beginGrouping();
            NSAnimationContext::currentContext().setDuration(0.35);
            fade.animator().setAlphaValue(0.0);
            NSAnimationContext::endGrouping();
        });
        super::dispatch_after(1.6, move || tint.removeFromSuperview());
    }

    // ------------------------------------------------------------ pane

    fn build_pane(&self) {
        // A live row came or went on this page: stay where the user was.
        let kept = self.keep_scroll.replace(false).then(|| self.scroll.contentView().bounds().origin.y);
        self.bindings.borrow_mut().clear();
        *self.preview.borrow_mut() = None;
        let mut page = Page::new(self);
        let cfg = super::current();
        build_section(&mut page, self.section.get(), &cfg);
        *self.row_frames.borrow_mut() = std::mem::take(&mut page.frames);
        let doc = page.finish();
        self.scroll.setDocumentView(Some(&doc));
        // Dev aid, debug builds only (screenshots without scrolling by hand): `DYN_STUDIO_SCROLL=<points>`.
        let y = if cfg!(debug_assertions) {
            std::env::var("DYN_STUDIO_SCROLL").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0)
        } else {
            0.0
        };
        doc.scrollPoint(NSPoint::new(0.0, kept.unwrap_or(y)));
        self.window.makeFirstResponder(None);
    }

    /// Push `cfg` into every control.
    fn sync(&self, cfg: &Config) {
        for b in self.bindings.borrow().iter() {
            match b {
                Binding::Toggle { get, view, .. } => {
                    view.setState(if get(cfg) { NSControlStateValueOn } else { NSControlStateValueOff });
                }
                Binding::Number { get, spec, slider, field, .. } => {
                    let v = get(cfg);
                    slider.setDoubleValue(spec.display(v));
                    if field.currentEditor().is_none() {
                        field.setStringValue(&NSString::from_str(&spec.format(v)));
                    }
                }
                Binding::Choice { get, view, .. } => {
                    let i = get(cfg) as isize;
                    match view {
                        Choice::Segmented(s) => s.setSelectedSegment(i),
                        Choice::Popup(p) => p.selectItemAtIndex(i),
                    }
                }
                Binding::Swatch { accent, ring } => {
                    ring.setOpacity(if cfg.accent == *accent { 1.0 } else { 0.0 });
                }
                Binding::Enabled { when, views } => {
                    let on = when(cfg);
                    for v in views {
                        v.setEnabled(on);
                    }
                }
                Binding::Text { get, view } => view.setStringValue(&NSString::from_str(&get(cfg))),
                Binding::Field { get, view, .. } => {
                    // Never under the user's typing.
                    if view.currentEditor().is_none() {
                        view.setStringValue(&NSString::from_str(&get(cfg)));
                    }
                }
                Binding::Title { get, view } => view.setTitle(&NSString::from_str(&get(cfg))),
            }
        }
        if let Some(p) = self.preview.borrow().as_ref() {
            p.update(cfg);
        }
    }

    fn bind(&self, b: Binding) -> isize {
        let mut v = self.bindings.borrow_mut();
        v.push(b);
        (v.len() - 1) as isize
    }
}

/// A control changed. Read its value, then write through `settings::update`
/// (with no `bindings` borrow held — the update re-enters `sync`).
fn on_control(tag: usize, sender: Option<&AnyObject>) {
    let Some(s) = studio() else { return };
    enum Job {
        Bool(SetB, bool, Option<fn(bool)>),
        Float(SetF, f64),
        Index(SetI, usize),
        Accent(Accent),
        Text(fn(&mut Config, String), String),
        Resync,
    }
    let job = {
        let bindings = s.bindings.borrow();
        match bindings.get(tag) {
            Some(Binding::Toggle { set, after, view, .. }) => Job::Bool(*set, view.state() == NSControlStateValueOn, *after),
            Some(Binding::Number { set, spec, slider, field, .. }) => {
                let from_field = sender.is_some_and(|s| std::ptr::eq(s as *const AnyObject, Retained::as_ptr(field).cast()));
                let v = if from_field {
                    spec.parse(&field.stringValue().to_string())
                } else {
                    Some(spec.store(slider.doubleValue()))
                };
                match v {
                    Some(v) => Job::Float(*set, v),
                    None => Job::Resync,
                }
            }
            Some(Binding::Choice { set, view, .. }) => {
                let i = match view {
                    Choice::Segmented(c) => c.selectedSegment(),
                    Choice::Popup(p) => p.indexOfSelectedItem(),
                };
                if i < 0 { Job::Resync } else { Job::Index(*set, i as usize) }
            }
            Some(Binding::Swatch { accent, .. }) => Job::Accent(*accent),
            Some(Binding::Field { set, view, .. }) => Job::Text(*set, view.stringValue().to_string()),
            _ => return,
        }
    };
    match job {
        Job::Bool(set, on, after) => {
            super::update(|c| set(c, on));
            if let Some(after) = after {
                after(on);
            }
        }
        Job::Float(set, v) => super::update(|c| set(c, v)),
        Job::Index(set, i) => super::update(|c| set(c, i)),
        Job::Accent(a) => super::update(|c| c.accent = a),
        Job::Text(set, text) => super::update(|c| set(c, text)),
        Job::Resync => {}
    }
    // Reformat the edited field even if the value did not change (e.g. "abc" → "0.55").
    s.sync(&super::current());
}

/// Build `section`'s page into `p`.
fn build_section(p: &mut Page, section: Section, cfg: &Config) {
    match section {
        Section::Glass => glass_page(p, cfg),
        Section::Island => island_page(p),
        Section::Lyrics => lyrics_page(p),
        Section::Media => media_page(p),
        Section::System => system_page(p),
        Section::Agents => agents_page(p),
        Section::About => about_page(p),
    }
}

// ================================================================== page builder

struct Page<'a> {
    studio: &'a Studio,
    mtm: MainThreadMarker,
    doc: Retained<FillView>,
    y: CGFloat,
    card: Option<(Retained<FillView>, CGFloat)>,
    /// The current card's heading.
    heading: Option<String>,
    /// Every row so far: (card heading, title, description), for search.
    entries: Vec<(Option<String>, String, String)>,
    /// Where every row so far sits (a search hit's tint).
    frames: Vec<RowFrame>,
}

impl<'a> Page<'a> {
    fn new(studio: &'a Studio) -> Self {
        let mtm = studio.mtm;
        let doc = FillView::new(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(PANE_W, WIN_H)), Fill::Clear);
        Page { studio, mtm, doc, y: 40.0, card: None, heading: None, entries: Vec::new(), frames: Vec::new() }
    }

    fn target(&self) -> &AnyObject {
        &self.studio.target
    }

    fn header(&mut self, title: &str, subtitle: &str) {
        let mtm = self.mtm;
        let h = label(mtm, title, 24.0, unsafe { NSFontWeightBold }, &NSColor::labelColor());
        place(&self.doc, &h, MARGIN, self.y, CARD_W);
        self.y += h.fittingSize().height + 2.0;
        let s = label(mtm, subtitle, 13.0, unsafe { NSFontWeightRegular }, &NSColor::secondaryLabelColor());
        place(&self.doc, &s, MARGIN, self.y, CARD_W);
        self.y += s.fittingSize().height + 22.0;
    }

    /// Start a card, optionally with a small heading above it.
    fn card(&mut self, heading: Option<&str>) {
        self.end_card();
        self.heading = heading.map(str::to_string);
        if let Some(text) = heading {
            let l = label(self.mtm, text, 13.0, unsafe { NSFontWeightSemibold }, &NSColor::labelColor());
            place(&self.doc, &l, MARGIN + 4.0, self.y, CARD_W);
            self.y += l.fittingSize().height + 8.0;
        }
        let card = FillView::new(self.mtm, NSRect::new(NSPoint::new(MARGIN, self.y), NSSize::new(CARD_W, 0.0)), Fill::Card);
        self.card = Some((card, 0.0));
    }

    fn end_card(&mut self) {
        if let Some((card, h)) = self.card.take() {
            card.setFrameSize(NSSize::new(CARD_W, h));
            self.doc.addSubview(&card);
            self.y += h + 22.0;
        }
    }

    /// Add a row to the current card: title (+ description) on the left,
    /// `control` right-aligned. Returns the description label, if any.
    fn row(&mut self, title: &str, desc: Option<&str>, control: Option<&NSView>) -> Option<Retained<NSTextField>> {
        let mtm = self.mtm;
        let (card, h) = self.card.as_mut().expect("row outside card");
        if *h > 0.0 {
            let sep = NSBox::initWithFrame(NSBox::alloc(mtm), NSRect::new(NSPoint::new(PAD, *h), NSSize::new(CARD_W - 2.0 * PAD, 1.0)));
            sep.setBoxType(NSBoxType::Separator);
            card.addSubview(&sep);
        }
        let control_w = control.map(|c| c.frame().size.width).unwrap_or(0.0);
        let text_w = CARD_W - 2.0 * PAD - if control_w > 0.0 { control_w + 16.0 } else { 0.0 };
        let (row_card, row_top) = (card.clone(), *h);

        let title_l = label(mtm, title, 13.0, unsafe { NSFontWeightRegular }, &NSColor::labelColor());
        let title_h = title_l.fittingSize().height;
        let mut desc_l = None;
        let row_h = match desc {
            Some(d) => {
                // Descriptions wrap (as many lines as they need) rather than
                // truncate. An empty description is filled live later, so
                // reserve two lines. Measured at the real width: `fittingSize`
                // could come out a line short for text that just fits (longer
                // Vietnamese descriptions lost their last words).
                let dl = label(mtm, if d.is_empty() { "X\nX" } else { d }, 11.0, unsafe { NSFontWeightRegular }, &NSColor::secondaryLabelColor());
                dl.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
                dl.setMaximumNumberOfLines(0);
                dl.setPreferredMaxLayoutWidth(text_w);
                let dh = dl.sizeThatFits(NSSize::new(text_w, 10_000.0)).height.ceil();
                if d.is_empty() {
                    dl.setStringValue(&NSString::from_str(""));
                }
                let row_h = (title_h + 2.0 + dh + 22.0).max(56.0).round();
                let top = *h + (row_h - title_h - dh - 2.0) / 2.0;
                place(card, &title_l, PAD, top, text_w);
                dl.setFrame(NSRect::new(NSPoint::new(PAD, (top + title_h + 2.0).round()), NSSize::new(text_w, dh)));
                card.addSubview(&dl);
                desc_l = Some(dl);
                row_h
            }
            None => {
                place(card, &title_l, PAD, *h + (44.0 - title_h) / 2.0, text_w);
                44.0
            }
        };
        if let Some(c) = control {
            let size = c.frame().size;
            c.setFrameOrigin(NSPoint::new(CARD_W - PAD - size.width, *h + ((row_h - size.height) / 2.0).round()));
            card.addSubview(c);
        }
        *h += row_h;
        self.entries.push((self.heading.clone(), title.to_string(), desc.unwrap_or("").to_string()));
        self.frames.push(RowFrame { group: self.heading.clone(), title: title.to_string(), card: row_card, y: row_top, h: row_h });
        desc_l
    }

    /// A free-standing view spanning the card width (outside any card).
    fn block(&mut self, view: &NSView, height: CGFloat) {
        self.end_card();
        view.setFrame(NSRect::new(NSPoint::new(MARGIN, self.y), NSSize::new(CARD_W, height)));
        self.doc.addSubview(view);
        self.y += height + 22.0;
    }

    fn finish(mut self) -> Retained<FillView> {
        self.end_card();
        let h = (self.y + 8.0).max(WIN_H);
        self.doc.setFrameSize(NSSize::new(PANE_W, h));
        self.doc
    }

    // ------------------------------------------------------------ controls

    fn toggle(&mut self, title: &str, desc: Option<&str>, get: GetB, set: SetB) -> Retained<NSSwitch> {
        self.toggle_with(title, desc, get, set, None)
    }

    fn toggle_with(&mut self, title: &str, desc: Option<&str>, get: GetB, set: SetB, after: Option<fn(bool)>) -> Retained<NSSwitch> {
        let sw = NSSwitch::new(self.mtm);
        sw.setControlSize(NSControlSize::Small);
        sw.setFrameSize(sw.fittingSize());
        let tag = self.studio.bind(Binding::Toggle { get, set, after, view: sw.clone() });
        self.wire(&sw, tag);
        self.row(title, desc, Some(&sw));
        sw
    }

    /// Slider + editable field (+ unit). Returns both controls (for enabling).
    fn number(&mut self, title: &str, desc: Option<&str>, spec: NumSpec, get: GetF, set: SetF) -> Vec<Retained<NSControl>> {
        let mtm = self.mtm;
        let (slider_w, field_w, unit_w) = (170.0, 56.0, 30.0);
        let box_h = 24.0;
        let container = FillView::new(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(slider_w + 10.0 + field_w + 4.0 + unit_w, box_h)), Fill::Clear);

        let slider = unsafe {
            NSSlider::sliderWithValue_minValue_maxValue_target_action(
                spec.display(spec.min),
                spec.min * spec.scale,
                spec.max * spec.scale,
                None,
                None,
                mtm,
            )
        };
        slider.setControlSize(NSControlSize::Small);
        slider.setContinuous(true);
        slider.setFrame(NSRect::new(NSPoint::new(0.0, 2.0), NSSize::new(slider_w, 20.0)));
        container.addSubview(&slider);

        let field = NSTextField::textFieldWithString(&NSString::from_str(""), mtm);
        field.setBezelStyle(NSTextFieldBezelStyle::RoundedBezel);
        field.setAlignment(NSTextAlignment::Right);
        field.setControlSize(NSControlSize::Small);
        field.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(11.0, unsafe { NSFontWeightRegular })));
        if let Some(cell) = field.cell() {
            cell.setSendsActionOnEndEditing(true);
        }
        field.setFrame(NSRect::new(NSPoint::new(slider_w + 10.0, 2.0), NSSize::new(field_w, 20.0)));
        container.addSubview(&field);

        let unit = match spec.unit {
            Unit::Percent => "%",
            Unit::Times => "×",
            Unit::Key(k) => t(k),
        };
        let unit_l = label(mtm, unit, 11.0, unsafe { NSFontWeightRegular }, &NSColor::secondaryLabelColor());
        place_v_center(&container, &unit_l, slider_w + 10.0 + field_w + 4.0, box_h, unit_w);

        let tag = self.studio.bind(Binding::Number { get, set, spec, slider: slider.clone(), field: field.clone() });
        self.wire(&slider, tag);
        self.wire(&field, tag);
        self.row(title, desc, Some(&container));
        vec![Retained::into_super(slider), Retained::into_super(field)]
    }

    fn segmented(&mut self, title: &str, desc: Option<&str>, labels: &[&str], get: GetI, set: SetI) -> Retained<NSControl> {
        let strings: Vec<Retained<NSString>> = labels.iter().map(|l| NSString::from_str(l)).collect();
        let arr = NSArray::from_retained_slice(&strings);
        let seg = unsafe {
            objc2_app_kit::NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &arr,
                NSSegmentSwitchTracking::SelectOne,
                None,
                None,
                self.mtm,
            )
        };
        seg.setControlSize(NSControlSize::Small);
        seg.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        // Equal-width segments read as a proper picker.
        let widest = labels.iter().map(|l| text_width(l, 11.0)).fold(0.0, f64::max);
        for i in 0..labels.len() {
            seg.setWidth_forSegment((widest + 18.0).max(44.0), i as isize);
        }
        seg.setFrameSize(seg.fittingSize());
        let tag = self.studio.bind(Binding::Choice { get, set, view: Choice::Segmented(seg.clone()) });
        self.wire(&seg, tag);
        self.row(title, desc, Some(&seg));
        Retained::into_super(seg)
    }

    fn popup(&mut self, title: &str, desc: Option<&str>, items: &[&str], get: GetI, set: SetI) -> Retained<NSControl> {
        let pop = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(self.mtm), NSRect::ZERO, false);
        let strings: Vec<Retained<NSString>> = items.iter().map(|l| NSString::from_str(l)).collect();
        pop.addItemsWithTitles(&NSArray::from_retained_slice(&strings));
        pop.setControlSize(NSControlSize::Small);
        pop.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        pop.sizeToFit();
        let size = pop.frame().size;
        pop.setFrameSize(NSSize::new(size.width.max(120.0), size.height));
        let tag = self.studio.bind(Binding::Choice { get, set, view: Choice::Popup(pop.clone()) });
        self.wire(&pop, tag);
        self.row(title, desc, Some(&pop));
        Retained::into_super(Retained::into_super(pop))
    }

    fn wire(&self, control: &NSControl, tag: isize) {
        control.setTag(tag);
        unsafe {
            control.setTarget(Some(self.target()));
            control.setAction(Some(sel!(controlChanged:)));
        }
    }

    fn enable_when(&self, when: GetB, views: Vec<Retained<NSControl>>) {
        self.studio.bind(Binding::Enabled { when, views });
    }
}

// ================================================================== pages

fn glass_page(p: &mut Page, cfg: &Config) {
    p.header(t("section.glass"), t("glass.subtitle"));

    let (view, preview) = build_preview(p.mtm);
    p.block(&view, 150.0);
    preview.update(cfg);
    *p.studio.preview.borrow_mut() = Some(preview);

    p.card(Some(t("glass.group.material")));
    let presets: Vec<&str> = GlassPreset::ALL
        .iter()
        .map(|g| match g {
            GlassPreset::Liquid => t("glass.liquid"),
            GlassPreset::Crystal => t("glass.crystal"),
            GlassPreset::Frosted => t("glass.frosted"),
            GlassPreset::Smoked => t("glass.smoked"),
        })
        .collect();
    p.segmented(
        t("glass.preset"),
        Some(t("glass.preset.desc")),
        &presets,
        |c| GlassPreset::ALL.iter().position(|g| *g == c.glass.preset).unwrap_or(0),
        |c, i| {
            let preset = GlassPreset::ALL[i.min(3)];
            if preset != c.glass.preset {
                c.glass.preset = preset;
                c.glass.dim = preset.default_dim();
            }
        },
    );
    // macOS 27+ (Liquid Glass): the system's transparency slider can set how
    // clear the island is; our darkening then stands aside.
    let system_slider = crate::fx::system_glass_slider() && objc2::runtime::AnyClass::get(c"NSGlassEffectView").is_some();
    if system_slider {
        p.toggle(t("glass.follow_system"), Some(t("glass.follow_system.desc")), |c| c.glass.follow_system, |c, v| {
            c.glass.follow_system = v
        });
    }
    let dim = p.number(t("glass.dim"), Some(t("glass.dim.desc")), PERCENT, |c| c.glass.dim, |c, v| c.glass.dim = v);
    if system_slider {
        p.enable_when(|c| !c.glass.follow_system, dim);
    }
    p.toggle(t("glass.shadow"), None, |c| c.glass.shadow, |c, v| c.glass.shadow = v);

    p.card(Some(t("glass.group.light")));
    p.toggle(t("glass.rim"), Some(t("glass.rim.desc")), |c| c.glass.rim_light, |c, v| c.glass.rim_light = v);
    let intensity = p.number(t("glass.rim_intensity"), None, PERCENT, |c| c.glass.rim_intensity, |c, v| c.glass.rim_intensity = v);
    p.enable_when(|c| c.glass.rim_light, intensity);
    p.toggle(t("glass.glint"), Some(t("glass.glint.desc")), |c| c.glass.glint, |c, v| c.glass.glint = v);
    p.toggle(t("motion.specular"), Some(t("motion.specular.desc")), |c| c.motion.specular, |c, v| c.motion.specular = v);

    p.card(Some(t("glass.group.color")));
    let swatches = build_swatches(p);
    let desc = p.row(t("glass.accent"), Some(t(cfg.accent.key())), Some(&swatches));
    if let Some(desc) = desc {
        p.studio.bind(Binding::Text { get: |c| t(c.accent.key()).to_string(), view: desc });
    }
}

const PERCENT: NumSpec = NumSpec { min: 0.0, max: 1.0, decimals: 0, scale: 100.0, unit: Unit::Percent };

fn island_page(p: &mut Page) {
    p.header(t("section.island"), t("island.subtitle"));

    p.card(Some(t("island.group.behavior")));
    p.toggle(t("island.hover_open"), None, |c| c.island.hover_open, |c, v| c.island.hover_open = v);
    let delay = p.number(
        t("island.hover_delay"),
        Some(t("island.hover_delay.desc")),
        NumSpec { min: 0.0, max: Config::HOVER_DELAY_MAX_MS as f64, decimals: 0, scale: 1.0, unit: Unit::Key("unit.ms") },
        |c| c.island.hover_delay_ms as f64,
        |c, v| c.island.hover_delay_ms = v.round() as u32,
    );
    p.enable_when(|c| c.island.hover_open, delay);
    p.toggle(
        t("island.keep_expanded"),
        Some(t("island.keep_expanded.desc")),
        |c| c.island.keep_expanded,
        |c, v| c.island.keep_expanded = v,
    );
    hotkey_row(p);
    let (lo, hi) = Config::SCALE_RANGE;
    p.number(
        t("island.scale"),
        None,
        NumSpec { min: lo, max: hi, decimals: 2, scale: 1.0, unit: Unit::Times },
        |c| c.island.scale,
        |c, v| c.island.scale = v,
    );
    let styles: Vec<&str> = MotionStyle::ALL.iter().map(|s| t(s.key())).collect();
    p.segmented(
        t("motion.style"),
        Some(t("motion.style.desc")),
        &styles,
        |c| MotionStyle::ALL.iter().position(|s| *s == c.motion.style).unwrap_or(1),
        |c, i| c.motion.style = MotionStyle::ALL[i.min(MotionStyle::ALL.len() - 1)],
    );

    p.card(Some(t("island.group.show")));
    p.toggle(t("island.show_clock"), None, |c| c.island.show_clock, |c, v| c.island.show_clock = v);
    let h24 = p.toggle(t("island.clock_24h"), Some(t("island.clock_24h.desc")), |c| c.island.clock_24h, |c, v| c.island.clock_24h = v);
    p.enable_when(|c| c.island.show_clock, vec![Retained::into_super(h24)]);
    p.toggle(t("island.show_battery"), None, |c| c.island.show_battery, |c, v| c.island.show_battery = v);
    p.toggle(t("island.show_cpu_ram"), None, |c| c.island.show_cpu_ram, |c, v| c.island.show_cpu_ram = v);
    p.toggle(t("island.privacy_dots"), Some(t("island.privacy_dots.desc")), |c| c.island.privacy_dots, |c, v| c.island.privacy_dots = v);
    // Two activities at once: side by side in the island, or the bubble.
    let multi: Vec<&str> = MultiActivity::ALL.iter().map(|m| t(m.key())).collect();
    p.popup(
        t("island.multi_activity"),
        Some(t("island.multi_activity.desc")),
        &multi,
        |c| MultiActivity::ALL.iter().position(|m| *m == c.island.multi_activity).unwrap_or(0),
        |c, i| c.island.multi_activity = MultiActivity::ALL[i.min(MultiActivity::ALL.len() - 1)],
    );

    p.card(Some(t("island.group.visibility")));
    p.toggle(t("island.fullscreen_autohide"), None, |c| c.island.fullscreen_autohide, |c, v| c.island.fullscreen_autohide = v);
    p.toggle(t("island.ghost_mode"), Some(t("island.ghost_mode.desc")), |c| c.island.ghost_mode, |c, v| c.island.ghost_mode = v);
    let styles: Vec<&str> = IslandStyle::ALL.iter().map(|s| t(s.key())).collect();
    p.popup(
        t("island.style"),
        Some(t("island.style.desc")),
        &styles,
        |c| IslandStyle::ALL.iter().position(|s| *s == c.island.style).unwrap_or(0),
        |c, i| c.island.style = IslandStyle::ALL[i.min(IslandStyle::ALL.len() - 1)],
    );
    p.toggle(
        t("island.auto_hide_top_edge"),
        Some(t("island.auto_hide_top_edge.desc")),
        |c| c.island.auto_hide_top_edge,
        |c, v| c.island.auto_hide_top_edge = v,
    );

    // Notch displays keep the island in the notch: these apply to the floating pill.
    p.card(Some(t("island.group.position")));
    let docks: Vec<&str> = Dock::ALL.iter().map(|d| t(d.key())).collect();
    p.popup(
        t("position.dock"),
        Some(t("position.dock.desc")),
        &docks,
        |c| Dock::ALL.iter().position(|d| *d == c.position.dock).unwrap_or(0),
        |c, i| c.position.dock = Dock::ALL[i.min(Dock::ALL.len() - 1)],
    );
    let (top_lo, top_hi) = Position::TOP_OFFSET_RANGE;
    let top = p.number(
        t("position.top_offset"),
        None,
        NumSpec { min: top_lo, max: top_hi, decimals: 0, scale: 1.0, unit: Unit::Key("unit.px") },
        |c| c.position.top_offset,
        |c, v| c.position.top_offset = v,
    );
    p.enable_when(|c| c.position.dock != Dock::Custom, top);
    let (h_lo, h_hi) = Position::H_OFFSET_RANGE;
    let side = p.number(
        t("position.horizontal_offset"),
        None,
        NumSpec { min: h_lo, max: h_hi, decimals: 0, scale: 1.0, unit: Unit::Key("unit.px") },
        |c| c.position.horizontal_offset,
        |c, v| c.position.horizontal_offset = v,
    );
    p.enable_when(|c| c.position.dock != Dock::Custom, side);
    p.toggle(t("position.lock"), Some(t("position.lock.desc")), |c| c.position.lock, |c, v| c.position.lock = v);
    let snap = p.toggle(
        t("position.magnetic_snap"),
        Some(t("position.magnetic_snap.desc")),
        |c| c.position.magnetic_snap,
        |c, v| c.position.magnetic_snap = v,
    );
    p.enable_when(|c| !c.position.lock, vec![Retained::into_super(snap)]);

    p.card(Some(t("island.group.developer")));
    p.toggle(t("island.fake_notch"), Some(t("island.fake_notch.desc")), |c| c.island.fake_notch, |c, v| c.island.fake_notch = v);
}

fn lyrics_page(p: &mut Page) {
    p.header(t("section.lyrics"), t("lyrics.subtitle"));

    p.card(None);
    p.toggle(t("lyrics.enabled"), None, |c| c.lyrics.enabled, |c, v| c.lyrics.enabled = v);
    let translation = p.toggle(
        t("lyrics.show_translation"),
        Some(t("lyrics.show_translation.desc")),
        |c| c.lyrics.show_translation,
        |c, v| c.lyrics.show_translation = v,
    );
    p.enable_when(|c| c.lyrics.enabled, vec![Retained::into_super(translation)]);

    p.card(Some(t("lyrics.group.pill")));
    p.segmented(t("lyrics.pill_lines"), None, &["1", "2", "3"], |c| (c.lyrics.pill_lines.max(1) - 1) as usize, |c, i| {
        c.lyrics.pill_lines = (i + 1) as u8
    });
    p.segmented(
        t("lyrics.pill_width"),
        None,
        &[t("lyrics.width.auto"), t("lyrics.width.fixed")],
        |c| matches!(c.lyrics.pill_width, PillWidth::Fixed(_)) as usize,
        |c, i| {
            c.lyrics.pill_width = match (i, c.lyrics.pill_width) {
                (0, _) => PillWidth::Auto,
                (_, PillWidth::Fixed(px)) => PillWidth::Fixed(px),
                (_, PillWidth::Auto) => PillWidth::Fixed(PillWidth::DEFAULT_FIXED),
            }
        },
    );
    let width = p.number(
        t("lyrics.fixed_width"),
        None,
        NumSpec { min: PillWidth::MIN, max: PillWidth::MAX, decimals: 0, scale: 1.0, unit: Unit::Key("unit.px") },
        |c| match c.lyrics.pill_width {
            PillWidth::Fixed(px) => px,
            PillWidth::Auto => PillWidth::DEFAULT_FIXED,
        },
        |c, v| c.lyrics.pill_width = PillWidth::Fixed(v),
    );
    p.enable_when(|c| matches!(c.lyrics.pill_width, PillWidth::Fixed(_)), width);
    const ALIGNS: [Align; 3] = [Align::Left, Align::Center, Align::Right];
    p.segmented(
        t("lyrics.align"),
        None,
        &[t("lyrics.align.left"), t("lyrics.align.center"), t("lyrics.align.right")],
        |c| ALIGNS.iter().position(|a| *a == c.lyrics.align).unwrap_or(1),
        |c, i| c.lyrics.align = ALIGNS[i.min(2)],
    );
    p.toggle(t("lyrics.show_icon"), None, |c| c.lyrics.show_icon, |c, v| c.lyrics.show_icon = v);

    p.card(Some(t("lyrics.group.motion")));
    const TRANSITIONS: [Transition; 5] =
        [Transition::Fade, Transition::Slide, Transition::Wipe, Transition::Instant, Transition::Karaoke];
    let transition = p.segmented(
        t("lyrics.transition"),
        None,
        &[
            t("lyrics.transition.fade"),
            t("lyrics.transition.slide"),
            t("lyrics.transition.wipe"),
            t("lyrics.transition.instant"),
            t("lyrics.transition.karaoke"),
        ],
        |c| TRANSITIONS.iter().position(|x| *x == c.lyrics.transition).unwrap_or(0),
        |c, i| c.lyrics.transition = TRANSITIONS[i.min(TRANSITIONS.len() - 1)],
    );
    let _ = transition;
    let (lo, hi) = Config::SPEED_RANGE;
    let speed = p.number(
        t("lyrics.transition_speed"),
        None,
        NumSpec { min: lo, max: hi, decimals: 1, scale: 1.0, unit: Unit::Times },
        |c| c.lyrics.transition_speed,
        |c, v| c.lyrics.transition_speed = v,
    );
    p.enable_when(|c| c.lyrics.transition != Transition::Instant, speed);

    p.card(Some(t("lyrics.group.timing")));
    let (lo, hi) = super::config::Lyrics::OFFSET_RANGE;
    p.number(
        t("lyrics.global_offset"),
        Some(t("lyrics.global_offset.desc")),
        NumSpec { min: lo, max: hi, decimals: 1, scale: 1.0, unit: Unit::Key("unit.s") },
        |c| c.lyrics.global_offset_s,
        |c, v| c.lyrics.global_offset_s = v,
    );
    p.toggle(
        t("lyrics.auto_bt_offset"),
        Some(t("lyrics.auto_bt_offset.desc")),
        |c| c.lyrics.auto_bluetooth_offset,
        |c, v| c.lyrics.auto_bluetooth_offset = v,
    );
    let bt = p.number(
        t("lyrics.bt_offset"),
        None,
        NumSpec { min: lo, max: hi, decimals: 2, scale: 1.0, unit: Unit::Key("unit.s") },
        |c| c.lyrics.bluetooth_offset_s,
        |c, v| c.lyrics.bluetooth_offset_s = v,
    );
    p.enable_when(|c| c.lyrics.auto_bluetooth_offset, bt);
    let clear = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(t("lyrics.per_track.clear")),
            Some(p.target()),
            Some(sel!(clearOffsets:)),
            p.mtm,
        )
    };
    clear.setControlSize(NSControlSize::Small);
    clear.setBezelStyle(NSBezelStyle::Push);
    clear.setFrameSize(clear.fittingSize());
    if let Some(desc) = p.row(t("lyrics.per_track"), Some(""), Some(&clear)) {
        p.studio.bind(Binding::Text {
            get: |c| match c.lyrics.per_track_offsets.len() {
                0 => t("lyrics.per_track.none").to_string(),
                n => t("lyrics.per_track.count").replace("{n}", &n.to_string()),
            },
            view: desc,
        });
    }
    p.enable_when(|c| !c.lyrics.per_track_offsets.is_empty(), vec![Retained::into_super(clear)]);
}

fn media_page(p: &mut Page) {
    p.header(t("section.media"), t("media.subtitle"));
    p.card(Some(t("media.group.sources")));
    p.toggle(
        t("media.web_browsing_mode"),
        Some(t("media.web_browsing_mode.desc")),
        |c| c.media.web_browsing_mode,
        |c, v| c.media.web_browsing_mode = v,
    );

    // macOS has no spectrum source: Bars / Pulse / Classic all loop the bars; Off stills them.
    p.card(Some(t("media.group.visualizer")));
    let styles: Vec<&str> = VisualizerStyle::ALL.iter().map(|s| t(s.key())).collect();
    p.popup(
        t("media.visualizer"),
        Some(t("media.visualizer.desc")),
        &styles,
        |c| VisualizerStyle::ALL.iter().position(|s| *s == c.media.visualizer_style).unwrap_or(0),
        |c, i| c.media.visualizer_style = VisualizerStyle::ALL[i.min(VisualizerStyle::ALL.len() - 1)],
    );

    // Process taps: macOS 14.4+ only (hidden below). Off by default: turning
    // it on asks for the audio-capture permission.
    if dyn_mac_system::mixer::supported() {
        p.card(Some(t("media.group.mixer")));
        p.toggle(
            t("media.per_app_volume"),
            Some(t("media.per_app_volume.desc")),
            |c| c.media.per_app_volume,
            |c, v| c.media.per_app_volume = v,
        );
        // Remembered levels (`media.app_levels`): Reset all forgets them and
        // brings the running apps back to 100 %.
        let reset = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(t("media.app_levels.reset")),
                Some(p.target()),
                Some(sel!(resetAppLevels:)),
                p.mtm,
            )
        };
        reset.setControlSize(NSControlSize::Small);
        reset.setBezelStyle(NSBezelStyle::Push);
        reset.setFrameSize(reset.fittingSize());
        if let Some(desc) = p.row(t("media.app_levels"), Some(""), Some(&reset)) {
            p.studio.bind(Binding::Text {
                get: |c| match c.media.app_levels.len() {
                    0 => t("media.app_levels.none").to_string(),
                    n => t("media.app_levels.count").replace("{n}", &n.to_string()),
                },
                view: desc,
            });
        }
        p.enable_when(|c| !c.media.app_levels.is_empty(), vec![Retained::into_super(reset)]);
    }
}

/// System › Hot processes (`hot_process.*`): the alert and its three lines.
fn hot_process_rows(p: &mut Page) {
    use crate::settings::config::HotProcess;
    p.card(Some(t("system.group.hot")));
    p.toggle(t("hot.enabled"), Some(t("hot.enabled.desc")), |c| c.hot_process.enabled, |c, v| c.hot_process.enabled = v);
    let (lo, hi) = HotProcess::CPU_RANGE;
    let mut rows = p.number(
        t("hot.cpu"),
        Some(t("hot.cpu.desc")),
        NumSpec { min: lo, max: hi, decimals: 0, scale: 1.0, unit: Unit::Percent },
        |c| c.hot_process.cpu_percent,
        |c, v| c.hot_process.cpu_percent = v,
    );
    let (lo, hi) = HotProcess::MINUTES_RANGE;
    rows.extend(p.number(
        t("hot.minutes"),
        None,
        NumSpec { min: lo, max: hi, decimals: 0, scale: 1.0, unit: Unit::Key("unit.min") },
        |c| c.hot_process.minutes,
        |c, v| c.hot_process.minutes = v,
    ));
    let (lo, hi) = HotProcess::MEMORY_RANGE_GB;
    rows.extend(p.number(
        t("hot.memory"),
        None,
        NumSpec { min: lo, max: hi, decimals: 0, scale: 1.0, unit: Unit::Key("unit.gb") },
        |c| c.hot_process.memory_gb,
        |c, v| c.hot_process.memory_gb = v,
    ));
    p.enable_when(|c| c.hot_process.enabled, rows);
}

/// System › Focus (`focus.*`): follow the Focus filter, and the values it leaves unset.
fn focus_rows(p: &mut Page) {
    use dyn_core::focus::Cards;
    p.card(Some(t("focus.group")));
    p.toggle(t("focus.follow"), Some(t("focus.follow.desc")), |c| c.focus.follow_system, |c, v| c.focus.follow_system = v);
    let labels: Vec<&str> = Cards::ALL.iter().map(|k| t(k.key())).collect();
    let cards = p.segmented(
        t("focus.cards"),
        Some(t("focus.cards.desc")),
        &labels,
        |c| Cards::ALL.iter().position(|k| *k == c.focus.cards).unwrap_or(1),
        |c, i| c.focus.cards = Cards::ALL[i.min(Cards::ALL.len() - 1)],
    );
    let peeks = p.toggle(t("focus.peeks"), None, |c| c.focus.peeks, |c, v| c.focus.peeks = v);
    let lyrics = p.toggle(t("focus.lyrics"), None, |c| c.focus.lyrics, |c, v| c.focus.lyrics = v);
    let sounds = p.toggle(t("focus.sounds"), None, |c| c.focus.sounds, |c, v| c.focus.sounds = v);
    let mut rows = vec![cards];
    rows.extend([peeks, lyrics, sounds].into_iter().map(Retained::into_super));
    p.enable_when(|c| c.focus.follow_system, rows);
    if let Some(desc) = p.row(t("focus.status"), Some(""), None) {
        p.studio.bind(Binding::Text {
            get: |c| match dyn_core::focus::system_focus() {
                None => t("focus.status.unknown").to_string(),
                Some(false) => t("focus.status.off").to_string(),
                Some(true) if !c.focus.follow_system => t("focus.status.ignored").to_string(),
                Some(true) => t("focus.status.on").replace("{n}", t(dyn_core::focus::current().cards.key())),
            },
            view: desc,
        });
    }
}

fn system_page(p: &mut Page) {
    p.header(t("section.system"), t("system.subtitle"));

    p.card(Some(t("system.group.activities")));
    p.toggle(t("system.replace_hud"), Some(t("system.replace_hud.desc")), |c| c.system.replace_system_hud, |c, v| {
        c.system.replace_system_hud = v
    });
    let hud_styles: Vec<&str> = HudStyle::ALL.iter().map(|s| t(s.key())).collect();
    p.popup(
        t("system.hud_style"),
        Some(t("system.hud_style.desc")),
        &hud_styles,
        |c| HudStyle::ALL.iter().position(|s| *s == c.system.hud_style).unwrap_or(0),
        |c, i| c.system.hud_style = HudStyle::ALL[i.min(HudStyle::ALL.len() - 1)],
    );
    p.toggle(t("system.charging"), Some(t("system.charging.desc")), |c| c.system.charging_activity, |c, v| {
        c.system.charging_activity = v
    });
    p.toggle(t("system.bluetooth"), Some(t("system.bluetooth.desc")), |c| c.system.bluetooth_activity, |c, v| {
        c.system.bluetooth_activity = v
    });
    p.toggle(t("system.system_huds"), Some(t("system.system_huds.desc")), |c| c.system.system_huds, |c, v| {
        c.system.system_huds = v
    });
    p.toggle(t("system.downloads"), Some(t("system.downloads.desc")), |c| c.system.downloads, |c, v| c.system.downloads = v);
    keep_awake_row(p);

    p.card(Some(t("system.group.alerts")));
    p.toggle(t("system.notify_output"), Some(t("system.notify_output.desc")), |c| c.system.notify_output, |c, v| {
        c.system.notify_output = v
    });
    p.toggle(t("system.notify_mic"), Some(t("system.notify_mic.desc")), |c| c.system.notify_mic, |c, v| {
        c.system.notify_mic = v
    });
    p.toggle(t("system.notify_battery"), Some(t("system.notify_battery.desc")), |c| c.system.notify_battery, |c, v| {
        c.system.notify_battery = v
    });
    p.toggle(t("system.notify_network"), Some(t("system.notify_network.desc")), |c| c.system.notify_network, |c, v| {
        c.system.notify_network = v
    });

    hot_process_rows(p);
    focus_rows(p);

    p.card(Some(t("system.group.weather")));
    p.toggle(t("weather.enabled"), Some(t("weather.enabled.desc")), |c| c.weather.enabled, |c, v| c.weather.enabled = v);
    let city = city_row(p);
    p.enable_when(|c| c.weather.enabled, city);
    let units: Vec<&str> = crate::settings::config::TempUnit::ALL.iter().map(|u| u.suffix()).collect();
    let units_row = p.segmented(
        t("weather.units"),
        None,
        &units,
        |c| crate::settings::config::TempUnit::ALL.iter().position(|u| *u == c.weather.units).unwrap_or(0),
        |c, i| c.weather.units = crate::settings::config::TempUnit::ALL[i.min(1)],
    );
    p.enable_when(|c| c.weather.enabled, vec![units_row]);
    if let Some(desc) = p.row(t("weather.now"), Some(""), None) {
        p.studio.bind(Binding::Text { get: |_| weather_status_text(), view: desc });
    }

    calendar_card(p);
    // AI usage (`ai_quota.*`): off by default, it may read Claude Code's login.
    p.card(Some(t("system.group.ai_quota")));
    p.toggle(t("quota.enabled"), Some(t("quota.enabled.desc")), |c| c.ai_quota.enabled, |c, v| c.ai_quota.enabled = v);
    let claude = p.toggle(t("quota.claude"), None, |c| c.ai_quota.claude, |c, v| c.ai_quota.claude = v);
    let account = p.toggle(t("quota.claude_account"), Some(t("quota.claude_account.desc")), |c| c.ai_quota.claude_account, |c, v| {
        c.ai_quota.claude_account = v
    });
    let codex = p.toggle(t("quota.codex"), Some(t("quota.codex.desc")), |c| c.ai_quota.codex, |c, v| c.ai_quota.codex = v);
    let alerts = p.toggle(t("quota.alerts"), Some(t("quota.alerts.desc")), |c| c.ai_quota.alerts, |c, v| c.ai_quota.alerts = v);
    p.enable_when(|c| c.ai_quota.enabled, [claude, codex, alerts].into_iter().map(Retained::into_super).collect());
    p.enable_when(|c| c.ai_quota.enabled && c.ai_quota.claude, vec![Retained::into_super(account)]);
    let percents = |v: &[u8]| v.iter().map(|p| format!("{p}%")).collect::<Vec<_>>();
    let warn = percents(&super::config::AiQuota::WARN_CHOICES);
    p.popup(
        t("quota.warn"),
        None,
        &warn.iter().map(String::as_str).collect::<Vec<_>>(),
        |c| choice_index(&super::config::AiQuota::WARN_CHOICES, c.ai_quota.warn_percent),
        |c, i| c.ai_quota.warn_percent = super::config::AiQuota::WARN_CHOICES[i.min(super::config::AiQuota::WARN_CHOICES.len() - 1)],
    );
    let critical = percents(&super::config::AiQuota::CRITICAL_CHOICES);
    p.popup(
        t("quota.critical"),
        None,
        &critical.iter().map(String::as_str).collect::<Vec<_>>(),
        |c| choice_index(&super::config::AiQuota::CRITICAL_CHOICES, c.ai_quota.critical_percent),
        |c, i| {
            let v = super::config::AiQuota::CRITICAL_CHOICES[i.min(super::config::AiQuota::CRITICAL_CHOICES.len() - 1)];
            c.ai_quota.critical_percent = v.max(c.ai_quota.warn_percent);
        },
    );
    let refresh = unsafe {
        NSButton::buttonWithTitle_target_action(&NSString::from_str(t("quota.refresh")), Some(p.target()), Some(sel!(quotaRefresh:)), p.mtm)
    };
    refresh.setControlSize(NSControlSize::Small);
    refresh.setBezelStyle(NSBezelStyle::Push);
    refresh.setFrameSize(refresh.fittingSize());
    if let Some(desc) = p.row(t("quota.claude"), Some(""), Some(&refresh)) {
        p.studio.bind(Binding::Text { get: |_| quota_status_text(dyn_core::quota::Provider::Claude), view: desc });
    }
    p.enable_when(|c| c.ai_quota.enabled && c.ai_quota.claude, vec![Retained::into_super(refresh)]);
    if let Some(desc) = p.row(t("quota.codex"), Some(""), None) {
        p.studio.bind(Binding::Text { get: |_| quota_status_text(dyn_core::quota::Provider::Codex), view: desc });
    }
    developer_card(p);

    p.card(Some(t("system.group.general")));
    p.toggle_with(
        t("system.launch_at_login"),
        Some(""),
        |c| match login::status() {
            login::Status::Enabled | login::Status::RequiresApproval => true,
            login::Status::NotRegistered => false,
            login::Status::Unavailable => c.system.launch_at_login,
        },
        |c, v| c.system.launch_at_login = v,
        Some(apply_launch_at_login),
    );
    // The description label of the row just added shows the live status.
    let desc = last_row_desc(p);
    if let Some(desc) = desc {
        p.studio.bind(Binding::Text { get: |_| login_status_text(), view: desc });
    }
    let names: Vec<&str> = Language::ALL.iter().map(|l| l.native_name()).collect();
    p.popup(
        t("system.language"),
        None,
        &names,
        |c| Language::ALL.iter().position(|l| *l == c.system.language).unwrap_or(0),
        |c, i| c.system.language = Language::ALL[i.min(2)],
    );
    let reset = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(t("system.reset.button")),
            Some(p.target()),
            Some(sel!(resetDefaults:)),
            p.mtm,
        )
    };
    reset.setControlSize(NSControlSize::Small);
    reset.setBezelStyle(NSBezelStyle::Push);
    reset.setFrameSize(reset.fittingSize());
    p.row(t("system.reset"), Some(t("system.reset.desc")), Some(&reset));
}

/// System › Calendar: the switch (turning it on asks for access), the
/// lead time, which calendars, and the live status.
fn calendar_card(p: &mut Page) {
    use dyn_core::calendar::LEAD_CHOICES;
    p.card(Some(t("system.group.calendar")));
    p.toggle(t("calendar.enabled"), Some(t("calendar.enabled.desc")), |c| c.calendar.enabled, |c, v| c.calendar.enabled = v);
    let leads: Vec<String> = LEAD_CHOICES.iter().map(|n| t("calendar.lead.choice").replace("{n}", &n.to_string())).collect();
    let leads: Vec<&str> = leads.iter().map(String::as_str).collect();
    let lead = p.popup(
        t("calendar.lead"),
        None,
        &leads,
        |c| LEAD_CHOICES.iter().position(|n| *n >= c.calendar.lead_min).unwrap_or(LEAD_CHOICES.len() - 1),
        |c, i| c.calendar.lead_min = LEAD_CHOICES[i.min(LEAD_CHOICES.len() - 1)],
    );
    // Which calendars: a pull-down of check marks, filled as it opens.
    let pick = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(p.mtm), NSRect::ZERO, true);
    pick.setControlSize(NSControlSize::Small);
    pick.setFont(Some(&NSFont::systemFontOfSize(11.0)));
    if let Some(menu) = pick.menu() {
        let target: &Target = &p.studio.target;
        menu.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(target)));
        fill_calendar_menu(&menu, target);
    }
    pick.sizeToFit();
    pick.setFrameSize(NSSize::new(pick.frame().size.width.max(140.0), pick.frame().size.height));
    p.row(t("calendar.calendars"), Some(t("calendar.calendars.desc")), Some(&pick));
    let pick: Retained<NSControl> = Retained::into_super(Retained::into_super(pick));
    p.enable_when(|c| c.calendar.enabled, vec![lead, pick]);
    if let Some(desc) = p.row(t("calendar.status"), Some(""), None) {
        p.studio.bind(Binding::Text { get: |_| crate::meeting::status_text(), view: desc });
    }
}

/// The calendars pull-down: its title (all, or the chosen names), then one
/// checked item per calendar the store reported.
fn fill_calendar_menu(menu: &NSMenu, target: &Target) {
    let mtm = MainThreadMarker::from(target);
    let all = crate::meeting::calendars();
    let chosen = super::read(|c| c.calendar.clone());
    menu.removeAllItems();
    let title = if chosen.calendars.is_empty() { t("calendar.calendars.all").to_string() } else { chosen.calendars.join(", ") };
    let head = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(&title), None, &NSString::from_str("")) };
    menu.addItem(&head);
    for name in &all {
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(name), Some(sel!(calendarPick:)), &NSString::from_str(""))
        };
        unsafe { item.setTarget(Some(target)) };
        item.setState(if chosen.uses(name) { NSControlStateValueOn } else { NSControlStateValueOff });
        menu.addItem(&item);
    }
}

/// Keep Awake: not a setting (it ends with the app) but live state. A
/// "For 1 hour" button beside the switch; the description says until when.
fn keep_awake_row(p: &mut Page) {
    let mtm = p.mtm;
    let sw = NSSwitch::new(mtm);
    sw.setControlSize(NSControlSize::Small);
    sw.setFrameSize(sw.fittingSize());
    let tag = p.studio.bind(Binding::Toggle {
        get: |_| crate::backends::keep_awake().on,
        set: |_, _| {},
        after: Some(|on| crate::controller::action(if on { "keep-awake:on" } else { "keep-awake:off" })),
        view: sw.clone(),
    });
    p.wire(&sw, tag);
    let hour = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(t("system.keep_awake.hour")),
            Some(p.target()),
            Some(sel!(keepAwakeHour:)),
            mtm,
        )
    };
    hour.setControlSize(NSControlSize::Small);
    hour.setBezelStyle(NSBezelStyle::Push);
    hour.setFrameSize(hour.fittingSize());
    let (hs, ss) = (hour.frame().size, sw.frame().size);
    let h = hs.height.max(ss.height);
    let box_v = FillView::new(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(hs.width + 10.0 + ss.width, h)), Fill::Clear);
    hour.setFrameOrigin(NSPoint::new(0.0, ((h - hs.height) / 2.0).round()));
    sw.setFrameOrigin(NSPoint::new(hs.width + 10.0, ((h - ss.height) / 2.0).round()));
    box_v.addSubview(&hour);
    box_v.addSubview(&sw);
    if let Some(desc) = p.row(t("system.keep_awake"), Some(""), Some(&box_v)) {
        p.studio.bind(Binding::Text { get: |_| keep_awake_text(), view: desc });
    }
}

/// System › Developer: Rex, long command finished, its rules, the shell snippet.
fn developer_card(p: &mut Page) {
    p.card(Some(t("system.group.developer")));
    p.toggle(t("dev.rex"), Some(t("dev.rex.desc")), |c| c.developer.rex, |c, v| c.developer.rex = v);
    // The island's Dev tab: greyed while nothing feeds it.
    let tab = p.toggle(t("dev.page.setting"), Some(t("dev.page.setting.desc")), |c| c.developer.dev_tab, |c, v| c.developer.dev_tab = v);
    p.enable_when(|c| c.developer.rex || c.developer.long_commands || c.agents.enabled, vec![Retained::into_super(tab)]);
    let mut rex_rows = vec![Retained::into_super(p.toggle(t("dev.ports"), Some(t("dev.ports.desc")), |c| c.developer.ports, |c, v| {
        c.developer.ports = v
    }))];
    rex_rows.extend(hosts_row(p));
    p.enable_when(|c| c.developer.rex, rex_rows);
    // Rex refused a client action: Later / Mute need its Remote Control. The page
    // is rebuilt when Rex's answer changes (`refresh_live`).
    let refused = dyn_rex::remote_control() == Some(false);
    p.studio.rex_hint.set(refused);
    if refused {
        p.row(t("dev.rex.remote"), Some(t("dev.rex.remote_hint")), None);
    }
    let output = p.toggle(t("dev.output"), Some(t("dev.output.desc")), |c| c.developer.rex_output, |c, v| c.developer.rex_output = v);
    p.enable_when(|c| c.developer.rex, vec![Retained::into_super(output)]);
    let vscode = p.toggle(t("dev.vscode"), Some(t("dev.vscode.desc")), |c| c.developer.open_in_vscode, |c, v| c.developer.open_in_vscode = v);
    p.enable_when(|c| c.developer.rex && c.developer.rex_output, vec![Retained::into_super(vscode)]);
    p.toggle(t("dev.long"), Some(t("dev.long.desc")), |c| c.developer.long_commands, |c, v| c.developer.long_commands = v);
    let (lo, hi) = dyn_core::dev::THRESHOLD_RANGE;
    let mut rows = p.number(
        t("dev.threshold"),
        None,
        NumSpec { min: lo as f64, max: hi as f64, decimals: 0, scale: 1.0, unit: Unit::Key("unit.s") },
        |c| c.developer.threshold_secs as f64,
        |c, v| c.developer.threshold_secs = v.round() as u32,
    );
    rows.push(Retained::into_super(p.toggle(t("dev.always"), Some(t("dev.always.desc")), |c| c.developer.always_show, |c, v| {
        c.developer.always_show = v
    })));
    rows.push(ignore_row(p));
    p.enable_when(|c| c.developer.long_commands, rows);
    snippet_row(p);
}

/// Check / uncheck a remote host (`developer.hosts`, opt-in).
fn set_host(c: &mut Config, label: &str, on: bool) {
    let hosts = &mut c.developer.hosts;
    hosts.retain(|h| !h.eq_ignore_ascii_case(label));
    if on {
        hosts.push(label.to_string());
    }
}

/// Developer › Remote hosts: a checkbox per Rex host (detected with
/// `rex hosts --json`, plus any checked one Rex no longer lists), all off
/// by default; without hosts, the description says how to add one.
fn hosts_row(p: &mut Page) -> Vec<Retained<NSControl>> {
    let mtm = p.mtm;
    let detected = crate::dev::hosts_for_studio();
    let enabled = super::read(|c| c.developer.hosts.clone());
    let mut labels = detected.clone().unwrap_or_default();
    for e in &enabled {
        if !labels.iter().any(|l| l.eq_ignore_ascii_case(e)) {
            labels.push(e.clone());
        }
    }
    STUDIO_HOSTS.with(|h| *h.borrow_mut() = labels.clone());
    if labels.is_empty() {
        let why = t(if detected.is_some() { "dev.hosts.none" } else { "dev.hosts.unknown" });
        p.row(t("dev.hosts"), Some(&format!("{} {why}", t("dev.hosts.desc"))), None);
        return Vec::new();
    }
    let boxes: Vec<Retained<NSButton>> = labels
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let b = unsafe { NSButton::checkboxWithTitle_target_action(&NSString::from_str(l), Some(p.target()), Some(sel!(toggleRexHost:)), mtm) };
            b.setControlSize(NSControlSize::Small);
            b.setFont(Some(&NSFont::systemFontOfSize(11.0)));
            b.setTag(i as isize);
            let on = enabled.iter().any(|e| e.eq_ignore_ascii_case(l));
            b.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
            b.setFrameSize(b.fittingSize());
            b
        })
        .collect();
    let row_h = 20.0;
    let w = boxes.iter().map(|b| b.frame().size.width).fold(0.0, f64::max).min(200.0);
    let box_v = FillView::new(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(w, row_h * boxes.len() as f64)), Fill::Clear);
    for (i, b) in boxes.iter().enumerate() {
        let s = b.frame().size;
        b.setFrame(NSRect::new(NSPoint::new(0.0, i as f64 * row_h + ((row_h - s.height) / 2.0).round()), NSSize::new(s.width.min(w), s.height)));
        box_v.addSubview(b);
    }
    p.row(t("dev.hosts"), Some(t("dev.hosts.desc")), Some(&box_v));
    boxes.into_iter().map(Retained::into_super).collect()
}

fn set_ignore(c: &mut Config, text: String) {
    c.developer.ignore = dyn_core::dev::parse_ignore(&text);
}

/// Developer › Ignore: a comma-separated text field (Return or leaving it saves).
fn ignore_row(p: &mut Page) -> Retained<NSControl> {
    let mtm = p.mtm;
    let field = NSTextField::textFieldWithString(&NSString::from_str(""), mtm);
    field.setBezelStyle(NSTextFieldBezelStyle::RoundedBezel);
    field.setControlSize(NSControlSize::Small);
    field.setFont(Some(&NSFont::systemFontOfSize(11.0)));
    if let Some(cell) = field.cell() {
        cell.setSendsActionOnEndEditing(true);
        cell.setScrollable(true);
    }
    let tag = p.studio.bind(Binding::Field { get: |c| dyn_core::dev::join_ignore(&c.developer.ignore), set: set_ignore, view: field.clone() });
    p.wire(&field, tag);
    field.setFrameSize(NSSize::new(240.0, 20.0));
    p.row(t("dev.ignore"), Some(t("dev.ignore.desc")), Some(&field));
    Retained::into_super(field)
}

/// Developer › Shell integration: one "copy" button per shell.
fn snippet_row(p: &mut Page) {
    let mtm = p.mtm;
    let buttons: Vec<Retained<NSButton>> = crate::dev::Shell::ALL
        .iter()
        .enumerate()
        .map(|(i, sh)| {
            let b = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(sh.name()), Some(p.target()), Some(sel!(copySnippet:)), mtm) };
            b.setControlSize(NSControlSize::Small);
            b.setBezelStyle(NSBezelStyle::Push);
            b.setTag(i as isize);
            b.setFrameSize(NSSize::new(b.fittingSize().width.max(60.0), b.fittingSize().height));
            b
        })
        .collect();
    let h = buttons.iter().map(|b| b.frame().size.height).fold(20.0, f64::max);
    let w: f64 = buttons.iter().map(|b| b.frame().size.width).sum::<f64>() + 6.0 * (buttons.len() as f64 - 1.0);
    let box_v = FillView::new(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(w, h)), Fill::Clear);
    let mut x = 0.0;
    for b in &buttons {
        let s = b.frame().size;
        b.setFrameOrigin(NSPoint::new(x, ((h - s.height) / 2.0).round()));
        box_v.addSubview(b);
        x += s.width + 6.0;
    }
    p.row(t("dev.snippet"), Some(t("dev.snippet.desc")), Some(&box_v));
}

/// `weather.city` from the field: trimmed, at most `CITY_MAX` characters.
fn set_city(c: &mut Config, text: String) {
    c.weather.city = text.trim().chars().take(super::config::Weather::CITY_MAX).collect();
}

/// Weather › City: a text field (Return or leaving it saves) and Look up
/// (saves and fetches now). Returns both controls (enabled with the glance).
fn city_row(p: &mut Page) -> Vec<Retained<NSControl>> {
    let mtm = p.mtm;
    let field = NSTextField::textFieldWithString(&NSString::from_str(""), mtm);
    field.setBezelStyle(NSTextFieldBezelStyle::RoundedBezel);
    field.setControlSize(NSControlSize::Small);
    field.setFont(Some(&NSFont::systemFontOfSize(11.0)));
    field.setPlaceholderString(Some(&NSString::from_str("Hanoi")));
    if let Some(cell) = field.cell() {
        cell.setSendsActionOnEndEditing(true);
        cell.setScrollable(true);
    }
    let tag = p.studio.bind(Binding::Field { get: |c| c.weather.city.clone(), set: set_city, view: field.clone() });
    p.wire(&field, tag);
    let look = unsafe {
        NSButton::buttonWithTitle_target_action(&NSString::from_str(t("weather.lookup")), Some(p.target()), Some(sel!(weatherLookup:)), mtm)
    };
    look.setControlSize(NSControlSize::Small);
    look.setBezelStyle(NSBezelStyle::Push);
    look.setFrameSize(look.fittingSize());
    let (fw, ls) = (180.0, look.frame().size);
    let h = ls.height.max(20.0);
    let box_v = FillView::new(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(fw + 8.0 + ls.width, h)), Fill::Clear);
    field.setFrame(NSRect::new(NSPoint::new(0.0, ((h - 20.0) / 2.0).round()), NSSize::new(fw, 20.0)));
    look.setFrameOrigin(NSPoint::new(fw + 8.0, ((h - ls.height) / 2.0).round()));
    box_v.addSubview(&field);
    box_v.addSubview(&look);
    p.row(t("weather.city"), Some(t("weather.city.desc")), Some(&box_v));
    CITY_FIELD.with(|f| *f.borrow_mut() = Some(field.clone()));
    vec![Retained::into_super(field), Retained::into_super(look)]
}

/// Island › Keyboard shortcut: a recorder button (click, then press the
/// combination; checked by the shared parser) beside the on / off switch.
/// The description names the shortcut, or says why one was refused.
fn hotkey_row(p: &mut Page) {
    let mtm = p.mtm;
    let rec = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(""), Some(p.target()), Some(sel!(recordHotkey:)), mtm) };
    rec.setControlSize(NSControlSize::Small);
    rec.setBezelStyle(NSBezelStyle::Push);
    rec.setFont(Some(&NSFont::systemFontOfSize(11.0)));
    rec.setTitle(&NSString::from_str(t("island.hotkey.record")));
    let rs = NSSize::new(rec.fittingSize().width.max(110.0), rec.fittingSize().height);
    rec.setFrameSize(rs);
    p.studio.bind(Binding::Title { get: |c| hotkey_title(c), view: rec.clone() });
    let sw = NSSwitch::new(mtm);
    sw.setControlSize(NSControlSize::Small);
    sw.setFrameSize(sw.fittingSize());
    let tag = p.studio.bind(Binding::Toggle {
        get: |c| c.island.hotkey().is_some(),
        set: |c, v| c.island.set_hotkey_enabled(v),
        after: None,
        view: sw.clone(),
    });
    p.wire(&sw, tag);
    let ss = sw.frame().size;
    let h = rs.height.max(ss.height);
    let box_v = FillView::new(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(rs.width + 10.0 + ss.width, h)), Fill::Clear);
    rec.setFrameOrigin(NSPoint::new(0.0, ((h - rs.height) / 2.0).round()));
    sw.setFrameOrigin(NSPoint::new(rs.width + 10.0, ((h - ss.height) / 2.0).round()));
    box_v.addSubview(&rec);
    box_v.addSubview(&sw);
    if let Some(desc) = p.row(t("island.hotkey"), Some(t("island.hotkey.desc")), Some(&box_v)) {
        p.studio.bind(Binding::Text { get: |c| hotkey_desc(c), view: desc });
    }
}

fn recording() -> bool {
    RECORDER.with(|r| r.borrow().is_some())
}

/// The recorder button: "Type shortcut…" while listening, else the shortcut ("⌥⌘I").
fn hotkey_title(c: &Config) -> String {
    if recording() {
        return t("island.hotkey.record").to_string();
    }
    crate::glance::hotkey_label(&c.island.hotkey).unwrap_or_else(|| t("island.hotkey.none").to_string())
}

fn hotkey_desc(c: &Config) -> String {
    if let Some(err) = HOTKEY_ERROR.with(Cell::get) {
        return t(err).to_string();
    }
    if recording() {
        return t("island.hotkey.recording").to_string();
    }
    // Every language's description names the default (⌥⌘I): name the real one.
    match crate::glance::hotkey_label(&c.island.hotkey) {
        Some(label) => t("island.hotkey.desc").replace("⌥⌘I", &label),
        None => t("island.hotkey.desc").to_string(),
    }
}

/// Start listening for a combination (a local key-down monitor: only key
/// presses sent to this app, while the Studio is the key window), or stop.
fn toggle_recording() {
    HOTKEY_ERROR.with(|e| e.set(None));
    if recording() {
        stop_recording();
        refresh_live();
        return;
    }
    let block = block2::RcBlock::new(|e: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: AppKit hands the monitor a live event.
        let ev = unsafe { e.as_ref() };
        let studio_key = studio().is_some_and(|s| s.window.isKeyWindow());
        if !recording() || !studio_key {
            // Stopped already, or the Studio went away: let the key through.
            let _held = stop_recording();
            return e.as_ptr();
        }
        match crate::glance::record(ev.modifierFlags().0, ev.keyCode()) {
            crate::glance::Recorded::Invalid(why) => {
                HOTKEY_ERROR.with(|h| h.set(Some(why)));
                refresh_live();
                return std::ptr::null_mut();
            }
            crate::glance::Recorded::Cancel => {}
            crate::glance::Recorded::Clear => super::update(|c| c.island.hotkey.clear()),
            crate::glance::Recorded::Set(text) => super::update(|c| c.island.hotkey = text),
        }
        HOTKEY_ERROR.with(|h| h.set(None));
        // Removed now, so a second press can never be recorded too; the monitor object is
        // held until this handler returns.
        let _held = stop_recording();
        refresh_live();
        std::ptr::null_mut()
    });
    // The current shortcut must reach the recorder (and not toggle the island) meanwhile.
    crate::backends::suspend_hotkey(true);
    // SAFETY: the block returns the event or nil, as the monitor expects.
    let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(objc2_app_kit::NSEventMask::KeyDown, &block) };
    if monitor.is_none() {
        crate::backends::suspend_hotkey(false);
    }
    RECORDER.with(|r| *r.borrow_mut() = monitor);
    refresh_live();
}

/// Stop listening (the monitor removed at once) and register the shortcut again. Returns
/// the removed monitor, for a caller inside its handler to hold until it returns.
fn stop_recording() -> Option<Retained<AnyObject>> {
    let m = RECORDER.with(|r| r.borrow_mut().take())?;
    // SAFETY: a monitor this module added and has not removed.
    unsafe { NSEvent::removeMonitor(&m) };
    crate::backends::suspend_hotkey(false);
    Some(m)
}

/// The Studio lost the keys or closes: stop listening, if it was.
fn end_recording() {
    if stop_recording().is_some() {
        HOTKEY_ERROR.with(|h| h.set(None));
        refresh_live();
    }
}

/// The weather row: the latest reading, or why there is none.
fn weather_status_text() -> String {
    let (enabled, city) = super::read(|c| (c.weather.enabled, c.weather.city.trim().to_string()));
    if !enabled {
        return t("weather.off").to_string();
    }
    if city.is_empty() {
        return t("weather.city.none").to_string();
    }
    match crate::controller::weather_now() {
        Some(w) => crate::glance::weather_line(&w, t(w.condition.key())),
        None => t("weather.waiting").to_string(),
    }
}

/// The nearest offered choice to a stored percent (a hand-edited value still shows).
fn choice_index(choices: &[u8], v: u8) -> usize {
    (0..choices.len()).min_by_key(|&i| choices[i].abs_diff(v)).unwrap_or(0)
}

/// A provider's AI usage row: its windows and resets, or why there is nothing.
fn quota_status_text(provider: dyn_core::quota::Provider) -> String {
    let wants = super::read(|c| c.ai_quota.wants(provider));
    if !wants {
        return t("quota.off").to_string();
    }
    match crate::controller::quota_now().into_iter().find(|r| r.provider == provider) {
        Some(r) => dyn_style::quota::status_line(&r, super::language(), crate::controller::unix_now()),
        None => t("quota.none").to_string(),
    }
}

fn keep_awake_text() -> String {
    let st = crate::backends::keep_awake();
    let text = t(crate::glance::awake_key(st.on, st.until.is_some()));
    match st.until {
        Some(until) if st.on => text.replace("{n}", &crate::app::clock_at(until)),
        _ => text.to_string(),
    }
}

/// Description label of the last row of the open card.
fn last_row_desc(p: &Page) -> Option<Retained<NSTextField>> {
    let (card, _) = p.card.as_ref()?;
    let subviews = card.subviews();
    // Row = [separator], title, desc, control → desc is second to last.
    let n = subviews.count();
    if n < 2 {
        return None;
    }
    let v = subviews.objectAtIndex(n - 2);
    v.downcast::<NSTextField>().ok()
}

/// The reset's confirm step: a warning alert, Cancel the default button.
fn confirm_reset(mtm: MainThreadMarker) -> bool {
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(NSAlertStyle::Warning);
    alert.setMessageText(&NSString::from_str(t("system.reset.confirm")));
    alert.setInformativeText(&NSString::from_str(t("system.reset.confirm.desc")));
    let ok = alert.addButtonWithTitle(&NSString::from_str(t("system.reset.ok")));
    ok.setHasDestructiveAction(true);
    let cancel = alert.addButtonWithTitle(&NSString::from_str(t("system.reset.cancel")));
    // Return confirms only with the pointer on Reset: Cancel takes Return.
    ok.setKeyEquivalent(&NSString::from_str(""));
    cancel.setKeyEquivalent(&NSString::from_str("\r"));
    alert.runModal() == NSAlertFirstButtonReturn
}

/// Every setting back to its default except the language; the login item
/// follows the default (on): registered if missing, an approval the user
/// still owes macOS left alone.
fn reset_to_defaults() {
    // Drops a pending write of the mixer levels too (it would bring them back).
    crate::backends::reset_mixer_levels();
    super::update(|c| *c = c.reset_keeping_language());
    let want = super::read(|c| c.system.launch_at_login);
    if want {
        login::ensure_at_launch(true);
    } else if matches!(login::status(), login::Status::Enabled | login::Status::RequiresApproval) {
        apply_launch_at_login(false);
    }
}

fn apply_launch_at_login(on: bool) {
    let result = login::set(on);
    LOGIN_ERROR.with(|e| {
        *e.borrow_mut() = match &result {
            Ok(_) => None,
            Err(msg) if msg.is_empty() => Some(t("login.unavailable").to_string()),
            Err(msg) => Some(t("login.error").replace("{n}", msg)),
        }
    });
    if result.is_err() {
        // Could not change it: settle the switch on the real state.
        let real = login::status() == login::Status::Enabled;
        super::update(|c| c.system.launch_at_login = real);
    }
}

fn login_status_text() -> String {
    if let Some(err) = LOGIN_ERROR.with(|e| e.borrow().clone()) {
        return err;
    }
    t(match login::status() {
        login::Status::Enabled => "login.enabled",
        login::Status::NotRegistered => "login.off",
        login::Status::RequiresApproval => "login.approval",
        login::Status::Unavailable => "login.unavailable",
    })
    .to_string()
}

fn agents_page(p: &mut Page) {
    p.header(t("section.agents"), t("agents.subtitle"));
    p.card(None);
    p.toggle(t("agents.enabled"), Some(t("agents.enabled.desc")), |c| c.agents.enabled, |c, v| c.agents.enabled = v);
    let approvals = p.toggle(t("agents.approvals"), Some(t("agents.approvals.desc")), |c| c.agents.approvals, |c, v| {
        c.agents.approvals = v
    });
    p.enable_when(|c| c.agents.enabled, vec![Retained::into_super(approvals)]);
    let (lo, hi) = super::config::Agents::TIMEOUT_RANGE_S;
    let timeout = p.number(
        t("agents.timeout"),
        None,
        NumSpec { min: f64::from(lo), max: f64::from(hi), decimals: 0, scale: 1.0, unit: Unit::Key("unit.s") },
        |c| f64::from(c.agents.timeout_s),
        |c, v| c.agents.timeout_s = v.round() as u32,
    );
    p.enable_when(|c| c.agents.enabled && c.agents.approvals, timeout);
    let logos = p.toggle(t("agents.logos"), Some(t("agents.logos.desc")), |c| c.agents.brand_logos, |c, v| c.agents.brand_logos = v);
    p.enable_when(|c| c.agents.enabled, vec![Retained::into_super(logos)]);

    p.card(Some(t("agents.hooks")));
    let mtm = p.mtm;
    let button = |key: &'static str, action| {
        let b = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(t(key)), Some(p.target()), Some(action), mtm) };
        b.setControlSize(NSControlSize::Small);
        b.setBezelStyle(NSBezelStyle::Push);
        b.setFrameSize(b.fittingSize());
        b
    };
    let install = button("agents.install", sel!(agentsInstall:));
    let uninstall = button("agents.uninstall", sel!(agentsUninstall:));
    let (is, us) = (install.frame().size, uninstall.frame().size);
    let box_v = FillView::new(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(is.width + 8.0 + us.width, is.height.max(us.height))), Fill::Clear);
    uninstall.setFrameOrigin(NSPoint::ZERO);
    install.setFrameOrigin(NSPoint::new(us.width + 8.0, 0.0));
    box_v.addSubview(&uninstall);
    box_v.addSubview(&install);
    p.row(t("agents.hooks"), Some(t("agents.hooks.desc")), Some(&box_v));
    if let Some(desc) = p.row(t("agents.not_installed"), Some(""), None) {
        p.studio.bind(Binding::Text { get: |_| agents_status_text(), view: desc });
    }
    p.row(t("agents.codex_trust"), None, None);
    p.row(t("agents.cli"), None, None);
}

/// The hooks' state, the last result, or why the listener did not start.
fn agents_status_text() -> String {
    if let Some(r) = HOOKS_RESULT.with(|r| r.borrow().clone()) {
        return r;
    }
    if let Some(e) = crate::agents::listener_error() {
        return t("agents.failed").replace("{n}", &e);
    }
    let on = dyn_ipc::install::Paths::user().is_some_and(|p| dyn_ipc::install::installed(&p));
    t(if on { "agents.installed" } else { "agents.not_installed" }).to_string()
}

/// Install (or uninstall) our hooks: show every file's diff, apply only on
/// confirm (a timestamped backup beside each file). Never runs on its own.
fn agents_hooks(mtm: MainThreadMarker, install: bool) {
    let set = |s: String| HOOKS_RESULT.with(|r| *r.borrow_mut() = Some(s));
    let Some(paths) = dyn_ipc::install::Paths::user() else { return set(t("agents.no_agents").into()) };
    if paths.present().is_empty() {
        return set(t("agents.no_agents").into());
    }
    let Some(bridge) = crate::agents::bridge_path() else {
        return set(t("agents.failed").replace("{n}", "22nd-notify"));
    };
    let plans = match dyn_ipc::install::plan(&paths, &bridge, install) {
        Ok(p) => p,
        Err(e) => return set(t("agents.failed").replace("{n}", &e.to_string())),
    };
    if plans.is_empty() {
        return set(t("agents.nothing").into());
    }
    let diff: String = plans.iter().map(|p| p.diff()).collect::<Vec<_>>().join("\n");
    if !confirm_hooks(mtm, if install { "agents.install" } else { "agents.uninstall" }, &diff) {
        return;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    match dyn_ipc::install::apply(&plans, now) {
        Ok(backups) => {
            let names: Vec<String> = backups.iter().map(|b| b.display().to_string()).collect();
            set(if names.is_empty() { t("agents.installed").into() } else { t("agents.done").replace("{n}", &names.join(", ")) })
        }
        Err(e) => set(t("agents.failed").replace("{n}", &e.to_string())),
    }
}

/// The preview: the diff in a scrolling monospaced view; Cancel takes Return.
fn confirm_hooks(mtm: MainThreadMarker, title_key: &'static str, diff: &str) -> bool {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(t(title_key).trim_end_matches('…')));
    alert.setInformativeText(&NSString::from_str(t("agents.preview")));
    let frame = NSRect::new(NSPoint::ZERO, NSSize::new(560.0, 320.0));
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
    scroll.setHasVerticalScroller(true);
    scroll.setHasHorizontalScroller(true);
    let text = objc2_app_kit::NSTextView::initWithFrame(objc2_app_kit::NSTextView::alloc(mtm), frame);
    text.setEditable(false);
    text.setFont(Some(&NSFont::monospacedSystemFontOfSize_weight(11.0, unsafe { NSFontWeightRegular })));
    text.setString(&NSString::from_str(diff));
    text.setHorizontallyResizable(true);
    scroll.setDocumentView(Some(&text));
    alert.setAccessoryView(Some(&scroll));
    let ok = alert.addButtonWithTitle(&NSString::from_str(t("agents.apply")));
    let cancel = alert.addButtonWithTitle(&NSString::from_str(t("agents.cancel")));
    ok.setKeyEquivalent(&NSString::from_str(""));
    cancel.setKeyEquivalent(&NSString::from_str("\r"));
    alert.runModal() == NSAlertFirstButtonReturn
}

fn about_page(p: &mut Page) {
    let mtm = p.mtm;
    let hero = FillView::new(mtm, NSRect::ZERO, Fill::Clear);
    hero.setFrameSize(NSSize::new(CARD_W, 236.0));
    let icon = icon_tile(mtm, "capsule.fill", ((0.22, 0.22, 0.25), (0.02, 0.02, 0.03)), 88.0, 34.0);
    icon.setFrameOrigin(NSPoint::new((CARD_W - 88.0) / 2.0, 8.0));
    hero.addSubview(&icon);
    let centered = |text: &str, size: CGFloat, weight: CGFloat, color: &NSColor, y: CGFloat| {
        let l = label(mtm, text, size, weight, color);
        l.setAlignment(NSTextAlignment::Center);
        place(&hero, &l, 0.0, y, CARD_W);
    };
    centered(t("app.name"), 24.0, unsafe { NSFontWeightBold }, &NSColor::labelColor(), 108.0);
    centered(
        &t("about.version").replace("{n}", env!("CARGO_PKG_VERSION")),
        12.0,
        unsafe { NSFontWeightRegular },
        &NSColor::secondaryLabelColor(),
        140.0,
    );
    centered(t("about.tagline"), 13.0, unsafe { NSFontWeightRegular }, &NSColor::labelColor(), 162.0);

    let gh = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(t("about.github")),
            Some(p.target()),
            Some(sel!(openGitHub:)),
            mtm,
        )
    };
    gh.setBezelStyle(NSBezelStyle::Push);
    if let Some(img) = symbol("arrow.up.right", 11.0, unsafe { NSFontWeightSemibold }) {
        gh.setImage(Some(&img));
        gh.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageTrailing);
    }
    gh.setToolTip(Some(&NSString::from_str(GITHUB_URL)));
    let size = gh.fittingSize();
    gh.setFrame(NSRect::new(NSPoint::new(((CARD_W - size.width) / 2.0).round(), 194.0), size));
    hero.addSubview(&gh);
    p.y = 28.0;
    p.block(&hero, 236.0);

    update_card(p);

    p.card(Some(t("onboard.about.group")));
    p.row(t("onboard.about.tour"), Some(t("onboard.about.tour.desc")), Some(&crate::onboarding::about_controls(mtm)));

    port_card(p);

    p.card(Some(t("about.group.credits")));
    p.row(t("about.mediaremote"), Some(t("about.mediaremote.desc")), None);
    p.row(t("about.lyrics_credit"), Some("lrclib.net · music.163.com"), None);
    p.row(t("about.license"), Some(t("about.license.desc")), None);
    p.row(t("about.copyright"), Some("tiendat.work"), None);
    p.row(t("about.notices"), Some(t("about.notices.desc")), None);
}

/// About › Settings file: Export… and Import…, each row's line showing its last outcome.
fn port_card(p: &mut Page) {
    let mtm = p.mtm;
    p.card(Some(t("port.group")));
    let button = |title: &str, action: objc2::runtime::Sel| {
        let b = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(title), Some(p.target()), Some(action), mtm) };
        b.setControlSize(NSControlSize::Small);
        b.setBezelStyle(NSBezelStyle::Push);
        b.setFrameSize(b.fittingSize());
        b
    };
    let export = button(t("port.export.button"), sel!(exportSettings:));
    let import = button(t("port.import.button"), sel!(importSettings:));
    if let Some(desc) = p.row(t("port.export"), Some(t("port.export.desc")), Some(&export)) {
        p.studio.bind(Binding::Text { get: |_| port_line(0, "port.export.desc"), view: desc });
    }
    if let Some(desc) = p.row(t("port.import"), Some(t("port.import.desc")), Some(&import)) {
        p.studio.bind(Binding::Text { get: |_| port_line(1, "port.import.desc"), view: desc });
    }
}

/// The export (0) / import (1) row's line: its last outcome, else `desc`.
fn port_line(op: usize, desc: &'static str) -> String {
    PORT_STATUS.with(|s| s.borrow()[op].clone()).unwrap_or_else(|| t(desc).to_string())
}

fn set_port_status(op: usize, line: String) {
    PORT_STATUS.with(|s| s.borrow_mut()[op] = Some(line));
}

/// A plain alert with one OK button.
fn tell(mtm: MainThreadMarker, text: &str) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(t("port.group")));
    alert.setInformativeText(&NSString::from_str(text));
    alert.runModal();
}

fn file_name(p: &std::path::Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// About › Settings file › Export…: the settings (minus this Mac's window
/// positions and update memory) to a file the user picks.
fn export_settings(mtm: MainThreadMarker) {
    let panel = NSSavePanel::savePanel(mtm);
    panel.setNameFieldStringValue(&NSString::from_str(portable::EXPORT_FILE_NAME));
    if panel.runModal() != NSModalResponseOK {
        return;
    }
    let Some(path) = panel.URL().and_then(|u| u.path()).map(|p| std::path::PathBuf::from(p.to_string())) else { return };
    // The copy leaves out this Mac's state: never write it over the settings in use.
    if super::config_path().is_some_and(|config| portable::is_same_file(&path, &config)) {
        return tell(mtm, t("port.export.live"));
    }
    let line = match std::fs::write(&path, portable::export_json(&super::current())) {
        Ok(()) => t("port.exported").replace("{n}", &file_name(&path)),
        Err(e) => t("port.error").replace("{n}", &e.to_string()),
    };
    set_port_status(0, line);
}

/// About › Settings file › Import…: read a settings file leniently, list what
/// changes and ask; on Apply read the settings in use again (asking again if
/// the list changed meanwhile), keep them as `config.before-import.json` next
/// to the config, then apply the file's values over them.
fn import_settings(mtm: MainThreadMarker) {
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseFiles(true);
    panel.setCanChooseDirectories(false);
    panel.setAllowsMultipleSelection(false);
    if panel.runModal() != NSModalResponseOK {
        return;
    }
    let Some(path) = panel.URLs().firstObject().and_then(|u| u.path()).map(|p| std::path::PathBuf::from(p.to_string())) else { return };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => return set_port_status(1, t("port.error").replace("{n}", &e.to_string())),
    };
    // Ask about the settings as they are; once confirmed, read them again (the
    // island may have moved or a switch flipped while the question was open)
    // and ask again if the file would now change something else.
    let mut asked: Option<Vec<portable::Change>> = None;
    let (live, got) = loop {
        let live = super::current();
        let Ok(got) = portable::import(&live, &text) else {
            return tell(mtm, t("port.import.invalid"));
        };
        if got.changes.is_empty() {
            return tell(mtm, t("port.import.same"));
        }
        if asked.as_ref() == Some(&got.changes) {
            break (live, got);
        }
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(&t("port.import.confirm").replace("{n}", &got.changes.len().to_string())));
        alert.setInformativeText(&NSString::from_str(&portable::summary(&got.changes, 12, t("port.import.more"))));
        alert.addButtonWithTitle(&NSString::from_str(t("port.import.apply")));
        alert.addButtonWithTitle(&NSString::from_str(t("system.reset.cancel")));
        if alert.runModal() != NSAlertFirstButtonReturn {
            return;
        }
        asked = Some(got.changes);
    };
    // Keep what is replaced: the settings in use now (the file may lag a pending save).
    let backup = super::config_path().map(|config| {
        let to = portable::backup_path(&config);
        let saved = live.save_to(&to);
        (to, saved)
    });
    if let Some((_, Err(e))) = &backup {
        return set_port_status(1, t("port.error").replace("{n}", &e.to_string()));
    }
    let login = got.config.system.launch_at_login;
    // Only the file's values, over the settings in use.
    super::update(move |c| {
        if let Ok(got) = portable::import(c, &text) {
            *c = got.config;
        }
    });
    if login != live.system.launch_at_login {
        // The login item follows the setting, as when its switch is flipped.
        apply_launch_at_login(login);
    }
    let name = backup.map_or_else(|| "\u{2014}".to_string(), |(to, _)| file_name(&to));
    set_port_status(1, t("port.imported").replace("{n}", &name));
}

/// About › Software Update: the version and the updater's status, Skip This
/// Version and Check Now / Update to <version>, and the automatic check.
fn update_card(p: &mut Page) {
    let mtm = p.mtm;
    p.card(Some(t("update.group")));
    let button = |title: &str, action: objc2::runtime::Sel| {
        let b = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(title), Some(p.target()), Some(action), mtm) };
        b.setControlSize(NSControlSize::Small);
        b.setBezelStyle(NSBezelStyle::Push);
        b
    };
    let skip = button(t("update.skip"), sel!(updateSkip:));
    skip.setFrameSize(skip.fittingSize());
    // Sized for the longer of its two titles (it is re-titled live).
    let main = button(&t("update.update_to").replace("{n}", "00.00.00"), sel!(updateMain:));
    let wide = main.fittingSize();
    main.setTitle(&NSString::from_str(t("update.check_now")));
    let main_w = wide.width.max(main.fittingSize().width);
    let h = wide.height.max(20.0);
    let box_v = FillView::new(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(skip.frame().size.width + 8.0 + main_w, h)), Fill::Clear);
    skip.setFrameOrigin(NSPoint::new(0.0, ((h - skip.frame().size.height) / 2.0).round()));
    main.setFrame(NSRect::new(NSPoint::new(skip.frame().size.width + 8.0, ((h - wide.height) / 2.0).round()), NSSize::new(main_w, wide.height)));
    box_v.addSubview(&skip);
    box_v.addSubview(&main);
    let current = t("update.current").replace("{n}", env!("CARGO_PKG_VERSION"));
    if let Some(desc) = p.row(&current, Some(""), Some(&box_v)) {
        p.studio.bind(Binding::Text { get: |_| crate::update::status_text(), view: desc });
    }
    p.studio.bind(Binding::Title {
        get: |_| match crate::update::offered() {
            Some(v) => t("update.update_to").replace("{n}", &v),
            None => t("update.check_now").to_string(),
        },
        view: main.clone(),
    });
    p.enable_when(|_| !crate::update::busy(), vec![Retained::into_super(main)]);
    p.enable_when(
        |c| crate::update::offered().is_some_and(|v| v != c.updates.skipped),
        vec![Retained::into_super(skip)],
    );
    p.toggle(t("update.auto"), Some(t("update.auto.desc")), |c| c.updates.auto_check, |c, v| c.updates.auto_check = v);
}

// ================================================================== preview

fn build_preview(mtm: MainThreadMarker) -> (Retained<NSView>, Preview) {
    let w = CARD_W;
    let h = 150.0;
    let frame = FillView::new(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(w, h)), Fill::Clear);
    let root = frame.layer().expect("layer");
    root.setCornerRadius(12.0);
    root.setCornerCurve(unsafe { kCACornerCurveContinuous });
    root.setMasksToBounds(true);

    // A colourful "wallpaper" so the glass has something to refract.
    let wall = CAGradientLayer::new();
    wall.setFrame(CGRect::new(CGPoint::ZERO, CGSize::new(w, h)));
    set_gradient(&wall, &[rgba(0.98, 0.55, 0.36, 1.0), rgba(0.77, 0.30, 0.62, 1.0), rgba(0.23, 0.30, 0.78, 1.0)]);
    wall.setStartPoint(CGPoint::new(0.0, 0.0));
    wall.setEndPoint(CGPoint::new(1.0, 1.0));
    root.addSublayer(&wall);
    for (x, y, r, a) in [(0.18, 0.75, 70.0, 0.35), (0.78, 0.30, 90.0, 0.25), (0.55, 0.85, 50.0, 0.30)] {
        let blob = CALayer::new();
        blob.setFrame(CGRect::new(CGPoint::new(w * x - r, h * y - r), CGSize::new(r * 2.0, r * 2.0)));
        blob.setCornerRadius(r);
        blob.setBackgroundColor(Some(&rgba(1.0, 0.95, 0.85, a).CGColor()));
        root.addSublayer(&blob);
    }
    // Menu bar strip.
    let bar = CALayer::new();
    bar.setFrame(CGRect::new(CGPoint::ZERO, CGSize::new(w, 22.0)));
    bar.setBackgroundColor(Some(&rgba(1.0, 1.0, 1.0, 0.18).CGColor()));
    root.addSublayer(&bar);

    // The island pill (flipped parent → y from top).
    let pill_size = NSSize::new(300.0, 52.0);
    let pill = FillView::new(mtm, NSRect::new(NSPoint::new(((w - pill_size.width) / 2.0).round(), 30.0), pill_size), Fill::Clear);
    let pl = pill.layer().expect("layer");
    pl.setShadowColor(Some(&rgba(0.0, 0.0, 0.0, 1.0).CGColor()));
    pl.setShadowOffset(CGSize::new(0.0, -6.0));
    pl.setShadowRadius(14.0);

    let clip = FillView::new(mtm, NSRect::new(NSPoint::ZERO, pill_size), Fill::Clear);
    let cl = clip.layer().expect("layer");
    cl.setCornerRadius(pill_size.height / 2.0);
    cl.setCornerCurve(unsafe { kCACornerCurveContinuous });
    cl.setMasksToBounds(true);
    pill.addSubview(&clip);

    let glass: Retained<NSView> = if objc2::runtime::AnyClass::get(c"NSGlassEffectView").is_some() {
        let g = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(mtm), NSRect::new(NSPoint::ZERO, pill_size));
        g.setCornerRadius(pill_size.height / 2.0);
        Retained::into_super(g)
    } else {
        let v = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), NSRect::new(NSPoint::ZERO, pill_size));
        v.setMaterial(NSVisualEffectMaterial::HUDWindow);
        v.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        v.setState(NSVisualEffectState::Active);
        Retained::into_super(v)
    };
    clip.addSubview(&glass);

    let overlay = FillView::new(mtm, NSRect::new(NSPoint::ZERO, pill_size), Fill::Clear);
    let ol = overlay.layer().expect("layer");
    let dim = CALayer::new();
    dim.setFrame(CGRect::new(CGPoint::ZERO, pill_size));
    dim.setBackgroundColor(Some(&rgba(0.0, 0.0, 0.0, 1.0).CGColor()));
    ol.addSublayer(&dim);

    // Artwork, title, artist, equaliser — white on glass like the island.
    let art = CAGradientLayer::new();
    art.setFrame(CGRect::new(CGPoint::new(10.0, 10.0), CGSize::new(32.0, 32.0)));
    set_gradient(&art, &[rgba(0.99, 0.36, 0.52, 1.0), rgba(0.45, 0.20, 0.85, 1.0)]);
    art.setCornerRadius(8.0);
    art.setCornerCurve(unsafe { kCACornerCurveContinuous });
    ol.addSublayer(&art);
    clip.addSubview(&overlay);
    let title = label(mtm, "Midnight City", 13.0, unsafe { NSFontWeightSemibold }, &rgba(1.0, 1.0, 1.0, 0.95));
    place(&clip, &title, 52.0, 9.0, 170.0);
    let artist = label(mtm, "M83", 11.0, unsafe { NSFontWeightMedium }, &rgba(1.0, 1.0, 1.0, 0.6));
    place(&clip, &artist, 52.0, 27.0, 170.0);

    let mut bars = Vec::new();
    let heights = [10.0, 18.0, 13.0, 20.0];
    for (i, bh) in heights.iter().enumerate() {
        let b = CALayer::new();
        // Overlay layer is not flipped (plain sublayer of a flipped view's layer → flipped geometry).
        b.setFrame(CGRect::new(CGPoint::new(pill_size.width - 46.0 + i as f64 * 6.0, 26.0 - bh / 2.0), CGSize::new(3.0, *bh)));
        b.setCornerRadius(1.5);
        ol.addSublayer(&b);
        bars.push(b);
    }

    let rim = CALayer::new();
    rim.setFrame(CGRect::new(CGPoint::ZERO, pill_size));
    rim.setCornerRadius(pill_size.height / 2.0);
    rim.setCornerCurve(unsafe { kCACornerCurveContinuous });
    rim.setBorderWidth(1.0);
    rim.setZPosition(10.0);
    cl.addSublayer(&rim);

    frame.addSubview(&pill);
    (
        Retained::into_super(frame),
        Preview { pill: Retained::into_super(pill), glass, dim, rim, bars },
    )
}

impl Preview {
    fn update(&self, cfg: &Config) {
        let (r, g, b, a) = cfg.glass.preset.tint();
        if let Ok(glass) = self.glass.clone().downcast::<NSGlassEffectView>() {
            glass.setTintColor(Some(&rgba(r, g, b, a)));
        }
        self.dim.setOpacity((cfg.glass.dim * 0.9) as f32);
        self.rim.setHidden(!cfg.glass.rim_light);
        self.rim.setBorderColor(Some(&rgba(1.0, 1.0, 1.0, 0.12 + 0.6 * cfg.glass.rim_intensity).CGColor()));
        if let Some(l) = self.pill.layer() {
            l.setShadowOpacity(if cfg.glass.shadow { 0.45 } else { 0.0 });
        }
        let (r, g, b) = cfg.accent.rgb().unwrap_or((0.99, 0.36, 0.52));
        for bar in &self.bars {
            bar.setBackgroundColor(Some(&rgba(r, g, b, 1.0).CGColor()));
        }
    }
}

// ================================================================== swatches

fn build_swatches(p: &mut Page) -> Retained<NSView> {
    let mtm = p.mtm;
    let d = 24.0;
    let gap = 5.0;
    let all: Vec<Accent> = Accent::NAMED.iter().copied().chain([Accent::AlbumArt]).collect();
    let w = all.len() as f64 * d + (all.len() - 1) as f64 * gap;
    let strip = FillView::new(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(w, d)), Fill::Clear);
    for (i, accent) in all.iter().copied().enumerate() {
        let sw = FillView::new(mtm, NSRect::new(NSPoint::new(i as f64 * (d + gap), 0.0), NSSize::new(d, d)), Fill::Clear);
        let l = sw.layer().expect("layer");
        let inset = 4.0;
        let dot_frame = CGRect::new(CGPoint::new(inset, inset), CGSize::new(d - 2.0 * inset, d - 2.0 * inset));
        let ring_color = match accent.rgb() {
            Some((r, g, b)) => {
                let dot = CALayer::new();
                dot.setFrame(dot_frame);
                dot.setCornerRadius(dot_frame.size.width / 2.0);
                dot.setBackgroundColor(Some(&rgba(r, g, b, 1.0).CGColor()));
                dot.setBorderWidth(0.5);
                dot.setBorderColor(Some(&rgba(0.0, 0.0, 0.0, 0.12).CGColor()));
                l.addSublayer(&dot);
                rgba(r, g, b, 1.0)
            }
            None => {
                let dot = CAGradientLayer::new();
                dot.setFrame(dot_frame);
                unsafe { dot.setType(objc2_quartz_core::kCAGradientLayerConic) };
                dot.setStartPoint(CGPoint::new(0.5, 0.5));
                dot.setEndPoint(CGPoint::new(0.5, 0.0));
                set_gradient(&dot, &[
                    rgba(1.0, 0.27, 0.23, 1.0),
                    rgba(1.0, 0.84, 0.04, 1.0),
                    rgba(0.19, 0.82, 0.35, 1.0),
                    rgba(0.04, 0.52, 1.0, 1.0),
                    rgba(0.69, 0.32, 0.87, 1.0),
                    rgba(1.0, 0.27, 0.23, 1.0),
                ]);
                dot.setCornerRadius(dot_frame.size.width / 2.0);
                dot.setMasksToBounds(true);
                l.addSublayer(&dot);
                NSColor::secondaryLabelColor()
            }
        };
        let ring = CALayer::new();
        ring.setFrame(CGRect::new(CGPoint::ZERO, CGSize::new(d, d)));
        ring.setCornerRadius(d / 2.0);
        ring.setBorderWidth(2.0);
        ring.setBorderColor(Some(&ring_color.CGColor()));
        ring.setOpacity(0.0);
        l.addSublayer(&ring);
        sw.setToolTip(Some(&NSString::from_str(t(accent.key()))));
        let tag = p.studio.bind(Binding::Swatch { accent, ring });
        sw.on_click(move || on_control(tag as usize, None));
        strip.addSubview(&sw);
    }
    Retained::into_super(strip)
}

// ================================================================== helpers

fn rgba(r: f64, g: f64, b: f64, a: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a)
}

fn label(mtm: MainThreadMarker, text: &str, size: CGFloat, weight: CGFloat, color: &NSColor) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    l.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
    l.setTextColor(Some(color));
    l.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    l
}

/// Put `view` at (x, y) in a flipped parent, `width` wide, at its natural height.
fn place(parent: &NSView, view: &NSView, x: CGFloat, y: CGFloat, width: CGFloat) {
    let h = view.fittingSize().height;
    view.setFrame(NSRect::new(NSPoint::new(x, y.round()), NSSize::new(width, h)));
    parent.addSubview(view);
}

fn place_v_center(parent: &NSView, view: &NSView, x: CGFloat, height: CGFloat, width: CGFloat) {
    let h = view.fittingSize().height;
    place(parent, view, x, ((height - h) / 2.0).round(), width);
}

fn text_width(text: &str, size: CGFloat) -> CGFloat {
    let l = NSTextField::labelWithString(&NSString::from_str(text), MainThreadMarker::new().expect("main thread"));
    l.setFont(Some(&NSFont::systemFontOfSize(size)));
    l.fittingSize().width.ceil()
}

fn symbol(name: &str, points: CGFloat, weight: CGFloat) -> Option<Retained<NSImage>> {
    let img = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)?;
    let cfg = NSImageSymbolConfiguration::configurationWithPointSize_weight(points, weight);
    img.imageWithSymbolConfiguration(&cfg)
}

/// Rounded gradient tile with a white SF Symbol — System Settings style.
fn icon_tile(
    mtm: MainThreadMarker,
    symbol_name: &str,
    (top, bottom): ((f64, f64, f64), (f64, f64, f64)),
    size: CGFloat,
    glyph: CGFloat,
) -> Retained<NSView> {
    let tile = FillView::new(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(size, size)), Fill::Clear);
    let l = tile.layer().expect("layer");
    let g = CAGradientLayer::new();
    g.setFrame(CGRect::new(CGPoint::ZERO, CGSize::new(size, size)));
    set_gradient(&g, &[rgba(top.0, top.1, top.2, 1.0), rgba(bottom.0, bottom.1, bottom.2, 1.0)]);
    // Flipped host: start = top.
    g.setStartPoint(CGPoint::new(0.5, 0.0));
    g.setEndPoint(CGPoint::new(0.5, 1.0));
    g.setCornerRadius(size * 0.225);
    g.setCornerCurve(unsafe { kCACornerCurveContinuous });
    g.setBorderWidth(0.5);
    g.setBorderColor(Some(&rgba(0.0, 0.0, 0.0, 0.12).CGColor()));
    l.addSublayer(&g);
    if let Some(img) = symbol(symbol_name, glyph, unsafe { NSFontWeightSemibold }) {
        let iv = NSImageView::imageViewWithImage(&img, mtm);
        iv.setContentTintColor(Some(&rgba(1.0, 1.0, 1.0, 1.0)));
        iv.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(size, size)));
        tile.addSubview(&iv);
    }
    Retained::into_super(tile)
}

fn set_gradient(layer: &CAGradientLayer, colors: &[Retained<NSColor>]) {
    let cg: Vec<Retained<AnyObject>> = colors
        .iter()
        .map(|c| unsafe { Retained::cast_unchecked::<AnyObject>(c.CGColor()) })
        .collect();
    unsafe { layer.setColors(Some(&NSArray::from_retained_slice(&cg))) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numspec_round_trip() {
        let pct = PERCENT;
        assert_eq!(pct.format(0.554), "55");
        assert_eq!(pct.store(55.4), 0.55);
        assert_eq!(pct.parse("72 %"), Some(0.72));
        assert_eq!(pct.parse("150"), Some(1.0));
        assert_eq!(pct.parse("abc"), None);
        let off = NumSpec { min: -5.0, max: 5.0, decimals: 1, scale: 1.0, unit: Unit::Key("unit.s") };
        assert_eq!(off.parse("-1,25"), Some(-1.3));
        assert_eq!(off.parse("−2"), Some(-2.0));
        assert_eq!(off.format(-0.01), "0.0");
        assert_eq!(off.store(-9.0), -5.0);
    }
}
