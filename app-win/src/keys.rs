//! Keyboard control of a hotkey-opened island.
//!
//! The island never takes the keyboard when the mouse opens it (both windows
//! are `WS_EX_NOACTIVATE`). Opened by the global hotkey, it does: [`take`]
//! remembers the window that had the keyboard and activates the hit window
//! (the hotkey press allows `SetForegroundWindow`), so ←/→ seek ∓/+10 s,
//! Space plays / pauses, Tab / Shift+Tab switch pages and Esc closes. Closing
//! ([`release`]) hands the keyboard back to the remembered window.
//!
//! Keys are only acted on while the island holds the keyboard this way; the
//! mapping itself is `dyn_core::gesture` (shared with macOS).

use dyn_core::gesture::NavKey;

/// Virtual-key codes the island listens to.
pub const VK_TAB: u16 = 0x09;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_SPACE: u16 = 0x20;
pub const VK_LEFT: u16 = 0x25;
pub const VK_RIGHT: u16 = 0x27;

/// A `WM_KEYDOWN` virtual key (with Shift held or not) as an island key.
pub fn nav_key(vk: u16, shift: bool) -> Option<NavKey> {
    Some(match vk {
        VK_LEFT => NavKey::Left,
        VK_RIGHT => NavKey::Right,
        VK_SPACE => NavKey::Space,
        VK_TAB => NavKey::Tab { back: shift },
        VK_ESCAPE => NavKey::Escape,
        _ => return None,
    })
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use std::cell::Cell;

    use dyn_core::gesture::{key_command, KeyCommand};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, IsWindow, SetForegroundWindow, WA_INACTIVE, WM_ACTIVATE, WM_KEYDOWN,
    };

    use super::nav_key;

    /// What the keyboard asks of the island.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum KeyEvent {
        Command(KeyCommand),
        /// The island lost the keyboard to another window (a click elsewhere,
        /// Alt+Tab): it no longer listens.
        Deactivated,
    }

    #[derive(Clone, Copy)]
    struct Focus {
        /// The hit window that holds the keyboard.
        hit: HWND,
        /// Who had it before (gets it back on [`release`]).
        prev: Option<HWND>,
    }

    thread_local! {
        static FOCUS: Cell<Option<Focus>> = const { Cell::new(None) };
        static HANDLER: Cell<Option<fn(KeyEvent)>> = const { Cell::new(None) };
    }

    /// Who acts on the keys (the controller).
    pub fn set_handler(f: fn(KeyEvent)) {
        HANDLER.with(|h| h.set(Some(f)));
    }

    /// The island listens to the keyboard ([`take`] without a [`release`] since).
    pub fn active() -> bool {
        FOCUS.with(|f| f.get().is_some())
    }

    /// Take the keyboard on `hit` (the hotkey opened the island), remembering
    /// the window that had it. Keys act even if Windows refused the activation
    /// (they then only come from our own posts).
    pub fn take(hit: HWND) {
        // SAFETY: plain window queries / activation of our own window.
        unsafe {
            let fg = GetForegroundWindow();
            let prev = FOCUS.with(|f| f.get()).and_then(|f| f.prev);
            let prev = if fg.is_invalid() || fg == hit { prev } else { Some(fg) };
            FOCUS.with(|f| f.set(Some(Focus { hit, prev })));
            let _ = SetForegroundWindow(hit);
        }
    }

    /// Stop listening; `restore`: hand the keyboard back to the window that had
    /// it (only if the island still holds it — the user may have moved on).
    pub fn release(restore: bool) {
        let Some(f) = FOCUS.with(|x| x.take()) else { return };
        if !restore {
            return;
        }
        // SAFETY: plain window queries; `prev` is checked to still exist.
        unsafe {
            if GetForegroundWindow() == f.hit {
                if let Some(p) = f.prev.filter(|&p| IsWindow(Some(p)).as_bool()) {
                    let _ = SetForegroundWindow(p);
                }
            }
        }
    }

    fn emit(e: KeyEvent) {
        if let Some(h) = HANDLER.with(|h| h.get()) {
            h(e);
        }
    }

    /// The hit window's keyboard messages. `None` = not ours.
    pub fn message(_hwnd: HWND, msg: u32, wparam: WPARAM, _lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_KEYDOWN if active() => {
                // SAFETY: reads this thread's key state.
                let shift = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0;
                let key = nav_key(wparam.0 as u16, shift)?;
                emit(KeyEvent::Command(key_command(key)));
                Some(LRESULT(0))
            }
            WM_ACTIVATE if (wparam.0 & 0xffff) as u32 == WA_INACTIVE && active() => {
                FOCUS.with(|f| f.set(None));
                emit(KeyEvent::Deactivated);
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_space_tab_and_escape_are_the_islands_keys() {
        assert_eq!(nav_key(VK_LEFT, false), Some(NavKey::Left));
        assert_eq!(nav_key(VK_RIGHT, true), Some(NavKey::Right));
        assert_eq!(nav_key(VK_SPACE, false), Some(NavKey::Space));
        assert_eq!(nav_key(VK_TAB, false), Some(NavKey::Tab { back: false }));
        assert_eq!(nav_key(VK_TAB, true), Some(NavKey::Tab { back: true }));
        assert_eq!(nav_key(VK_ESCAPE, false), Some(NavKey::Escape));
        // Letters, Enter, Up / Down are not taken.
        for vk in [0x41, 0x0D, 0x26, 0x28] {
            assert_eq!(nav_key(vk, false), None);
        }
    }
}
