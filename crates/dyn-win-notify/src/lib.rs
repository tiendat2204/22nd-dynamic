#![cfg(windows)]
//! Notification banners for 22nd Dynamic on Windows, published as
//! [`dyn_core::Event::Notification`]:
//!
//! - **Toasts** from the Action Center through `UserNotificationListener`. The user must
//!   allow notification access (Settings > Privacy > Notifications); the first enable asks,
//!   [`NotificationMonitor::access`] reports the answer, and a denied access is re-checked
//!   quietly every 15 s while enabled. Changes arrive as events where Windows allows it,
//!   else a write in the Action Center's database folder triggers a read, with a backed-off
//!   fallback read (1 s -> 30 s).
//! - **Social tabs**: browser windows and background tabs titled like `"(3) Instagram"`
//!   (Threads, Instagram, Messenger, Facebook, Zalo, Discord, WhatsApp, Telegram), read
//!   through UI Automation when a browser window's title changes, else every 60 s. A banner
//!   fires when a count goes up, a tab appears, or its title changes to more than the bare
//!   brand.
//!
//! Everything runs on one thread (`dyn-win-notify`, plus `dyn-win-notify-hints` for the
//! wake-ups) and only while enabled and active ([`set_active`]: the island shown, the
//! display on); otherwise it blocks in the kernel (disabled, it also drops every listener and
//! UIA handle). Existing toasts and unread tabs are never announced: the first pass after
//! enabling only seeds.

mod activate;
mod banners;
mod clipboard;
mod hints;
mod otp;
mod tabs;
mod text;
mod toast;
mod track;
mod worker;

pub use activate::activate_notification_target;
pub use banners::{banner_guard, restore_system_banners, GUARD_FLAG as BANNER_GUARD_FLAG};
pub use clipboard::copy_to_clipboard;
pub use otp::find_otp;

/// Lowercase exe name of the foreground window's process (`windowsterminal.exe`):
/// "is the terminal that ran a command in front?".
pub fn foreground_exe() -> Option<String> {
    let hwnd = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    tabs::window_exe_name(hwnd)
}

use dyn_core::{Banner, EventSink};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use worker::Msg;

/// Whether toasts can be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ToastAccess {
    /// Not asked yet (notifications never enabled), or the user hasn't decided.
    Unknown = 0,
    Allowed = 1,
    /// The user (or policy) refused notification access; social tabs still work.
    Denied = 2,
    /// The listener API is missing (old Windows, or Windows refused it).
    Unavailable = 3,
}

impl ToastAccess {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Allowed,
            2 => Self::Denied,
            3 => Self::Unavailable,
            _ => Self::Unknown,
        }
    }
}

static ACTIVE: AtomicBool = AtomicBool::new(true);
/// The running monitor's worker, for [`set_active`].
static WORKER: Mutex<Option<Sender<Msg>>> = Mutex::new(None);

/// The island is on screen and the display on (`true`, the default) or not: inactive, the
/// monitor reads nothing (no toast reads, no tab scans, no hint thread) and Windows shows its
/// own banners. Back to active, a toast that came meanwhile is announced only if it is
/// younger than 2 minutes. May be called before or after [`NotificationMonitor::start`].
pub fn set_active(active: bool) {
    if ACTIVE.swap(active, Ordering::Relaxed) != active {
        if let Some(tx) = WORKER.lock().ok().and_then(|g| g.clone()) {
            let _ = tx.send(Msg::Active(active));
        }
    }
}

pub(crate) fn is_active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Owns the worker thread. Dropping it unsubscribes everything and joins the thread.
pub struct NotificationMonitor {
    tx: Sender<Msg>,
    access: Arc<AtomicU8>,
    worker: Option<JoinHandle<()>>,
}

impl NotificationMonitor {
    /// Starts the monitor; with `enabled` false nothing is read until [`Self::set_enabled`].
    ///
    /// # Panics
    /// If the OS refuses to create the thread.
    pub fn start(sink: EventSink, enabled: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let access = Arc::new(AtomicU8::new(ToastAccess::Unknown as u8));
        let (wake, a) = (tx.clone(), access.clone());
        if let Ok(mut g) = WORKER.lock() {
            *g = Some(tx.clone());
        }
        let worker = std::thread::Builder::new()
            .name("dyn-win-notify".into())
            .spawn(move || worker::run(rx, wake, sink, enabled, a))
            .expect("spawn dyn-win-notify");
        Self { tx, access, worker: Some(worker) }
    }

    /// Turns notification banners on or off. Off drops all state; on seeds again, so
    /// nothing already there is announced.
    pub fn set_enabled(&self, on: bool) {
        let _ = self.tx.send(Msg::Enable(on));
    }

    /// `notifications.hide_system_banner`: turn Windows' own banner off for every app whose
    /// toasts the island shows (only while notifications are on and readable), recording each
    /// previous value; `false` puts them all back. Call once after [`Self::start`] with the
    /// saved setting and on every change. Dropping the monitor (quit) restores them too.
    /// Hiding starts a guard process (this exe with `--banner-guard <pid>`, which the host must
    /// answer with [`banner_guard`] before anything else) that restores them if this process
    /// dies; without it nothing is hidden.
    pub fn set_hide_system_banners(&self, hide: bool) {
        let _ = self.tx.send(Msg::HideBanners(hide));
    }

    /// Notification access for toasts, as last seen by the worker.
    pub fn access(&self) -> ToastAccess {
        ToastAccess::from_u8(self.access.load(Ordering::Relaxed))
    }

    /// Brings the banner's source window (and browser tab) to the front, on a helper thread.
    pub fn activate(&self, banner: &Banner) {
        activate_notification_target(&banner.target);
    }
}

impl Drop for NotificationMonitor {
    fn drop(&mut self) {
        if let Ok(mut g) = WORKER.lock() {
            *g = None;
        }
        let _ = self.tx.send(Msg::Stop);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// Disabled, the monitor asks for nothing and reads nothing; toggling and drop are prompt.
    #[test]
    fn disabled_monitor_is_silent_and_stops_promptly() {
        let events: Arc<Mutex<Vec<dyn_core::Event>>> = Arc::default();
        let e = events.clone();
        let mon = NotificationMonitor::start(Arc::new(move |ev| e.lock().unwrap().push(ev)), false);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(mon.access(), ToastAccess::Unknown, "access must not be requested while disabled");
        mon.set_enabled(false);
        std::thread::sleep(Duration::from_millis(100));
        assert!(events.lock().unwrap().is_empty());
        let stop = Instant::now();
        drop(mon);
        assert!(stop.elapsed() < Duration::from_secs(1), "drop took {:?}", stop.elapsed());
    }

    /// Live, read-only: prints the social tabs the scanner sees right now and the toast
    /// access status. `cargo test -p dyn-win-notify -- --ignored --nocapture live_`
    #[test]
    #[ignore = "reads the user's browser tabs and notification access"]
    fn live_scan_prints_social_tabs_and_access() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut wins = Vec::new();
        tabs::collect_browser_windows(&mut wins, &mut Default::default());
        println!("browser windows: {}", wins.len());
        let mut scanner = tabs::UiaTabScanner::new();
        println!("uia scanner: {}", scanner.is_some());
        let t = Instant::now();
        let found = tabs::scan_all_social_tabs(&wins, scanner.as_mut());
        println!("scan took {:?}", t.elapsed());
        for f in &found {
            println!("  {f:?}");
        }
        if let Some(s) = &scanner {
            for &w in &wins {
                println!("  window {:#x} tabs: {:?}", w.0 as isize, s.debug_tab_names(w));
            }
        }
        let access = AtomicU8::new(0);
        let (tx, _rx) = mpsc::channel::<()>();
        let toasts = toast::Toasts::open(tx, || (), &access);
        println!(
            "toast access: {:?}, change events: {:?}",
            ToastAccess::from_u8(access.load(Ordering::Relaxed)),
            toasts.as_ref().map(|t| t.has_events())
        );
        if let Some(mut t) = toasts.filter(|t| t.allowed()) {
            println!("first pass (seeds): {:?}", t.poll(None).map(|f| f.app));
        }
    }
}
