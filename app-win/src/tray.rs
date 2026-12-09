//! The notification-area icon: a left click opens the Studio, a right click
//! opens a small menu (Studio…, Hide / Show island, Open on hover, Web
//! Browsing Mode, Lyrics, Quit 22nd Dynamic). Hiding the island lasts for the
//! session only (not saved), like DynamicRust's tray toggle.
//!
//! * The icon is the executable's own (resource id 1, `res/app.ico`).
//! * It uses `NOTIFYICON_VERSION_4`, so the keyboard (Enter / the menu key on
//!   the focused icon) works and the click position arrives with the message;
//!   `NIF_SHOWTIP` keeps the tooltip, which version 4 otherwise suppresses.
//! * `TaskbarCreated` re-adds the icon after Explorer restarts.
//! * The menu is read from the settings every time it opens, so it is always
//!   in the current language and shows the current toggles; a toggle is a
//!   [`settings::update`], applied and saved like any Studio change.
//! * Quit ends the message loop (`PostQuitMessage`), the app's one quit path.
//!
//! Dev flag (debug builds): `--demo-tray-menu` opens the menu at the icon 0.9 s
//! after start and closes it again after 3.6 s (screenshots).
//!
//! Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/tray.rs, modified 2026-12-08
//! (the resource-less window handling and the re-add path).

use std::cell::Cell;

use dyn_settings::i18n::t_in;
use dyn_settings::{Config, Language};
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, LoadImageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, HICON, IMAGE_ICON, LR_SHARED, WM_APP, WM_CONTEXTMENU, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::menu::{popup_menu, Item, Place};
use crate::settings;

// ------------------------------------------------------------------ menu model

pub const ID_STUDIO: u32 = 1;
pub const ID_HOVER: u32 = 2;
pub const ID_WEB: u32 = 3;
pub const ID_LYRICS: u32 = 4;
pub const ID_QUIT: u32 = 5;
pub const ID_VISIBLE: u32 = 6;
/// Keep Awake on / off (checked while on), and on for an hour.
pub const ID_AWAKE: u32 = 7;
pub const ID_AWAKE_HOUR: u32 = 8;

/// The tray menu for the current settings, in the settings' language;
/// `hidden`: the island is hidden from this menu (the item shows it again).
pub fn menu_items(cfg: &Config, hidden: bool, awake: bool) -> Vec<Item> {
    let lang = cfg.system.language;
    vec![
        Item::new(ID_STUDIO, format!("{}…", t_in(lang, "studio.title")), false),
        Item::new(ID_VISIBLE, t_in(lang, if hidden { "menu.show_island" } else { "menu.hide_island" }), false),
        Item::separator(),
        Item::new(ID_HOVER, t_in(lang, "island.hover_open"), cfg.island.hover_open),
        Item::new(ID_WEB, t_in(lang, "media.web_browsing_mode"), cfg.media.web_browsing_mode),
        Item::new(ID_LYRICS, t_in(lang, "section.lyrics"), cfg.lyrics.enabled),
        Item::separator(),
        Item::new(ID_AWAKE, t_in(lang, "keep_awake"), awake),
        Item::new(ID_AWAKE_HOUR, t_in(lang, "keep_awake.hour"), false),
        Item::separator(),
        Item::new(ID_QUIT, t_in(lang, "menu.quit"), false),
    ]
}

/// The settings change a toggle command makes (`None` for the other commands).
pub fn toggle_edit(id: u32) -> Option<fn(&mut Config)> {
    Some(match id {
        ID_HOVER => |c: &mut Config| c.island.hover_open = !c.island.hover_open,
        ID_WEB => |c: &mut Config| c.media.web_browsing_mode = !c.media.web_browsing_mode,
        ID_LYRICS => |c: &mut Config| c.lyrics.enabled = !c.lyrics.enabled,
        _ => return None,
    })
}

// ------------------------------------------------------------------ tray window

/// Callback message of the notification icon.
const WM_TRAY: u32 = WM_APP + 2;
const NIN_SELECT: u32 = 0x400;
const NIN_KEYSELECT: u32 = 0x401;
const ICON_ID: u32 = 1;

thread_local! {
    /// The tray window and `TaskbarCreated`, for the window procedure.
    static TRAY: Cell<Option<(HWND, u32)>> = const { Cell::new(None) };
}

/// Small-icon size for the system DPI (16 px at 100 %).
fn icon_size() -> i32 {
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    (16 * dpi / 96).clamp(16, 64) as i32
}

/// The executable's icon (resource id 1) at the small-icon size. Shared: the
/// system owns it, nothing to destroy.
fn app_icon() -> HICON {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return HICON::default() };
        let size = icon_size();
        // MAKEINTRESOURCE(1).
        let id = PCWSTR(std::ptr::without_provenance(1));
        LoadImageW(Some(module.into()), id, IMAGE_ICON, size, size, LR_SHARED)
            .map(|h| HICON(h.0))
            .unwrap_or_default()
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: ICON_ID, ..Default::default() }
}

/// Tooltip text, in `lang`.
fn with_tip(nid: &mut NOTIFYICONDATAW, lang: Language) {
    nid.szTip = [0; 128];
    for (i, ch) in t_in(lang, "app.name").encode_utf16().take(127).enumerate() {
        nid.szTip[i] = ch;
    }
}

/// Add the icon (also after Explorer restarted).
fn add(hwnd: HWND) {
    let mut nid = data(hwnd);
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = app_icon();
    with_tip(&mut nid, settings::language());
    unsafe {
        if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
            nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
        }
    }
}

fn show_menu(hwnd: HWND, at: POINT) {
    let hidden = crate::controller::island_hidden();
    let awake = crate::backends::keep_awake().on;
    let items = menu_items(&settings::current(), hidden, awake);
    // No borrow of any app state is held while the menu runs its loop.
    match popup_menu(hwnd, &items, at, Place::Above) {
        Some(ID_STUDIO) => settings::open_studio(None),
        Some(ID_VISIBLE) => crate::controller::set_island_hidden(!hidden),
        Some(ID_QUIT) => unsafe { PostQuitMessage(0) },
        Some(ID_AWAKE) => crate::controller::action(if awake { "keep-awake:off" } else { "keep-awake:on" }),
        Some(ID_AWAKE_HOUR) => crate::controller::action("keep-awake:60"),
        Some(id) => {
            if let Some(edit) = toggle_edit(id) {
                settings::update(edit);
            }
        }
        None => {}
    }
}

extern "system" fn tray_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let taskbar_created = TRAY.with(|t| t.get()).map_or(0, |(_, m)| m);
    match msg {
        WM_TRAY => {
            match (lparam.0 as u32) & 0xFFFF {
                NIN_SELECT | NIN_KEYSELECT => settings::open_studio(None),
                WM_CONTEXTMENU => {
                    // Version 4: the click position is in wParam (screen coordinates).
                    let at = POINT { x: (wparam.0 & 0xFFFF) as i16 as i32, y: ((wparam.0 >> 16) & 0xFFFF) as i16 as i32 };
                    show_menu(hwnd, at);
                }
                _ => {}
            }
            LRESULT(0)
        }
        #[cfg(debug_assertions)]
        windows::Win32::UI::WindowsAndMessaging::WM_TIMER => {
            demo::timer(hwnd, wparam.0);
            LRESULT(0)
        }
        m if m != 0 && m == taskbar_created => {
            add(hwnd);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The notification-area icon. Dropping it removes the icon.
pub struct Tray {
    hwnd: HWND,
}

impl Tray {
    /// Add the icon. The menu and the Studio work on [`crate::settings`].
    pub fn new() -> Result<Tray> {
        unsafe {
            let hinstance = GetModuleHandleW(None)?;
            let class = w!("22ndDynamic.Tray");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(tray_proc),
                hInstance: hinstance.into(),
                lpszClassName: class,
                ..Default::default()
            });
            // A hidden top-level window: it has to be top-level to receive
            // the `TaskbarCreated` broadcast (message-only windows do not).
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class,
                w!("22nd Dynamic tray"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance.into()),
                None,
            )?;
            TRAY.with(|t| t.set(Some((hwnd, RegisterWindowMessageW(w!("TaskbarCreated"))))));
            add(hwnd);
            #[cfg(debug_assertions)]
            demo::arm(hwnd);
            Ok(Tray { hwnd })
        }
    }

    /// The language changed: re-word the tooltip.
    pub fn set_language(&self, lang: Language) {
        let mut nid = data(self.hwnd);
        nid.uFlags = NIF_TIP | NIF_SHOWTIP;
        with_tip(&mut nid, lang);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data(self.hwnd));
            let _ = DestroyWindow(self.hwnd);
        }
        TRAY.with(|t| t.set(None));
    }
}

/// `--demo-tray-menu` (debug builds).
#[cfg(debug_assertions)]
mod demo {
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::UI::Shell::{Shell_NotifyIconGetRect, NOTIFYICONIDENTIFIER};
    use windows::Win32::UI::WindowsAndMessaging::{EndMenu, GetCursorPos, KillTimer, SetTimer};

    const OPEN: usize = 1;
    const CLOSE: usize = 2;

    pub fn arm(hwnd: HWND) {
        if std::env::args().any(|a| a == "--demo-tray-menu") {
            unsafe {
                SetTimer(Some(hwnd), OPEN, 900, None);
            }
        }
    }

    pub fn timer(hwnd: HWND, id: usize) {
        unsafe {
            let _ = KillTimer(Some(hwnd), id);
            match id {
                OPEN => {
                    let ident = NOTIFYICONIDENTIFIER {
                        cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
                        hWnd: hwnd,
                        uID: super::ICON_ID,
                        ..Default::default()
                    };
                    let at = match Shell_NotifyIconGetRect(&ident) {
                        Ok(r) => POINT { x: (r.left + r.right) / 2, y: r.top },
                        Err(_) => {
                            let mut p = POINT::default();
                            let _ = GetCursorPos(&mut p);
                            p
                        }
                    };
                    SetTimer(Some(hwnd), CLOSE, 2700, None);
                    super::show_menu(hwnd, at);
                }
                CLOSE => {
                    let _ = EndMenu();
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        Config::default()
    }

    #[test]
    fn menu_has_the_documented_rows() {
        let items = menu_items(&cfg(), false, false);
        let ids: Vec<u32> = items.iter().map(|i| i.id).collect();
        assert_eq!(ids, [ID_STUDIO, ID_VISIBLE, 0, ID_HOVER, ID_WEB, ID_LYRICS, 0, ID_AWAKE, ID_AWAKE_HOUR, 0, ID_QUIT]);
        assert!(items[2].separator && items[6].separator && items[9].separator);
        assert_eq!(items[7].text, "Keep Awake");
        assert_eq!(items[8].text, "Keep Awake for 1 hour");
        assert_eq!(items[0].text, "Studio…");
        assert_eq!(items[1].text, "Hide island");
        assert_eq!(items[3].text, "Open on hover");
        assert_eq!(items[4].text, "Web Browsing Mode");
        assert_eq!(items[5].text, "Lyrics");
        assert_eq!(items[10].text, "Quit 22nd Dynamic");
        // Hidden: the same item shows it again.
        assert_eq!(menu_items(&cfg(), true, false)[1].text, "Show island");
        assert!(!menu_items(&cfg(), true, false)[1].checked);
    }

    #[test]
    fn checked_states_follow_the_settings() {
        let mut c = cfg();
        c.island.hover_open = true;
        c.media.web_browsing_mode = false;
        c.lyrics.enabled = true;
        let items = menu_items(&c, false, true);
        let checked = |id| items.iter().find(|i| i.id == id).unwrap().checked;
        assert!(checked(ID_AWAKE) && !checked(ID_AWAKE_HOUR));
        assert!(checked(ID_HOVER));
        assert!(!checked(ID_WEB));
        assert!(checked(ID_LYRICS));
        assert!(!checked(ID_STUDIO) && !checked(ID_QUIT));
    }

    #[test]
    fn menu_is_localized() {
        let mut c = cfg();
        c.system.language = Language::Vi;
        let items = menu_items(&c, false, false);
        assert_eq!(items[0].text, "Studio…");
        assert_eq!(items[1].text, "Ẩn đảo");
        assert_eq!(items[3].text, "Mở khi di chuột");
        assert_eq!(items[5].text, "Lời bài hát");
        assert_eq!(items[7].text, "Giữ máy thức");
        assert_eq!(items[10].text, "Thoát 22nd Dynamic");
        c.system.language = Language::Zh;
        assert_eq!(menu_items(&c, true, false)[1].text, "显示灵动岛");
        assert_eq!(menu_items(&c, false, false)[10].text, "退出 22nd Dynamic");
    }

    #[test]
    fn toggles_flip_their_own_setting_only() {
        let before = cfg();
        for (id, check) in [
            (ID_HOVER, (|c: &Config| c.island.hover_open) as fn(&Config) -> bool),
            (ID_WEB, |c: &Config| c.media.web_browsing_mode),
            (ID_LYRICS, |c: &Config| c.lyrics.enabled),
        ] {
            let mut c = before.clone();
            toggle_edit(id).unwrap()(&mut c);
            assert_ne!(check(&c), check(&before), "toggle {id}");
            // Toggling twice restores everything.
            toggle_edit(id).unwrap()(&mut c);
            assert_eq!(c, before, "toggle {id} twice");
        }
        assert!(toggle_edit(ID_STUDIO).is_none());
        assert!(toggle_edit(ID_QUIT).is_none());
        assert!(toggle_edit(ID_VISIBLE).is_none(), "session only, not a setting");
    }

    #[test]
    fn the_exe_icon_loads() {
        // Resource id 1 is linked into every build of the binary (tests too).
        assert!(!app_icon().0.is_null());
    }
}
