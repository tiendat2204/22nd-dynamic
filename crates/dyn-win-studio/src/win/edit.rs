//! Single-line text fields: a native `EDIT` (dark themed, so it keeps caret,
//! selection, clipboard and accessibility) subclassed for two things:
//!
//! * Enter saves the field (`pane::commit_field`) instead of being a dialog's
//!   default button; leaving the field saves it too (`EN_KILLFOCUS`);
//! * the shortcut field ([`Kind::Hotkey`]) turns a pressed combination
//!   ("Alt+Win+I") into its text and saves it; plain typing still works. Alt
//!   presses don't reach the menu loop (no beep), and the keyboard hook skips
//!   `IsDialogMessage` for it (`keys::route`) so Alt / Ctrl combinations reach it.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RETURN, VK_RWIN, VK_SHIFT};
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::util::{send, wide};
use crate::field::{self, Held};

const SUBCLASS_ID: usize = 0x4544_5431; // "EDT1"
const DLGC_WANTALLKEYS: isize = 0x0004;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Hotkey,
}

/// Subclass a freshly created `EDIT` as a field of `kind`.
pub fn attach(hwnd: HWND, kind: Kind) {
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(proc), SUBCLASS_ID, kind as usize);
    }
}

/// The field's text.
pub fn text(hwnd: HWND) -> String {
    let n = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
    let mut buf = vec![0u16; n + 1];
    let got = unsafe { GetWindowTextW(hwnd, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..got.min(n)])
}

/// Replace the field's text (caret at the end).
pub fn set_text(hwnd: HWND, s: &str) {
    let t = wide(s);
    unsafe {
        let _ = SetWindowTextW(hwnd, windows::core::PCWSTR(t.as_ptr()));
    }
    let end = s.encode_utf16().count();
    send(hwnd, EM_SETSEL, end, end as isize);
}

fn down(vk: u16) -> bool {
    let state = unsafe { GetKeyState(i32::from(vk)) };
    state < 0
}

fn held() -> Held {
    Held {
        ctrl: down(VK_CONTROL.0),
        alt: down(VK_MENU.0),
        shift: down(VK_SHIFT.0),
        win: down(VK_LWIN.0) || down(VK_RWIN.0),
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, id: usize, data: usize) -> LRESULT {
    let kind = if data == Kind::Hotkey as usize { Kind::Hotkey } else { Kind::Text };
    match msg {
        // Enter comes to the field (not the dialog's default button).
        WM_GETDLGCODE if wparam.0 == usize::from(VK_RETURN.0) => {
            LRESULT(unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }.0 | DLGC_WANTALLKEYS)
        }
        WM_KEYDOWN if wparam.0 == usize::from(VK_RETURN.0) && kind == Kind::Text => {
            commit(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if kind == Kind::Hotkey => {
            if let Some(combo) = field::captured(held(), wparam.0 as u16) {
                set_text(hwnd, &combo);
                commit(hwnd);
                return LRESULT(0);
            }
            if wparam.0 == usize::from(VK_RETURN.0) {
                commit(hwnd);
                return LRESULT(0);
            }
            if msg == WM_SYSKEYDOWN {
                // Alt held: no menu loop.
                return LRESULT(0);
            }
            unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
        }
        // The characters of a captured combination (Ctrl+I's tab, Alt's
        // menu letters) are not typed.
        WM_SYSCHAR | WM_SYSKEYUP if kind == Kind::Hotkey => LRESULT(0),
        WM_CHAR if kind == Kind::Hotkey && (held().ctrl || held().win || wparam.0 == 0x0D) => LRESULT(0),
        WM_CHAR if wparam.0 == 0x0D => LRESULT(0),
        WM_NCDESTROY => {
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(proc), id);
            }
            unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

fn commit(hwnd: HWND) {
    if let Some(s) = super::studio() {
        super::pane::commit_field(&s, hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip_through_the_subclass_data() {
        assert_eq!(Kind::Text as usize, 0);
        assert_eq!(Kind::Hotkey as usize, 1);
    }
}
