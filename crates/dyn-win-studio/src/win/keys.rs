//! Keyboard and wheel routing while the Studio is open.
//!
//! The host app owns the message loop and knows nothing about the Studio, so a
//! `WH_GETMESSAGE` hook on the UI thread (installed on open, removed on close)
//! does the two things a dialog loop would:
//!
//! * `IsDialogMessage` for Tab / Shift+Tab / arrows / Esc inside the window;
//! * mouse-wheel messages anywhere over the window scroll the pane (trackbars
//!   and combo boxes would otherwise change value under the cursor);
//! * the search field: Ctrl+F reaches it, Enter / Down open the first result,
//!   Esc empties it (and only then closes the window).

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use std::rc::Rc;

use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::util::send;
use super::{find, pane, studio, window, Studio};

pub fn install(s: &Studio) {
    if !s.hook.get().is_invalid() {
        return;
    }
    let hook = unsafe { SetWindowsHookExW(WH_GETMESSAGE, Some(proc), None, GetCurrentThreadId()) };
    if let Ok(h) = hook {
        s.hook.set(h);
    }
}

pub fn remove(s: &Studio) {
    let h = s.hook.replace(HHOOK::default());
    if !h.is_invalid() {
        unsafe {
            let _ = UnhookWindowsHookEx(h);
        }
    }
}

unsafe extern "system" fn proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && is_remove(wparam.0) {
        // SAFETY: for WH_GETMESSAGE `lparam` points to the MSG being delivered.
        let msg = unsafe { &mut *(lparam.0 as *mut MSG) };
        if let Some(s) = studio() {
            route(&s, msg);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// `WH_GETMESSAGE`'s `wparam`: whether the message is being removed from the queue.
/// A bit test: newer systems OR other flags (`PM_QS_*`, `PM_NOYIELD`) into the value, so
/// comparing for equality with `PM_REMOVE` would miss real deliveries.
fn is_remove(wparam: usize) -> bool {
    wparam as u32 & PM_REMOVE.0 != 0
}

fn belongs(main: HWND, h: HWND) -> bool {
    !main.0.is_null() && (h == main || unsafe { IsChild(main, h).as_bool() })
}

/// Search keys: `true` when the key was used (and must not reach anything else).
fn search_key(s: &Rc<Studio>, msg: &MSG, focus: HWND, in_field: bool) -> bool {
    let search = s.search.get();
    if search.0.is_null() {
        return false;
    }
    let in_search = focus == search;
    let key = msg.wParam.0;
    if msg.message == WM_CHAR {
        // Enter / Esc in the field would beep.
        return in_search && (key == 0x0D || key == 0x1B);
    }
    if msg.message != WM_KEYDOWN {
        return false;
    }
    let ctrl = unsafe { GetKeyState(i32::from(VK_CONTROL.0)) } < 0;
    if ctrl && key == usize::from(b'F') {
        find::focus(s);
        return true;
    }
    let searching = find::active(s);
    if key == usize::from(VK_ESCAPE.0) && searching && (in_search || !in_field) {
        find::clear(s);
        return true;
    }
    if in_search && searching && (key == usize::from(VK_RETURN.0) || key == usize::from(VK_DOWN.0)) {
        // The first result (or the one picked already), opened; the list takes the keyboard on Down.
        let nav = s.nav.get();
        let i = usize::try_from(send(nav, LB_GETCURSEL, 0, 0).0).unwrap_or(0);
        if find::target(s, i).is_some() {
            send(nav, LB_SETCURSEL, i, 0);
            window::jump(s, i);
            if key == usize::from(VK_DOWN.0) {
                unsafe {
                    let _ = SetFocus(Some(nav));
                }
            }
        }
        return true;
    }
    false
}

fn route(s: &Rc<Studio>, msg: &mut MSG) {
    let main = s.hwnd.get();
    if !belongs(main, msg.hwnd) {
        return;
    }
    match msg.message {
        WM_MOUSEWHEEL => {
            msg.hwnd = s.pane.get();
        }
        WM_KEYDOWN | WM_KEYUP | WM_CHAR | WM_SYSKEYDOWN | WM_SYSKEYUP | WM_SYSCHAR => {
            let was_tab = msg.message == WM_KEYDOWN && msg.wParam.0 == usize::from(VK_TAB.0);
            // A text field types (and the shortcut field captures Alt / Ctrl
            // combinations) itself; only Tab moves on.
            let focus = unsafe { GetFocus() };
            let in_field = {
                let ui = s.ui.borrow();
                ui.ctls.iter().any(|c| c.hwnd == focus && c.kind.is_field())
            };
            if search_key(s, msg, focus, in_field) {
                msg.message = WM_NULL;
                return;
            }
            let tab_key = msg.wParam.0 == usize::from(VK_TAB.0) && matches!(msg.message, WM_KEYDOWN | WM_KEYUP | WM_CHAR);
            if in_field && !tab_key {
                return;
            }
            if unsafe { IsDialogMessageW(main, msg).as_bool() } {
                msg.message = WM_NULL;
                if was_tab {
                    let f = unsafe { GetFocus() };
                    pane::ensure_visible(s, f);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_removed_message_is_detected_with_or_without_other_peek_flags() {
        assert!(is_remove(PM_REMOVE.0 as usize));
        // PM_REMOVE | PM_NOYIELD, PM_REMOVE | PM_QS_INPUT: what a loop that asks for only
        // some message classes produces.
        assert!(is_remove(PM_REMOVE.0 as usize | 0x0002));
        assert!(is_remove(PM_REMOVE.0 as usize | 0x1C00_0000));
    }

    #[test]
    fn a_message_left_in_the_queue_is_not() {
        assert!(!is_remove(PM_NOREMOVE.0 as usize));
        assert!(!is_remove(PM_NOREMOVE.0 as usize | 0x0002));
        assert!(!is_remove(0x1C00_0000));
    }
}
