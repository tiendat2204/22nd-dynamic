//! In-app updates on Windows (`dyn_update`): the same check, schedule and
//! card as macOS (`app/src/update.rs`); "Update" opens the release page.
//!
//! The card is a banner (`Banner::update`: an "Update" button and the ×).
//! Installing in place (download the zip, verify its `.minisig`, swap the
//! exe folder with an `--apply-update` helper) is a HANDOFF to-do: until
//! then nothing is downloaded on Windows.

use std::cell::RefCell;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use dyn_core::{Banner, BannerTarget};
use dyn_update::net::{Checked, Client, NetError};
use dyn_update::{state, Endpoint, Outcome, Phase, Release, Trigger, Updater};

use crate::settings;
use crate::ui;

/// The banner's target hint (its clicks are ours while it shows).
const HINT: &str = "update:";
/// How often the wall-clock schedule is looked at, and a pending check's answer.
const TICK_SECS: f64 = 30.0 * 60.0;
const POLL_SECS: f64 = 0.5;

#[derive(Default)]
struct State {
    updater: Updater,
    etag: Option<String>,
    latest: Option<Release>,
    /// Unix seconds the next automatic check is due (0: not scheduled).
    due: f64,
    /// Opened the release page for this version (Studio says so).
    opened: Option<String>,
    demo: bool,
}

thread_local! {
    static S: RefCell<State> = RefCell::new(State::default());
}

/// A check's answer, handed from its thread to the UI thread's poll.
static ANSWER: Mutex<Option<Result<Checked, NetError>>> = Mutex::new(None);

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn t(key: &'static str) -> &'static str {
    dyn_settings::i18n::t_in(settings::language(), key)
}

/// Launch: schedule the first automatic check, then look every half hour.
pub fn start() {
    S.with(|s| s.borrow_mut().due = now() + state::launch_delay(state::seed()));
    tick(state::LAUNCH_DELAY_SECS + state::LAUNCH_JITTER_SECS + 1.0);
}

fn tick(after: f64) {
    ui::dispatch_after(after, || {
        let due = S.with(|s| s.borrow().due);
        if settings::read(|c| c.updates.auto_check) && due > 0.0 && now() >= due {
            S.with(|s| s.borrow_mut().due = now() + state::next_delay(state::seed()));
            check(Trigger::Auto);
        }
        tick(TICK_SECS);
    });
}

/// Ask GitHub now; one at a time.
pub fn check(trigger: Trigger) {
    let etag = S.with(|s| {
        let mut s = s.borrow_mut();
        if s.demo || !s.updater.begin_check(trigger) {
            return None;
        }
        s.opened = None;
        Some(s.etag.clone())
    });
    let Some(etag) = etag else { return };
    crate::controller::publish_live();
    std::thread::spawn(move || {
        let result = Client::new(Endpoint::from_env()).check(etag.as_deref());
        if let Ok(mut a) = ANSWER.lock() {
            *a = Some(result);
        }
    });
    poll();
}

fn poll() {
    ui::dispatch_after(POLL_SECS, || {
        let answer = ANSWER.lock().ok().and_then(|mut a| a.take());
        match answer {
            Some(result) => checked(result),
            None => poll(),
        }
    });
}

fn checked(result: Result<Checked, NetError>) {
    let (announced, skipped) = settings::read(|c| (c.updates.announced.clone(), c.updates.skipped.clone()));
    let outcome = S.with(|s| {
        let mut s = s.borrow_mut();
        let latest = match result {
            Ok(Checked::NotModified) => s.latest.clone(),
            Ok(Checked::Latest { release, etag }) => {
                s.etag = etag;
                s.latest = release.clone();
                release
            }
            Err(e) => {
                eprintln!("22nd Dynamic: update check failed ({e:?})");
                s.updater.failed(e.key());
                return None;
            }
        };
        Some(s.updater.checked(latest, &dyn_update::current_version(), &announced, &skipped))
    });
    if let Some(Outcome::Announce(r)) = outcome {
        let v = r.version.to_string();
        settings::update(|c| c.updates.announced = v);
        show_card(&r);
    }
    crate::controller::publish_live();
}

/// The update card as a banner: "22nd DYNAMIC · now", the title, the notes'
/// first line, Update and ×.
fn show_card(r: &Release) {
    let texts = dyn_style::update::texts(settings::language(), &r.version.to_string(), &r.note);
    let (cr, cg, cb, _) = dyn_style::update::CARD_STATUS.tint();
    let c = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = Banner {
        id: u64::MAX / 4,
        app: t("app.name").to_string(),
        title: texts.title,
        body: texts.subtitle,
        icon: None,
        accent: (c(cr) << 16) | (c(cg) << 8) | c(cb),
        badge: badge(),
        unread: 0,
        target: BannerTarget { window: 0, hint: format!("{HINT}{}", r.version) },
        otp: None,
        join: None,
        update: true,
    };
    crate::controller::with_system(|sys| (sys.offer_card(b, dyn_style::update::CARD_SECS), ()));
}

fn badge() -> &'static str {
    static BADGE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    BADGE.get_or_init(|| Box::leak(crate::icons::glyph_str(dyn_style::update::GLYPH).into_boxed_str()))
}

/// The island shows the update card (its clicks are ours).
pub fn card_shown() -> bool {
    crate::controller::with_system(|sys| (crate::system::Reaction::default(), sys.banner().is_some_and(|b| b.update && b.target.hint.starts_with(HINT))))
}

fn take_card() {
    if card_shown() {
        crate::controller::with_system(|sys| (sys.dismiss_banner(), ()));
    }
}

/// `update-install`, `update-later`, `update-check`, `update-skip` (and the
/// debug `update-demo`); `true` when `name` was one.
pub fn action(name: &str) -> bool {
    match name {
        "update-install" => {
            take_card();
            open_release();
        }
        "update-later" => take_card(),
        "update-check" => check(Trigger::Manual),
        "update-skip" => {
            let v = S.with(|s| s.borrow().updater.release().map(|r| r.version.to_string()));
            if let Some(v) = v {
                settings::update(|c| c.updates.skipped = v);
                take_card();
            }
            crate::controller::publish_live();
        }
        "update-demo" => demo(),
        _ => return false,
    }
    true
}

/// Update on Windows: the release's page (this repository's only).
fn open_release() {
    let Some(r) = S.with(|s| s.borrow().updater.release().cloned()) else { return };
    let page = if r.page.starts_with(&dyn_update::releases_page()) { r.page.clone() } else { dyn_update::releases_page() };
    open(&page);
    S.with(|s| s.borrow_mut().opened = Some(r.version.to_string()));
    crate::controller::publish_live();
}

fn open(url: &str) {
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    if std::env::var_os("DYN_OPEN_DRY_RUN").is_some() {
        eprintln!("22nd Dynamic: (dry run) would open {url}");
        return;
    }
    let wide: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
    // SAFETY: a NUL-terminated string that outlives the call.
    unsafe { ShellExecuteW(None, w!("open"), PCWSTR(wide.as_ptr()), None, None, SW_SHOWNORMAL) };
}

/// Studio › About › Software Update: the status line.
pub fn status_line(lang: dyn_settings::Language) -> String {
    let tr = |k: &'static str| dyn_settings::i18n::t_in(lang, k);
    S.with(|s| {
        let s = s.borrow();
        if let Some(v) = &s.opened {
            return tr("update.status.page").replace("{n}", v);
        }
        let skipped = settings::read(|c| c.updates.skipped.clone());
        match s.updater.phase() {
            Phase::Idle => tr("update.status.idle").to_string(),
            Phase::Checking => tr("update.status.checking").to_string(),
            Phase::UpToDate => tr("update.status.up_to_date").to_string(),
            Phase::Available(r) => {
                let v = r.version.to_string();
                tr(if v == skipped { "update.status.skipped" } else { "update.status.available" }).replace("{n}", &v)
            }
            Phase::Downloading { release, .. } => tr("update.status.downloading").replace("{n}", &release.version.to_string()),
            Phase::Installing(r) => tr("update.status.installing").replace("{n}", &r.version.to_string()),
            Phase::Failed { key, .. } => tr(key).to_string(),
        }
    })
}

/// A newer version is known (Studio's Update / Skip buttons).
pub fn available() -> bool {
    S.with(|s| {
        let s = s.borrow();
        !s.updater.busy() && s.updater.release().is_some()
    })
}

/// `--demo-update` / the `update-demo` action: a made-up 0.3.0, no network.
pub fn demo() {
    let r = Release::demo(dyn_update::Version::parse("0.3.0").expect("demo version"), "Faster lyrics, a new update card, and smoother springs.");
    S.with(|s| {
        let mut s = s.borrow_mut();
        s.demo = true;
        s.updater.demo(r.clone());
    });
    show_card(&r);
    crate::controller::publish_live();
}
