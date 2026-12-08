//! The notification-area icon: a left click opens the Studio, a right click
//! opens a small menu (Studio…, Open on hover, Web Browsing Mode, Lyrics,
//! Quit 22nd Dynamic).
//!
//! * The icon is generated (no `.ico` ships with the Windows build yet): the
//!   island's capsule, a dark pill with a light ring and a camera dot.
//! * It uses `NOTIFYICON_VERSION_4`, so the keyboard (Enter / the menu key on
//!   the focused icon) works and the click position arrives with the message.
//! * `TaskbarCreated` re-adds the icon after Explorer restarts.
//! * The menu is read from the settings every time it opens, so it is always
//!   in the current language and shows the current toggles; a toggle is a
//!   [`SettingsHost::update`], which the app applies and saves like any other
//!   change.
//!
//! Dev flag: `--demo-tray-menu` opens the menu at the icon 0.9 s after start
//! and closes it again after 3.6 s (screenshots).
//!
//! Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/tray.rs, modified 2026-12-08
//! (the context menu with the `WS_EX_NOACTIVATE` foreground trick, the
//! resource-less icon handling and the re-add path).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Once;

use dyn_settings::i18n::t_in;
use dyn_settings::Config;
use dyn_win_studio::{ConfigEdit, StudioHost};
use windows::core::{w, Result, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconGetRect, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION,
    NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, EndMenu, GetCursorPos, GetWindowLongW, KillTimer, PostMessageW, RegisterClassW,
    RegisterWindowMessageW, SetForegroundWindow, SetTimer, SetWindowLongW, TrackPopupMenu, GWL_EXSTYLE, HICON,
    HMENU, ICONINFO, MF_CHECKED, MF_SEPARATOR, MF_STRING, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_NULL, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_POPUP,
};

/// What the tray needs from the app's settings: read them, change them.
/// (The same two operations the Studio needs, so one handle serves both.)
pub trait SettingsHost {
    /// A copy of the current settings.
    fn current(&self) -> Config;
    /// Apply a change. The host clamps, notifies listeners and saves.
    fn update(&self, f: Edit);
}

/// Settings held in memory only: for the demo flags and tests. The real app
/// passes its settings store instead.
pub struct MemorySettings(RefCell<Config>);

impl MemorySettings {
    pub fn new(cfg: Config) -> MemorySettings {
        MemorySettings(RefCell::new(cfg))
    }
}

impl SettingsHost for MemorySettings {
    fn current(&self) -> Config {
        self.0.borrow().clone()
    }

    fn update(&self, f: Edit) {
        let before = self.current();
        let mut next = before.clone();
        f(&mut next);
        next.clamp();
        if next != before {
            *self.0.borrow_mut() = next;
            // The Studio (if open) re-reads its controls.
            dyn_win_studio::refresh();
        }
    }
}

// ------------------------------------------------------------------ menu model

pub const ID_STUDIO: u32 = 1;
pub const ID_HOVER: u32 = 2;
pub const ID_WEB: u32 = 3;
pub const ID_LYRICS: u32 = 4;
pub const ID_QUIT: u32 = 5;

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

/// The tray menu for the current settings, in the settings' language.
pub fn menu_items(cfg: &Config) -> Vec<Item> {
    let lang = cfg.system.language;
    vec![
        Item::new(ID_STUDIO, format!("{}…", t_in(lang, "studio.title")), false),
        Item::separator(),
        Item::new(ID_HOVER, t_in(lang, "island.hover_open"), cfg.island.hover_open),
        Item::new(ID_WEB, t_in(lang, "media.web_browsing_mode"), cfg.media.web_browsing_mode),
        Item::new(ID_LYRICS, t_in(lang, "section.lyrics"), cfg.lyrics.enabled),
        Item::separator(),
        Item::new(ID_QUIT, t_in(lang, "menu.quit"), false),
    ]
}

/// A settings change handed to [`SettingsHost::update`].
pub type Edit = Box<dyn FnOnce(&mut Config)>;

/// The settings change a toggle command makes (`None` for the other commands).
pub fn toggle_edit(id: u32) -> Option<Edit> {
    Some(match id {
        ID_HOVER => Box::new(|c: &mut Config| c.island.hover_open = !c.island.hover_open),
        ID_WEB => Box::new(|c: &mut Config| c.media.web_browsing_mode = !c.media.web_browsing_mode),
        ID_LYRICS => Box::new(|c: &mut Config| c.lyrics.enabled = !c.lyrics.enabled),
        _ => return None,
    })
}

// ------------------------------------------------------------------ icon

/// Straight-alpha BGRA, top row first, of the tray icon at `size` × `size`:
/// the island's capsule (dark fill, light ring) with a small camera dot.
/// Anti-aliased from signed distances, so it is crisp at any size.
pub fn icon_bgra(size: u32) -> Vec<u8> {
    let s = size as f32;
    let (cx, cy) = (s / 2.0, s / 2.0);
    let half_w = s / 2.0 - (s / 16.0).max(0.5);
    let half_h = s * 0.23;
    let ring = (s * 0.075).max(1.0);
    let dot = (cx + half_w - half_h * 0.95, cy);
    let dot_r = (s * 0.06).max(0.8);
    // Coverage of a pixel whose centre is `d` pixels outside an edge.
    let cover = |d: f32| (0.5 - d).clamp(0.0, 1.0);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;

    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            // Capsule distance.
            let dx = (px.abs() - (half_w - half_h)).max(0.0);
            let d = dx.hypot(py) - half_h;
            let outer = cover(d);
            // Fill inside the ring.
            let inner = cover(d + ring);
            let (fr, ff) = (0.95f32, 0.08f32); // ring and fill brightness
            let mut c = mix(fr, ff, inner);
            let mut a = outer;
            // Camera dot: a light disc over the fill.
            let dd = ((x as f32 + 0.5 - dot.0).hypot(y as f32 + 0.5 - dot.1) - dot_r).max(-1.0);
            let dot_cover = cover(dd) * 0.95;
            c = mix(c, 0.95, dot_cover * inner);
            a = a.max(0.0);
            let v = (c.clamp(0.0, 1.0) * 255.0).round() as u8;
            out.extend_from_slice(&[v, v, v, (a * 255.0).round() as u8]);
        }
    }
    out
}

/// A system-DPI-sized `HICON` of the generated icon (the caller destroys it).
unsafe fn create_icon(size: u32) -> Result<HICON> {
    let bgra = icon_bgra(size);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
    std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
    // The mask is ignored for a 32-bit colour bitmap with alpha, but must exist.
    let mask = CreateBitmap(size as i32, size as i32, 1, 1, None);
    let icon = CreateIconIndirect(&ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color });
    let _ = DeleteObject(HGDIOBJ(color.0));
    let _ = DeleteObject(HGDIOBJ(mask.0));
    icon
}

/// Small-icon size for the system DPI (16 px at 100 %).
fn icon_size() -> u32 {
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    (16 * dpi / 96).clamp(16, 64)
}

// ------------------------------------------------------------------ popup menu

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

/// Which side of the anchor point a popup menu opens on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The menu's bottom edge at the point (the tray icon sits in the taskbar).
    Above,
    /// The menu's top edge at the point (a button inside the island).
    #[allow(dead_code)] // the island's own menus
    Below,
}

static MENU_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Show a popup menu at screen point `at` and return the chosen item's id
/// (`None` if dismissed). Blocks in the menu's own loop.
///
/// `owner` must be a window of this thread. Windows only dismisses a popup
/// when you click elsewhere if the owner is the foreground window, and the
/// island's windows are `WS_EX_NOACTIVATE`: that style is lifted for the
/// duration (adapted from DynamicRust's tray menu).
pub fn popup_menu(owner: HWND, items: &[Item], at: POINT, place: Place) -> Option<u32> {
    use std::sync::atomic::Ordering;
    if MENU_OPEN.swap(true, Ordering::AcqRel) {
        return None;
    }
    enable_dark_menus();
    let chosen = unsafe { track(owner, items, at, place) };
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
    (cmd.0 > 0).then_some(cmd.0 as u32)
}

// ------------------------------------------------------------------ tray window

/// Callback message of the notification icon.
const WM_TRAY: u32 = WM_APP + 2;
const NIN_SELECT: u32 = 0x400;
const NIN_KEYSELECT: u32 = 0x401;
const ICON_ID: u32 = 1;
const TIMER_DEMO_OPEN: usize = 1;
const TIMER_DEMO_CLOSE: usize = 2;

struct Inner {
    hwnd: Cell<HWND>,
    /// The island's window: Quit closes it, which ends the app.
    panel: HWND,
    settings: Rc<dyn SettingsHost>,
    studio: Rc<StudioHost>,
    icon: HICON,
    /// `RegisterWindowMessage("TaskbarCreated")`.
    taskbar_created: u32,
}

thread_local! {
    static TRAY: RefCell<Option<Rc<Inner>>> = const { RefCell::new(None) };
}

fn with_tray<R>(f: impl FnOnce(&Rc<Inner>) -> R) -> Option<R> {
    let inner = TRAY.with(|t| t.borrow().clone())?;
    Some(f(&inner))
}

impl Inner {
    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd.get(),
            uID: ICON_ID,
            ..Default::default()
        }
    }

    /// Add the icon (also after Explorer restarted).
    fn add(&self) {
        let mut nid = self.data();
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = self.icon;
        let lang = self.settings.current().system.language;
        for (i, ch) in t_in(lang, "app.name").encode_utf16().take(127).enumerate() {
            nid.szTip[i] = ch;
        }
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
            }
        }
    }

    fn open_studio(&self, section: Option<&str>) {
        dyn_win_studio::open(self.studio.clone(), section);
    }

    /// The icon's rectangle on screen, if the shell has placed it.
    fn icon_rect(&self) -> Option<RECT> {
        let id = NOTIFYICONIDENTIFIER {
            cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: self.hwnd.get(),
            uID: ICON_ID,
            ..Default::default()
        };
        unsafe { Shell_NotifyIconGetRect(&id).ok() }
    }

    fn show_menu(&self, at: POINT) {
        let items = menu_items(&self.settings.current());
        // No borrow of any app state is held while the menu runs its loop.
        match popup_menu(self.hwnd.get(), &items, at, Place::Above) {
            Some(ID_STUDIO) => self.open_studio(None),
            Some(ID_QUIT) => unsafe {
                let _ = PostMessageW(Some(self.panel), WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            Some(id) => {
                if let Some(edit) = toggle_edit(id) {
                    self.settings.update(edit);
                }
            }
            None => {}
        }
    }
}

extern "system" fn tray_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let taskbar_created = with_tray(|t| t.taskbar_created).unwrap_or(0);
    match msg {
        WM_TRAY => {
            let event = (lparam.0 as u32) & 0xFFFF;
            match event {
                NIN_SELECT | NIN_KEYSELECT => {
                    with_tray(|t| t.open_studio(None));
                }
                WM_CONTEXTMENU => {
                    // Version 4: the click position is in wParam (screen coordinates).
                    let at = POINT { x: (wparam.0 & 0xFFFF) as i16 as i32, y: ((wparam.0 >> 16) & 0xFFFF) as i16 as i32 };
                    with_tray(|t| t.show_menu(at));
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER => {
            unsafe {
                let _ = KillTimer(Some(hwnd), wparam.0);
            }
            match wparam.0 {
                TIMER_DEMO_OPEN => {
                    with_tray(|t| {
                        let at = match t.icon_rect() {
                            Some(r) => POINT { x: (r.left + r.right) / 2, y: r.top },
                            None => {
                                let mut p = POINT::default();
                                unsafe {
                                    let _ = GetCursorPos(&mut p);
                                }
                                p
                            }
                        };
                        if std::env::var_os("DYN_DEBUG").is_some() {
                            eprintln!("tray: icon rect {:?}, menu at {at:?}", t.icon_rect());
                        }
                        unsafe {
                            SetTimer(Some(hwnd), TIMER_DEMO_CLOSE, 2700, None);
                        }
                        t.show_menu(at);
                    });
                }
                TIMER_DEMO_CLOSE => unsafe {
                    let _ = EndMenu();
                },
                _ => {}
            }
            LRESULT(0)
        }
        m if m != 0 && m == taskbar_created => {
            with_tray(|t| t.add());
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The notification-area icon. Dropping it removes the icon.
pub struct Tray {
    inner: Rc<Inner>,
}

impl Tray {
    /// Add the icon. `panel` is the island's window (Quit posts `WM_CLOSE`
    /// to it); `settings` backs the menu toggles and the Studio.
    pub fn new(panel: HWND, settings: Rc<dyn SettingsHost>) -> Result<Tray> {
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
            let host = {
                let (a, b) = (settings.clone(), settings.clone());
                Rc::new(StudioHost {
                    current: Box::new(move || a.current()),
                    update: Box::new(move |f: ConfigEdit| b.update(f)),
                })
            };
            let inner = Rc::new(Inner {
                hwnd: Cell::new(hwnd),
                panel,
                settings,
                studio: host,
                icon: create_icon(icon_size())?,
                taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            });
            TRAY.with(|t| *t.borrow_mut() = Some(inner.clone()));
            inner.add();
            if std::env::args().any(|a| a == "--demo-tray-menu") {
                SetTimer(Some(hwnd), TIMER_DEMO_OPEN, 900, None);
            }
            Ok(Tray { inner })
        }
    }

    /// Open the Studio (the island's gear button does the same).
    #[allow(dead_code)] // for the controller's gear button
    pub fn open_studio(&self, section: Option<&str>) {
        self.inner.open_studio(section);
    }

    /// The Studio's host (settings handle), for other callers that open it.
    #[allow(dead_code)] // for the controller
    pub fn studio_host(&self) -> Rc<StudioHost> {
        self.inner.studio.clone()
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.inner.data());
            let _ = DestroyWindow(self.inner.hwnd.get());
            let _ = DestroyIcon(self.inner.icon);
        }
        TRAY.with(|t| *t.borrow_mut() = None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_settings::Language;

    fn cfg() -> Config {
        Config::default()
    }

    #[test]
    fn menu_has_the_documented_rows() {
        let items = menu_items(&cfg());
        let ids: Vec<u32> = items.iter().map(|i| i.id).collect();
        assert_eq!(ids, [ID_STUDIO, 0, ID_HOVER, ID_WEB, ID_LYRICS, 0, ID_QUIT]);
        assert!(items[1].separator && items[5].separator);
        assert_eq!(items[0].text, "Studio…");
        assert_eq!(items[2].text, "Open on hover");
        assert_eq!(items[3].text, "Web Browsing Mode");
        assert_eq!(items[4].text, "Lyrics");
        assert_eq!(items[6].text, "Quit 22nd Dynamic");
    }

    #[test]
    fn checked_states_follow_the_settings() {
        let mut c = cfg();
        c.island.hover_open = true;
        c.media.web_browsing_mode = false;
        c.lyrics.enabled = true;
        let items = menu_items(&c);
        let checked = |id| items.iter().find(|i| i.id == id).unwrap().checked;
        assert!(checked(ID_HOVER));
        assert!(!checked(ID_WEB));
        assert!(checked(ID_LYRICS));
        assert!(!checked(ID_STUDIO) && !checked(ID_QUIT));
    }

    #[test]
    fn menu_is_localized() {
        let mut c = cfg();
        c.system.language = Language::Vi;
        let items = menu_items(&c);
        assert_eq!(items[0].text, "Studio…");
        assert_eq!(items[2].text, "Mở khi di chuột");
        assert_eq!(items[4].text, "Lời bài hát");
        assert_eq!(items[6].text, "Thoát 22nd Dynamic");
        c.system.language = Language::Zh;
        assert_eq!(menu_items(&c)[6].text, "退出 22nd Dynamic");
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
    }

    #[test]
    fn memory_settings_apply_edits() {
        let s = MemorySettings::new(cfg());
        let hover = s.current().island.hover_open;
        s.update(toggle_edit(ID_HOVER).unwrap());
        assert_eq!(s.current().island.hover_open, !hover);
    }

    #[test]
    fn icon_is_a_light_ringed_capsule() {
        for size in [16u32, 20, 24, 32] {
            let px = icon_bgra(size);
            assert_eq!(px.len(), (size * size * 4) as usize);
            let at = |x: u32, y: u32| &px[((y * size + x) * 4) as usize..][..4];
            // Corners are transparent, the middle is opaque.
            assert_eq!(at(0, 0)[3], 0, "{size}");
            assert_eq!(at(size - 1, size - 1)[3], 0, "{size}");
            let mid = at(size / 2, size / 2);
            assert_eq!(mid[3], 255, "{size}");
            // The fill is dark, the ring light.
            assert!(mid[0] < 80, "{size}: fill {}", mid[0]);
            let ring = at(size / 2, ((size as f32) * 0.5 - (size as f32) * 0.23).round() as u32);
            assert!(ring[3] > 128 && ring[0] > 150, "{size}: ring {ring:?}");
        }
    }

    #[test]
    fn icon_is_left_right_symmetric_apart_from_the_dot() {
        let size = 32u32;
        let px = icon_bgra(size);
        let alpha = |x: u32, y: u32| px[((y * size + x) * 4 + 3) as usize];
        for y in 0..size {
            for x in 0..size / 2 {
                assert_eq!(alpha(x, y), alpha(size - 1 - x, y), "({x},{y})");
            }
        }
    }
}
