//! "Replace Windows volume flyout" (`system.replace_windows_osd`, opt-in): while the island
//! shows its own HUD, Windows' volume / brightness flyout is kept fully transparent and
//! click-through. Explorer still shows it; nothing of it is visible.
//!
//! It must never stay hidden after the app. Each window changed carries a property ([`PROP`])
//! holding its original extended style, and every window with that property is put back: when
//! the option goes off, when the monitor is dropped (quit), and from a guard process, the app's
//! own exe started with `--osd-guard <pid>`, which waits for the app to end in any way (crash,
//! Task Manager) and restores. Without a running guard nothing is hidden.
//!
//! Only flyout hosts that are visible right after a volume or brightness change are touched, in
//! a short burst of scans, so other small Explorer windows of the same class are left alone
//! unless they happen to show at that moment. No timer runs otherwise.
//!
//! A volume key at 0 % / 100 % changes nothing, so it never starts a burst; while hiding,
//! [`crate::volkeys`] swallows such a press before Windows sees it and shows the island's HUD.

use crate::volkeys::VolumeKeys;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, COLORREF, HANDLE, HWND, LPARAM, RECT, TRUE};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GetPropW, GetShellWindow, GetSystemMetrics, GetWindowLongW, GetWindowRect,
    GetWindowThreadProcessId, IsWindowVisible, RemovePropW, SetLayeredWindowAttributes, SetPropW, SetWindowLongW,
    GWL_EXSTYLE, LWA_ALPHA, SM_CXSCREEN, SM_CYSCREEN, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
};

/// The window property that marks a hidden flyout and holds its original extended style.
pub const PROP: PCWSTR = w!("22ndDynamicHiddenOsd");
/// Set above the 32-bit style, so a stored style of 0 is still a property.
const MARK: usize = 1 << 32;
/// The flyout appears with the change or shortly after; scans run every `SCAN` until
/// `BURST` after the last change.
const SCAN: Duration = Duration::from_millis(100);
const BURST: Duration = Duration::from_millis(800);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// The command-line flag the host app must answer with [`osd_guard`].
pub const GUARD_FLAG: &str = "--osd-guard";

// ---------------------------------------------------------------- state machine (pure)

/// What the caller does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Nothing,
    /// Start the guard process, then report with [`Osd::guard_started`].
    SpawnGuard,
    /// Put every hidden flyout back; stop the guard process too when `stop_guard`.
    Restore { stop_guard: bool },
    /// Start a burst thread that calls [`Osd::tick`] every `SCAN`.
    StartBurst,
    /// Hide the visible flyouts now.
    Scan,
    /// The burst thread ends.
    EndBurst,
}

/// The option, the guard and the scan burst. Pure: times come in, steps go out.
#[derive(Debug, Default)]
pub(crate) struct Osd {
    enabled: bool,
    guard: bool,
    bursting: bool,
    last_change: Option<Instant>,
}

impl Osd {
    /// Flyouts are hidden only with the option on and a guard running.
    pub fn hiding(&self) -> bool {
        self.enabled && self.guard
    }

    pub fn set(&mut self, on: bool) -> Step {
        if on {
            self.enabled = true;
            if self.guard {
                Step::Nothing
            } else {
                Step::SpawnGuard
            }
        } else if !self.enabled && !self.guard {
            Step::Nothing
        } else {
            let was = std::mem::take(&mut self.guard);
            self.enabled = false;
            Step::Restore { stop_guard: was }
        }
    }

    /// Without a guard nothing is hidden (the option stays on; the next `set(true)` tries again).
    pub fn guard_started(&mut self, ok: bool) {
        self.guard = ok && self.enabled;
    }

    /// A volume or brightness change at `now`; `guard_alive` as the process reports it.
    pub fn change(&mut self, now: Instant, guard_alive: bool) -> Step {
        if !self.hiding() {
            return Step::Nothing;
        }
        if !guard_alive {
            // A guard that died (ended from Task Manager) can no longer clean up: stop hiding.
            self.guard = false;
            return Step::Restore { stop_guard: false };
        }
        self.last_change = Some(now);
        if self.bursting {
            return Step::Nothing;
        }
        self.bursting = true;
        Step::StartBurst
    }

    /// One beat of the burst thread.
    pub fn tick(&mut self, now: Instant) -> Step {
        let quiet = self.last_change.is_none_or(|t| now.saturating_duration_since(t) >= BURST);
        if !self.bursting || !self.hiding() || quiet {
            self.bursting = false;
            return Step::EndBurst;
        }
        Step::Scan
    }
}

// ---------------------------------------------------------------- process-wide state

struct Shared {
    osd: Osd,
    guard: Option<Child>,
    /// The volume-key hook, only while hiding.
    keys: Option<VolumeKeys>,
}

static SHARED: Mutex<Shared> =
    Mutex::new(Shared { osd: Osd { enabled: false, guard: false, bursting: false, last_change: None }, guard: None, keys: None });

fn shared() -> std::sync::MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Turns hiding on (starting the guard first) or off (restoring every flyout and stopping the
/// guard). Cheap when nothing changes.
pub fn set_replace_windows_osd(on: bool) {
    let mut s = shared();
    let step = s.osd.set(on);
    run(&mut s, step);
}

/// A volume or brightness change made by someone else: the flyout is showing or about to.
pub(crate) fn after_change() {
    let mut s = shared();
    if !s.osd.hiding() {
        return;
    }
    let alive = s.guard.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
    let step = s.osd.change(Instant::now(), alive);
    run(&mut s, step);
}

fn run(s: &mut Shared, step: Step) {
    match step {
        Step::Nothing | Step::Scan | Step::EndBurst => {}
        Step::SpawnGuard => {
            // Leftovers of a run whose guard did not get to clean up.
            restore();
            let child = spawn_guard().inspect_err(|e| eprintln!("osd: guard failed, the flyout stays: {e}")).ok();
            s.osd.guard_started(child.is_some());
            s.guard = child;
            if s.osd.hiding() && s.keys.is_none() {
                s.keys = VolumeKeys::start();
            }
        }
        Step::Restore { .. } => {
            // Keys first: no press is swallowed once the flyout may show again.
            s.keys = None;
            restore();
            // A guard that is still running is stopped; a dead one is reaped.
            if let Some(mut child) = s.guard.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        Step::StartBurst => {
            let spawned = thread::Builder::new().name("dyn-osd-burst".into()).spawn(|| loop {
                {
                    let mut s = shared();
                    match s.osd.tick(Instant::now()) {
                        Step::Scan => suppress(),
                        _ => break,
                    }
                }
                thread::sleep(SCAN);
            });
            if spawned.is_err() {
                s.osd.tick(Instant::now() + BURST);
            }
        }
    }
}

fn spawn_guard() -> std::io::Result<Child> {
    Command::new(std::env::current_exe()?)
        .arg(GUARD_FLAG)
        .arg(std::process::id().to_string())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
}

/// The guard process (the host's `main` on `--osd-guard <pid>`): waits for that process to
/// end, however it ends, then restores. A pid it cannot open restores at once. Returns the
/// exit code.
pub fn osd_guard(pid: &str) -> i32 {
    if let Ok(pid) = pid.parse::<u32>() {
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                WaitForSingleObject(process, INFINITE);
                let _ = CloseHandle(process);
            }
        }
    }
    restore();
    0
}

// ---------------------------------------------------------------- windows

fn suppress() {
    for hwnd in unsafe { flyouts() } {
        unsafe {
            let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let saved = GetPropW(hwnd, PROP);
            let original = if saved.is_invalid() {
                // Layered by Explorer itself: its own transparency is not ours to change.
                if style & WS_EX_LAYERED.0 != 0 {
                    continue;
                }
                // Not marked, not touched: a window we could not find again is never hidden.
                if SetPropW(hwnd, PROP, Some(HANDLE((MARK | style as usize) as _))).is_err() {
                    continue;
                }
                style
            } else {
                saved.0 as usize as u32
            };
            // Explorer may reset the style when it shows the flyout again; applying it twice is harmless.
            SetWindowLongW(hwnd, GWL_EXSTYLE, (original | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as i32);
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
        }
    }
}

/// Puts back every window hidden by any run of the app, found by its property; safe to call
/// any time, also from another process.
pub fn restore_windows_osd() {
    let _s = shared();
    restore();
}

fn restore() {
    unsafe {
        // The flyouts live in a shell z-order band that EnumWindows does not list;
        // FindWindowExW, which `flyouts` uses to hide them, does find them.
        for class in FLYOUT_CLASSES {
            let mut after = None;
            while let Ok(hwnd) = FindWindowExW(None, after, class, PCWSTR::null()) {
                after = Some(hwnd);
                let _ = restore_one(hwnd, LPARAM(0));
            }
        }
        let _ = EnumWindows(Some(restore_one), LPARAM(0));
    }
}

/// The window classes `flyouts` hides and `restore` looks through.
pub const FLYOUT_CLASSES: [PCWSTR; 2] = [w!("XamlExplorerHostIslandWindow"), w!("NativeHWNDHost")];

unsafe extern "system" fn restore_one(hwnd: HWND, _: LPARAM) -> BOOL {
    unsafe { restore_window(hwnd) };
    TRUE
}

/// Puts one marked window back (does nothing to an unmarked one).
///
/// # Safety
/// `hwnd` may be any window handle (an invalid one is ignored by Windows).
pub unsafe fn restore_window(hwnd: HWND) {
    unsafe {
        let saved = GetPropW(hwnd, PROP);
        if !saved.is_invalid() {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            SetWindowLongW(hwnd, GWL_EXSTYLE, saved.0 as usize as u32 as i32);
            let _ = RemovePropW(hwnd, PROP);
        }
    }
}

/// Visible flyout hosts of Explorer: on Windows 11 a small non-activating
/// `XamlExplorerHostIslandWindow` (the same class also hosts full-screen surfaces such as Task
/// View, which the size leaves out); on Windows 10 the `NativeHWNDHost` with a `DirectUIHWND`.
unsafe fn flyouts() -> Vec<HWND> {
    let mut found = Vec::new();
    unsafe {
        // Explorer's process from its desktop window, not the taskbar: a taskbar replacement
        // may register its own Shell_TrayWnd.
        let shell = GetShellWindow();
        if shell.is_invalid() {
            return found;
        }
        let mut explorer = 0;
        GetWindowThreadProcessId(shell, Some(&mut explorer));
        let (screen_w, screen_h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        for (class, win10) in [(FLYOUT_CLASSES[0], false), (FLYOUT_CLASSES[1], true)] {
            let mut after = None;
            while let Ok(hwnd) = FindWindowExW(None, after, class, PCWSTR::null()) {
                after = Some(hwnd);
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                let mut rect = RECT::default();
                let small = GetWindowRect(hwnd, &mut rect).is_ok()
                    && rect.right - rect.left < screen_w / 2
                    && rect.bottom - rect.top < screen_h / 2;
                let host = if win10 {
                    FindWindowExW(Some(hwnd), None, w!("DirectUIHWND"), PCWSTR::null()).is_ok()
                } else {
                    GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0 != 0
                };
                if pid == explorer && small && host && IsWindowVisible(hwnd).as_bool() {
                    found.push(hwnd);
                }
            }
        }
    }
    found
}

/// Hides one window the way a flyout is hidden (for the live test's own window).
#[doc(hidden)]
pub fn hide_window_for_test(hwnd: HWND) -> bool {
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if SetPropW(hwnd, PROP, Some(HANDLE((MARK | style as usize) as _))).is_err() {
            return false;
        }
        SetWindowLongW(hwnd, GWL_EXSTYLE, (style | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as i32);
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Instant {
        use std::sync::OnceLock;
        static T0: OnceLock<Instant> = OnceLock::new();
        *T0.get_or_init(Instant::now) + Duration::from_millis(ms)
    }

    fn on() -> Osd {
        let mut o = Osd::default();
        assert_eq!(o.set(true), Step::SpawnGuard);
        o.guard_started(true);
        o
    }

    #[test]
    fn off_by_default_and_changes_do_nothing() {
        let mut o = Osd::default();
        assert!(!o.hiding());
        assert_eq!(o.change(at(0), true), Step::Nothing);
    }

    #[test]
    fn enabling_needs_a_guard_before_hiding() {
        let mut o = Osd::default();
        assert_eq!(o.set(true), Step::SpawnGuard);
        assert!(!o.hiding(), "nothing hidden before the guard runs");
        o.guard_started(false);
        assert!(!o.hiding(), "no guard, no hiding");
        assert_eq!(o.change(at(0), false), Step::Nothing);
        assert_eq!(o.set(true), Step::SpawnGuard, "tries again");
        o.guard_started(true);
        assert!(o.hiding());
        assert_eq!(o.set(true), Step::Nothing, "a running guard is kept");
    }

    #[test]
    fn disabling_restores_and_stops_the_guard() {
        let mut o = on();
        assert_eq!(o.set(false), Step::Restore { stop_guard: true });
        assert!(!o.hiding());
        assert_eq!(o.set(false), Step::Nothing, "already off");
        let mut failed = Osd::default();
        failed.set(true);
        failed.guard_started(false);
        assert_eq!(failed.set(false), Step::Restore { stop_guard: false }, "on without a guard still restores");
        // A late guard report after the option went off does not turn hiding on.
        o.guard_started(true);
        assert!(!o.hiding());
    }

    #[test]
    fn a_change_starts_one_burst_that_ends_after_the_last_change() {
        let mut o = on();
        assert_eq!(o.change(at(0), true), Step::StartBurst);
        assert_eq!(o.tick(at(0)), Step::Scan);
        assert_eq!(o.change(at(500), true), Step::Nothing, "the running burst carries on");
        assert_eq!(o.tick(at(1000)), Step::Scan, "800 ms after the last change, not the first");
        assert_eq!(o.tick(at(1300)), Step::EndBurst);
        assert_eq!(o.tick(at(1400)), Step::EndBurst);
        assert_eq!(o.change(at(2000), true), Step::StartBurst, "a later change starts a new burst");
    }

    #[test]
    fn a_dead_guard_stops_hiding_and_restores() {
        let mut o = on();
        assert_eq!(o.change(at(0), false), Step::Restore { stop_guard: false });
        assert!(!o.hiding());
        assert_eq!(o.change(at(10), true), Step::Nothing);
    }

    #[test]
    fn turning_off_mid_burst_ends_it() {
        let mut o = on();
        assert_eq!(o.change(at(0), true), Step::StartBurst);
        assert_eq!(o.set(false), Step::Restore { stop_guard: true });
        assert_eq!(o.tick(at(100)), Step::EndBurst);
    }

    /// Our own window, hidden and restored the way a flyout is: the style and alpha come back
    /// and the mark is gone.
    #[test]
    fn restore_puts_back_a_marked_window() {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetLayeredWindowAttributes, LAYERED_WINDOW_ATTRIBUTES_FLAGS, WS_EX_TOOLWINDOW, WS_POPUP,
        };
        unsafe {
            let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), w!("osd-test"), WS_POPUP, 0, 0, 10, 10, None, None, None, None).unwrap();
            let before = GetWindowLongW(hwnd, GWL_EXSTYLE);
            assert!(hide_window_for_test(hwnd));
            let hidden = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            assert_ne!(hidden & (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0), 0);
            let mut alpha = 255u8;
            let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
            let _ = GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags));
            assert_eq!(alpha, 0);
            restore_window(hwnd);
            assert_eq!(GetWindowLongW(hwnd, GWL_EXSTYLE), before);
            assert!(GetPropW(hwnd, PROP).is_invalid());
            let _ = DestroyWindow(hwnd);
        }
    }
}
