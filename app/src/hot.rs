//! The hot process card (`dyn_core::hot`, `hot_process.*`): one process kept
//! the CPU over the line for minutes, or passed the memory line. A compact
//! alert card: the app's icon (a dev tool's logo, else Phosphor `cpu` /
//! `gauge`) in the leading well, the name in the monospaced face, the value
//! ("312% CPU · 3 min", "5.2 GB memory") under it, Show (Activity Monitor)
//! and ×. Nothing is ever quit or signalled.
//!
//! The sampler (`dyn_mac_system`, worker thread) already debounced the
//! alert; this module only words and shows it.

use crate::controller;
use crate::island::{self, Activity, CardButtons};
use dyn_core::activity::Kind;
use dyn_core::hot::{HotAlert, HotKind};
use objc2::rc::Retained;
use objc2_app_kit::{NSImage, NSWorkspace};
use objc2_foundation::NSString;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// The card stays this long (hover holds it).
const DWELL: f64 = 8.0;
const SHOW: &str = "hot-show";
const DISMISS: &str = "hot-dismiss";
const ACTIVITY_MONITOR: &str = "com.apple.ActivityMonitor";

thread_local! {
    /// The card up (arbiter id), for Show / × to take it down.
    static CARD: Cell<Option<u64>> = const { Cell::new(None) };
    /// App icons by bundle path (kept: their addresses mark them as drawn).
    static ICONS: RefCell<HashMap<String, Retained<NSImage>>> = RefCell::new(HashMap::new());
}

/// An app bundle's icon for the card's well, drawn at `size` (cached; the
/// icon holds every resolution, so it stays crisp).
pub(crate) fn app_icon_image(path: &str, size: objc2_foundation::NSSize) -> Retained<NSImage> {
    let img = ICONS.with(|c| {
        c.borrow_mut()
            .entry(path.to_owned())
            .or_insert_with(|| {
                let img = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path));
                island::mark_drawn(&img);
                img
            })
            .clone()
    });
    if size.width > 0.0 {
        img.setSize(size);
    }
    img
}

fn t(key: &'static str) -> String {
    crate::settings::t(key).to_owned()
}

/// "312% CPU · 3 min" / "5.2 GB memory".
fn value_text(kind: HotKind) -> String {
    match kind {
        HotKind::Cpu { cores, secs } => t("hot.card.cpu")
            .replace("{n}", &HotAlert::cpu_percent(cores).to_string())
            .replace("{m}", &HotAlert::minutes(secs).to_string()),
        HotKind::Memory { bytes } => t("hot.card.memory").replace("{n}", &HotAlert::gigabytes(bytes)),
    }
}

/// The card for `a`; `app` = (name, bundle path) of the app behind it.
fn card(a: &HotAlert, app: Option<(String, String)>) -> Activity {
    let (r, g, b, _) = dyn_style::status::Status::Blocked.tint();
    let (title, icon_path) = match app {
        Some((name, path)) if !name.is_empty() => (name, Some(path)),
        _ => (a.name.clone(), None),
    };
    let logo = icon_path.is_none().then(|| dyn_style::logo::for_program(&a.name).map(|l| l.token())).flatten();
    let detail = value_text(a.kind);
    Activity {
        icon: match a.kind {
            HotKind::Cpu { .. } => "cpu",
            HotKind::Memory { .. } => "gauge.high",
        }
        .into(),
        speech: Some(format!("{title}, {detail}")),
        text: title,
        mono: true,
        detail: Some(detail),
        tint: (r, g, b),
        status: Some(dyn_style::status::Status::Blocked),
        logo,
        app_icon: icon_path,
        buttons: Some(CardButtons {
            primary: Some(t("hot.show")),
            glyph: None,
            fill: None,
            on_primary: SHOW.into(),
            close_label: t("hot.dismiss"),
            on_close: DISMISS.into(),
        }),
        dwell: Some(DWELL),
        ..Default::default()
    }
}

/// An alert from the sampler (`Event::HotProcess`).
pub fn on_alert(a: &HotAlert) {
    if !crate::settings::read(|c| c.hot_process.enabled) {
        return;
    }
    let app = if a.pid != 0 { dyn_mac_system::app_for_pid(a.pid) } else { None };
    show(card(a, app));
}

fn show(act: Activity) {
    let id = controller::push_activity(Kind::Notice, act, DWELL);
    CARD.with(|c| c.set(Some(id)));
}

fn take_down() {
    if let Some(id) = CARD.with(|c| c.take()) {
        controller::remove_activity(id);
        island::with(|i| i.close_card(Some(id)));
    }
}

/// Open Activity Monitor (a fixed bundle id: nothing from the process
/// reaches a shell or a URL). `DYN_OPEN_DRY_RUN` logs instead.
fn open_activity_monitor() {
    if std::env::var_os("DYN_OPEN_DRY_RUN").is_some() {
        eprintln!("22nd Dynamic: (dry run) would open {ACTIVITY_MONITOR}");
        return;
    }
    let ws = NSWorkspace::sharedWorkspace();
    match ws.URLForApplicationWithBundleIdentifier(&NSString::from_str(ACTIVITY_MONITOR)) {
        Some(url) => {
            ws.openURL(&url);
        }
        None => eprintln!("22nd Dynamic: Activity Monitor not found"),
    }
}

/// `hot-show` / `hot-dismiss`; `true` when `name` was one.
pub fn action(name: &str) -> bool {
    match name {
        SHOW => {
            open_activity_monitor();
            take_down();
            true
        }
        DISMISS => {
            take_down();
            true
        }
        _ => false,
    }
}

/// `--demo-hot[=memory|app]`: the card for a made-up alert (no sampling).
pub fn demo(kind: &str) {
    let mut a = HotAlert::demo();
    let mut app = None;
    match kind {
        "memory" => {
            a.name = "node".into();
            a.kind = HotKind::Memory { bytes: 5 * dyn_core::hot::GIB + dyn_core::hot::GIB / 5 };
        }
        "app" => {
            a.name = "Terminal".into();
            app = Some(("Terminal".to_string(), "/System/Applications/Utilities/Terminal.app".to_string()));
        }
        _ => {}
    }
    show(card(&a, app));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_words_and_glyphs() {
        let c = card(&HotAlert::demo(), None);
        assert_eq!(c.text, "rustc");
        assert!(c.mono && c.app_icon.is_none() && c.logo.is_none());
        assert_eq!(c.icon, "cpu");
        assert_eq!(c.detail.as_deref(), Some("312% CPU · 3 min"));
        let b = c.buttons.unwrap();
        assert_eq!((b.on_primary.as_str(), b.on_close.as_str()), (SHOW, DISMISS));

        let m = HotAlert { pid: 1, name: "node".into(), kind: HotKind::Memory { bytes: 5 * dyn_core::hot::GIB } };
        let c = card(&m, None);
        assert_eq!(c.icon, "gauge.high");
        assert_eq!(c.detail.as_deref(), Some("5.0 GB memory"));
        // A dev tool with a logo shows it.
        assert_eq!(c.logo.as_deref(), Some(dyn_style::logo::Logo::Node.token().as_str()));

        // An app: its name and icon, no logo.
        let c = card(&m, Some(("Xcode".into(), "/Applications/Xcode.app".into())));
        assert_eq!(c.text, "Xcode");
        assert_eq!(c.app_icon.as_deref(), Some("/Applications/Xcode.app"));
        assert!(c.logo.is_none());
    }
}
