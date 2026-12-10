//! In-app updates on macOS: the automatic check, the island card, Studio's
//! status, and the install (`dyn_update` holds the logic and the checks).
//!
//! - Check: at launch (after `dyn_update::state::launch_delay`) and every
//!   24 h ± 1 h (`next_delay`, wall clock: a sleeping Mac checks on its next
//!   tick), only while Studio › About › "Check for updates automatically" is
//!   on; "Check Now" any time. One at a time (`Updater::busy`), on its own
//!   thread; the answer comes back to the main thread.
//! - Card: a newer version found by an automatic check shows the update card
//!   once per version (`config.updates.announced`), not for a skipped one.
//! - Install: `.minisig` first (no signature → refused), the DMG streamed
//!   into `~/Library/Caches/<bundle id>/updates/<version>/` with the ring
//!   pill, verified, then mounted, checked, copied next to the running app and
//!   swapped by the relaunch helper as the app quits (`dyn_update::mac`).
//!   Bundle folder not writable → the verified DMG opens in Finder to drag.
//!   Not running from a bundle (`cargo run`) → the release page opens.

use std::cell::RefCell;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use dyn_core::activity::Kind;
use dyn_update::net::{Checked, Client, NetError};
use dyn_update::{mac, release, state, verify, Endpoint, Outcome, Phase, Release, Trigger, Updater};
use objc2_app_kit::{NSApplication, NSWorkspace};
use objc2_foundation::{MainThreadMarker, NSString, NSURL};

use crate::controller;
use crate::island::{self, Activity, CardButtons};
use crate::settings::{self, t};

/// Card / pill actions.
const INSTALL: &str = "update-install";
const LATER: &str = "update-later";
/// How often the wall-clock schedule is looked at.
const TICK_SECS: f64 = 30.0 * 60.0;

#[derive(Default)]
struct State {
    updater: Updater,
    /// The last check's `ETag` and answer (a 304 reuses it).
    etag: Option<String>,
    latest: Option<Release>,
    /// Unix seconds the next automatic check is due (0: not scheduled).
    due: f64,
    ticking: bool,
    /// The card's / the download pill's arbiter entry.
    card: Option<u64>,
    pill: Option<u64>,
    /// The last percent shown on the pill (pushes only on change).
    shown_pct: Option<u32>,
    /// Studio's status after a fallback (drag / page), keyed + version.
    note: Option<(&'static str, String)>,
    /// `--demo-update`: no network, the install only animates.
    demo: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// Launch: schedule the first automatic check (the tick is armed only while
/// automatic checks are on; `on_settings` arms it when they are turned on).
pub fn start() {
    STATE.with(|s| s.borrow_mut().due = now() + state::launch_delay(state::seed()));
    if settings::read(|c| c.updates.auto_check) {
        arm_tick(state::LAUNCH_DELAY_SECS + state::LAUNCH_JITTER_SECS + 1.0);
    }
}

/// The schedule's tick: check when due (and the setting is on).
fn arm_tick(after: f64) {
    let already = STATE.with(|s| std::mem::replace(&mut s.borrow_mut().ticking, true));
    if already {
        return;
    }
    island::dispatch_after(after, || {
        STATE.with(|s| s.borrow_mut().ticking = false);
        let (due, demo) = STATE.with(|s| (s.borrow().due, s.borrow().demo));
        if !demo && settings::read(|c| c.updates.auto_check) && due > 0.0 && now() >= due {
            STATE.with(|s| s.borrow_mut().due = now() + state::next_delay(state::seed()));
            check(Trigger::Auto);
        }
        // Automatic checks off: no tick at all until they are turned on
        // (`on_settings`).
        if demo || settings::read(|c| c.updates.auto_check) {
            arm_tick(TICK_SECS);
        }
    });
}

/// Studio settings changed: automatic checks turned on start the tick again
/// (a no-op while it runs).
pub fn on_settings(cfg: &settings::Config) {
    if cfg.updates.auto_check {
        // Due sooner than a tick (turned on before the launch check ran): then.
        let due = STATE.with(|s| s.borrow().due);
        let wait = if due > 0.0 { (due - now()).clamp(5.0, TICK_SECS) } else { TICK_SECS };
        arm_tick(wait);
    }
}

/// Ask GitHub now (`Trigger::Manual`: Studio's Check Now).
pub fn check(trigger: Trigger) {
    let etag = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.demo || !s.updater.begin_check(trigger) {
            return None;
        }
        s.note = None;
        Some(s.etag.clone())
    });
    let Some(etag) = etag else { return };
    settings::refresh_studio();
    std::thread::spawn(move || {
        let result = Client::new(Endpoint::from_env()).check(etag.as_deref());
        on_main(move || checked(result));
    });
}

fn on_main(f: impl FnOnce() + Send + 'static) {
    dispatch2::DispatchQueue::main().exec_async(f);
}

/// A check answered (main thread).
fn checked(result: Result<Checked, NetError>) {
    let (announced, skipped) = settings::read(|c| (c.updates.announced.clone(), c.updates.skipped.clone()));
    let outcome = STATE.with(|s| {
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
    // A newer release: keep its notes for What's New (no network after the update).
    if let Some(r) = STATE.with(|s| s.borrow().updater.release().cloned()) {
        crate::onboarding::cache(&r);
    }
    if let Some(Outcome::Announce(r)) = outcome {
        let v = r.version.to_string();
        eprintln!("22nd Dynamic: update {v} available");
        settings::update(|c| c.updates.announced = v);
        show_card(&r);
        // End-to-end tests only (debug-assertion builds): press Update
        // without a pointer (`DYN_UPDATE_AUTO_INSTALL`).
        if cfg!(debug_assertions) && std::env::var_os("DYN_UPDATE_AUTO_INSTALL").is_some() {
            island::dispatch_after(2.0, || {
                action(INSTALL);
            });
        }
    }
    settings::refresh_studio();
}

/// The update card: glyph, "22nd Dynamic 0.3.0 is available", the notes'
/// first line, Later and Update.
fn show_card(r: &Release) {
    let texts = dyn_style::update::texts(settings::language(), &r.version.to_string(), &r.note);
    let status = dyn_style::update::CARD_STATUS;
    let (cr, cg, cb, _) = status.tint();
    let id = controller::push_activity(
        Kind::Notice,
        Activity {
            icon: dyn_style::update::GLYPH.into(),
            text: texts.title,
            tint: (cr, cg, cb),
            status: Some(status),
            detail: Some(texts.subtitle),
            buttons: Some(CardButtons {
                primary: Some(t("update.update").into()),
                // The arrow and the word on the download blue (as Windows);
                // Later is the hover ×.
                glyph: Some(dyn_style::update::GLYPH.into()),
                fill: Some(dyn_style::download::TINT),
                on_primary: INSTALL.into(),
                close_label: t("update.later").into(),
                on_close: LATER.into(),
            }),
            dwell: Some(dyn_style::update::CARD_SECS),
            speech: Some(texts.speech),
            ..Default::default()
        },
        dyn_style::update::CARD_SECS,
    );
    STATE.with(|s| s.borrow_mut().card = Some(id));
}

fn take_card() {
    if let Some(id) = STATE.with(|s| s.borrow_mut().card.take()) {
        controller::remove_activity(id);
        island::with(|i| i.close_card(Some(id)));
    }
}

/// A card button or a Studio control. Returns whether `name` was ours.
pub fn action(name: &str) -> bool {
    match name {
        INSTALL => {
            take_card();
            install();
        }
        LATER => take_card(),
        "update-check" => {
            // Checking by hand undoes Skip This Version: the user asked again.
            settings::update(|c| c.updates.skipped.clear());
            check(Trigger::Manual)
        }
        "update-skip" => {
            let v = STATE.with(|s| s.borrow().updater.release().map(|r| r.version.to_string()));
            if let Some(v) = v {
                settings::update(|c| c.updates.skipped = v);
                take_card();
            }
            settings::refresh_studio();
        }
        _ => return false,
    }
    true
}

/// The ring pill while downloading (`fraction` 0..=1 when known).
fn show_progress(version: &str, fraction: Option<f32>) {
    let pct = fraction.map(|f| (f.clamp(0.0, 1.0) * 100.0) as u32);
    let (prev, id) = STATE.with(|s| (s.borrow().shown_pct, s.borrow().pill));
    if id.is_some() && prev == pct {
        return;
    }
    let (text, label) = dyn_style::update::progress_texts(settings::language(), version, fraction);
    let a = Activity {
        icon: dyn_style::download::RING_ICON.into(),
        text,
        tint: dyn_style::download::TINT,
        ring: Some(crate::glance::Ring { progress: fraction, label }),
        ..Default::default()
    };
    let live = id.is_some_and(|id| controller::update_activity(id, a.clone()));
    if !live {
        let id = controller::push_activity(Kind::Notice, a, dyn_style::update::PROGRESS_SECS);
        STATE.with(|s| s.borrow_mut().pill = Some(id));
    }
    STATE.with(|s| s.borrow_mut().shown_pct = pct);
}

fn take_pill() {
    if let Some(id) = STATE.with(|s| s.borrow_mut().pill.take()) {
        controller::remove_activity(id);
    }
    STATE.with(|s| s.borrow_mut().shown_pct = None);
}

/// The failure card (the error status, the reason).
fn show_failure(key: &'static str) {
    let status = dyn_style::status::Status::Error;
    let (r, g, b, _) = status.tint();
    controller::push_activity(
        Kind::Notice,
        Activity {
            icon: status.symbol().into(),
            text: t("update.card.failed").into(),
            tint: (r, g, b),
            status: Some(status),
            detail: Some(t(key).into()),
            ..Default::default()
        },
        dyn_style::alert::DWELL * 2.0,
    );
}

fn open_url(url: &str) {
    if let Some(u) = NSURL::URLWithString(&NSString::from_str(url)) {
        NSWorkspace::sharedWorkspace().openURL(&u);
    }
}

/// Update: download, verify, install (or the fallbacks).
fn install() {
    let (release, demo) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.note = None;
        (s.updater.begin_install(), s.demo)
    });
    let Some(release) = release else { return };
    let version = release.version.to_string();
    settings::refresh_studio();
    if demo {
        return demo_install(version, 0);
    }
    crate::onboarding::cache(&release);
    // Not a bundle (`cargo run`): the release page only.
    let Some(bundle) = mac::running_bundle() else {
        open_url(&release.page);
        finish_fallback("update.status.page", &version);
        return;
    };
    let Some(download) = release.download(release::Platform::Mac, Endpoint::from_env().allow) else {
        // No signed DMG in this release: nothing is installed from it.
        fail("update.error.unsigned");
        open_url(&release.page);
        return;
    };
    show_progress(&version, Some(0.0));
    std::thread::spawn(move || {
        let v = version.clone();
        let result = fetch_and_install(&release, &download, &bundle, &mut |got, total| {
            let f = (total > 0).then(|| got as f32 / total as f32);
            let v = v.clone();
            on_main(move || {
                STATE.with(|s| s.borrow_mut().updater.progress(got, total));
                show_progress(&v, f);
            });
        });
        on_main(move || installed(result, &version));
    });
}

/// What the install thread ended with.
enum Done {
    /// The helper waits for this process to quit, then swaps and relaunches.
    Relaunch,
    /// The bundle's folder is not writable: the verified DMG was opened.
    Drag,
}

/// The background half: everything that touches the network or the disk.
fn fetch_and_install(
    release: &Release,
    download: &release::Download,
    bundle: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Done, &'static str> {
    let client = Client::new(Endpoint::from_env());
    let version = release.version.to_string();
    let dir = mac::cache_dir().ok_or("update.error.disk")?.join(&version);
    // A fresh folder for this version: earlier leftovers go.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|_| "update.error.disk")?;
    let sig = client.fetch_text(&download.sig.url, verify::MAX_SIG).map_err(|e| e.key())?;
    let dmg = dir.join(&download.asset.name);
    client
        .download(&download.asset.url, &dmg, download.asset.size, release::Platform::Mac.max_bytes(), progress)
        .map_err(|e| e.key())?;
    if let Err(e) = verify::verify_file(&dmg, &sig, &download.asset.name, dyn_update::PUBLIC_KEY) {
        eprintln!("22nd Dynamic: update signature refused ({e:?})");
        let _ = std::fs::remove_file(&dmg);
        return Err("update.error.signature");
    }
    if !mac::can_replace(bundle) {
        return if mac::open_path(&dmg) { Ok(Done::Drag) } else { Err("update.error.mount") };
    }
    let new = {
        let mounted = mac::Mounted::attach(&dmg, &dir.join("mnt")).map_err(|e| e.key())?;
        let app = mac::check_bundle(mounted.path(), &release.version).map_err(|e| e.key())?;
        mac::stage(&app, bundle).map_err(|e| e.key())?
        // Detached here (drop).
    };
    let _ = std::fs::remove_file(&dmg);
    mac::spawn_relaunch(bundle, &new).map_err(|e| {
        let _ = std::fs::remove_dir_all(&new);
        e.key()
    })?;
    Ok(Done::Relaunch)
}

/// The install thread finished (main thread).
fn installed(result: Result<Done, &'static str>, version: &str) {
    take_pill();
    match result {
        Ok(Done::Relaunch) => {
            STATE.with(|s| s.borrow_mut().updater.installing());
            settings::refresh_studio();
            settings::flush();
            if let Some(mtm) = MainThreadMarker::new() {
                NSApplication::sharedApplication(mtm).terminate(None);
            }
        }
        Ok(Done::Drag) => {
            show_drag_card(version);
            finish_fallback("update.status.drag", version);
        }
        Err(key) => fail(key),
    }
}

fn show_drag_card(version: &str) {
    let status = dyn_style::update::CARD_STATUS;
    let (r, g, b, _) = status.tint();
    controller::push_activity(
        Kind::Notice,
        Activity {
            icon: dyn_style::update::GLYPH.into(),
            text: t("update.card.drag").into(),
            tint: (r, g, b),
            status: Some(status),
            detail: Some(t("update.status.drag").replace("{n}", version)),
            dwell: Some(dyn_style::update::DRAG_SECS),
            ..Default::default()
        },
        dyn_style::update::DRAG_SECS,
    );
}

fn finish_fallback(key: &'static str, version: &str) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.updater.settle();
        s.note = Some((key, version.to_string()));
    });
    settings::refresh_studio();
}

fn fail(key: &'static str) {
    eprintln!("22nd Dynamic: update failed ({key})");
    take_pill();
    STATE.with(|s| s.borrow_mut().updater.failed(key));
    show_failure(key);
    settings::refresh_studio();
}

// ---------------------------------------------------------------- Studio

/// Studio › About › Software Update: the status line.
pub fn status_text() -> String {
    STATE.with(|s| {
        let s = s.borrow();
        if let Some((key, v)) = &s.note {
            return t(key).replace("{n}", v);
        }
        let skipped = settings::read(|c| c.updates.skipped.clone());
        match s.updater.phase() {
            Phase::Idle => t("update.status.idle").to_string(),
            Phase::Checking => t("update.status.checking").to_string(),
            Phase::UpToDate => t("update.status.up_to_date").to_string(),
            Phase::Available(r) => {
                let v = r.version.to_string();
                let key = if v == skipped { "update.status.skipped" } else { "update.status.available" };
                t(key).replace("{n}", &v)
            }
            Phase::Downloading { release, .. } => {
                let base = t("update.status.downloading").replace("{n}", &release.version.to_string());
                match s.updater.fraction() {
                    Some(f) => format!("{base} {}%", (f * 100.0) as u32),
                    None => base,
                }
            }
            Phase::Installing(r) => t("update.status.installing").replace("{n}", &r.version.to_string()),
            Phase::Failed { key, .. } => t(key).to_string(),
        }
    })
}

/// The version Studio's Update button offers, when one can be started.
pub fn offered() -> Option<String> {
    let v = STATE.with(|s| {
        let s = s.borrow();
        (!s.updater.busy()).then(|| s.updater.release().map(|r| r.version.to_string())).flatten()
    })?;
    // A skipped version is not offered: Studio's main button goes back to
    // Check Now, so a newer release can still be found this session.
    (settings::read(|c| c.updates.skipped.clone()) != v).then_some(v)
}

/// A check or an install is in flight (Studio's buttons wait).
pub fn busy() -> bool {
    STATE.with(|s| s.borrow().updater.busy())
}

// ---------------------------------------------------------------- demo

/// `--demo-update[=progress]`: a made-up 0.3.0 (no network): the card, or
/// the download ring at 46 %.
pub fn demo(kind: &str) {
    let r = Release::demo(
        dyn_update::Version::parse("0.3.0").expect("demo version"),
        "Faster lyrics, a new update card, and smoother springs.",
    );
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.demo = true;
        s.updater.demo(r.clone());
    });
    if kind == "progress" {
        STATE.with(|s| s.borrow_mut().updater.begin_install());
        STATE.with(|s| s.borrow_mut().updater.progress(46, 100));
        show_progress("0.3.0", Some(0.46));
    } else {
        show_card(&r);
    }
    settings::refresh_studio();
}

/// The demo's Update: the ring fills, then the release page note (nothing
/// is downloaded).
fn demo_install(version: String, step: u32) {
    if step > 10 {
        take_pill();
        finish_fallback("update.status.page", &version);
        return;
    }
    let f = step as f32 / 10.0;
    STATE.with(|s| s.borrow_mut().updater.progress(u64::from(step), 10));
    show_progress(&version, Some(f));
    settings::refresh_studio();
    island::dispatch_after(0.4, move || demo_install(version, step + 1));
}

