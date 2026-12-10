//! Keyboard control of a hotkey-opened island.
//!
//! The island never takes the keyboard when the mouse opens it (both windows
//! are `WS_EX_NOACTIVATE`). Opened by the global hotkey, it does: [`take`]
//! remembers the window that had the keyboard and activates the hit window
//! (the hotkey press allows `SetForegroundWindow`), so ←/→ seek ∓/+10 s,
//! Space plays / pauses, Tab / Shift+Tab switch pages and Esc closes. Closing
//! ([`release`]) hands the keyboard back to the remembered window.
//!
//! Keys are only acted on while the island holds the keyboard this way.
//!
//! The island's own popups (a right-click menu, the Share sheet) [`hold`] it:
//! while one is up, losing activation does not stop the listening, and the
//! pointer leaving does not collapse the island. When the last one ends, the
//! handler gets [`KeyEvent::HoldEnded`] and decides once
//! (`dyn_core::hold::after_hold`).

/// Seek step of ← / → (seconds).
pub const KEY_SEEK_S: f64 = 10.0;

/// The keys a hotkey-opened island listens to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavKey {
    Left,
    Right,
    Space,
    /// Tab; `back` = with Shift.
    Tab { back: bool },
    Escape,
    /// ↑ / ↓ (and Rex's ⌃P / ⌃N, ⌃K / ⌃J): the Dev page's selection.
    Up,
    Down,
    /// Return: open the selected Dev page row.
    Enter,
}

/// What a key does on the open island.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KeyCommand {
    /// Seek by this many seconds (← −10, → +10).
    Seek(f64),
    TogglePlay,
    /// Move this many pages (Tab +1, Shift+Tab −1), wrapping.
    Page(i32),
    /// Close the island and give the keyboard back.
    Close,
    /// Move the Dev page's selection (−1 up, +1 down).
    Row(i32),
    /// Open the selected Dev page row.
    Open,
}

pub fn key_command(key: NavKey) -> KeyCommand {
    match key {
        NavKey::Left => KeyCommand::Seek(-KEY_SEEK_S),
        NavKey::Right => KeyCommand::Seek(KEY_SEEK_S),
        NavKey::Space => KeyCommand::TogglePlay,
        NavKey::Tab { back } => KeyCommand::Page(if back { -1 } else { 1 }),
        NavKey::Escape => KeyCommand::Close,
        NavKey::Up => KeyCommand::Row(-1),
        NavKey::Down => KeyCommand::Row(1),
        NavKey::Enter => KeyCommand::Open,
    }
}

/// Where a relative seek lands: `position + delta`, kept inside the track
/// (`None` without a known duration).
pub fn seek_target(position: f64, duration: f64, delta: f64) -> Option<f64> {
    (duration.is_finite() && duration > 0.0 && position.is_finite() && delta.is_finite())
        .then(|| (position + delta).clamp(0.0, duration))
}

/// Page `index` moved by `step` among `count` pages, wrapping both ways.
pub fn step_page(index: usize, count: usize, step: i32) -> usize {
    if count == 0 {
        return 0;
    }
    (index as i64 + i64::from(step)).rem_euclid(count as i64) as usize
}

/// Virtual-key codes the island listens to.
pub const VK_TAB: u16 = 0x09;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_SPACE: u16 = 0x20;
pub const VK_LEFT: u16 = 0x25;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_UP: u16 = 0x26;
pub const VK_DOWN: u16 = 0x28;

/// A `WM_KEYDOWN` virtual key (with Shift held or not) as an island key.
pub fn nav_key(vk: u16, shift: bool) -> Option<NavKey> {
    Some(match vk {
        VK_LEFT => NavKey::Left,
        VK_RIGHT => NavKey::Right,
        VK_SPACE => NavKey::Space,
        VK_TAB => NavKey::Tab { back: shift },
        VK_ESCAPE => NavKey::Escape,
        VK_UP => NavKey::Up,
        VK_DOWN => NavKey::Down,
        VK_RETURN => NavKey::Enter,
        _ => return None,
    })
}

/// Rex's list keys with Ctrl held: ⌃P / ⌃K up, ⌃N / ⌃J down.
pub fn ctrl_nav_key(vk: u16) -> Option<NavKey> {
    match vk {
        0x50 | 0x4B => Some(NavKey::Up),
        0x4E | 0x4A => Some(NavKey::Down),
        _ => None,
    }
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use std::cell::Cell;

    use super::{key_command, KeyCommand};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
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
        /// The last popup holding the island ([`hold`]) ended.
        HoldEnded,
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
        /// Popups holding the island open ([`hold`] / [`unhold`]).
        static HOLDS: Cell<u32> = const { Cell::new(0) };
    }

    /// One of the island's popups (a menu, the Share sheet) is up: until the
    /// matching [`unhold`], a lost activation keeps the keyboard mode and the
    /// island does not collapse.
    pub fn hold() {
        HOLDS.with(|h| h.set(h.get() + 1));
    }

    /// A popup from [`hold`] ended. After the last one, the handler gets
    /// [`KeyEvent::HoldEnded`] once the current message is done (so a popup
    /// that opens another — the menu's Share… — keeps the island held).
    pub fn unhold() {
        let left = HOLDS.with(|h| {
            let n = h.get().saturating_sub(1);
            h.set(n);
            n
        });
        if left == 0 {
            crate::ui::post(|| {
                if !held() {
                    emit(KeyEvent::HoldEnded);
                }
            });
        }
    }

    /// A popup holds the island open.
    pub fn held() -> bool {
        HOLDS.with(|h| h.get() > 0)
    }

    /// The island listens and its window has the keyboard (again).
    pub fn has_foreground() -> bool {
        // SAFETY: a plain window query.
        FOCUS.with(|f| f.get()).is_some_and(|f| unsafe { GetForegroundWindow() } == f.hit)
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
                let ctrl = unsafe { GetKeyState(i32::from(VK_CONTROL.0)) } < 0;
                let vk = wparam.0 as u16;
                let key = if ctrl { super::ctrl_nav_key(vk)? } else { nav_key(vk, shift)? };
                emit(KeyEvent::Command(key_command(key)));
                Some(LRESULT(0))
            }
            // A popup of ours took the keyboard: the hold's end decides.
            WM_ACTIVATE if (wparam.0 & 0xffff) as u32 == WA_INACTIVE && active() && !held() => {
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
        // Up / Down / Return move and open the Dev page's selection; letters are not taken.
        assert_eq!(nav_key(VK_UP, false), Some(NavKey::Up));
        assert_eq!(nav_key(VK_DOWN, false), Some(NavKey::Down));
        assert_eq!(nav_key(VK_RETURN, false), Some(NavKey::Enter));
        assert_eq!(nav_key(0x41, false), None);
        // Rex's list keys with Ctrl: P / K up, N / J down.
        assert_eq!(ctrl_nav_key(0x50), Some(NavKey::Up));
        assert_eq!(ctrl_nav_key(0x4B), Some(NavKey::Up));
        assert_eq!(ctrl_nav_key(0x4E), Some(NavKey::Down));
        assert_eq!(ctrl_nav_key(0x4A), Some(NavKey::Down));
        assert_eq!(ctrl_nav_key(0x41), None);
        assert_eq!(key_command(NavKey::Up), KeyCommand::Row(-1));
        assert_eq!(key_command(NavKey::Enter), KeyCommand::Open);
    }

    #[test]
    fn keys_map_to_commands() {
        assert_eq!(key_command(NavKey::Left), KeyCommand::Seek(-10.0));
        assert_eq!(key_command(NavKey::Right), KeyCommand::Seek(10.0));
        assert_eq!(key_command(NavKey::Space), KeyCommand::TogglePlay);
        assert_eq!(key_command(NavKey::Tab { back: false }), KeyCommand::Page(1));
        assert_eq!(key_command(NavKey::Tab { back: true }), KeyCommand::Page(-1));
        assert_eq!(key_command(NavKey::Escape), KeyCommand::Close);
    }

    #[test]
    fn seeks_stay_inside_the_track() {
        assert_eq!(seek_target(30.0, 240.0, 10.0), Some(40.0));
        assert_eq!(seek_target(5.0, 240.0, -10.0), Some(0.0));
        assert_eq!(seek_target(235.0, 240.0, 10.0), Some(240.0));
        assert_eq!(seek_target(5.0, 0.0, 10.0), None);
        assert_eq!(seek_target(f64::NAN, 240.0, 10.0), None);
    }

    #[test]
    fn pages_wrap_both_ways() {
        assert_eq!(step_page(0, 4, 1), 1);
        assert_eq!(step_page(3, 4, 1), 0);
        assert_eq!(step_page(0, 4, -1), 3);
        assert_eq!(step_page(2, 4, -6), 0);
        assert_eq!(step_page(0, 0, 1), 0);
    }
}
