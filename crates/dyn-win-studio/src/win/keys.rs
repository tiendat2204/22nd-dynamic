//! Keyboard and wheel routing while the Studio is open.
//!
//! The host app owns the message loop and knows nothing about the Studio, so a
//! `WH_GETMESSAGE` hook on the UI thread (installed on open, removed on close)
//! does the two things a dialog loop would:
//!
//! * `IsDialogMessage` for Tab / Shift+Tab / arrows / Esc inside the window;
//! * mouse-wheel messages anywhere over the window scroll the pane (trackbars
//!   and combo boxes would otherwise change value under the cursor).

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::{pane, studio, Studio};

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
    if code >= 0 && wparam.0 as u32 == PM_REMOVE.0 {
        // SAFETY: for WH_GETMESSAGE `lparam` points to the MSG being delivered.
        let msg = unsafe { &mut *(lparam.0 as *mut MSG) };
        if let Some(s) = studio() {
            route(&s, msg);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn belongs(main: HWND, h: HWND) -> bool {
    !main.0.is_null() && (h == main || unsafe { IsChild(main, h).as_bool() })
}

fn route(s: &Studio, msg: &mut MSG) {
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
