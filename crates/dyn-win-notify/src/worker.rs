//! The `dyn-win-notify` thread: toasts (event-driven, polled only where Windows refuses
//! the change event) and the social-tab scan, both only while enabled. Disabled, the
//! thread drops every listener and UIA handle and blocks until re-enabled.

use crate::tabs::{collect_browser_windows, scan_all_social_tabs, UiaTabScanner};
use crate::banners::{default_state_file, BannerHider, Guard, Guarded, SETTINGS};
use crate::otp::find_otp;
use crate::text::classify_brand;
use crate::toast::{FreshToast, Toasts};
use crate::track::{TabTracker, TabUnread};
use dyn_core::{Banner, BannerTarget, Event, EventSink};
use std::collections::HashMap;
use std::sync::atomic::AtomicU8;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

/// Background browser tabs are read this often.
const TAB_SCAN_INTERVAL: Duration = Duration::from_secs(8);
/// Toast polling when Windows gives no change events.
const TOAST_POLL_INTERVAL: Duration = Duration::from_secs(1);
/// Quiet re-check of a missing notification access.
const ACCESS_RECHECK_INTERVAL: Duration = Duration::from_secs(15);

pub(crate) enum Msg {
    Enable(bool),
    /// `notifications.hide_system_banner`.
    HideBanners(bool),
    ToastChanged,
    Stop,
}

struct Worker {
    sink: EventSink,
    access: Arc<AtomicU8>,
    wake: Sender<Msg>,
    enabled: bool,
    toasts: Option<Toasts>,
    toasts_opened: bool,
    toast_dirty: bool,
    last_access_check: Instant,
    scanner: Option<UiaTabScanner>,
    scanner_tried: bool,
    wins: Vec<windows::Win32::Foundation::HWND>,
    browser_cache: HashMap<isize, bool>,
    tabs: TabTracker,
    last_tab_scan: Option<Instant>,
    next_id: u64,
    /// Windows' own banners: `None` until the host says, then the option's value.
    hide_banners: Option<bool>,
    hider: BannerHider,
    /// The guard process that restores the banners if this process ends uncleanly.
    guard: Guard,
    /// App ids of the toasts in the last pass, while hiding.
    toast_apps: Vec<String>,
}

pub(crate) fn run(rx: Receiver<Msg>, wake: Sender<Msg>, sink: EventSink, enabled: bool, access: Arc<AtomicU8>) {
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let mut w = Worker {
        sink,
        access,
        wake,
        enabled,
        toasts: None,
        toasts_opened: false,
        toast_dirty: true,
        last_access_check: Instant::now(),
        scanner: None,
        scanner_tried: false,
        wins: Vec::with_capacity(4),
        browser_cache: HashMap::new(),
        tabs: TabTracker::default(),
        last_tab_scan: None,
        next_id: 0,
        hide_banners: None,
        hider: BannerHider::load(SETTINGS, default_state_file()),
        guard: Guard::default(),
        toast_apps: Vec::new(),
    };
    // Banners a previous run left hidden (it ended without restoring, and its guard did not
    // either) come back first; with the option on they are hidden again, guarded, below.
    if w.hider.left_hidden() {
        w.hider.restore_all();
    }
    w.run(rx);
    // Quitting (or the monitor dropped): Windows' banners come back, then the guard goes.
    w.restore_banners();
    // COM objects must go before COM does.
    drop(w);
    if com {
        unsafe { CoUninitialize() };
    }
}

impl Worker {
    fn run(&mut self, rx: Receiver<Msg>) {
        loop {
            if !self.enabled {
                self.forget();
                // Blocks in the kernel: no wakeups while disabled.
                match rx.recv() {
                    Ok(m) => {
                        if self.apply(m) {
                            return;
                        }
                    }
                    Err(_) => return,
                }
                continue;
            }
            self.tick();
            match rx.recv_timeout(self.next_wait()) {
                Ok(m) => {
                    if self.apply(m) {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while let Ok(m) = rx.try_recv() {
                if self.apply(m) {
                    return;
                }
            }
        }
    }

    /// True = stop.
    fn apply(&mut self, m: Msg) -> bool {
        match m {
            Msg::Enable(on) => self.enabled = on,
            Msg::HideBanners(on) if self.hide_banners != Some(on) => {
                self.hide_banners = Some(on);
                // A toggle lets a guard that gave up be tried again.
                self.guard.reset();
                if on {
                    // One pass to see which apps are in the Action Center now.
                    self.toast_dirty = true;
                } else {
                    self.restore_banners();
                }
            }
            Msg::HideBanners(_) => {}
            Msg::ToastChanged => self.toast_dirty = true,
            Msg::Stop => return true,
        }
        false
    }

    /// Drops listeners, UIA handles and everything remembered about notifications.
    fn forget(&mut self) {
        self.toasts = None;
        self.toasts_opened = false;
        self.toast_dirty = true;
        self.scanner = None;
        self.scanner_tried = false;
        self.browser_cache.clear();
        self.tabs.reset();
        self.last_tab_scan = None;
        // Banners off: the island shows no toasts, so Windows must.
        self.restore_banners();
    }

    /// Every hidden banner back; the guard is no longer needed.
    fn restore_banners(&mut self) {
        self.hider.restore_all();
        self.guard.stop();
    }

    fn tick(&mut self) {
        if !self.toasts_opened {
            self.toasts_opened = true;
            self.last_access_check = Instant::now();
            self.toasts = Toasts::open(self.wake.clone(), || Msg::ToastChanged, &self.access);
        }
        let mut banner = None;
        if let Some(t) = self.toasts.as_mut() {
            if !t.allowed() && self.last_access_check.elapsed() >= ACCESS_RECHECK_INTERVAL {
                self.last_access_check = Instant::now();
                if t.recheck_access(&self.access) {
                    self.toast_dirty = true;
                }
            }
            if t.allowed() && (self.toast_dirty || !t.has_events()) {
                self.toast_dirty = false;
                // Nothing is hidden without a guard to put it back if this process dies.
                let hiding = self.hide_banners == Some(true)
                    && match self.guard.ensure() {
                        Guarded::Up => true,
                        Guarded::Fresh => {
                            // An earlier guard that ended put the banners back: start over.
                            self.hider.restore_all();
                            true
                        }
                        Guarded::Down => {
                            self.hider.restore_all();
                            false
                        }
                    };
                if hiding {
                    // Apps hidden in earlier runs: before their toasts, not after the first.
                    self.hider.hide_known();
                }
                let fresh = t.poll(hiding.then_some(&mut self.toast_apps));
                let mut popped = Vec::new();
                for app in self.toast_apps.drain(..) {
                    if self.hider.hide(&app) {
                        popped.push(app);
                    }
                }
                // An app met for the first time: Windows has already shown this toast as its
                // own banner (its banner is off from now on), so the island does not repeat it.
                // Unless Windows holds banners back (Focus Assist / Do Not Disturb, a full-screen
                // app, presentation): then it showed none, and the island must.
                let windows_pops_up = !popped.is_empty() && windows_shows_banners();
                banner = fresh
                    .filter(|f| !island_skips(&f.aumid, &popped, windows_pops_up))
                    .map(|f| toast_banner(f, &mut self.next_id));
            }
        }
        // Toasts unreadable (access denied, no listener): the island cannot replace Windows' banners.
        if !self.toasts.as_ref().is_some_and(Toasts::allowed) {
            self.restore_banners();
        }
        if self.last_tab_scan.is_none_or(|t| t.elapsed() >= TAB_SCAN_INTERVAL) {
            self.last_tab_scan = Some(Instant::now());
            collect_browser_windows(&mut self.wins, &mut self.browser_cache);
            if !self.wins.is_empty() && !self.scanner_tried {
                self.scanner_tried = true;
                self.scanner = UiaTabScanner::new();
            }
            let found = scan_all_social_tabs(&self.wins, self.scanner.as_mut());
            if let Some(tab) = self.tabs.observe(found) {
                // One banner per tick; a toast wins.
                if banner.is_none() {
                    banner = Some(tab_banner(tab, &mut self.next_id));
                }
            }
        }
        if let Some(b) = banner {
            (self.sink)(Event::Notification(b));
        }
    }

    fn next_wait(&self) -> Duration {
        let to_scan = self
            .last_tab_scan
            .map_or(Duration::ZERO, |t| TAB_SCAN_INTERVAL.saturating_sub(t.elapsed()))
            .max(Duration::from_millis(200));
        match &self.toasts {
            Some(t) if t.allowed() && !t.has_events() => to_scan.min(TOAST_POLL_INTERVAL),
            _ => to_scan,
        }
    }
}

/// The island leaves out a toast whose app's own banner was still on when it arrived, when
/// Windows was showing banners at all.
fn island_skips(aumid: &str, popped: &[String], windows_pops_up: bool) -> bool {
    windows_pops_up && !aumid.is_empty() && popped.iter().any(|a| a.eq_ignore_ascii_case(aumid))
}

/// Windows shows notification banners now (not Focus Assist / Do Not Disturb, full screen,
/// presentation mode, or the quiet time after sign-in). Unknown counts as not.
fn windows_shows_banners() -> bool {
    use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_ACCEPTS_NOTIFICATIONS};
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_ACCEPTS_NOTIFICATIONS)
}

fn next(id: &mut u64) -> u64 {
    *id = id.wrapping_add(1).max(1);
    *id
}

fn toast_banner(t: FreshToast, id: &mut u64) -> Banner {
    let style = classify_brand(&t.app, &t.title, &t.body);
    // A browser toast shown as its site's brand: the browser's logo would mislead.
    let rebranded = style.brand.is_some_and(|b| !t.app.to_lowercase().contains(&b.to_lowercase()));
    let app = style.brand.map_or(t.app, str::to_string);
    let otp = find_otp(&format!("{}\n{}", t.title, t.body));
    Banner {
        otp,
        join: None,
        update: false,
        id: next(id),
        target: BannerTarget { window: 0, hint: app.clone() },
        app,
        title: t.title,
        body: t.body,
        icon: if rebranded { None } else { t.icon },
        accent: style.accent,
        badge: style.badge,
        unread: 0,
    }
}

fn tab_banner(t: TabUnread, id: &mut u64) -> Banner {
    let style = classify_brand(t.brand, &t.title, "");
    Banner {
        id: next(id),
        app: t.brand.to_string(),
        title: t.title,
        body: String::new(),
        icon: None,
        accent: style.accent,
        badge: style.badge,
        unread: t.count,
        target: BannerTarget { window: t.window, hint: t.brand.to_string() },
        otp: None,
        join: None,
        update: false,
    }
}

#[cfg(test)]
mod tests {
    use super::island_skips;

    #[test]
    fn only_a_toast_windows_already_popped_up_is_skipped() {
        let popped = vec!["Slack.Desktop".to_string()];
        assert!(island_skips("slack.desktop", &popped, true));
        assert!(!island_skips("Teams", &popped, true));
        assert!(!island_skips("", &popped, true), "no app id: shown");
        assert!(!island_skips("Slack.Desktop", &[], true));
        assert!(!island_skips("Slack.Desktop", &popped, false), "Focus Assist / full screen: Windows showed none");
    }
}
