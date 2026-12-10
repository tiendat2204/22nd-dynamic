//! Cheap wake-ups for the notify worker, so it does not have to poll.
//!
//! One thread (`dyn-win-notify-hints`) blocks in `MsgWaitForMultipleObjectsEx` on:
//!
//! - a change notification on the Action Center's database folder
//!   (`%LOCALAPPDATA%\Microsoft\Windows\Notifications`, where `wpndatabase.db-wal` is written
//!   when a toast arrives or goes): [`Msg::ToastHint`]. Windows refuses `NotificationChanged`
//!   to unpackaged apps, so this is the toast trigger.
//! - out-of-context WinEvent hooks: `EVENT_SYSTEM_FOREGROUND` (system-wide, rare) to find
//!   browser processes as they come to the front, and `EVENT_OBJECT_NAMECHANGE` scoped to each
//!   browser process, filtered to a top-level browser window's own title (`OBJID_WINDOW`):
//!   [`Msg::TabsHint`] when a browser window's title changes (`"(3) Messenger"`).
//!
//! The thread exists only while notifications are on and the island is shown; dropping
//! [`Hints`] unhooks everything and joins it.

use crate::tabs::{collect_browser_windows, has_browser_class, is_browser_window};
use crate::worker::Msg;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM};
use windows::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetAncestor, GetWindowThreadProcessId, MsgWaitForMultipleObjectsEx, PeekMessageW,
    PostThreadMessageW, TranslateMessage, CHILDID_SELF, EVENT_OBJECT_NAMECHANGE, EVENT_SYSTEM_FOREGROUND, GA_ROOT,
    MSG, MWMO_INPUTAVAILABLE, OBJID_WINDOW, PM_NOREMOVE, PM_REMOVE, QS_ALLINPUT, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_QUIT, WM_USER,
};

/// A browser whose title keeps changing sends at most one hint per this long.
const TITLE_HINT_GAP: Duration = Duration::from_secs(1);
/// The database is written in bursts (hundreds of writes over ~10 s): after a hint the folder
/// is watched again only this much later (changes meanwhile are kept by Windows and signal at
/// once), so a burst wakes this thread about once a second.
const FOLDER_HINT_GAP: Duration = Duration::from_secs(1);

/// A title change worth a tab scan: a top-level browser window's own name (not a control,
/// not the web page).
pub(crate) fn is_window_title_change(event: u32, id_object: i32, id_child: i32, is_top_level: bool) -> bool {
    event == EVENT_OBJECT_NAMECHANGE && id_object == OBJID_WINDOW.0 && id_child == CHILDID_SELF as i32 && is_top_level
}

/// The hint thread; dropping it unhooks and joins.
pub(crate) struct Hints {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
    /// The Action Center folder is watched ([`Msg::ToastHint`] will come).
    watching_toasts: bool,
}

impl Hints {
    /// Starts the thread; it sends hints through `tx`. `None` if it could not start.
    pub fn start(tx: Sender<Msg>) -> Option<Hints> {
        let (ready_tx, ready) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("dyn-win-notify-hints".into())
            .spawn(move || run(tx, ready_tx))
            .ok()?;
        let (thread_id, watching_toasts) = ready.recv_timeout(Duration::from_secs(5)).unwrap_or((0, false));
        Some(Hints { thread_id, thread: Some(thread), watching_toasts })
    }

    pub fn watching_toasts(&self) -> bool {
        self.watching_toasts
    }
}

impl Drop for Hints {
    fn drop(&mut self) {
        if self.thread_id == 0 {
            return; // Never announced itself: leave it detached rather than block.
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

struct State {
    tx: Sender<Msg>,
    /// Browser process id → its name-change hook and a handle to notice it ended.
    hooks: HashMap<u32, (HWINEVENTHOOK, HANDLE)>,
    browser_cache: HashMap<isize, bool>,
    last_title_hint: Option<Instant>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// The Action Center database folder.
fn notifications_dir() -> Option<HSTRING> {
    // SAFETY: the returned string is freed with CoTaskMemFree.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DEFAULT, None).ok()?;
        let dir = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        Some(HSTRING::from(format!("{}\\Microsoft\\Windows\\Notifications", dir?)))
    }
}

fn run(tx: Sender<Msg>, ready: Sender<(u32, bool)>) {
    // SAFETY: message-queue, hook and wait calls on this thread; the callback is a plain
    // function; every hook and handle is released before the thread ends.
    unsafe {
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
        STATE.with(|s| {
            *s.borrow_mut() =
                Some(State { tx, hooks: HashMap::new(), browser_cache: HashMap::new(), last_title_hint: None })
        });
        let foreground = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        // The browsers already open.
        let mut wins = Vec::new();
        STATE.with(|s| {
            if let Some(s) = s.borrow_mut().as_mut() {
                collect_browser_windows(&mut wins, &mut s.browser_cache);
            }
        });
        for w in wins {
            follow_browser(w);
        }
        let change = notifications_dir()
            .and_then(|d| {
                FindFirstChangeNotificationW(
                    &d,
                    false,
                    FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_FILE_NAME,
                )
                .ok()
            })
            .filter(|h| !h.is_invalid());
        let _ = ready.send((GetCurrentThreadId(), change.is_some()));
        let mut handles: Vec<HANDLE> = change.into_iter().collect();
        let mut rearm_at: Option<Instant> = None;
        'outer: loop {
            let timeout = rearm_at.map_or(INFINITE, |t| t.saturating_duration_since(Instant::now()).as_millis() as u32);
            let woke = MsgWaitForMultipleObjectsEx(Some(&handles), timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            if !handles.is_empty() && woke == WAIT_OBJECT_0 {
                send(Msg::ToastHint);
                handles.clear();
                rearm_at = Some(Instant::now() + FOLDER_HINT_GAP);
            } else if woke == WAIT_TIMEOUT {
                if let Some(h) = change.filter(|_| rearm_at.take().is_some()) {
                    if FindNextChangeNotification(h).is_err() {
                        break;
                    }
                    handles.push(h);
                }
            }
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'outer;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if let Some(h) = change {
            let _ = FindCloseChangeNotification(h);
        }
        if !foreground.0.is_null() {
            let _ = UnhookWinEvent(foreground);
        }
        STATE.with(|s| {
            if let Some(s) = s.borrow_mut().take() {
                for (_, (hook, process)) in s.hooks {
                    let _ = UnhookWinEvent(hook);
                    let _ = CloseHandle(process);
                }
            }
        });
    }
}

fn send(m: Msg) {
    STATE.with(|s| {
        if let Some(s) = s.borrow().as_ref() {
            let _ = s.tx.send(m);
        }
    });
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if hwnd.0.is_null() {
        return;
    }
    if event == EVENT_SYSTEM_FOREGROUND {
        follow_browser(hwnd);
        return;
    }
    // Cheap checks first: most name changes are a page's or a control's.
    if !is_window_title_change(event, id_object, id_child, true) {
        return;
    }
    // SAFETY: plain window queries.
    if unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd || !has_browser_class(hwnd) {
        return;
    }
    let due = STATE.with(|s| {
        s.borrow_mut().as_mut().is_some_and(|s| {
            let due = s.last_title_hint.is_none_or(|t| t.elapsed() >= TITLE_HINT_GAP);
            if due {
                s.last_title_hint = Some(Instant::now());
            }
            due
        })
    });
    if due {
        send(Msg::TabsHint);
    }
}

/// `hwnd` came to the front (or was open at start): when it is a browser's, hook that
/// process's name changes. Hooks of browsers that ended are dropped here too.
fn follow_browser(hwnd: HWND) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(s) = s.as_mut() else { return };
        // SAFETY: handles owned by `hooks`; a signalled process handle = the process ended.
        s.hooks.retain(|_, (hook, process)| unsafe {
            let alive = WaitForSingleObject(*process, 0) != WAIT_OBJECT_0;
            if !alive {
                let _ = UnhookWinEvent(*hook);
                let _ = CloseHandle(*process);
            }
            alive
        });
        if !is_browser_window(hwnd, &mut s.browser_cache) {
            return;
        }
        let mut pid = 0u32;
        // SAFETY: read-only query with a valid out-pointer.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == 0 || s.hooks.contains_key(&pid) {
            return;
        }
        // SAFETY: a wait-only handle, closed when the hook goes.
        let Ok(process) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }) else { return };
        // SAFETY: out-of-context hook delivered on this thread's message loop.
        let hook = unsafe {
            SetWinEventHook(EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE, None, Some(on_event), pid, 0, WINEVENT_OUTOFCONTEXT)
        };
        if hook.0.is_null() {
            // SAFETY: just opened.
            let _ = unsafe { CloseHandle(process) };
            return;
        }
        s.hooks.insert(pid, (hook, process));
        if s.browser_cache.len() > 64 {
            s.browser_cache.retain(|&h, _| unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(HWND(h as *mut _))).as_bool() });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_browser_windows_own_title_counts() {
        let name = EVENT_OBJECT_NAMECHANGE;
        assert!(is_window_title_change(name, OBJID_WINDOW.0, 0, true));
        // The web page, a tab or a button (MSAA client objects, Chromium's negative ids).
        assert!(!is_window_title_change(name, -4, 0, true));
        assert!(!is_window_title_change(name, -4, -12345, true));
        assert!(!is_window_title_change(name, OBJID_WINDOW.0, 3, true));
        // A child window, or another kind of window.
        assert!(!is_window_title_change(name, OBJID_WINDOW.0, 0, false));
        assert!(!is_window_title_change(EVENT_SYSTEM_FOREGROUND, OBJID_WINDOW.0, 0, true));
    }

    #[test]
    fn starts_and_stops_promptly() {
        let (tx, _rx) = mpsc::channel();
        let h = Hints::start(tx).expect("hint thread");
        assert_ne!(h.thread_id, 0);
        std::thread::sleep(Duration::from_millis(200));
        let t = Instant::now();
        drop(h);
        assert!(t.elapsed() < Duration::from_secs(1), "stop took {:?}", t.elapsed());
    }
}
