//! Settings on the UI thread: the persisted [`Config`], live change
//! notification and a debounced save — the Windows twin of
//! `app/src/settings/mod.rs` (same API, so the Studio window can plug in).
//!
//! ```ignore
//! settings::load();                                  // once, at startup
//! let cfg = settings::current();                     // cheap clone
//! settings::subscribe(Box::new(|c| island.apply_settings(c)));
//! settings::update(|c| c.island.scale = 1.1);        // clamps, notifies, saves ~300 ms later
//! ```
//!
//! The file is `%APPDATA%\22nd Dynamic\config.json` (shared schema with
//! macOS through `dyn-settings`); it is written with the defaults on first run.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

pub use dyn_settings::config;
#[allow(unused_imports)]
pub use dyn_settings::config::{track_key, Accent, Align, Config, GlassPreset, Language, PillWidth, Transition};

/// Delay between the last change and writing `config.json`.
const SAVE_DEBOUNCE_S: f64 = 0.3;

type Listener = Rc<dyn Fn(&Config)>;

#[derive(Default)]
struct State {
    config: Config,
    /// Where to save. `None` until [`load`] runs (so tests never touch the disk).
    path: Option<PathBuf>,
    listeners: Vec<(usize, Listener)>,
    next_id: usize,
    /// Incremented on every change; a pending save only runs if it is still the latest.
    generation: u64,
    dirty: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Handle returned by [`subscribe`], for [`unsubscribe`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Subscription(usize);

/// Read `config.json` (or defaults) into memory. Call once at startup, before
/// anything reads settings. On first run the language follows the system and
/// the defaults are written out.
pub fn load() -> Config {
    let path = config::default_path();
    let mut missing = false;
    let loaded = path.as_deref().and_then(|p| match Config::load_from(p) {
        Ok(c) => Some(c),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            missing = true;
            None
        }
        Err(e) => {
            eprintln!("22nd Dynamic: could not read {}: {e}", p.display());
            None
        }
    });
    let config = loaded.unwrap_or_else(|| {
        let mut c = Config::default();
        c.system.language = system_language();
        c
    });
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.config = config.clone();
        s.path = path;
        // First run: write the defaults (a broken file is left alone).
        s.dirty = missing;
    });
    if missing {
        flush();
    }
    config
}

/// A copy of the current settings.
pub fn current() -> Config {
    STATE.with(|s| s.borrow().config.clone())
}

/// Read one value without cloning the whole config.
pub fn read<R>(f: impl FnOnce(&Config) -> R) -> R {
    STATE.with(|s| f(&s.borrow().config))
}

/// The current UI language.
pub fn language() -> Language {
    read(|c| c.system.language)
}

/// Open the Studio on these settings (tray icon, tray menu, the island's gear).
/// Its changes go through [`update`]; the controller keeps it in sync.
pub fn open_studio(section: Option<&str>) {
    thread_local! {
        static HOST: Rc<dyn_win_studio::StudioHost> = Rc::new(dyn_win_studio::StudioHost {
            current: Box::new(current),
            update: Box::new(|f| update(f)),
            // After the current message: the action may refresh the Studio.
            action: Box::new(|name| {
                let name = name.to_string();
                crate::ui::post(move || crate::controller::action(&name));
            }),
        });
    }
    crate::controller::studio_opening();
    dyn_win_studio::open(HOST.with(Rc::clone), section);
}

/// Change settings. The result is clamped; if anything changed, listeners are
/// notified immediately and the file is saved after a short debounce.
pub fn update(f: impl FnOnce(&mut Config)) {
    let changed = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let mut next = s.config.clone();
        f(&mut next);
        next.clamp();
        if next == s.config {
            return None;
        }
        s.config = next.clone();
        s.generation += 1;
        s.dirty = true;
        let listeners: Vec<Listener> = s.listeners.iter().map(|(_, l)| l.clone()).collect();
        Some((next, listeners, s.generation, s.path.is_some()))
    });
    let Some((config, listeners, generation, persist)) = changed else { return };
    if persist {
        crate::ui::dispatch_after(SAVE_DEBOUNCE_S, move || {
            if STATE.with(|s| s.borrow().generation) == generation {
                flush();
            }
        });
    }
    // Called with no borrow held, so listeners may read or even update settings.
    for l in listeners {
        l(&config);
    }
}

/// `config` with a JSON patch merged in (objects merge key by key, anything
/// else replaces), read back leniently like `config.json`.
#[cfg(any(debug_assertions, test))]
pub fn patched(config: &Config, patch: &str) -> Result<Config, String> {
    fn merge(base: &mut serde_json::Value, patch: serde_json::Value) {
        match (base, patch) {
            (serde_json::Value::Object(b), serde_json::Value::Object(p)) => {
                for (k, v) in p {
                    merge(b.entry(k).or_insert(serde_json::Value::Null), v);
                }
            }
            (b, p) => *b = p,
        }
    }
    let patch: serde_json::Value = serde_json::from_str(patch).map_err(|e| e.to_string())?;
    let mut value: serde_json::Value = serde_json::from_str(&config.to_json()).map_err(|e| e.to_string())?;
    merge(&mut value, patch);
    Ok(Config::from_json(&value.to_string()))
}

/// Call `f` after every change (not immediately).
pub fn subscribe(f: Box<dyn Fn(&Config)>) -> Subscription {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let id = s.next_id;
        s.next_id += 1;
        s.listeners.push((id, Rc::from(f)));
        Subscription(id)
    })
}

#[cfg(test)]
pub fn unsubscribe(sub: Subscription) {
    STATE.with(|s| s.borrow_mut().listeners.retain(|(id, _)| *id != sub.0));
}

/// Drop every listener (and what it captured). Call at shutdown.
pub fn clear_listeners() {
    let old = STATE.with(|s| std::mem::take(&mut s.borrow_mut().listeners));
    drop(old);
}

/// Write pending changes now (call on quit).
pub fn flush() {
    let job = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !s.dirty {
            return None;
        }
        s.dirty = false;
        s.path.clone().map(|p| (p, s.config.clone()))
    });
    if let Some((path, config)) = job {
        if let Err(e) = config.save_to(&path) {
            eprintln!("22nd Dynamic: could not save {}: {e}", path.display());
        }
    }
}

/// The user's UI language (BCP-47 tag, e.g. `vi-VN`) mapped onto ours.
fn system_language() -> Language {
    use windows::Win32::Globalization::GetUserDefaultLocaleName;
    let mut buf = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(&mut buf) };
    if n <= 1 {
        return Language::default();
    }
    Language::from_tag(&String::from_utf16_lossy(&buf[..n as usize - 1]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn update_clamps_and_notifies_only_on_change() {
        let hits = Rc::new(Cell::new(0));
        let h = hits.clone();
        let sub = subscribe(Box::new(move |c| {
            assert!(c.island.scale <= 1.25);
            h.set(h.get() + 1);
        }));
        update(|c| c.island.scale = 4.0);
        assert_eq!(current().island.scale, 1.25);
        assert_eq!(hits.get(), 1);
        // Same value again → no notification.
        update(|c| c.island.scale = 1.25);
        assert_eq!(hits.get(), 1);
        // A listener may update settings itself without a RefCell panic.
        let nested = subscribe(Box::new(|c| {
            if c.accent == Accent::Red {
                update(|c| c.accent = Accent::Green);
            }
        }));
        update(|c| c.accent = Accent::Red);
        assert_eq!(current().accent, Accent::Green);
        unsubscribe(nested);
        unsubscribe(sub);
        update(|c| c.island.scale = 1.0);
        assert_eq!(hits.get(), 3);
        assert_eq!(read(|c| c.island.scale), 1.0);
    }

    #[test]
    fn json_patches_merge_into_the_config() {
        let base = Config::default();
        let c = patched(&base, r#"{"lyrics":{"pill_lines":2,"transition":"slide"},"accent":"album_art"}"#).unwrap();
        assert_eq!(c.lyrics.pill_lines, 2);
        assert_eq!(c.lyrics.transition, Transition::Slide);
        assert_eq!(c.accent, Accent::AlbumArt);
        // Untouched fields keep their values; a bad field costs only itself.
        assert_eq!(c.lyrics.show_icon, base.lyrics.show_icon);
        let c = patched(&base, r#"{"lyrics":{"pill_lines":"many"}}"#).unwrap();
        assert_eq!(c.lyrics.pill_lines, base.lyrics.pill_lines);
        assert!(patched(&base, "not json").is_err());
    }

    #[test]
    fn system_language_is_known() {
        // Whatever the machine's locale, it maps onto one of ours.
        let _ = system_language();
    }
}
