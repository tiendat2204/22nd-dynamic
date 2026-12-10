//! First-run setup and What's New on Windows (`dyn_onboard` holds the rules).
//!
//! - [`probe`] (before `settings::load`, which writes the defaults on the
//!   first run): was there a `config.json`?
//! - [`launch`] (after the load, before the backends start): decide, remember
//!   the version, and on the first run turn off the settings that would ask
//!   Windows for access (banners) so the setup explains them first. Then,
//!   after a moment: the setup in Studio, or the What's New card.
//! - The card ("Updated to 0.3.3 · What's new"): a banner; a click opens
//!   Studio's What's New page, × dismisses it. No network: the notes come
//!   from `whats-new.json`, written when the updater found or downloaded the
//!   release ([`cache`]).
//! - The setup: Studio's Welcome page, one step at a time (`onboard-next`,
//!   `onboard-back`, `onboard-skip`); a permission row's button
//!   (`onboard-grant:<name>`) is the only thing that turns its setting on.
//!   Re-opened from Studio › About (`onboard-open`).

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use dyn_core::{Banner, BannerTarget};
use dyn_onboard::flow::{self, Flow, Permission, Platform};
use dyn_onboard::{launch as rules, notes, Notes};

use crate::settings;
use crate::ui;

/// The banner's target hint (its clicks are ours while it shows).
const HINT: &str = "whatsnew:";
/// Seconds after launch before the setup opens / the card shows (the island
/// and the backends settle first).
const SETUP_DELAY: f64 = 1.2;
const CARD_DELAY: f64 = 2.5;

thread_local! {
    static FIRST_RUN: Cell<bool> = const { Cell::new(false) };
    static FLOW: RefCell<Flow> = RefCell::new(Flow::new());
}

fn current() -> dyn_update::Version {
    dyn_update::current_version()
}

/// The folder of `config.json` (where the notes cache lives).
fn data_dir() -> Option<PathBuf> {
    dyn_settings::config::default_path().and_then(|p| p.parent().map(PathBuf::from))
}

/// Before `settings::load`: no `config.json` yet means the first run.
pub fn probe() {
    let first = dyn_settings::config::default_path().is_some_and(|p| p.symlink_metadata().is_err());
    FIRST_RUN.with(|f| f.set(first));
}

/// After `settings::load`, before the backends start (see the module docs).
/// `demo`: the demo modes show nothing and remember nothing.
pub fn launch(demo: bool) {
    if demo {
        return;
    }
    let first_run = FIRST_RUN.with(Cell::get);
    let v = current();
    let plan = settings::read(|c| rules::plan(first_run, &c.welcome, &v));
    settings::update(|c| {
        rules::record(c, &plan, &v);
        if plan.first_run {
            flow::defer(c, Platform::Windows);
        }
    });
    if plan.onboarding {
        ui::dispatch_after(SETUP_DELAY, || open_setup(true));
    } else if plan.whats_new {
        ui::dispatch_after(CARD_DELAY, show_card);
    }
}

/// The updater found or is downloading `r`: keep its notes for What's New.
pub fn cache(r: &dyn_update::Release) {
    let Some(dir) = data_dir() else { return };
    if let Err(e) = notes::save(&dir, &Notes::of(r)) {
        eprintln!("22nd Dynamic: could not cache the release notes: {e}");
    }
}

/// The cached notes, when they are this version's.
fn cached() -> Option<Notes> {
    let v = current().to_string();
    data_dir().and_then(|d| notes::load(&d)).filter(|n| n.version == v)
}

// ---------------------------------------------------------------- card

fn show_card() {
    let (title, body) = dyn_onboard::card_texts(settings::language(), &current().to_string());
    let (r, g, b, _) = dyn_style::update::CARD_STATUS.tint();
    let c = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    let banner = Banner {
        id: u64::MAX / 4 + 1,
        app: dyn_settings::i18n::t_in(settings::language(), "app.name").to_string(),
        title,
        body,
        icon: None,
        accent: (c(r) << 16) | (c(g) << 8) | c(b),
        badge: badge(),
        unread: 0,
        target: BannerTarget { window: 0, hint: format!("{HINT}{}", current()) },
        otp: None,
        join: None,
        update: false,
    };
    crate::controller::with_system(|sys| (sys.offer_card(banner, dyn_onboard::CARD_SECS), ()));
}

fn badge() -> &'static str {
    static BADGE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    BADGE.get_or_init(|| Box::leak(crate::icons::glyph_str(dyn_onboard::CARD_GLYPH).into_boxed_str()))
}

/// `b` is the What's New card (the banner view gives it its See capsule).
pub fn is_card(b: &Banner) -> bool {
    b.target.hint.starts_with(HINT)
}

/// The island shows the What's New card (its clicks are ours).
pub fn card_shown() -> bool {
    crate::controller::with_system(|sys| (crate::system::Reaction::default(), sys.banner().is_some_and(|b| b.target.hint.starts_with(HINT))))
}

fn take_card() {
    if card_shown() {
        crate::controller::with_system(|sys| (sys.dismiss_banner(), ()));
    }
}

// ---------------------------------------------------------------- Studio

/// What's New in Studio, with this version's notes.
fn open_whats_new() {
    let n = cached();
    dyn_win_studio::set_whats_new_text(dyn_onboard::notes_text(settings::language(), n.as_ref(), &current().to_string()));
    settings::open_studio(Some("whatsnew"));
}

/// The setup in Studio, from its first step.
fn open_setup(restart: bool) {
    if restart {
        FLOW.with(|f| f.borrow_mut().restart());
    }
    let step = FLOW.with(|f| f.borrow().step());
    dyn_win_studio::set_onboarding_step(step);
    settings::open_studio(Some("welcome"));
    dyn_win_studio::rebuild();
}

/// The setup moved (or ended: remembered, Studio closes).
fn moved() {
    let (step, finished) = FLOW.with(|f| (f.borrow().step(), f.borrow().finished()));
    if finished {
        settings::update(|c| c.welcome.onboarded = true);
        close_studio();
        return;
    }
    dyn_win_studio::set_onboarding_step(step);
    dyn_win_studio::rebuild();
}

fn close_studio() {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    if let Some(h) = dyn_win_studio::hwnd() {
        // SAFETY: our own Studio window's handle, while it exists.
        unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

/// The release page of this version (from the cache, else built).
fn open_notes() {
    let page = cached().map_or_else(|| notes::page_for(&current().to_string()), |n| n.page_or_default());
    if std::env::var_os("DYN_OPEN_DRY_RUN").is_some() {
        eprintln!("22nd Dynamic: (dry run) would open {page}");
        return;
    }
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide: Vec<u16> = page.encode_utf16().chain(Some(0)).collect();
    // SAFETY: a NUL-terminated string that outlives the call.
    unsafe { ShellExecuteW(None, w!("open"), PCWSTR(wide.as_ptr()), None, None, SW_SHOWNORMAL) };
}

/// `whats-new-open` / `-later` / `-notes`, `onboard-open`, `onboard-next` /
/// `-back` / `-skip`, `onboard-grant:<permission>` (and the debug
/// `whats-new-demo`); `true` when `name` was one.
pub fn action(name: &str) -> bool {
    match name {
        "whats-new-open" => {
            take_card();
            open_whats_new();
        }
        "whats-new-later" => take_card(),
        "whats-new-notes" => open_notes(),
        // The card on demand (checks, screenshots): no state changes.
        "whats-new-demo" => show_card(),
        "onboard-open" => open_setup(true),
        _ if FLOW.with(|f| f.borrow_mut().act(name)) => moved(),
        _ => {
            let Some(p) = Permission::from_action(name) else { return false };
            settings::update(|c| flow::grant(c, p));
            if dyn_win_studio::is_open() {
                dyn_win_studio::refresh();
            }
        }
    }
    true
}
