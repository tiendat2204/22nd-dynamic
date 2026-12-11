//! Settings: the persisted [`Config`], live change notification, i18n and the Studio window.
//!
//! Everything here is main-thread only (state lives in a `thread_local!`).
//!
//! ```ignore
//! settings::load();                                  // once, at startup
//! let cfg = settings::current();                     // cheap clone
//! settings::subscribe(Box::new(|c| island.apply_settings(c)));
//! settings::update(|c| c.island.scale = 1.1);        // clamps, notifies, saves ~300 ms later
//! settings::open_studio(mtm);                        // the settings window
//! ```

#[cfg(test)]
mod key_lint;
pub(crate) mod login;
mod studio;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use objc2_foundation::MainThreadMarker;

// The model and the string table live in the shared `dyn-settings` crate; the
// module paths (`settings::config::…`) and names are re-exported unchanged.
pub use dyn_settings::config;
#[allow(unused_imports)]
pub use dyn_settings::config::{
    track_key, Accent, Align, Config, GlassPreset, Language, PillWidth, Transition,
};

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
/// anything reads settings. On first run the language follows the system.
pub fn load() -> Config {
    let path = config::default_path();
    let loaded = path.as_deref().and_then(|p| match config::Config::load_from(p) {
        Ok(c) => Some(c),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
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
    });
    config
}

/// Where the settings are saved (`None` before [`load`], and in tests).
pub(crate) fn config_path() -> Option<PathBuf> {
    STATE.with(|s| s.borrow().path.clone())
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

/// Look `key` up in the current settings language (see [`dyn_settings::i18n::t_in`]).
pub fn t(key: &'static str) -> &'static str {
    dyn_settings::i18n::t_in(language(), key)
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
        dispatch_after(SAVE_DEBOUNCE_S, move || {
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

#[allow(dead_code)]
pub fn unsubscribe(sub: Subscription) {
    STATE.with(|s| s.borrow_mut().listeners.retain(|(id, _)| *id != sub.0));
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

/// Show the Studio settings window (creating it on first use) and bring the app forward.
pub fn open_studio(mtm: MainThreadMarker) {
    studio::open(mtm);
}

/// Re-read live state into the open Studio's controls (Keep Awake, the
/// weather row): a no-op while it is closed.
pub fn refresh_studio() {
    studio::refresh_live();
}

/// [`open_studio`] on a named section ("glass", "island", "lyrics", "media", "system", "about").
pub fn open_studio_section(mtm: MainThreadMarker, section: &str) {
    studio::open_section(mtm, section);
}

fn system_language() -> Language {
    let langs = objc2_foundation::NSLocale::preferredLanguages();
    langs
        .firstObject()
        .map(|tag| Language::from_tag(&tag.to_string()))
        .unwrap_or_default()
}

/// Run `f` on the main queue after `secs`.
pub(crate) fn dispatch_after(secs: f64, f: impl FnOnce() + 'static) {
    // The main queue only runs closures on the main thread, so a non-Send
    // closure is sound here; wrap it to satisfy the `Send` bound.
    struct MainOnly<F>(F);
    unsafe impl<F> Send for MainOnly<F> {}
    let f = MainOnly(f);
    let when = dispatch2::DispatchTime::NOW.time((secs * 1e9) as i64);
    let _ = dispatch2::DispatchQueue::main().after(when, move || {
        let f = f;
        (f.0)()
    });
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
}
