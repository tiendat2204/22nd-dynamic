//! UI-thread plumbing: one-shot timers, hops from background threads onto
//! the UI thread, and the `--action=` hook.
//!
//! Everything runs through one message-only window (`22ndDynamic.Main`),
//! serviced by the app's message loop:
//!
//! - [`dispatch_after`] / [`post`]: run a closure on the UI thread later. A
//!   timer is a non-coalesced `SetCoalescableTimer` one-shot; nothing here
//!   repeats, so an idle app has no timer at all.
//! - [`sink`]: the `EventSink` handed to the backends. Their threads push
//!   events into a queue and post one wake-up; the UI thread drains the queue
//!   into the handler set with [`set_event_handler`].
//! - [`send_action`]: another process (`22nd-dynamic-win --action=toggle`) hands
//!   an action string to the running instance through `WM_COPYDATA`; it runs
//!   on the UI thread via [`set_action_handler`]. A development and test aid
//!   (prev / next / toggle / seek / mode switches without synthetic clicks).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};

use dyn_core::{Event, EventSink};
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW, KillTimer, PostMessageW, RegisterClassW,
    SendMessageTimeoutW, SetCoalescableTimer, HWND_MESSAGE, SMTO_ABORTIFHUNG, TIMERV_NO_COALESCING, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_APP, WM_COPYDATA, WM_TIMER, WNDCLASSW,
};

const CLASS: PCWSTR = w!("22ndDynamic.Main");
/// Backend events are queued: drain them.
const WM_EVENTS: u32 = WM_APP + 10;
/// [`post`]ed closures are queued: run them.
const WM_RUN: u32 = WM_APP + 11;
/// [`post_from_any`] closures are queued: run them.
const WM_RUN_SEND: u32 = WM_APP + 12;
/// `COPYDATASTRUCT.dwData` of an action string.
const ACTION_TAG: usize = 0x22D1_AC71;

/// Handle of a pending [`dispatch_after`] (for [`cancel`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimerId(usize);

type Job = Box<dyn FnOnce()>;
type EventHandler = Rc<dyn Fn(Event)>;
type ActionHandler = Rc<dyn Fn(String)>;

thread_local! {
    static WINDOW: Cell<Option<HWND>> = const { Cell::new(None) };
    static TIMERS: RefCell<HashMap<usize, Job>> = RefCell::new(HashMap::new());
    static NEXT_TIMER: Cell<usize> = const { Cell::new(1) };
    static POSTED: RefCell<VecDeque<Job>> = const { RefCell::new(VecDeque::new()) };
    static ON_EVENT: RefCell<Option<EventHandler>> = const { RefCell::new(None) };
    static ON_ACTION: RefCell<Option<ActionHandler>> = const { RefCell::new(None) };
}

/// The message-only window (as an integer: background threads post to it).
static TARGET: AtomicIsize = AtomicIsize::new(0);
static QUEUE: Mutex<VecDeque<Event>> = Mutex::new(VecDeque::new());
type SendJob = Box<dyn FnOnce() + Send>;
/// Closures from background threads ([`post_from_any`]).
static SEND_JOBS: Mutex<VecDeque<SendJob>> = Mutex::new(VecDeque::new());
/// A `WM_EVENTS` is on its way (don't post another).
static WAKE_PENDING: AtomicBool = AtomicBool::new(false);

/// Create the message-only window. Call once on the UI thread, before
/// anything else here.
pub fn init() -> Result<()> {
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hinstance, lpszClassName: CLASS, ..Default::default() });
        let title = instance_title();
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            &title,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(hinstance),
            None,
        )?;
        WINDOW.with(|w| w.set(Some(hwnd)));
        TARGET.store(hwnd.0 as isize, Ordering::SeqCst);
    }
    Ok(())
}

/// Destroy the window and drop every pending closure and handler (and
/// whatever they captured). Events still queued are discarded.
pub fn shutdown() {
    TARGET.store(0, Ordering::SeqCst);
    if let Some(hwnd) = WINDOW.with(|w| w.take()) {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
    let timers = TIMERS.with(|t| std::mem::take(&mut *t.borrow_mut()));
    drop(timers);
    let posted = POSTED.with(|p| std::mem::take(&mut *p.borrow_mut()));
    drop(posted);
    let handlers = (ON_EVENT.with(|h| h.borrow_mut().take()), ON_ACTION.with(|h| h.borrow_mut().take()));
    drop(handlers);
    if let Ok(mut q) = QUEUE.lock() {
        q.clear();
    }
    let sent = SEND_JOBS.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
    drop(sent);
}

/// Milliseconds for a delay in seconds (rounded up; negative / NaN = now).
pub fn delay_ms(secs: f64) -> u32 {
    if secs.is_finite() && secs > 0.0 {
        (secs * 1000.0).ceil().min(f64::from(u32::MAX / 2)) as u32
    } else {
        0
    }
}

/// Run `f` on the UI thread after `secs`, once.
pub fn dispatch_after(secs: f64, f: impl FnOnce() + 'static) -> TimerId {
    let id = NEXT_TIMER.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    });
    let Some(hwnd) = WINDOW.with(|w| w.get()) else { return TimerId(id) };
    TIMERS.with(|t| t.borrow_mut().insert(id, Box::new(f)));
    unsafe {
        if SetCoalescableTimer(Some(hwnd), id, delay_ms(secs), None, TIMERV_NO_COALESCING) == 0 {
            TIMERS.with(|t| t.borrow_mut().remove(&id));
        }
    }
    TimerId(id)
}

/// Cancel a pending [`dispatch_after`] (no-op if it already ran).
pub fn cancel(id: TimerId) {
    let job = TIMERS.with(|t| t.borrow_mut().remove(&id.0));
    if job.is_some() {
        if let Some(hwnd) = WINDOW.with(|w| w.get()) {
            unsafe {
                let _ = KillTimer(Some(hwnd), id.0);
            }
        }
    }
    drop(job);
}

/// A one-shot that replaces itself: scheduling cancels the pending run.
#[derive(Default)]
pub struct OneShot(Cell<Option<TimerId>>);

impl OneShot {
    pub const fn new() -> OneShot {
        OneShot(Cell::new(None))
    }

    pub fn schedule(&self, secs: f64, f: impl FnOnce() + 'static) {
        self.cancel();
        self.0.set(Some(dispatch_after(secs, f)));
    }

    pub fn cancel(&self) {
        if let Some(id) = self.0.take() {
            cancel(id);
        }
    }
}

/// Run `f` on the UI thread soon (after the current message), in order.
pub fn post(f: impl FnOnce() + 'static) {
    let Some(hwnd) = WINDOW.with(|w| w.get()) else { return };
    let first = POSTED.with(|p| {
        let mut p = p.borrow_mut();
        p.push_back(Box::new(f));
        p.len() == 1
    });
    if first {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_RUN, WPARAM(0), LPARAM(0));
        }
    }
}

/// Run `f` on the UI thread soon, from any thread (a worker's result).
/// Dropped when the window is gone.
pub fn post_from_any(f: impl FnOnce() + Send + 'static) {
    let target = TARGET.load(Ordering::SeqCst);
    if target == 0 {
        return;
    }
    let Ok(mut q) = SEND_JOBS.lock() else { return };
    let first = q.is_empty();
    q.push_back(Box::new(f));
    drop(q);
    if first {
        unsafe {
            let _ = PostMessageW(Some(HWND(target as *mut _)), WM_RUN_SEND, WPARAM(0), LPARAM(0));
        }
    }
}

fn run_sent() {
    while let Some(job) = SEND_JOBS.lock().ok().and_then(|mut q| q.pop_front()) {
        job();
    }
}

/// Where backend events go once they reach the UI thread.
pub fn set_event_handler(f: impl Fn(Event) + 'static) {
    ON_EVENT.with(|h| *h.borrow_mut() = Some(Rc::new(f)));
}

/// What to do with an action string from [`send_action`].
pub fn set_action_handler(f: impl Fn(String) + 'static) {
    ON_ACTION.with(|h| *h.borrow_mut() = Some(Rc::new(f)));
}

/// An `EventSink` for the backends: callable from any thread; the event is
/// handled on the UI thread, in order.
pub fn sink() -> EventSink {
    Arc::new(|ev: Event| {
        let Ok(mut q) = QUEUE.lock() else { return };
        q.push_back(ev);
        drop(q);
        if !WAKE_PENDING.swap(true, Ordering::SeqCst) {
            let target = TARGET.load(Ordering::SeqCst);
            let posted = target != 0
                && unsafe { PostMessageW(Some(HWND(target as *mut _)), WM_EVENTS, WPARAM(0), LPARAM(0)) }.is_ok();
            if !posted {
                // No wake-up on its way (window gone, queue full): let the
                // next event try again instead of the queue never draining.
                WAKE_PENDING.store(false, Ordering::SeqCst);
            }
        }
    })
}

/// Give back the pages touched by one-off work (startup, a lyrics fetch, an
/// artwork decode). The island then idles at a few MB: pages that are used
/// again come back from the standby list on demand (soft faults).
pub fn trim_working_set() {
    use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// The message window's title: the instance tag (`DYN_INSTANCE`, debug builds)
/// is part of it, so `--action=` reaches the instance it was started for.
fn instance_title() -> HSTRING {
    let tag = if cfg!(debug_assertions) { std::env::var("DYN_INSTANCE").unwrap_or_default() } else { String::new() };
    HSTRING::from(format!("22nd Dynamic{tag}"))
}

/// How long [`send_action`] waits for the running instance.
const SEND_TIMEOUT_MS: u32 = 2000;

/// Hand `action` to the running instance. False if none runs (or it doesn't
/// answer within [`SEND_TIMEOUT_MS`] / is hung).
pub fn send_action(action: &str) -> bool {
    unsafe {
        let Ok(hwnd) = FindWindowExW(Some(HWND_MESSAGE), None, CLASS, &instance_title()) else { return false };
        let bytes = action.as_bytes();
        let data = COPYDATASTRUCT { dwData: ACTION_TAG, cbData: bytes.len() as u32, lpData: bytes.as_ptr() as *mut _ };
        let answered = SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&data as *const COPYDATASTRUCT as isize),
            SMTO_ABORTIFHUNG,
            SEND_TIMEOUT_MS,
            None,
        );
        answered.0 != 0
    }
}

fn drain_events() {
    WAKE_PENDING.store(false, Ordering::SeqCst);
    let Some(handler) = ON_EVENT.with(|h| h.borrow().clone()) else { return };
    loop {
        let next = QUEUE.lock().ok().and_then(|mut q| q.pop_front());
        match next {
            Some(ev) => handler(ev),
            None => break,
        }
    }
}

fn run_posted() {
    // Jobs posted while running are picked up by the same loop.
    while let Some(job) = POSTED.with(|p| p.borrow_mut().pop_front()) {
        job();
    }
}

extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            unsafe {
                let _ = KillTimer(Some(hwnd), wparam.0);
            }
            if let Some(job) = TIMERS.with(|t| t.borrow_mut().remove(&wparam.0)) {
                job();
            }
            LRESULT(0)
        }
        WM_EVENTS => {
            drain_events();
            LRESULT(0)
        }
        WM_RUN => {
            run_posted();
            LRESULT(0)
        }
        WM_RUN_SEND => {
            run_sent();
            LRESULT(0)
        }
        WM_COPYDATA => {
            let data = lparam.0 as *const COPYDATASTRUCT;
            if data.is_null() {
                return LRESULT(0);
            }
            let data = unsafe { &*data };
            if data.dwData != ACTION_TAG || data.lpData.is_null() || data.cbData > 4096 {
                return LRESULT(0);
            }
            let bytes = unsafe { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) };
            let action = String::from_utf8_lossy(bytes).into_owned();
            // Sent from another process: run it from the message loop, not
            // from inside whatever call is pumping this message.
            post(move || {
                if let Some(h) = ON_ACTION.with(|h| h.borrow().clone()) {
                    h(action);
                }
            });
            LRESULT(1)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delays_round_up_to_whole_ms() {
        assert_eq!(delay_ms(0.0), 0);
        assert_eq!(delay_ms(-1.0), 0);
        assert_eq!(delay_ms(f64::NAN), 0);
        assert_eq!(delay_ms(0.0101), 11);
        assert_eq!(delay_ms(1.5), 1500);
        assert_eq!(delay_ms(1e12), u32::MAX / 2);
    }
}
