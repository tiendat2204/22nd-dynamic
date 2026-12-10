//! Volume keys at the end of the range while "Replace Windows volume flyout" is on.
//!
//! Up at 100 % or down at 0 % changes nothing, so no volume callback fires and the flyout
//! hiding in [`crate::osd`] never runs, yet Explorer still shows its flyout for the key. While
//! replacement is on, a low-level keyboard hook (its own thread, installed only then) swallows
//! such a press, so Windows never sees it, and the island's HUD is shown at the end instead.
//! Every other key, and a volume key that does move the level, passes untouched. The decision
//! reads the last level the worker reported ([`note_audio`]); before the first report nothing
//! is swallowed.

use dyn_core::{volume_key_at_end, Event, EventSink, HudKind, HudState};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Mutex;
use std::thread::JoinHandle;
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_VOLUME_DOWN, VK_VOLUME_UP};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, PeekMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION,
    KBDLLHOOKSTRUCT, MSG, PM_NOREMOVE, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

/// Bit 33: a level is known; bit 32: muted; low 32 bits: the level as `f32` bits.
static AUDIO: AtomicU64 = AtomicU64::new(0);
const KNOWN: u64 = 1 << 33;
const MUTED: u64 = 1 << 32;
/// A swallowed key-down per key (up, down): its key-up is swallowed too.
static HELD: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
static SINK: Mutex<Option<EventSink>> = Mutex::new(None);
/// Posted by the hook to its own thread: show the HUD at the end (wparam = level bits).
const WM_AT_END: u32 = WM_APP + 1;

/// The output volume as last reported (every `Event::Audio`).
pub(crate) fn note_audio(level: f32, muted: bool) {
    AUDIO.store(KNOWN | if muted { MUTED } else { 0 } | u64::from(level.to_bits()), Ordering::Relaxed);
}

fn audio() -> Option<(f32, bool)> {
    let v = AUDIO.load(Ordering::Relaxed);
    (v & KNOWN != 0).then(|| (f32::from_bits(v as u32), v & MUTED != 0))
}

/// Where the HUD for a swallowed key goes (`None` when the monitor stops).
pub(crate) fn set_sink(sink: Option<EventSink>) {
    *SINK.lock().unwrap_or_else(|e| e.into_inner()) = sink;
}

/// The hook thread; dropping it unhooks and joins.
pub(crate) struct VolumeKeys {
    thread: u32,
    join: Option<JoinHandle<()>>,
}

impl VolumeKeys {
    /// Installs the hook on a thread of its own; `None` when Windows refuses it (the flyout
    /// then still shows at the ends, as before).
    pub fn start() -> Option<Self> {
        let (tx, rx) = mpsc::sync_channel(1);
        let join = std::thread::Builder::new().name("dyn-volume-keys".into()).spawn(move || run(&tx)).ok()?;
        match rx.recv() {
            Ok(Some(thread)) => Some(Self { thread, join: Some(join) }),
            _ => {
                let _ = join.join();
                None
            }
        }
    }
}

impl Drop for VolumeKeys {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        for h in &HELD {
            h.store(false, Ordering::Relaxed);
        }
    }
}

fn run(ready: &mpsc::SyncSender<Option<u32>>) {
    unsafe {
        // The message queue exists before the thread id is handed out, so WM_QUIT is never lost.
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let module = GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0));
        let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), module, 0) else {
            eprintln!("osd: volume-key hook refused; the flyout still shows at 0 % / 100 %");
            let _ = ready.send(None);
            return;
        };
        let _ = ready.send(Some(GetCurrentThreadId()));
        // The hook runs inside this loop; WM_QUIT (or an error) ends it.
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_AT_END {
                let level = f32::from_bits(msg.wParam.0 as u32);
                let sink = SINK.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if let Some(sink) = sink {
                    sink(Event::Hud(HudState { kind: HudKind::Volume, level, muted: false }));
                }
            }
        }
        let _ = UnhookWindowsHookEx(hook);
    }
}

/// What the hook does with one keyboard event. Pure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyStep {
    Pass,
    /// Swallow a key-down at the end and show the HUD.
    SwallowAndShow,
    /// Swallow the key-up of a swallowed key-down.
    Swallow,
}

fn key_step(up_key: bool, down: bool, held: bool, audio: Option<(f32, bool)>) -> KeyStep {
    if !down {
        return if held { KeyStep::Swallow } else { KeyStep::Pass };
    }
    match audio {
        Some((level, muted)) if volume_key_at_end(up_key, level, muted) => KeyStep::SwallowAndShow,
        _ => KeyStep::Pass,
    }
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && lparam.0 != 0 {
            let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
            let key = match kb.vkCode {
                v if v == u32::from(VK_VOLUME_UP.0) => Some(0),
                v if v == u32::from(VK_VOLUME_DOWN.0) => Some(1),
                _ => None,
            };
            let msg = wparam.0 as u32;
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            if let Some(i) = key.filter(|_| down || msg == WM_KEYUP || msg == WM_SYSKEYUP) {
                let audio = audio();
                match key_step(i == 0, down, HELD[i].load(Ordering::Relaxed), audio) {
                    KeyStep::Pass => HELD[i].store(false, Ordering::Relaxed),
                    KeyStep::SwallowAndShow => {
                        HELD[i].store(true, Ordering::Relaxed);
                        let level = audio.map_or(0.0, |(l, _)| l);
                        // The sink runs outside the hook, which must return at once.
                        let _ = PostThreadMessageW(GetCurrentThreadId(), WM_AT_END, WPARAM(level.to_bits() as usize), LPARAM(0));
                        return LRESULT(1);
                    }
                    KeyStep::Swallow => {
                        HELD[i].store(false, Ordering::Relaxed);
                        return LRESULT(1);
                    }
                }
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_presses_at_the_end_are_swallowed_with_their_release() {
        let full = Some((1.0, false));
        let zero = Some((0.0, false));
        assert_eq!(key_step(true, true, false, full), KeyStep::SwallowAndShow);
        assert_eq!(key_step(true, false, true, full), KeyStep::Swallow, "its key-up too");
        assert_eq!(key_step(false, true, false, full), KeyStep::Pass, "down from 100 % moves");
        assert_eq!(key_step(false, true, false, zero), KeyStep::SwallowAndShow);
        assert_eq!(key_step(true, true, false, zero), KeyStep::Pass);
        assert_eq!(key_step(true, false, false, full), KeyStep::Pass, "a key-up we did not swallow the press of");
        assert_eq!(key_step(true, true, false, Some((1.0, true))), KeyStep::Pass, "muted: the key unmutes");
        assert_eq!(key_step(true, true, false, None), KeyStep::Pass, "no level yet");
    }

    #[test]
    fn the_last_reported_level_is_read_back() {
        note_audio(0.42, true);
        assert_eq!(audio(), Some((0.42, true)));
        note_audio(1.0, false);
        assert_eq!(audio(), Some((1.0, false)));
    }
}
