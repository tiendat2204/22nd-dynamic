//! System display accessibility options: Reduce Motion, Reduce Transparency
//! and Increase Contrast.
//!
//! All are read once and cached; [`observe`] refreshes the cache when the
//! user flips a switch (System Settings ▸ Accessibility ▸ Display) and lets
//! the island re-apply its state at once.
//!
//! `DYN_A11Y=motion,transparency,contrast` (any of them) forces an option on —
//! the system switches can't be scripted, so this is how the reduced and
//! high-contrast paths are checked by hand.

use std::sync::atomic::{AtomicU8, Ordering};

use dyn_style::look::Label;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAccessibility, NSButton, NSColor, NSColorSpace, NSImageView, NSTextField, NSView, NSWorkspace,
    NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
};
use objc2_foundation::{MainThreadMarker, NSNotification, NSNumber, NSOperationQueue, NSString};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub reduce_motion: bool,
    pub reduce_transparency: bool,
    pub increase_contrast: bool,
}

const KNOWN: u8 = 1;
const MOTION: u8 = 2;
const TRANSPARENCY: u8 = 4;
const CONTRAST: u8 = 8;

/// Cached options (`KNOWN` set once read).
static CACHE: AtomicU8 = AtomicU8::new(0);
/// Options switched on at runtime by [`dev_flip_contrast`] (hand checks of
/// the live path, which the system switch can't be scripted to drive).
static DEV: AtomicU8 = AtomicU8::new(0);

impl Options {
    fn bits(self) -> u8 {
        KNOWN
            | if self.reduce_motion { MOTION } else { 0 }
            | if self.reduce_transparency { TRANSPARENCY } else { 0 }
            | if self.increase_contrast { CONTRAST } else { 0 }
    }

    fn from_bits(b: u8) -> Options {
        Options {
            reduce_motion: b & MOTION != 0,
            reduce_transparency: b & TRANSPARENCY != 0,
            increase_contrast: b & CONTRAST != 0,
        }
    }
}

/// The user prefers reduced motion: springs become short cross-fades, no glint.
pub fn reduce_motion() -> bool {
    current().reduce_motion
}

/// The user prefers reduced transparency: a solid fill instead of glass.
pub fn reduce_transparency() -> bool {
    current().reduce_transparency
}

/// The user wants more contrast: the high-contrast label ramp and look
/// (`dyn_style::look::HC`), no hover dimming, no glint.
pub fn increase_contrast() -> bool {
    current().increase_contrast
}

fn current() -> Options {
    let b = CACHE.load(Ordering::Relaxed);
    if b & KNOWN != 0 {
        return Options::from_bits(b);
    }
    refresh();
    Options::from_bits(CACHE.load(Ordering::Relaxed))
}

/// Re-read the system options; `true` if they changed.
fn refresh() -> bool {
    let ws = NSWorkspace::sharedWorkspace();
    let system = Options {
        reduce_motion: ws.accessibilityDisplayShouldReduceMotion(),
        reduce_transparency: ws.accessibilityDisplayShouldReduceTransparency(),
        increase_contrast: ws.accessibilityDisplayShouldIncreaseContrast(),
    };
    let now = resolve(system, std::env::var("DYN_A11Y").ok().as_deref()).bits() | DEV.load(Ordering::Relaxed);
    CACHE.swap(now, Ordering::Relaxed) != now
}

/// System options with the `DYN_A11Y` overrides switched on.
fn resolve(system: Options, force: Option<&str>) -> Options {
    let forced = |name: &str| force.is_some_and(|f| f.split(',').any(|p| p.trim().eq_ignore_ascii_case(name)));
    Options {
        reduce_motion: system.reduce_motion || forced("motion"),
        reduce_transparency: system.reduce_transparency || forced("transparency"),
        increase_contrast: system.increase_contrast || forced("contrast"),
    }
}

/// Dev: flip a runtime Increase Contrast override (on top of the system
/// switch and `DYN_A11Y`) and refresh the cache; the caller re-styles.
pub fn dev_flip_contrast() {
    DEV.fetch_xor(CONTRAST, Ordering::Relaxed);
    refresh();
}

/// Call `on_change` (main thread) whenever Reduce Motion, Reduce
/// Transparency or Increase Contrast is switched, after the cache has been
/// refreshed.
pub fn observe(on_change: impl Fn() + 'static) {
    let block = block2::RcBlock::new(move |_n: std::ptr::NonNull<NSNotification>| {
        if refresh() {
            on_change();
        }
    });
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    let token = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
            None,
            // Main queue: the island lives in main-thread-local storage.
            Some(&NSOperationQueue::mainQueue()),
            &block,
        )
    };
    // Lives as long as the app.
    std::mem::forget(token);
}

// ---------------------------------------------------------------- VoiceOver

/// VoiceOver labels for the icon-only controls (what they do, not the SF
/// Symbol's name). English for now: moving them into the shared
/// `dyn_settings::i18n` table (`a11y.*`, with Windows) is a follow-up.
pub mod label {
    pub const PREVIOUS: &str = "Previous track";
    pub const NEXT: &str = "Next track";
    pub const PLAY: &str = "Play";
    pub const PAUSE: &str = "Pause";
    pub const TABS: [&str; 3] = ["Media", "Shelf", "Timer"];
    pub const SETTINGS: &str = "Settings";
    pub const POSITION: &str = "Playback position";
    pub const TIMER_START: &str = "Start timer";
    pub const TIMER_PAUSE: &str = "Pause timer";
    pub const TIMER_RESTART: &str = "Restart timer";
    pub const TIMER_RESET: &str = "Reset timer";
    pub const TIMER_CUSTOM: &str = "Custom duration";
    pub const AIRDROP: &str = "AirDrop";
    pub const SHELF_CLEAR: &str = "Clear shelf";
}

/// Label `v` for VoiceOver (a no-op when it already reads `text`).
pub fn set_label(v: &NSView, text: &str) {
    if v.accessibilityLabel().is_some_and(|l| l.to_string() == text) {
        return;
    }
    v.setAccessibilityLabel(Some(&NSString::from_str(text)));
}

/// Hide a decorative view (artwork, equalizer, glyphs) from VoiceOver.
/// A control (image view) answers through its cell, so that goes too.
pub fn set_decorative(v: &NSView) {
    v.setAccessibilityElement(false);
    if let Some(cell) = v.downcast_ref::<objc2_app_kit::NSControl>().and_then(|c| c.cell()) {
        cell.setAccessibilityElement(false);
    }
}

/// Show or hide a text label for VoiceOver by what it says: a blank one is
/// nothing to read. An `NSTextField` answers through its cell; marking the
/// view itself an element would read as an unlabelled "unknown" instead.
pub fn set_text_readable(t: &objc2_app_kit::NSTextField, text: &str) {
    let on = readable(text);
    if let Some(cell) = t.cell() {
        if cell.isAccessibilityElement() != on {
            cell.setAccessibilityElement(on);
        }
    }
}

/// Whether a label's text is worth reading (not blank).
fn readable(text: &str) -> bool {
    !text.trim().is_empty()
}

/// Hide every image view under `root` (glyphs beside a text, empty-state
/// art) from VoiceOver; buttons keep theirs.
pub fn hide_images(root: &NSView) {
    for sub in root.subviews().iter() {
        if sub.downcast_ref::<NSImageView>().is_some() {
            set_decorative(&sub);
        }
        hide_images(&sub);
    }
}

/// A seekable progress track: an adjustable slider whose value is the
/// position (`min`…`max` seconds) and whose description reads it as times.
pub fn set_slider(v: &NSView, position: f64, duration: f64, description: &str) {
    v.setAccessibilityElement(true);
    v.setAccessibilityRole(Some(unsafe { objc2_app_kit::NSAccessibilitySliderRole }));
    set_label(v, label::POSITION);
    unsafe {
        v.setAccessibilityMinValue(Some(&NSNumber::new_f64(0.0)));
        v.setAccessibilityMaxValue(Some(&NSNumber::new_f64(duration.max(0.0))));
        v.setAccessibilityValue(Some(&NSNumber::new_f64(position.clamp(0.0, duration.max(0.0)))));
    }
    v.setAccessibilityValueDescription(Some(&NSString::from_str(description)));
}

/// Ask VoiceOver to speak `text` now (a HUD or status change it would not
/// otherwise notice — the island replaces the system HUD).
pub fn announce(text: &str) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
    let keys = unsafe { [objc2_app_kit::NSAccessibilityAnnouncementKey, objc2_app_kit::NSAccessibilityPriorityKey] };
    let announcement = NSString::from_str(text);
    let priority = NSNumber::new_isize(objc2_app_kit::NSAccessibilityPriorityLevel::High.0);
    let values: [&objc2::runtime::AnyObject; 2] = [&announcement, &priority];
    let info = objc2_foundation::NSDictionary::from_slices(&keys, &values);
    unsafe {
        objc2_app_kit::NSAccessibilityPostNotificationWithUserInfo(
            &app,
            objc2_app_kit::NSAccessibilityAnnouncementRequestedNotification,
            Some(&info),
        );
    }
}

/// What VoiceOver says for an activity (`icon` SF Symbol, trailing `text`,
/// optional `level` 0..=1): its purpose and value, e.g. "Volume 62%".
pub fn activity_label(icon: &str, text: &str, level: Option<f32>) -> String {
    let pct = level.map(|l| format!("{}%", dyn_style::text::level_value(l)));
    let with = |what: &str| match &pct {
        Some(p) => format!("{what} {p}"),
        None => what.to_owned(),
    };
    match icon {
        i if i.starts_with("speaker.slash") => "Muted".to_owned(),
        i if i.starts_with("speaker") => with("Volume"),
        i if i.starts_with("sun") => with("Brightness"),
        i if i.starts_with("light") => with("Keyboard brightness"),
        i if i.starts_with("battery") => format!("Charging {}", text.trim()).trim().to_owned(),
        _ if text.trim().is_empty() => pct.unwrap_or_default(),
        _ => text.trim().to_owned(),
    }
}

// ---------------------------------------------------------------- contrast restyle

/// The same label level on the other contrast ramp: `alpha` is a level of
/// the ramp in use before (`!to_high`), the result its level on the other.
/// `None` for colours off the ramp (accents, capsule fills, …): left alone.
fn swap_ramp(alpha: f64, to_high: bool) -> Option<f64> {
    Label::ALL
        .into_iter()
        .find(|l| (l.alpha_for(!to_high) - alpha).abs() < 1e-3)
        .map(|l| l.alpha_for(to_high))
}

/// White `alpha` of `c` if it is a white (any alpha), else `None`.
fn white_alpha(c: &NSColor) -> Option<f64> {
    let c = c.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    let (r, g, b) = (c.redComponent(), c.greenComponent(), c.blueComponent());
    (r > 0.99 && g > 0.99 && b > 0.99).then(|| c.alphaComponent())
}

/// Increase Contrast switched (or on at launch): move every white label-ramp
/// colour under `root` — text, symbol tints, view layer fills (progress /
/// level tracks) — to the same level of the other ramp (`Label::alpha_for`).
/// Exact both ways: the two ramps share no value, and nothing in the island
/// tree is plain opaque white (which reads as the high Primary). Sublayers
/// and attributed titles are restyled by their owners; colours set later go
/// through the contrast-aware ramp helpers.
pub fn restyle_tree(root: &NSView, high: bool) {
    let swap = |current: Option<Retained<NSColor>>, set: &dyn Fn(&NSColor)| {
        if let Some(to) = current.as_deref().and_then(white_alpha).and_then(|a| swap_ramp(a, high)) {
            set(&NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, to));
        }
    };
    if let Some(t) = root.downcast_ref::<NSTextField>() {
        swap(t.textColor(), &|c| t.setTextColor(Some(c)));
    }
    if let Some(b) = root.downcast_ref::<NSButton>() {
        swap(b.contentTintColor(), &|c| b.setContentTintColor(Some(c)));
    }
    if let Some(i) = root.downcast_ref::<NSImageView>() {
        swap(i.contentTintColor(), &|c| i.setContentTintColor(Some(c)));
    }
    if let Some(l) = root.layer() {
        swap(l.backgroundColor().and_then(|c| NSColor::colorWithCGColor(&c)), &|c| l.setBackgroundColor(Some(&c.CGColor())));
    }
    for sub in root.subviews().iter() {
        restyle_tree(&sub, high);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_labels_are_not_read() {
        assert!(readable("M83"));
        assert!(!readable(""));
        assert!(!readable("  \n"));
    }

    #[test]
    fn ramp_swaps_level_for_level_both_ways() {
        for l in Label::ALL {
            assert_eq!(swap_ramp(l.alpha(), true), Some(l.high_contrast()));
            assert_eq!(swap_ramp(l.high_contrast(), false), Some(l.alpha()));
        }
        // Off-ramp colours (capsule 0.12, drop zone 0.22) stay as they are.
        assert_eq!(swap_ramp(0.12, true), None);
        assert_eq!(swap_ramp(0.22, false), None);
        // Already on the high ramp: nothing to raise (no double step).
        assert_eq!(swap_ramp(0.78, true), None);
    }

    #[test]
    fn activities_read_by_purpose_and_value() {
        assert_eq!(activity_label("speaker.wave.2.fill", "", Some(0.62)), "Volume 62%");
        assert_eq!(activity_label("speaker.slash.fill", "", Some(0.0)), "Muted");
        // Volume 0 is not muted: the controller slashes the icon only when muted.
        assert_eq!(activity_label("speaker.wave.1.fill", "", Some(0.0)), "Volume 0%");
        assert_eq!(activity_label("sun.max.fill", "", Some(0.5)), "Brightness 50%");
        assert_eq!(activity_label("light.max", "", Some(1.0)), "Keyboard brightness 100%");
        assert_eq!(activity_label("battery.75.bolt", "85%", Some(0.85)), "Charging 85%");
        assert_eq!(activity_label("airpods", "AirPods · 80%", None), "AirPods · 80%");
        assert_eq!(activity_label("checkmark.circle.fill", "Copied", None), "Copied");
    }

    #[test]
    fn ramps_share_no_value_so_a_swap_round_trips() {
        for l in Label::ALL {
            assert!(Label::ALL.iter().all(|m| (m.alpha() - l.high_contrast()).abs() > 1e-3));
            let up = swap_ramp(l.alpha(), true).unwrap();
            assert_eq!(swap_ramp(up, false), Some(l.alpha()));
        }
    }

    const OFF: Options = Options { reduce_motion: false, reduce_transparency: false, increase_contrast: false };

    #[test]
    fn system_options_pass_through() {
        let on = Options { reduce_motion: true, reduce_transparency: true, increase_contrast: true };
        assert_eq!(resolve(on, None), on);
        assert_eq!(resolve(OFF, None), OFF);
        assert_eq!(resolve(OFF, Some("")), OFF);
    }

    #[test]
    fn env_forces_options_on() {
        assert_eq!(resolve(OFF, Some("motion")), Options { reduce_motion: true, ..OFF });
        assert_eq!(resolve(OFF, Some("Transparency")), Options { reduce_transparency: true, ..OFF });
        assert_eq!(resolve(OFF, Some("contrast")), Options { increase_contrast: true, ..OFF });
        assert_eq!(
            resolve(OFF, Some("motion, transparency,CONTRAST")),
            Options { reduce_motion: true, reduce_transparency: true, increase_contrast: true }
        );
        // It can't switch a system option off.
        let rm = Options { reduce_motion: true, ..OFF };
        assert!(resolve(rm, Some("transparency")).reduce_motion);
    }

    #[test]
    fn bits_round_trip() {
        for m in [false, true] {
            for t in [false, true] {
                for c in [false, true] {
                    let o = Options { reduce_motion: m, reduce_transparency: t, increase_contrast: c };
                    assert_eq!(Options::from_bits(o.bits()), o);
                    assert_ne!(o.bits() & KNOWN, 0);
                }
            }
        }
    }
}
