//! Backends whose events the island shows later (the UI wave): downloads, system alerts,
//! Keep Awake, the global hotkey, the weather glance and the AI quota feeder.
//! Started with the controller, configured from the settings, reported through the
//! controller's sink as `dyn_core::Event`s. Everything here is off (no thread) while its
//! setting is off.
//!
//! Controller hooks: [`start`] wraps the controller's sink (every backend, the system monitor
//! included, gets the wrapped one), [`apply`] on every settings change,
//! [`action`] first in `controller::action`, [`shutdown`] before teardown.

use std::cell::RefCell;

use dyn_core::awake::KeepAwakeRequest;
use dyn_core::notice::{self, NoticeHandle};
use dyn_core::EventSink;
use dyn_settings::Config;
use dyn_core::hotkey::HotkeyAction;
use dyn_weather::{WeatherConfig, WeatherService};
use dyn_core::mixer::MixerAction;
use dyn_quota::{QuotaConfig, QuotaService};
use dyn_win_system::{AudioMixer, CalendarWatch, DownloadWatcher, GlobalHotkey, KeepAwake};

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
    /// `media.per_app_volume`: the audio sessions (actions `mixer-level:…`, `mixer-mute:…`).
    mixer: Option<AudioMixer>,
    /// `calendar.enabled`: the appointment-store reader (reports `Unavailable` unpackaged).
    calendar: Option<CalendarWatch>,
    /// `ai_quota.*`: started the first time it is turned on (idle while off).
    quota: Option<QuotaService>,
    /// The island is on screen and the display on (`set_visible`, `set_awake`): the quota
    /// feeder pauses otherwise.
    shown: (bool, bool),
}

thread_local! {
    static B: RefCell<Option<Backends>> = const { RefCell::new(None) };
}

/// Wrap `sink` with the system-alert gate ([`dyn_core::notice::gated`]: alerts derived from
/// `Audio` / `Power`, groups filtered by the settings) and keep it for the backends; returns
/// the wrapped sink for everyone else. [`apply`] starts what the settings want.
pub fn start(sink: EventSink) -> EventSink {
    let (sink, notices) = notice::gated(sink);
    B.with(|b| *b.borrow_mut() = Some(Backends { sink: sink.clone(), downloads: None, notices, awake: KeepAwake::new(sink.clone()), hotkey: None, weather: None, mixer: None, quota: None, shown: (true, true), calendar: None }));
    sink
}

/// Start / stop each backend to match `cfg` (a no-op for those already right).
pub fn apply(cfg: &Config) {
    B.with(|b| {
        let mut b = b.borrow_mut();
        let Some(b) = b.as_mut() else { return };
        b.notices.lock().unwrap_or_else(|e| e.into_inner()).set_kinds(cfg.system.notice_kinds());
        if b.hotkey.as_ref().map(|h| h.0.as_str()) != Some(cfg.island.hotkey.as_str()) {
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
            let on = b.shown.0 && b.shown.1;
            b.weather.get_or_insert_with(|| { let w = WeatherService::start(b.sink.clone()); w.set_active(on); w }).set(want);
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
            let svc = QuotaService::start(b.sink.clone(), dyn_quota::Sources::system());
            svc.set_active(b.shown.0 && b.shown.1);
            b.quota = Some(svc);
        }
        if let Some(svc) = b.quota.as_ref() {
            svc.set(want);
        }
        if cfg.system.downloads != b.downloads.is_some() {
            b.downloads = if cfg.system.downloads { DownloadWatcher::start(b.sink.clone()) } else { None };
        }
        if cfg.media.per_app_volume != b.mixer.is_some() {
            b.mixer = if cfg.media.per_app_volume { AudioMixer::start(b.sink.clone()) } else { None };
        }
    });
}

/// The mixer runs (on and started): the picker gets its Apps view.
pub fn mixer_on() -> bool {
    B.with(|b| b.borrow().as_ref().is_some_and(|b| b.mixer.is_some()))
}

/// `--action=` names the backends handle; `true` when `name` was one of them:
/// `keep-awake` (toggle), `keep-awake:<minutes>`, `keep-awake:on`, `keep-awake:off`,
/// `weather-refresh`, `calendar-refresh`, `quota-refresh`.
pub fn action(name: &str) -> bool {
    if let Some(a) = MixerAction::parse(name) {
        B.with(|b| {
            if let Some(m) = b.borrow().as_ref().and_then(|b| b.mixer.as_ref()) {
                match a {
                    MixerAction::Level { key, level } => m.set_level(&key, level),
                    MixerAction::Mute { key, muted } => m.set_muted(&key, muted),
                }
            }
        });
        return true;
    }
    if name == "calendar-refresh" {
        B.with(|b| {
            if let Some(c) = b.borrow().as_ref().and_then(|b| b.calendar.as_ref()) {
                c.refresh();
            }
        });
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
    if name == dyn_win_studio::DEV_SNIPPET_ACTION {
        // Studio › Developer › Shell integration: the PowerShell snippet on the
        // clipboard, pointing at the bridge beside the exe by its absolute path
        // (nothing goes into PATH).
        let snippet = include_str!("../../assets/shell/22nd-notify.ps1");
        let bridge = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("22nd-notify.exe"))).filter(|p| p.is_file());
        let text = match bridge {
            Some(p) => dyn_core::dev::snippet_with_bridge(dyn_core::dev::SnippetShell::PowerShell, snippet, &p.to_string_lossy())
                .unwrap_or_else(|_| snippet.to_string()),
            None => snippet.to_string(),
        };
        dyn_win_notify::copy_to_clipboard(&text);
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

/// Stop every backend (threads joined).
pub fn shutdown() {
    let old = B.with(|b| b.borrow_mut().take());
    drop(old);
}

/// The island went off screen (fullscreen app, hidden by the user) or came back.
pub fn set_visible(visible: bool) {
    set_shown(|s| s.0 = visible);
}

/// The display turned off or on (`WM_POWERBROADCAST`, `GUID_CONSOLE_DISPLAY_STATE`).
pub fn set_awake(awake: bool) {
    set_shown(|s| s.1 = awake);
}

/// The AI quota feeder, the weather and the notification monitor read only while the island is visible
/// and the display on.
fn set_shown(f: impl FnOnce(&mut (bool, bool))) {
    B.with(|b| {
        if let Some(b) = b.borrow_mut().as_mut() {
            let was = b.shown;
            f(&mut b.shown);
            if b.shown != was {
                dyn_win_notify::set_active(b.shown.0 && b.shown.1);
                if let Some(q) = b.quota.as_ref() {
                    q.set_active(b.shown.0 && b.shown.1);
                }
                if let Some(w) = b.weather.as_ref() {
                    w.set_active(b.shown.0 && b.shown.1);
                }
            }
        }
    });
}
