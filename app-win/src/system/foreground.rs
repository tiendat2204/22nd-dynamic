//! Event-driven "is a fullscreen app frontmost?" → `Event::Fullscreen(bool)`.
//!
//! A dedicated thread runs a message loop with two out-of-context WinEvent hooks:
//!
//! - `EVENT_SYSTEM_FOREGROUND` (system-wide): the foreground window changed. The state is
//!   checked at once and once more after [`SETTLE_MS`] (a game or video player resizes
//!   itself a moment after it is activated; macOS re-checks after 0.6 s for the same reason).
//! - The shell's own signal for an app going fullscreen *in place* (F11 in a browser, the
//!   YouTube fullscreen button, a player toggling), which never changes the foreground window:
//!   a hidden window registered as an app bar (`ABM_NEW` only: no `ABM_SETPOS`, so it reserves
//!   no screen space) gets `ABN_FULLSCREENAPP` when a fullscreen app opens or closes.
//! - Until that notification has been seen once (and whenever the island is not on the
//!   primary monitor, the one an app bar without a position hears about):
//!   `EVENT_OBJECT_LOCATIONCHANGE`, scoped to the foreground window's process and filtered to
//!   that top-level window, throttled to one check per [`LOCATION_MS`]. This hook wakes the
//!   thread for every caret blink, cursor move and scroll in the foreground app, which is
//!   why it goes once the shell's signal is known to work.
//!
//! Nothing polls: the thread blocks in `GetMessageW` and wakes only for those events and its
//! own one-shot timer. Only transitions are reported.
//!
//! The foreground-hook approach follows DynamicRust's fullscreen auto-hide.
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/win_app.rs, modified 2026-12-08

use std::cell::RefCell;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use dyn_core::{Event, EventSink};
use dyn_win_system::is_fullscreen_app_active;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MonitorFromWindow, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_NEW, ABM_REMOVE, ABN_FULLSCREENAPP, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow, GetMessageW,
    GetWindowThreadProcessId, KillTimer, PeekMessageW, PostThreadMessageW, RegisterClassW, RegisterWindowMessageW, SetTimer,
    TranslateMessage, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, MSG, OBJID_WINDOW, PM_NOREMOVE,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP, WM_QUIT, WM_TIMER, WM_USER, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_POPUP,
};

/// Re-check this long after a foreground change (the new window may still be resizing).
const SETTLE_MS: u32 = 600;
/// At most one check per this long while the foreground window keeps moving / resizing.
const LOCATION_MS: u32 = 250;
/// The app bar's callback message.
const WM_APPBAR: u32 = WM_APP + 0x2D;

/// The location hook is still needed: the shell's fullscreen notification was not seen yet,
/// or the island is on a monitor an unpositioned app bar does not hear about.
fn needs_location_hook(shell_signal_seen: bool, panel_on_primary: bool) -> bool {
    !(shell_signal_seen && panel_on_primary)
}

/// Reports a value only when it differs from the last one reported.
#[derive(Debug, Default)]
struct Transitions {
    last: bool,
}

impl Transitions {
    fn update(&mut self, now: bool) -> Option<bool> {
        (now != self.last).then(|| {
            self.last = now;
            now
        })
    }
}

/// A location change worth a re-check: the top-level foreground window itself (not a child
/// control, the caret or the cursor).
fn is_foreground_window_move(event: u32, id_object: i32, hwnd: isize, foreground: isize) -> bool {
    event == EVENT_OBJECT_LOCATIONCHANGE && id_object == OBJID_WINDOW.0 && hwnd != 0 && hwnd == foreground
}

/// State of the hook thread; the WinEvent callbacks run on that same thread.
struct Watch {
    sink: EventSink,
    panel: isize,
    transitions: Transitions,
    /// The foreground window the location hook is filtered to.
    foreground: isize,
    location_hook: Option<(HWINEVENTHOOK, u32)>,
    /// Thread timer id of the pending re-check (0 = none).
    timer: usize,
    /// `ABN_FULLSCREENAPP` arrived at least once: the shell's signal works here.
    shell_signal_seen: bool,
}

thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// Owns the hook thread; dropping it unhooks and joins.
pub struct FullscreenWatcher {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl FullscreenWatcher {
    /// Start watching; `panel_hwnd` is the island window (`0` = the primary monitor). Returns
    /// once the hooks are installed.
    pub fn start(sink: EventSink, panel_hwnd: isize) -> FullscreenWatcher {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("dyn-fullscreen-hook".into())
            .spawn(move || run(sink, panel_hwnd, tx))
            .expect("spawn dyn-fullscreen-hook");
        // The thread reports its id once its queue exists (so `WM_QUIT` can be posted to it).
        let thread_id = rx.recv_timeout(Duration::from_secs(5)).unwrap_or(0);
        FullscreenWatcher { thread_id, thread: Some(thread) }
    }
}

impl Drop for FullscreenWatcher {
    fn drop(&mut self) {
        // A thread that never announced itself can't be told to quit: leave it detached
        // rather than block the app's exit on it.
        if self.thread_id == 0 {
            return;
        }
        // SAFETY: posts WM_QUIT to our own thread's queue.
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The island's own windows move with every spring: the location hook never wakes for them.
/// (Tests keep own-process events: the live harness's probe window is in-process.)
const LOCATION_FLAGS: u32 =
    if cfg!(test) { WINEVENT_OUTOFCONTEXT } else { WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS };

fn run(sink: EventSink, panel: isize, ready: mpsc::Sender<u32>) {
    // SAFETY: message-queue and hook calls on this thread; the callback is a plain function and
    // the hooks are removed before the thread ends.
    unsafe {
        // Create this thread's message queue before announcing it.
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);

        WATCH.with(|w| {
            *w.borrow_mut() = Some(Watch {
                sink,
                panel,
                transitions: Transitions::default(),
                foreground: 0,
                location_hook: None,
                timer: 0,
                shell_signal_seen: false,
            });
        });
        let appbar = register_appbar();
        let foreground_hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        if foreground_hook.0.is_null() {
            eprintln!("22nd Dynamic: fullscreen auto-hide unavailable (SetWinEventHook failed)");
        }
        let _ = ready.send(GetCurrentThreadId());

        // A fullscreen app may already be frontmost.
        foreground_changed(GetForegroundWindow());

        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_TIMER && msg.hwnd.0.is_null() {
                timer_fired(msg.wParam.0);
            } else {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        if !foreground_hook.0.is_null() {
            let _ = UnhookWinEvent(foreground_hook);
        }
        if let Some(hwnd) = appbar {
            let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: hwnd, ..Default::default() };
            SHAppBarMessage(ABM_REMOVE, &mut abd);
            let _ = DestroyWindow(hwnd);
        }
        WATCH.with(|w| {
            if let Some(mut w) = w.borrow_mut().take() {
                set_location_hook(&mut w, 0);
                if w.timer != 0 {
                    let _ = KillTimer(None, w.timer);
                }
            }
        });
    }
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if event == EVENT_SYSTEM_FOREGROUND {
        foreground_changed(hwnd);
    } else {
        let hwnd = hwnd.0 as isize;
        let moved = WATCH.with(|w| {
            w.borrow().as_ref().is_some_and(|w| is_foreground_window_move(event, id_object, hwnd, w.foreground))
        });
        if moved {
            arm_timer(LOCATION_MS, false);
        }
    }
}

/// A hidden window registered as an app bar (no position: it reserves no space), so the
/// shell tells it when a fullscreen app opens or closes. `None` if the shell refused.
unsafe fn register_appbar() -> Option<HWND> {
    unsafe {
        let hinstance = GetModuleHandleW(None).ok()?;
        let class = w!("22ndDynamic.FullscreenAppBar");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(appbar_proc),
            hInstance: hinstance.into(),
            lpszClassName: class,
            ..Default::default()
        });
        let hwnd =
            CreateWindowExW(WS_EX_TOOLWINDOW, class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(hinstance.into()), None)
                .ok()?;
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: hwnd,
            uCallbackMessage: WM_APPBAR,
            ..Default::default()
        };
        if SHAppBarMessage(ABM_NEW, &mut abd) == 0 {
            let _ = DestroyWindow(hwnd);
            return None;
        }
        TASKBAR_CREATED.with(|t| t.set(RegisterWindowMessageW(w!("TaskbarCreated"))));
        Some(hwnd)
    }
}

thread_local! {
    /// Explorer restarted (it forgot every app bar): register again.
    static TASKBAR_CREATED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

unsafe extern "system" fn appbar_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_APPBAR {
        if wparam.0 as u32 == ABN_FULLSCREENAPP {
            WATCH.with(|w| {
                if let Some(w) = w.borrow_mut().as_mut() {
                    w.shell_signal_seen = true;
                }
            });
            // SAFETY: plain query.
            foreground_changed(unsafe { GetForegroundWindow() });
        }
        return LRESULT(0);
    }
    if msg != 0 && msg == TASKBAR_CREATED.with(std::cell::Cell::get) {
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: hwnd,
            uCallbackMessage: WM_APPBAR,
            ..Default::default()
        };
        // SAFETY: re-registers our own window.
        unsafe { SHAppBarMessage(ABM_NEW, &mut abd) };
        return LRESULT(0);
    }
    // SAFETY: default handling for our own window.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// The island (`panel`, `0` = primary) is on the primary monitor.
fn panel_on_primary(panel: isize) -> bool {
    if panel == 0 {
        return true;
    }
    // SAFETY: plain monitor queries.
    unsafe {
        MonitorFromWindow(HWND(panel as *mut _), MONITOR_DEFAULTTOPRIMARY)
            == MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
    }
}

/// The foreground window changed to `hwnd`: follow it with the location hook, check now and
/// again once things settle.
fn foreground_changed(hwnd: HWND) {
    follow(hwnd);
    check();
    arm_timer(SETTLE_MS, true);
}

/// Track `hwnd` as the foreground window: the location hook moves to its process.
fn follow(hwnd: HWND) {
    let mut pid = 0u32;
    if !hwnd.0.is_null() {
        // SAFETY: read-only query with a valid out-pointer.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    }
    WATCH.with(|w| {
        if let Some(w) = w.borrow_mut().as_mut() {
            w.foreground = hwnd.0 as isize;
            let pid = if needs_location_hook(w.shell_signal_seen, panel_on_primary(w.panel)) { pid } else { 0 };
            set_location_hook(w, pid);
        }
    });
}

/// Hook location changes of process `pid` (`0` = unhook only), replacing the previous hook
/// unless it already targets `pid`.
fn set_location_hook(w: &mut Watch, pid: u32) {
    if pid != 0 && w.location_hook.is_some_and(|(_, p)| p == pid) {
        return;
    }
    if let Some((hook, _)) = w.location_hook.take() {
        // SAFETY: `hook` came from SetWinEventHook on this thread.
        unsafe {
            let _ = UnhookWinEvent(hook);
        }
    }
    if pid != 0 {
        // SAFETY: out-of-context hook delivered on this thread's message loop.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(on_event),
                pid,
                0,
                LOCATION_FLAGS,
            )
        };
        if !hook.0.is_null() {
            w.location_hook = Some((hook, pid));
        }
    }
}

/// Arm the one-shot re-check timer: `replace` restarts a pending one, otherwise a pending
/// timer is left alone (throttle).
fn arm_timer(ms: u32, replace: bool) {
    WATCH.with(|w| {
        if let Some(w) = w.borrow_mut().as_mut() {
            if w.timer != 0 {
                if !replace {
                    return;
                }
                // SAFETY: kills this thread's pending timer; a WM_TIMER it already posted is
                // ignored in `timer_fired` (the id no longer matches).
                unsafe {
                    let _ = KillTimer(None, w.timer);
                }
            }
            // SAFETY: thread timer (no window): the system picks the id.
            w.timer = unsafe { SetTimer(None, 0, ms, None) };
        }
    });
}

fn timer_fired(id: usize) {
    let mine = WATCH.with(|w| {
        w.borrow_mut().as_mut().is_some_and(|w| {
            let hit = w.timer == id;
            if hit {
                w.timer = 0;
            }
            hit
        })
    });
    if mine {
        // SAFETY: kills the one-shot thread timer that just fired.
        unsafe {
            let _ = KillTimer(None, id);
        }
        check();
    }
}

/// Evaluate "fullscreen app on the island's monitor" and report a change.
fn check() {
    let panel = WATCH.with(|w| w.borrow().as_ref().map(|w| w.panel));
    let Some(panel) = panel else { return };
    // Self-heal: a foreground event can carry no window mid-transition; re-sync with the OS.
    // SAFETY: plain query.
    let fg = unsafe { GetForegroundWindow() };
    if WATCH.with(|w| w.borrow().as_ref().is_some_and(|w| w.foreground != fg.0 as isize)) {
        follow(fg);
    }
    let on = is_fullscreen_app_active(panel);
    // Release the borrow before calling out: the sink is user code.
    let sink = WATCH.with(|w| {
        w.borrow_mut().as_mut().and_then(|w| w.transitions.update(on).map(|on| (w.sink.clone(), on)))
    });
    if let Some((sink, on)) = sink {
        sink(Event::Fullscreen(on));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transitions_report_changes_only() {
        let mut t = Transitions::default();
        // Not fullscreen at start: nothing to report.
        assert_eq!(t.update(false), None);
        assert_eq!(t.update(true), Some(true));
        assert_eq!(t.update(true), None);
        assert_eq!(t.update(false), Some(false));
        assert_eq!(t.update(false), None);
    }

    #[test]
    fn the_location_hook_goes_once_the_shell_signal_works_for_the_islands_monitor() {
        assert!(needs_location_hook(false, true), "not seen yet");
        assert!(needs_location_hook(false, false));
        assert!(needs_location_hook(true, false), "island on another monitor");
        assert!(!needs_location_hook(true, true));
    }

    /// The shell takes the hidden app bar (no position, so no screen space) and lets it go.
    #[test]
    fn appbar_registers_and_unregisters() {
        // SAFETY: our own hidden window, removed and destroyed on this thread.
        unsafe {
            let hwnd = register_appbar().expect("ABM_NEW");
            let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: hwnd, ..Default::default() };
            assert_ne!(SHAppBarMessage(ABM_REMOVE, &mut abd), 0);
            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn only_the_foreground_top_level_window_counts() {
        let move_ = EVENT_OBJECT_LOCATIONCHANGE;
        assert!(is_foreground_window_move(move_, OBJID_WINDOW.0, 0x10, 0x10));
        // Another window of the same process.
        assert!(!is_foreground_window_move(move_, OBJID_WINDOW.0, 0x11, 0x10));
        // Caret / cursor / client objects.
        assert!(!is_foreground_window_move(move_, -8, 0x10, 0x10));
        assert!(!is_foreground_window_move(move_, -9, 0x10, 0x10));
        assert!(!is_foreground_window_move(move_, 1, 0x10, 0x10));
        // Other events, null windows.
        assert!(!is_foreground_window_move(EVENT_SYSTEM_FOREGROUND, OBJID_WINDOW.0, 0x10, 0x10));
        assert!(!is_foreground_window_move(move_, OBJID_WINDOW.0, 0, 0));
    }

    /// Live check of both hooks with an (almost invisible, click-through) probe window of this
    /// process, which takes the foreground for ~4 s and hands it back:
    /// 1. it appears small and takes the foreground: no fullscreen event;
    /// 2. it grows to cover the primary monitor *without* a foreground change (the in-place
    ///    fullscreen case): `Fullscreen(true)` through the location hook;
    /// 3. it shrinks again: `Fullscreen(false)`.
    ///
    /// `cargo test -p app-win system::foreground::tests::live -- --ignored --nocapture`
    #[test]
    #[ignore = "briefly takes the foreground with an invisible probe window"]
    fn live_fullscreen() {
        use std::sync::{Arc, Mutex};
        use std::time::Instant;
        use windows::core::w;
        use windows::Win32::Foundation::{COLORREF, POINT};
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
        };
        use windows::Win32::UI::HiDpi::{
            SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, SetForegroundWindow, SetLayeredWindowAttributes, SetWindowPos,
            LWA_ALPHA, SWP_NOACTIVATE, SWP_NOZORDER, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
            WS_POPUP, WS_VISIBLE,
        };

        let t0 = Instant::now();
        let at = || t0.elapsed().as_secs_f32();
        let seen: Arc<Mutex<Vec<(f32, bool)>>> = Arc::default();
        let s = seen.clone();
        let sink: EventSink = Arc::new(move |e| {
            if let Event::Fullscreen(on) = e {
                println!("[{:5.2}s] Event::Fullscreen({on})", t0.elapsed().as_secs_f32());
                s.lock().unwrap().push((t0.elapsed().as_secs_f32(), on));
            }
        });
        let watcher = FullscreenWatcher::start(sink, 0);
        std::thread::sleep(Duration::from_millis(500));
        assert!(seen.lock().unwrap().is_empty(), "a fullscreen app is already up: {:?}", seen.lock().unwrap());

        // SAFETY: one window created, moved and destroyed on this thread; no pointers escape.
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let prev = GetForegroundWindow();
            let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            assert!(GetMonitorInfoW(mon, &mut mi).as_bool());
            let r = mi.rcMonitor;
            let win = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT,
                w!("STATIC"),
                w!("dyn fullscreen probe"),
                WS_POPUP | WS_VISIBLE,
                r.left + 100,
                r.top + 100,
                300,
                200,
                None,
                None,
                None,
                None,
            )
            .expect("probe window");
            let _ = SetLayeredWindowAttributes(win, COLORREF(0), 1, LWA_ALPHA);
            let fg = SetForegroundWindow(win).as_bool();
            println!("[{:5.2}s] small probe window up, foreground: {fg}", at());
            std::thread::sleep(Duration::from_millis(1000));
            let owns_foreground = GetForegroundWindow() == win;
            println!("[{:5.2}s] probe window is the foreground window: {owns_foreground}", at());
            if !owns_foreground {
                // The OS refused to hand the foreground over (focus-stealing lock): not a
                // failure of the hooks, so there is nothing to check.
                let _ = DestroyWindow(win);
                println!("skipped: could not take the foreground");
                return;
            }
            assert!(seen.lock().unwrap().is_empty(), "small window reported fullscreen: {:?}", seen.lock().unwrap());

            println!("[{:5.2}s] growing to cover the monitor (no foreground change)", at());
            let _ = SetWindowPos(win, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_NOZORDER);
            std::thread::sleep(Duration::from_millis(1000));

            println!("[{:5.2}s] shrinking", at());
            let _ = SetWindowPos(win, None, r.left + 100, r.top + 100, 300, 200, SWP_NOACTIVATE | SWP_NOZORDER);
            std::thread::sleep(Duration::from_millis(1000));

            let _ = DestroyWindow(win);
            if !prev.0.is_null() {
                let _ = SetForegroundWindow(prev);
            }
            println!("[{:5.2}s] probe window destroyed", at());
        }
        std::thread::sleep(Duration::from_millis(500));
        drop(watcher);

        let seen = seen.lock().unwrap();
        assert_eq!(seen.iter().map(|(_, on)| *on).collect::<Vec<_>>(), [true, false], "{seen:?}");
    }

    /// The thread starts, hooks, reports no transition for a normal desktop and stops
    /// promptly. (Read-only: it only queries the foreground window.)
    #[test]
    fn watcher_starts_and_stops() {
        use std::sync::{Arc, Mutex};
        use std::time::Instant;

        let seen: Arc<Mutex<Vec<bool>>> = Arc::default();
        let s = seen.clone();
        let sink: EventSink = Arc::new(move |e| {
            if let Event::Fullscreen(on) = e {
                s.lock().unwrap().push(on);
            }
        });
        let w = FullscreenWatcher::start(sink, 0);
        assert_ne!(w.thread_id, 0, "the hook thread must announce itself");
        std::thread::sleep(Duration::from_millis(300));
        let t = Instant::now();
        drop(w);
        assert!(t.elapsed() < Duration::from_secs(1), "stop took {:?}", t.elapsed());
        // Transitions alternate, starting with "on".
        let seen = seen.lock().unwrap();
        for (i, on) in seen.iter().enumerate() {
            assert_eq!(*on, i % 2 == 0, "{seen:?}");
        }
    }
}
