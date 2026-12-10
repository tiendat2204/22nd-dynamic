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
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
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
/// Per key (up, down), the press so far: [`SWALLOWED`] / [`PASSED`] bits of its key-downs.
static PRESS: [AtomicU8; 2] = [AtomicU8::new(0), AtomicU8::new(0)];
const SWALLOWED: u8 = 1;
const PASSED: u8 = 2;
static SINK: Mutex<Option<EventSink>> = Mutex::new(None);
/// Posted by the hook to its own thread: show the HUD at the end (wparam = level bits).
const WM_AT_END: u32 = WM_APP + 1;

/// The output volume as last reported (every `Event::Audio`); `None` without an output device
/// (nothing is swallowed then).
pub(crate) fn note_audio(audio: Option<(f32, bool)>) {
    let v = audio.map_or(0, |(level, muted)| KNOWN | if muted { MUTED } else { 0 } | u64::from(level.to_bits()));
    AUDIO.store(v, Ordering::Relaxed);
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
        for p in &PRESS {
            p.store(0, Ordering::Relaxed);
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
    /// Swallow a key-up.
    Swallow,
}

/// One event of a press (`press`: [`SWALLOWED`] / [`PASSED`] bits of its key-downs so far)
/// gives a step and the press after it. A key-up is swallowed only when no key-down of the
/// press reached Windows (else Windows would see the key stay down: held from 98 %, the
/// first down passes, the repeats at 100 % are swallowed, the up must pass).
fn key_step(up_key: bool, down: bool, press: u8, audio: Option<(f32, bool)>) -> (KeyStep, u8) {
    if !down {
        let step = if press == SWALLOWED { KeyStep::Swallow } else { KeyStep::Pass };
        return (step, 0);
    }
    match audio {
        Some((level, muted)) if volume_key_at_end(up_key, level, muted) => (KeyStep::SwallowAndShow, press | SWALLOWED),
        _ => (KeyStep::Pass, press | PASSED),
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
                let (step, press) = key_step(i == 0, down, PRESS[i].load(Ordering::Relaxed), audio);
                PRESS[i].store(press, Ordering::Relaxed);
                match step {
                    KeyStep::Pass => {}
                    KeyStep::SwallowAndShow => {
                        let level = audio.map_or(0.0, |(l, _)| l);
                        // The sink runs outside the hook, which must return at once.
                        let _ = PostThreadMessageW(GetCurrentThreadId(), WM_AT_END, WPARAM(level.to_bits() as usize), LPARAM(0));
                        return LRESULT(1);
                    }
                    KeyStep::Swallow => return LRESULT(1),
                }
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs a press (`true` = key-down) through [`key_step`] at the given levels.
    fn press(up_key: bool, events: &[(bool, f32)]) -> Vec<KeyStep> {
        let mut state = 0;
        events
            .iter()
            .map(|&(down, level)| {
                let (step, next) = key_step(up_key, down, state, Some((level, false)));
                state = next;
                step
            })
            .collect()
    }

    #[test]
    fn only_presses_at_the_end_are_swallowed_with_their_release() {
        use KeyStep::*;
        assert_eq!(press(true, &[(true, 1.0), (true, 1.0), (false, 1.0)]), [SwallowAndShow, SwallowAndShow, Swallow]);
        assert_eq!(press(false, &[(true, 0.0), (false, 0.0)]), [SwallowAndShow, Swallow]);
        assert_eq!(press(false, &[(true, 1.0), (false, 0.98)]), [Pass, Pass], "down from 100 % moves");
        assert_eq!(press(true, &[(true, 0.0), (false, 0.02)]), [Pass, Pass]);
        assert_eq!(
            press(true, &[(true, 0.98), (true, 1.0), (true, 1.0), (false, 1.0)]),
            [Pass, SwallowAndShow, SwallowAndShow, Pass],
            "held from 98 %: Windows saw the key go down, so it sees it go up"
        );
        assert_eq!(press(true, &[(false, 1.0)]), [Pass], "a key-up without a press");
        assert_eq!(key_step(true, true, 0, Some((1.0, true))).0, Pass, "muted: the key unmutes");
        assert_eq!(key_step(true, true, 0, None).0, Pass, "no output / no level yet");
    }

    #[test]
    fn the_last_reported_level_is_read_back() {
        note_audio(Some((0.42, true)));
        assert_eq!(audio(), Some((0.42, true)));
        note_audio(Some((1.0, false)));
        assert_eq!(audio(), Some((1.0, false)));
        note_audio(None);
        assert_eq!(audio(), None, "no output device");
    }
}
