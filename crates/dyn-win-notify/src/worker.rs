//! The `dyn-win-notify` thread: toasts and the social-tab scan, only while enabled and
//! active (the island shown, the display on). Disabled, the thread drops every listener and
//! UIA handle and blocks until re-enabled; inactive, it keeps them but blocks too.
//!
//! Nothing runs on a fast timer:
//! - Toasts come from `NotificationChanged` where Windows allows it (packaged). Unpackaged
//!   (the normal case) a write in the Action Center's database folder ([`Hints`]) triggers a
//!   read ~0.3 s later plus one follow-up; a fallback read backs off 1 s -> 30 s while nothing
//!   new turns up (1 s -> 10 s if the folder cannot be watched). Reading the Action Center
//!   writes that database itself (~40 writes during the ~0.5 s read, measured), so writes
//!   seen up to [`TOAST_SELF_WRITES`] after a read are ours and ignored, or every read would
//!   trigger the next. Worst case, a toast that lands in that window (or that the folder watch
//!   missed) shows up one fallback interval (<= 30 s) late.
//! - Browser tabs are scanned on a browser window title change ([`Hints`], debounced: >= 0.5 s
//!   after it and >= 5 s after the last scan) and otherwise every 60 s (8 s without the hint
//!   thread). A background tab's count that changes without any title change is seen at the
//!   next fallback scan.
//! - Back from inactive, the first toast read announces only a toast younger than 2 min.

use crate::hints::Hints;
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

/// Background browser tabs are read this often without a title change ...
const TAB_SCAN_FALLBACK: Duration = Duration::from_secs(60);
/// ... or this often when the hint thread could not start.
const TAB_SCAN_NO_HINTS: Duration = Duration::from_secs(8);
/// A title change is scanned this long after it (the title settles) ...
const TAB_HINT_DELAY: Duration = Duration::from_millis(500);
/// ... and never sooner than this after the last scan.
const TAB_SCAN_MIN_GAP: Duration = Duration::from_secs(5);
/// Toast reads without change events: the fallback back-off.
const TOAST_POLL_MIN: Duration = Duration::from_secs(1);
const TOAST_POLL_MAX: Duration = Duration::from_secs(30);
/// The fallback's ceiling when the Action Center folder cannot be watched.
const TOAST_POLL_MAX_UNWATCHED: Duration = Duration::from_secs(10);
/// A database write is read this long after it, then once more [`TOAST_HINT_FOLLOWUP`] later;
/// during a burst of writes, at most once per [`TOAST_HINT_MIN_GAP`].
const TOAST_HINT_DELAY: Duration = Duration::from_millis(300);
const TOAST_HINT_MIN_GAP: Duration = Duration::from_secs(2);
/// Database writes this soon after a read ended are the read's own (the hint thread re-arms
/// once a second, so it can report them up to ~1 s late).
const TOAST_SELF_WRITES: Duration = Duration::from_millis(2500);
const TOAST_HINT_FOLLOWUP: Duration = Duration::from_millis(1500);
/// Quiet re-check of a missing notification access.
const ACCESS_RECHECK_INTERVAL: Duration = Duration::from_secs(15);
/// Back from inactive: only a toast this young is announced.
const RESUME_MAX_AGE: Duration = Duration::from_secs(120);

pub(crate) enum Msg {
    Enable(bool),
    /// The island is shown and the display on ([`crate::set_active`]).
    Active(bool),
    /// `notifications.hide_system_banner`.
    HideBanners(bool),
    ToastChanged,
    /// The Action Center's database was written ([`Hints`]).
    ToastHint,
    /// A browser window's title changed ([`Hints`]).
    TabsHint,
    Stop,
}

/// Doubling wait, from `min` to `max`.
#[derive(Debug)]
pub(crate) struct Backoff {
    gap: Duration,
    min: Duration,
    max: Duration,
}

impl Backoff {
    pub fn new(min: Duration, max: Duration) -> Self {
        Self { gap: min, min, max }
    }

    /// Something happened: the shortest wait again.
    pub fn reset(&mut self) -> Duration {
        self.gap = self.min;
        self.gap
    }

    /// Nothing happened: the next, longer wait.
    pub fn grow(&mut self) -> Duration {
        self.gap = (self.gap * 2).min(self.max);
        self.gap
    }

    pub fn set_max(&mut self, max: Duration) {
        self.max = max;
        self.gap = self.gap.min(max);
    }
}

/// When to scan tabs after a title change at `now`: not before the title settles, not
/// sooner than the minimum gap after the last scan, and never later than already planned.
pub(crate) fn tab_scan_after_hint(now: Instant, last_scan: Option<Instant>, planned: Instant) -> Instant {
    let earliest = last_scan.map_or(now, |t| t + TAB_SCAN_MIN_GAP);
    (now + TAB_HINT_DELAY).max(earliest).min(planned)
}

/// When to read toasts after a database write at `now`: shortly after it, but during a burst
/// of writes not sooner than the minimum gap after the last read; never later than planned.
pub(crate) fn toast_read_after_hint(now: Instant, last_read: Option<Instant>, planned: Instant) -> Instant {
    let earliest = last_read.map_or(now, |t| t + TOAST_HINT_MIN_GAP);
    (now + TOAST_HINT_DELAY).max(earliest).min(planned)
}

/// A toast created at `created` (100 ns ticks since 1601, WinRT `DateTime`) is at most
/// `max_age` old at `now` (same unit). Unknown times (0) count as old.
pub(crate) fn is_recent(created: i64, now: i64, max_age: Duration) -> bool {
    created > 0 && now.saturating_sub(created) <= (max_age.as_nanos() / 100) as i64
}

/// Now, in WinRT `DateTime` ticks.
fn now_ticks() -> i64 {
    const UNIX_TO_1601_SECS: u128 = 11_644_473_600;
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    ((unix.as_nanos() / 100) + UNIX_TO_1601_SECS * 10_000_000) as i64
}

struct Worker {
    sink: EventSink,
    access: Arc<AtomicU8>,
    wake: Sender<Msg>,
    enabled: bool,
    /// Island shown and display on.
    active: bool,
    hints: Option<Hints>,
    /// The hints were started for this active spell (`hints` may still be `None`: failed).
    hints_tried: bool,
    toasts: Option<Toasts>,
    toasts_opened: bool,
    toast_dirty: bool,
    /// The next fallback read (no change events).
    toast_due: Instant,
    last_toast_read: Option<Instant>,
    toast_backoff: Backoff,
    /// A follow-up read is owed after a database write.
    toast_followup: bool,
    /// The next read is the first since the island came back: old toasts are not news.
    toast_resumed: bool,
    last_access_check: Instant,
    scanner: Option<UiaTabScanner>,
    scanner_tried: bool,
    wins: Vec<windows::Win32::Foundation::HWND>,
    browser_cache: HashMap<isize, bool>,
    tabs: TabTracker,
    last_tab_scan: Option<Instant>,
    tabs_due: Instant,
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
    let now = Instant::now();
    let mut w = Worker {
        sink,
        access,
        wake,
        enabled,
        active: crate::is_active(),
        hints: None,
        hints_tried: false,
        toasts: None,
        toasts_opened: false,
        toast_dirty: true,
        toast_due: now,
        last_toast_read: None,
        toast_backoff: Backoff::new(TOAST_POLL_MIN, TOAST_POLL_MAX_UNWATCHED),
        toast_followup: false,
        toast_resumed: false,
        last_access_check: now,
        scanner: None,
        scanner_tried: false,
        wins: Vec::with_capacity(4),
        browser_cache: HashMap::new(),
        tabs: TabTracker::default(),
        last_tab_scan: None,
        tabs_due: now,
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
            if !self.enabled || !self.active {
                if self.enabled {
                    self.pause();
                } else {
                    self.forget();
                }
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
            if !self.hints_tried {
                self.resume();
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
            Msg::Active(on) => self.active = on,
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
            // Our own read's writes: not news (and reading again would loop).
            Msg::ToastHint if self.last_toast_read.is_some_and(|t| t.elapsed() < TOAST_SELF_WRITES) => {}
            Msg::ToastHint => {
                self.toast_due = toast_read_after_hint(Instant::now(), self.last_toast_read, self.toast_due);
                self.toast_followup = true;
            }
            Msg::TabsHint => self.tabs_due = tab_scan_after_hint(Instant::now(), self.last_tab_scan, self.tabs_due),
            Msg::Stop => return true,
        }
        false
    }

    /// Inactive (island hidden, display off): no hints, no reads; Windows shows its own
    /// banners meanwhile. Listeners and what was seen are kept.
    fn pause(&mut self) {
        if self.hints_tried {
            self.hints = None;
            self.hints_tried = false;
            self.toast_resumed = self.toasts_opened;
            self.restore_banners();
        }
    }

    /// Enabled and active again (or for the first time): start the hints and read now.
    fn resume(&mut self) {
        self.hints_tried = true;
        self.hints = Hints::start(self.wake.clone());
        let watched = self.hints.as_ref().is_some_and(Hints::watching_toasts);
        self.toast_backoff.set_max(if watched { TOAST_POLL_MAX } else { TOAST_POLL_MAX_UNWATCHED });
        self.toast_backoff.reset();
        let now = Instant::now();
        self.toast_due = now;
        self.toast_dirty = true;
        self.tabs_due = now;
    }

    fn tab_interval(&self) -> Duration {
        if self.hints.is_some() {
            TAB_SCAN_FALLBACK
        } else {
            TAB_SCAN_NO_HINTS
        }
    }

    /// Drops listeners, UIA handles and everything remembered about notifications.
    fn forget(&mut self) {
        self.hints = None;
        self.hints_tried = false;
        self.toast_resumed = false;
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
            let now = Instant::now();
            if t.allowed() && (self.toast_dirty || (!t.has_events() && now >= self.toast_due)) {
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
                let mut fresh = t.poll(hiding.then_some(&mut self.toast_apps));
                if std::mem::take(&mut self.toast_resumed) {
                    fresh = fresh.filter(|f| is_recent(f.created, now_ticks(), RESUME_MAX_AGE));
                }
                // The next fallback read: soon after news or a database write, later and
                // later while nothing turns up.
                let gap = if fresh.is_some() {
                    self.toast_backoff.reset()
                } else if std::mem::take(&mut self.toast_followup) {
                    TOAST_HINT_FOLLOWUP
                } else {
                    self.toast_backoff.grow()
                };
                let read_at = Instant::now();
                self.last_toast_read = Some(read_at);
                self.toast_due = read_at + gap;
                let mut popped = Vec::new();
                for app in self.toast_apps.drain(..) {
                    if self.hider.hide(&app) {
                        popped.push(app);
                    }
                }
                // An app met for the first time: Windows has already shown this toast as its
                // own banner (its banner is off from now on), so the island does not repeat it.
                // Unless Windows holds banners back for a full-screen app or presentation: then
                // it showed none, and the island must. Held for quiet time: the island holds it too.
                let state = if fresh.is_some() { banner_state() } else { WinBanners::Shown };
                let windows_pops_up = !popped.is_empty() && state == WinBanners::Shown;
                banner = fresh
                    .filter(|f| state != WinBanners::HeldQuiet && !island_skips(&f.aumid, &popped, windows_pops_up))
                    .map(|f| toast_banner(f, &mut self.next_id));
            }
        }
        // Toasts unreadable (access denied, no listener): the island cannot replace Windows' banners.
        if !self.toasts.as_ref().is_some_and(Toasts::allowed) {
            self.restore_banners();
        }
        if Instant::now() >= self.tabs_due {
            let now = Instant::now();
            self.last_tab_scan = Some(now);
            self.tabs_due = now + self.tab_interval();
            collect_browser_windows(&mut self.wins, &mut self.browser_cache);
            if !self.wins.is_empty() && !self.scanner_tried {
                self.scanner_tried = true;
                self.scanner = UiaTabScanner::new();
            }
            let found = scan_all_social_tabs(&self.wins, self.scanner.as_mut());
            if let Some(tab) = self.tabs.observe(found) {
                // One banner per tick; a toast wins. Quiet time holds it like a toast.
                if banner.is_none() && banner_state() != WinBanners::HeldQuiet {
                    banner = Some(tab_banner(tab, &mut self.next_id));
                }
            }
        }
        if let Some(b) = banner {
            (self.sink)(Event::Notification(b));
        }
    }

    fn next_wait(&self) -> Duration {
        let mut due = self.tabs_due;
        match &self.toasts {
            Some(t) if t.allowed() && !t.has_events() => due = due.min(self.toast_due),
            Some(t) if !t.allowed() => due = due.min(self.last_access_check + ACCESS_RECHECK_INTERVAL),
            _ => {}
        }
        due.saturating_duration_since(Instant::now()).max(Duration::from_millis(50))
    }
}

/// The island leaves out a toast whose app's own banner was still on when it arrived, when
/// Windows was showing banners at all.
fn island_skips(aumid: &str, popped: &[String], windows_pops_up: bool) -> bool {
    windows_pops_up && !aumid.is_empty() && popped.iter().any(|a| a.eq_ignore_ascii_case(aumid))
}

/// What Windows does with notification banners now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WinBanners {
    /// Windows shows them.
    Shown,
    /// Held for a full-screen app, presentation mode, a busy app, a locked screen (or unknown):
    /// Windows showed none, so the island shows the toast.
    HeldBusy,
    /// Held because the user asked for quiet (`QUNS_QUIET_TIME`; Do Not Disturb, where Windows
    /// reports it here): the island holds the toast too and never breaks through.
    HeldQuiet,
}

/// `SHQueryUserNotificationState`'s value (`None`: the call failed) as a [`WinBanners`].
fn classify_quns(quns: Option<i32>) -> WinBanners {
    use windows::Win32::UI::Shell::{QUNS_ACCEPTS_NOTIFICATIONS, QUNS_QUIET_TIME};
    match quns {
        Some(v) if v == QUNS_ACCEPTS_NOTIFICATIONS.0 => WinBanners::Shown,
        Some(v) if v == QUNS_QUIET_TIME.0 => WinBanners::HeldQuiet,
        _ => WinBanners::HeldBusy,
    }
}

/// Windows' banner state now (asked once per new banner, never on a timer). With
/// `DYN_DEBUG` set, logs the raw value when it changes (the Do Not Disturb hand check).
fn banner_state() -> WinBanners {
    use std::sync::atomic::{AtomicI32, Ordering};
    use windows::Win32::UI::Shell::SHQueryUserNotificationState;
    static LAST: AtomicI32 = AtomicI32::new(i32::MIN);
    let quns = unsafe { SHQueryUserNotificationState() }.ok().map(|s| s.0);
    let raw = quns.unwrap_or(-1);
    if LAST.swap(raw, Ordering::Relaxed) != raw && std::env::var_os("DYN_DEBUG").is_some() {
        eprintln!("[notify] SHQueryUserNotificationState = {raw} ({:?})", classify_quns(quns));
    }
    classify_quns(quns)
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
    use super::*;

    #[test]
    fn toast_fallback_backs_off_and_resets_on_news() {
        let mut b = Backoff::new(TOAST_POLL_MIN, TOAST_POLL_MAX);
        let waits: Vec<u64> = (0..8).map(|_| b.grow().as_secs()).collect();
        assert_eq!(waits, [2, 4, 8, 16, 30, 30, 30, 30]);
        assert_eq!(b.reset(), TOAST_POLL_MIN);
        b.set_max(TOAST_POLL_MAX_UNWATCHED);
        assert_eq!((0..5).map(|_| b.grow().as_secs()).last(), Some(10));
    }

    #[test]
    fn a_title_change_scans_soon_but_not_too_often() {
        let t0 = Instant::now();
        let planned = t0 + TAB_SCAN_FALLBACK;
        // Never scanned: after the settle delay.
        assert_eq!(tab_scan_after_hint(t0, None, planned), t0 + TAB_HINT_DELAY);
        // Just scanned: not before the minimum gap.
        assert_eq!(tab_scan_after_hint(t0, Some(t0), planned), t0 + TAB_SCAN_MIN_GAP);
        // Long ago: after the settle delay.
        let later = t0 + Duration::from_secs(30);
        assert_eq!(tab_scan_after_hint(later, Some(t0), t0 + TAB_SCAN_FALLBACK), later + TAB_HINT_DELAY);
        // Never later than already planned.
        assert_eq!(tab_scan_after_hint(t0, Some(t0), t0 + Duration::from_secs(1)), t0 + Duration::from_secs(1));
    }

    #[test]
    fn a_burst_of_database_writes_reads_every_two_seconds_at_most() {
        let t0 = Instant::now();
        let planned = t0 + TOAST_POLL_MAX;
        assert_eq!(toast_read_after_hint(t0, None, planned), t0 + TOAST_HINT_DELAY);
        assert_eq!(toast_read_after_hint(t0, Some(t0), planned), t0 + TOAST_HINT_MIN_GAP);
        assert_eq!(toast_read_after_hint(t0, Some(t0), t0 + Duration::from_millis(1)), t0 + Duration::from_millis(1));
    }

    #[test]
    fn only_young_toasts_count_after_a_pause() {
        let now = now_ticks();
        let sec = 10_000_000i64;
        assert!(is_recent(now - 5 * sec, now, RESUME_MAX_AGE));
        assert!(!is_recent(now - 3600 * sec, now, RESUME_MAX_AGE));
        assert!(!is_recent(0, now, RESUME_MAX_AGE), "unknown time");
        // 2026 is about 1.34e17 ticks after 1601.
        assert!(now > 130_000_000_000_000_000 && now < 140_000_000_000_000_000, "{now}");
    }

    #[test]
    fn quiet_time_holds_and_full_screen_shows_on_the_island() {
        assert_eq!(classify_quns(Some(5)), WinBanners::Shown, "QUNS_ACCEPTS_NOTIFICATIONS");
        assert_eq!(classify_quns(Some(6)), WinBanners::HeldQuiet, "QUNS_QUIET_TIME");
        for v in [1, 2, 3, 4, 7] {
            assert_eq!(classify_quns(Some(v)), WinBanners::HeldBusy, "QUNS {v}: busy / full screen / presentation");
        }
        assert_eq!(classify_quns(None), WinBanners::HeldBusy, "unknown: as before");
    }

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
