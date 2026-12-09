//! Backends whose events the island shows later (the UI wave): downloads and system alerts.
//! Started with the controller, configured from the settings, reported through the
//! controller's sink as `dyn_core::Event`s. Everything here is off (no thread) while its
//! setting is off.
//!
//! Controller hooks: [`start`] wraps the controller's sink (every backend, the system monitor
//! included, gets the wrapped one), [`apply`] on every settings change,
//! [`action`] first in `controller::action`, [`shutdown`] before teardown.

use std::cell::RefCell;

use dyn_core::notice::{self, NoticeHandle};
use dyn_core::EventSink;
use dyn_settings::Config;
use dyn_win_system::DownloadWatcher;

struct Backends {
    sink: EventSink,
    /// `system.downloads`: the Downloads folder watcher.
    downloads: Option<DownloadWatcher>,
    /// `system.notify_*`: which system alerts pass (`Event::Notice`).
    notices: NoticeHandle,
}

thread_local! {
    static B: RefCell<Option<Backends>> = const { RefCell::new(None) };
}

/// Wrap `sink` with the system-alert gate ([`dyn_core::notice::gated`]: alerts derived from
/// `Audio` / `Power`, groups filtered by the settings) and keep it for the backends; returns
/// the wrapped sink for everyone else. [`apply`] starts what the settings want.
pub fn start(sink: EventSink) -> EventSink {
    let (sink, notices) = notice::gated(sink);
    B.with(|b| *b.borrow_mut() = Some(Backends { sink: sink.clone(), downloads: None, notices }));
    sink
}

/// Start / stop each backend to match `cfg` (a no-op for those already right).
pub fn apply(cfg: &Config) {
    B.with(|b| {
        let mut b = b.borrow_mut();
        let Some(b) = b.as_mut() else { return };
        b.notices.lock().unwrap_or_else(|e| e.into_inner()).set_kinds(cfg.system.notice_kinds());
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
