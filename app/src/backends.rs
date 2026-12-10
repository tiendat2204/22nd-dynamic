//! Backends whose events the island shows later (the UI wave): downloads, system alerts,
//! Keep Awake, the global hotkey, the weather glance, the calendar and the AI quota feeder.
//! Started with the controller, configured from the settings, reported through the
//! controller's sink as `dyn_core::Event`s. Everything here is off (no thread) while its
//! setting is off.
//!
//! Controller hooks: [`start`] wraps the controller's sink (every backend, the system monitor
//! included, gets the wrapped one), [`apply`] on every settings change,
//! [`action`] first in `controller::action` (the process exit stops the rest).

use std::cell::RefCell;

use dyn_core::awake::KeepAwakeRequest;
use dyn_core::notice::{self, NoticeHandle};
use dyn_core::EventSink;
use crate::settings::Config;
use dyn_core::hotkey::HotkeyAction;
use dyn_weather::{WeatherConfig, WeatherService};
use dyn_core::mixer::{self, MixerAction, SavedLevel};
use dyn_quota::{QuotaConfig, QuotaService};
use dyn_mac_system::{AppVolumeMixer, CalendarWatch, DownloadWatcher, GlobalHotkey, KeepAwake};

struct Backends {
    sink: EventSink,
    /// `system.downloads`: the Downloads folder watcher.
    downloads: Option<DownloadWatcher>,
    /// `system.notify_*`: which system alerts pass (`Event::Notice`).
    notices: NoticeHandle,
    /// Keep Awake (actions `keep-awake`, `keep-awake:<minutes>`, `keep-awake:on|off`); not
    /// persisted: it ends with the app.
    awake: KeepAwake,
    /// `island.hotkey`: the registered shortcut and the text it came from.
    hotkey: Option<(String, GlobalHotkey)>,
    /// `weather.*`: started the first time the glance is turned on (idle while off).
    weather: Option<WeatherService>,
    /// `calendar.enabled`: the EventKit reader (started = access asked the first time).
    calendar: Option<CalendarWatch>,
    /// `ai_quota.*`: started the first time it is turned on (idle while off).
    quota: Option<QuotaService>,
    /// The island is on screen and the displays awake (`set_visible`, `set_awake`): the
    /// quota feeder pauses otherwise.
    shown: (bool, bool),
    /// The Studio's shortcut recorder listens: the shortcut is unregistered meanwhile (it
    /// would toggle the island and never reach the recorder).
    hotkey_suspended: bool,
    /// `media.per_app_volume` (macOS 14.4+): the process-tap mixer (actions
    /// `mixer-level:…`, `mixer-mute:…`). Dropping it gives every app its own path back.
    mixer: Option<AppVolumeMixer>,
    /// Mixer levels adjusted since `media.app_levels` was last written; written
    /// after `mixer::SAVE_IDLE_S` of quiet (not per slider step), and on quit.
    saved: Option<Vec<SavedLevel>>,
    /// Bumped per adjustment: only the latest pending write runs.
    saved_gen: u64,
    /// Apps running turned down right now (`mixer::live_keys` of the last
    /// `Event::Mixer`): their saved entries are never evicted.
    live: std::collections::HashSet<String>,
}

thread_local! {
    static B: RefCell<Option<Backends>> = const { RefCell::new(None) };
}

/// Wrap `sink` with the system-alert gate ([`dyn_core::notice::gated`]: alerts derived from
/// `Audio` / `Power`, groups filtered by the settings) and keep it for the backends; returns
/// the wrapped sink for everyone else. [`apply`] starts what the settings want.
pub fn start(sink: EventSink) -> EventSink {
    // A crashed run's taps would keep apps muted: destroy them first.
    let orphans = dyn_mac_system::mixer::destroy_orphans();
    if orphans > 0 {
        eprintln!("22nd Dynamic: removed {orphans} leftover mixer taps");
    }
    let (sink, notices) = notice::gated(sink);
    B.with(|b| *b.borrow_mut() = Some(Backends { sink: sink.clone(), downloads: None, notices, awake: KeepAwake::new(sink.clone()), hotkey: None, weather: None, hotkey_suspended: false, mixer: None, quota: None, shown: (true, true), calendar: None, saved: None, saved_gen: 0, live: Default::default() }));
    sink
}

/// Start / stop each backend to match `cfg` (a no-op for those already right).
pub fn apply(cfg: &Config) {
    B.with(|b| {
        let mut b = b.borrow_mut();
        let Some(b) = b.as_mut() else { return };
        b.notices.lock().unwrap_or_else(|e| e.into_inner()).set_kinds(cfg.system.notice_kinds());
        if b.hotkey_suspended {
            b.hotkey = None;
        } else if b.hotkey.as_ref().map(|h| h.0.as_str()) != Some(cfg.island.hotkey.as_str()) {
            // Unregister first: the same combination may be registered again.
            b.hotkey = None;
            if let Some(hk) = cfg.island.hotkey() {
                match GlobalHotkey::register(hk, HotkeyAction::ToggleIsland, b.sink.clone()) {
                    Ok(g) => b.hotkey = Some((cfg.island.hotkey.clone(), g)),
                    Err(e) => eprintln!("22nd Dynamic: shortcut {}: {e}", cfg.island.hotkey),
                }
            } else if !cfg.island.hotkey.is_empty() {
                eprintln!("22nd Dynamic: shortcut {:?} is not valid", cfg.island.hotkey);
            }
        }
        let want = cfg.weather.active_city().map(|city| WeatherConfig { city: city.to_string(), unit: cfg.weather.units });
        if want.is_some() || b.weather.is_some() {
            b.weather.get_or_insert_with(|| WeatherService::start(b.sink.clone())).set(want);
        }
        if cfg.calendar.enabled != b.calendar.is_some() {
            b.calendar = if cfg.calendar.enabled { CalendarWatch::start(b.sink.clone()) } else { None };
        }
        let q = &cfg.ai_quota;
        let want = q.enabled.then(|| QuotaConfig {
            claude: q.claude,
            codex: q.codex,
            claude_account: q.claude_account,
            thresholds: q.thresholds(),
            alerts: q.alerts,
        });
        if want.is_some() && b.quota.is_none() {
            let q = QuotaService::start(b.sink.clone(), dyn_quota::Sources::system());
            q.set_active(b.shown.0 && b.shown.1);
            b.quota = Some(q);
        }
        if let Some(q) = b.quota.as_ref() {
            q.set(want);
        }
        if cfg.system.downloads != b.downloads.is_some() {
            b.downloads = if cfg.system.downloads { DownloadWatcher::start(b.sink.clone()) } else { None };
        }
        // Turned on: start (and ask for the audio-capture permission the first time).
        if cfg.media.per_app_volume != b.mixer.is_some() {
            // The saved levels come back for the apps that run (once the
            // audio-capture permission is granted); a write still pending wins.
            b.mixer = if cfg.media.per_app_volume {
                let saved = b.saved.clone().unwrap_or_else(|| cfg.media.app_levels.clone());
                AppVolumeMixer::start(b.sink.clone(), saved)
            } else {
                None
            };
        }
    });
}

/// The mixer runs (on, and macOS 14.4+): the picker gets its Apps view.
pub fn mixer_on() -> bool {
    B.with(|b| b.borrow().as_ref().is_some_and(|b| b.mixer.is_some()))
}

/// Quit: give every tapped app its own path back now (the levels adjusted
/// last are saved first; `settings::flush` follows).
pub fn shutdown_mixer() {
    commit_levels();
    B.with(|b| {
        if let Some(b) = b.borrow_mut().as_mut() {
            b.mixer = None;
        }
    });
    dyn_mac_system::mixer::teardown_all();
}

/// Studio › Media › Reset all: forget every saved level and bring the
/// running apps back to 100 % unmuted (their taps retire).
pub fn reset_mixer_levels() {
    B.with(|b| {
        if let Some(b) = b.borrow_mut().as_mut() {
            b.saved = None;
            b.saved_gen += 1;
            if let Some(m) = &b.mixer {
                m.reset();
            }
        }
    });
    crate::settings::update(|c| c.media.app_levels.clear());
}

/// The mixer's apps that run turned down right now (from `Event::Mixer`).
pub fn mixer_live(keys: std::collections::HashSet<String>) {
    B.with(|b| {
        if let Some(b) = b.borrow_mut().as_mut() {
            b.live = keys;
        }
    });
}

/// Write the pending saved levels to `media.app_levels` (no borrow held:
/// `settings::update` calls [`apply`] back).
fn commit_levels() {
    let pending = B.with(|b| b.borrow_mut().as_mut().and_then(|b| b.saved.take()));
    if let Some(levels) = pending {
        crate::settings::update(|c| c.media.app_levels = levels);
    }
}

/// A mixer adjustment: note it in the pending saved levels and write them
/// once the slider has been quiet for `mixer::SAVE_IDLE_S`.
fn remember_level(a: &MixerAction) {
    let generation = B.with(|b| {
        let mut b = b.borrow_mut();
        let b = b.as_mut()?;
        b.mixer.as_ref()?;
        let live = &b.live;
        let saved = b.saved.get_or_insert_with(|| crate::settings::read(|c| c.media.app_levels.clone()));
        match a {
            MixerAction::Level { key, level } => {
                let muted = mixer::saved_of(saved, key).1;
                mixer::remember(saved, key, *level, muted, |k| live.contains(k));
            }
            MixerAction::Mute { key, muted } => {
                let level = mixer::saved_of(saved, key).0;
                mixer::remember(saved, key, level, *muted, |k| live.contains(k));
            }
        }
        b.saved_gen += 1;
        Some(b.saved_gen)
    });
    let Some(generation) = generation else { return };
    crate::settings::dispatch_after(mixer::SAVE_IDLE_S, move || {
        if B.with(|b| b.borrow().as_ref().is_some_and(|b| b.saved_gen == generation)) {
            commit_levels();
        }
    });
}

/// The Studio's shortcut recorder starts (`true`) / stops listening: the global shortcut is
/// unregistered meanwhile, then registered again from the settings (the new one, if recorded).
pub fn suspend_hotkey(on: bool) {
    let changed = B.with(|b| b.borrow_mut().as_mut().is_some_and(|b| std::mem::replace(&mut b.hotkey_suspended, on) != on));
    if changed {
        crate::settings::read(apply);
    }
}

/// `--action=` names the backends handle; `true` when `name` was one of them:
/// `keep-awake` (toggle), `keep-awake:<minutes>`, `keep-awake:on`, `keep-awake:off`,
/// `weather-refresh`, `calendar-refresh`, `quota-refresh`.
pub fn action(name: &str) -> bool {
    if name == "calendar-refresh" {
        B.with(|b| {
            if let Some(c) = b.borrow().as_ref().and_then(|b| b.calendar.as_ref()) {
                c.refresh();
            }
        });
        return true;
    }
    if let Some(a) = MixerAction::parse(name) {
        B.with(|b| {
            if let Some(m) = b.borrow().as_ref().and_then(|b| b.mixer.as_ref()) {
                match &a {
                    MixerAction::Level { key, level } => m.set_level(key, *level),
                    MixerAction::Mute { key, muted } => m.set_muted(key, *muted),
                }
            }
        });
        remember_level(&a);
        return true;
    }
    if name == "quota-refresh" {
        B.with(|b| {
            if let Some(q) = b.borrow().as_ref().and_then(|b| b.quota.as_ref()) {
                q.refresh();
            }
        });
        return true;
    }
    if name == "weather-refresh" {
        B.with(|b| {
            if let Some(w) = b.borrow().as_ref().and_then(|b| b.weather.as_ref()) {
                w.refresh();
            }
        });
        return true;
    }
    if let Some(r) = KeepAwakeRequest::parse(name) {
        B.with(|b| {
            if let Some(b) = b.borrow_mut().as_mut() {
                b.awake.request(r);
            }
        });
        return true;
    }
    false
}

/// Keep Awake as it is now (for a menu check mark / the System page).
pub fn keep_awake() -> dyn_core::awake::KeepAwakeState {
    B.with(|b| b.borrow().as_ref().map(|b| b.awake.state()).unwrap_or_default())
}

/// The island went off screen (fullscreen app, "Hide island") or came back.
pub fn set_visible(visible: bool) {
    set_shown(|s| s.0 = visible);
}

/// The displays went to sleep or woke.
pub fn set_awake(awake: bool) {
    set_shown(|s| s.1 = awake);
}

/// The quota feeder polls only while the island is visible and the displays awake.
fn set_shown(f: impl FnOnce(&mut (bool, bool))) {
    B.with(|b| {
        if let Some(b) = b.borrow_mut().as_mut() {
            let was = b.shown;
            f(&mut b.shown);
            if b.shown != was {
                if let Some(q) = b.quota.as_ref() {
                    q.set_active(b.shown.0 && b.shown.1);
                }
            }
        }
    });
}
