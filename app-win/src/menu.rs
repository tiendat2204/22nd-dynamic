//! Popup menus for the tray icon and the island's own controls (the timer's
//! custom length): a small item model and [`popup_menu`].
//!
//! Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/tray.rs, modified 2026-12-08
//! (the `WS_EX_NOACTIVATE` foreground trick).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;

use windows::core::{w, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetForegroundWindow, GetWindowLongW, IsWindow, PostMessageW,
    SetForegroundWindow, SetWindowLongW, TrackPopupMenu, GWL_EXSTYLE, HMENU, MF_CHECKED, MF_SEPARATOR, MF_STRING,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN, WM_NULL,
    WS_EX_NOACTIVATE,
};

/// One row of a popup menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: u32,
    pub text: String,
    pub checked: bool,
    pub separator: bool,
}

impl Item {
    pub fn new(id: u32, text: impl Into<String>, checked: bool) -> Item {
        Item { id, text: text.into(), checked, separator: false }
    }

    pub fn separator() -> Item {
        Item { id: 0, text: String::new(), checked: false, separator: true }
    }
}

/// Which side of the anchor point a popup menu opens on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The menu's bottom edge at the point (the tray icon sits in the taskbar).
    Above,
    /// The menu's top edge at the point (a button inside the island).
    Below,
}

/// Let the process's popup menus follow the system theme (dark in dark mode).
/// Uses the two undocumented uxtheme ordinals every themed Win32 app uses
/// (135 `SetPreferredAppMode`, 136 `FlushMenuThemes`); failure is harmless.
fn enable_dark_menus() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(ux) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        if let Some(f) = GetProcAddress(ux, PCSTR(135 as *const u8)) {
            let set_mode: extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set_mode(1); // AllowDark: follow the system setting
        }
        if let Some(f) = GetProcAddress(ux, PCSTR(136 as *const u8)) {
            let flush: extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    });
}

static MENU_OPEN: AtomicBool = AtomicBool::new(false);

/// Show a popup menu at screen point `at` and return the chosen item's id
/// (`None` if dismissed). Blocks in the menu's own loop.
///
/// `owner` must be a window of this thread. Windows only dismisses a popup
/// when you click elsewhere if the owner is the foreground window, and the
/// island's windows are `WS_EX_NOACTIVATE`: that style is lifted for the
/// duration, and the previous foreground window gets the focus back after.
pub fn popup_menu(owner: HWND, items: &[Item], at: POINT, place: Place) -> Option<u32> {
    if MENU_OPEN.swap(true, Ordering::AcqRel) {
        return None;
    }
    enable_dark_menus();
    // The menu takes the pointer (and, from the tray, the keyboard): keep a
    // hotkey-opened island open and listening meanwhile.
    crate::keys::hold();
    let chosen = unsafe { track(owner, items, at, place) };
    crate::keys::unhold();
    MENU_OPEN.store(false, Ordering::Release);
    chosen
}

unsafe fn track(owner: HWND, items: &[Item], at: POINT, place: Place) -> Option<u32> {
    let menu: HMENU = CreatePopupMenu().ok()?;
    let texts: Vec<Vec<u16>> = items.iter().map(|i| i.text.encode_utf16().chain(std::iter::once(0)).collect()).collect();
    for (item, text) in items.iter().zip(&texts) {
        if item.separator {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        } else {
            let flags = if item.checked { MF_STRING | MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(menu, flags, item.id as usize, PCWSTR(text.as_ptr()));
        }
    }
    let previous = GetForegroundWindow();
    let ex = GetWindowLongW(owner, GWL_EXSTYLE);
    let lifted = ex & WS_EX_NOACTIVATE.0 as i32 != 0;
    if lifted {
        SetWindowLongW(owner, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE.0 as i32));
    }
    let _ = SetForegroundWindow(owner);
    let vertical = match place {
        Place::Above => TPM_BOTTOMALIGN,
        Place::Below => TPM_TOPALIGN,
    };
    let cmd = TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | vertical | TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_RETURNCMD,
        at.x,
        at.y,
        None,
        owner,
        None,
    );
    if lifted {
        SetWindowLongW(owner, GWL_EXSTYLE, GetWindowLongW(owner, GWL_EXSTYLE) | WS_EX_NOACTIVATE.0 as i32);
    }
    // KB135788: lets the menu close cleanly on the next click.
    let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);
    // Hand the focus back to whatever had it (unless the menu's own click moved
    // it elsewhere already).
    if !previous.0.is_null() && previous != owner && GetForegroundWindow() == owner && IsWindow(Some(previous)).as_bool() {
        let _ = SetForegroundWindow(previous);
    }
    (cmd.0 > 0).then_some(cmd.0 as u32)
}
