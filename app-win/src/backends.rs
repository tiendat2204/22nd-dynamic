//! Backends whose events the island shows later (the UI wave): downloads. Started with the
//! controller, configured from the settings, reported through the controller's sink as
//! `dyn_core::Event`s. Everything here is off (no thread) while its setting is off.
//!
//! Controller hooks: [`start`] after the sink exists, [`apply`] on every settings change,
//! [`action`] first in `controller::action`, [`shutdown`] before teardown.

use std::cell::RefCell;

use dyn_core::EventSink;
use dyn_settings::Config;
use dyn_win_system::DownloadWatcher;

struct Backends {
    sink: EventSink,
    /// `system.downloads`: the Downloads folder watcher.
    downloads: Option<DownloadWatcher>,
}

thread_local! {
    static B: RefCell<Option<Backends>> = const { RefCell::new(None) };
}

/// Keep `sink` for the backends; [`apply`] starts the ones the settings want.
pub fn start(sink: EventSink) {
    B.with(|b| *b.borrow_mut() = Some(Backends { sink, downloads: None }));
}

/// Start / stop each backend to match `cfg` (a no-op for those already right).
pub fn apply(cfg: &Config) {
    B.with(|b| {
        let mut b = b.borrow_mut();
        let Some(b) = b.as_mut() else { return };
        if cfg.system.downloads != b.downloads.is_some() {
            b.downloads = if cfg.system.downloads { DownloadWatcher::start(b.sink.clone()) } else { None };
        }
    });
}

/// `--action=` names the backends handle; `true` when `name` was one of them.
pub fn action(_name: &str) -> bool {
    false
}

/// Stop every backend (threads joined).
pub fn shutdown() {
    let old = B.with(|b| b.borrow_mut().take());
    drop(old);
}
