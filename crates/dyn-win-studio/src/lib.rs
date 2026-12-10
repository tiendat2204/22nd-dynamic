//! Studio — the Windows settings window of 22nd Dynamic.
//!
//! A native Win32 window (comctl32 v6 controls, dark mode, Mica, per-monitor DPI)
//! laid out like the macOS Studio: Glass / Island / Lyrics / Media / System / About,
//! same rows, same i18n strings, same `enable_when` rules. Every change is written
//! through [`StudioHost::update`] immediately (live apply); saving is the host's job.
//!
//! The window exists only while open: closing it destroys everything, so a closed
//! Studio costs no memory.
//!
//! ```ignore
//! let host = Rc::new(StudioHost {
//!     current: Box::new(|| settings::current()),
//!     update: Box::new(|f| settings::update(f)),
//!     action: Box::new(|name| controller::action(name)),
//! });
//! dyn_win_studio::open(host.clone(), Some("lyrics"));   // tray menu: Studio…
//! settings::subscribe(|_| dyn_win_studio::refresh());   // keep the controls in sync
//! ```
//!
//! # Host requirements
//!
//! * Call everything on the UI thread that runs the Win32 message loop.
//! * The process manifest should declare comctl32 v6 (and per-monitor DPI v2);
//!   without v6 the window still works but with classic-looking, light controls:
//!
//! ```xml
//! <dependency><dependentAssembly>
//!   <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls"
//!     version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
//! </dependentAssembly></dependency>
//! ```
//!
//! * While the window is open a thread-local `WH_GETMESSAGE` hook provides Tab / arrow /
//!   Esc handling and wheel scrolling; the host's loop needs no `IsDialogMessage` call.
//! * The window icon is resource id 1 of the host executable, if present.

#![cfg_attr(not(windows), allow(dead_code))]

mod controls;
mod field;
mod layout;
mod model;
mod spec;
mod switch;

#[cfg(windows)]
mod win;

#[cfg(windows)]
use std::rc::Rc;

pub use model::{
    live_status, notification_access, set_live_status, set_notification_access, LiveStatus, NotificationAccess, DEV_SNIPPET_ACTION,
};
pub use model::{onboarding_step, set_onboarding_step, set_whats_new_text, whats_new_text};

/// A settings mutation handed to [`StudioHost::update`].
#[cfg(windows)]
pub type ConfigEdit = Box<dyn FnOnce(&mut dyn_settings::Config)>;

/// What the Studio needs from the app: read the settings, change them.
#[cfg(windows)]
pub struct StudioHost {
    /// A copy of the current settings.
    pub current: Box<dyn Fn() -> dyn_settings::Config>,
    /// Apply a change. The host clamps, notifies, and schedules the save.
    pub update: Box<dyn Fn(ConfigEdit)>,
    /// Run an app action that is not a setting (`keep-awake:on`, `weather-refresh`).
    pub action: Box<dyn Fn(&str)>,
}

/// Show the Studio window (create on first use, focus if open). Must be called on the
/// app's UI thread (which runs a Win32 message loop). `section`: "glass" | "island" |
/// "lyrics" | "media" | "system" | "about"; unknown names are ignored.
#[cfg(windows)]
pub fn open(host: Rc<StudioHost>, section: Option<&str>) {
    win::open(host, section);
}

/// Re-read all controls from `host.current()`. Call after any settings change, including a
/// language change (the window re-labels itself).
#[cfg(windows)]
pub fn refresh() {
    win::refresh();
}

/// Rebuild the open page from scratch (its rows changed shape, e.g. the
/// setup moved to its next step), scrolled to the top.
#[cfg(windows)]
pub fn rebuild() {
    win::rebuild_page();
}

/// Whether the window currently exists.
#[cfg(windows)]
pub fn is_open() -> bool {
    win::is_open()
}

/// The window's `HWND` as an integer, while open (e.g. to close it with `WM_CLOSE`).
#[cfg(windows)]
pub fn hwnd() -> Option<isize> {
    win::hwnd()
}
