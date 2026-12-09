//! The global hotkey on Windows: `RegisterHotKey` on a thread of its own (the hotkey is bound
//! to that thread's message queue, so no window is needed). The thread sleeps in
//! `GetMessageW` and sends `Event::Hotkey` on each press; dropping the hotkey posts `WM_QUIT`
//! to that thread, which unregisters it.

use dyn_core::hotkey::{Hotkey, HotkeyAction};
use dyn_core::{Event, EventSink};
use std::thread::JoinHandle;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_NOREPEAT};
use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, PeekMessageW, PostThreadMessageW, MSG, PM_NOREMOVE, WM_HOTKEY, WM_QUIT};

const ID: i32 = 0x22D;

/// A registered global hotkey; dropping it unregisters it.
pub struct GlobalHotkey {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl GlobalHotkey {
    /// Registers `hotkey`; each press sends `Event::Hotkey(action)` to `sink`. Fails when
    /// another app (or Windows) already owns the combination.
    pub fn register(hotkey: Hotkey, action: HotkeyAction, sink: EventSink) -> Result<GlobalHotkey, String> {
        let (tx, rx) = std::sync::mpsc::channel::<Result<u32, String>>();
        let thread = std::thread::Builder::new()
            .name("dyn-win-hotkey".into())
            .spawn(move || run(hotkey, action, sink, tx))
            .map_err(|e| e.to_string())?;
        match rx.recv() {
            Ok(Ok(thread_id)) => Ok(GlobalHotkey { thread_id, thread: Some(thread) }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err("hotkey thread ended".into())
            }
        }
    }
}

impl Drop for GlobalHotkey {
    fn drop(&mut self) {
        // SAFETY: posts to our own hotkey thread's queue (created before `register` returned).
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(hotkey: Hotkey, action: HotkeyAction, sink: EventSink, tx: std::sync::mpsc::Sender<Result<u32, String>>) {
    let mut msg = MSG::default();
    // SAFETY: creates this thread's message queue before its id is handed out, so a
    // PostThreadMessageW from `Drop` cannot be lost.
    unsafe {
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
    }
    let mods = HOT_KEY_MODIFIERS(hotkey.win_modifiers()) | MOD_NOREPEAT;
    // SAFETY: registers on this thread (no window); unregistered below on the same thread.
    if let Err(e) = unsafe { RegisterHotKey(None, ID, mods, u32::from(hotkey.vk())) } {
        let _ = tx.send(Err(format!("{} is taken: {e}", hotkey.label_windows())));
        return;
    }
    // SAFETY: plain call.
    let _ = tx.send(Ok(unsafe { GetCurrentThreadId() }));
    // SAFETY: standard message loop on this thread; WM_QUIT ends it.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_HOTKEY && msg.wParam.0 == ID as usize {
                sink(Event::Hotkey(action));
            }
        }
        let _ = UnregisterHotKey(None, ID);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// Registers an unlikely combination and releases it; a second registration of the same
    /// combination while the first holds it fails.
    #[test]
    fn registers_and_unregisters() {
        let hk = Hotkey::parse("Ctrl+Alt+Shift+Win+F19").unwrap();
        let sink: EventSink = Arc::new(|_| {});
        let first = GlobalHotkey::register(hk, HotkeyAction::ToggleIsland, sink.clone()).expect("register");
        assert!(GlobalHotkey::register(hk, HotkeyAction::ToggleIsland, sink.clone()).is_err(), "already taken");
        drop(first);
        let again = GlobalHotkey::register(hk, HotkeyAction::ToggleIsland, sink).expect("free again after drop");
        drop(again);
    }
}
