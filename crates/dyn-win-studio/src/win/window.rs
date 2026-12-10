//! The Studio's top-level window: creation, DWM styling (dark title bar, Mica),
//! DPI, the glass navigation strip, and the public entry points.

use std::ffi::c_void;
use std::rc::Rc;
use std::sync::Once;

use dyn_settings::config::Language;
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::util::{self, pal, scale, send, wide, Fonts};
use super::{find, keys, pane, set_studio, studio, Studio};
use crate::layout::{MIN_W, SIDEBAR_W, WIN_W};
use crate::spec::Section;
use crate::StudioHost;

const CLASS: PCWSTR = w!("DynStudioWindow");
/// Posted to re-label / rebuild outside the handler that caused it.
const WM_REBUILD: u32 = WM_APP + 1;

/// About › "This app uses": one sample a second, only while the page shows.
const RESOURCES_TIMER: usize = 0x5253; // "RS"
const RESOURCES_MS: u32 = 1000;

const WIN_H: i32 = 560;
const MIN_H: i32 = 440;
const NAV_ITEM_H: i32 = 40;
/// A search result: its title over where it lives.
const NAV_HIT_H: i32 = 50;
/// The search field's box above the list.
const SEARCH_H: i32 = 34;

// ------------------------------------------------------------------ public API

/// Show the Studio (create it on first use, otherwise bring it forward).
pub fn open(host: Rc<StudioHost>, section: Option<&str>) {
    let section = section.and_then(Section::parse);
    if let Some(s) = studio() {
        *s.host.borrow_mut() = host;
        if let Some(sec) = section {
            select(&s, sec);
        }
        sync(&s);
        show(&s);
        return;
    }
    create(host, section.unwrap_or(Section::Glass));
}

/// Re-read every control from the host's settings.
pub fn refresh() {
    if let Some(s) = studio() {
        sync(&s);
    }
}

/// Rebuild the current page after the current message, scrolled to the top.
pub fn rebuild_page() {
    if let Some(s) = studio() {
        s.ui.borrow_mut().scroll = 0;
        if !s.rebuild_pending.replace(true) {
            unsafe {
                let _ = PostMessageW(Some(s.hwnd.get()), WM_REBUILD, WPARAM(0), LPARAM(0));
            }
        }
    }
}

pub fn is_open() -> bool {
    studio().is_some_and(|s| !s.hwnd.get().0.is_null())
}

/// The window handle (for hosts that want to position or close it).
pub fn hwnd() -> Option<isize> {
    studio().map(|s| s.hwnd.get()).filter(|h| !h.0.is_null()).map(|h| h.0 as isize)
}

// ------------------------------------------------------------------ creation

fn hinstance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default() }
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES | ICC_STANDARD_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);
        let hinst = hinstance();
        let arrow = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let icon = LoadIconW(Some(hinst), PCWSTR(std::ptr::without_provenance::<u16>(1))).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(main_proc),
            hInstance: hinst,
            hCursor: arrow,
            hIcon: icon,
            hIconSm: icon,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let pc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(pane::proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: pane::CLASS,
            ..Default::default()
        };
        RegisterClassExW(&pc);
    });
}

/// DPI of the monitor under the pointer (where the user just clicked the tray).
fn pointer_monitor() -> (HMONITOR, u32) {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (mon, dx.max(96))
    }
}

fn create(host: Rc<StudioHost>, section: Section) {
    // Make the window per-monitor aware even if the host process is not.
    let _dpi_guard = util::pmv2_scope();
    register_class();
    let (mon, dpi) = pointer_monitor();
    let studio = Rc::new(Studio::new(host, section, dpi));
    set_studio(Some(studio.clone()));

    // Outer size for a WIN_W × WIN_H client area, centred on the work area.
    let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
    let mut outer = RECT { left: 0, top: 0, right: scale(WIN_W, dpi), bottom: scale(WIN_H, dpi) };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut outer, style, false, WS_EX_APPWINDOW, dpi);
    }
    let (ow, oh) = (outer.right - outer.left, outer.bottom - outer.top);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let work = unsafe {
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            mi.rcWork
        } else {
            RECT { left: 0, top: 0, right: 1280, bottom: 800 }
        }
    };
    let x = work.left + ((work.right - work.left - ow) / 2).max(0);
    let y = work.top + ((work.bottom - work.top - oh) / 2).max(0);

    let title = wide(&window_title(studio.lang.get()));
    let hwnd = unsafe {
        CreateWindowExW(WS_EX_APPWINDOW, CLASS, PCWSTR(title.as_ptr()), style, x, y, ow, oh, None, None, Some(hinstance()), None)
    };
    let Ok(hwnd) = hwnd else {
        set_studio(None);
        return;
    };
    studio.hwnd.set(hwnd);
    style_window(hwnd);

    // The search field first: Tab goes search → list → page.
    find::create(&studio, hwnd, hinstance());
    // Navigation list on the glass strip.
    let nav = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("LISTBOX"),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | LBS_OWNERDRAWFIXED as u32 | LBS_NOTIFY as u32 | LBS_HASSTRINGS as u32 | LBS_NOINTEGRALHEIGHT as u32),
            0,
            0,
            10,
            10,
            Some(hwnd),
            None,
            Some(hinstance()),
            None,
        )
        .unwrap_or_default()
    };
    studio.nav.set(nav);
    let pane_hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            pane::CLASS,
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_CLIPCHILDREN.0 | WS_VSCROLL.0),
            0,
            0,
            10,
            10,
            Some(hwnd),
            None,
            Some(hinstance()),
            None,
        )
        .unwrap_or_default()
    };
    studio.pane.set(pane_hwnd);
    unsafe {
        let _ = SetWindowTheme(pane_hwnd, w!("DarkMode_Explorer"), PCWSTR::null());
        let _ = SetWindowTheme(nav, w!("DarkMode_Explorer"), PCWSTR::null());
    }
    fill_nav(&studio);
    apply_layout(&studio);
    pane::build(&studio);
    pane::layout(&studio);
    sync(&studio);

    keys::install(&studio);
    show(&studio);
}

fn window_title(lang: Language) -> String {
    format!("{} {}", dyn_settings::i18n::t_in(lang, "app.name"), dyn_settings::i18n::t_in(lang, "studio.title"))
}

/// Dark title bar and the Mica backdrop.
fn style_window(hwnd: HWND) {
    unsafe {
        let dark = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as *const c_void, 4);
        let backdrop = DWMSBT_MAINWINDOW;
        if DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &backdrop as *const _ as *const c_void, 4).is_err() {
            // Windows 11 21H2 (22000): the undocumented Mica switch.
            let on = BOOL(1);
            let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(1029), &on as *const _ as *const c_void, 4);
        }
    }
}

fn show(s: &Studio) {
    let hwnd = s.hwnd.get();
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = SetForegroundWindow(hwnd);
        // The setup starts on its Continue; a settings page on the section list.
        let nav = s.nav.get();
        if !pane::focus_primary(s) && !nav.0.is_null() {
            let _ = SetFocus(Some(nav));
        }
    }
    arm_resources(s);
}

// ------------------------------------------------------------------ state

/// Read the settings and push them into the controls (re-labelling on a language change).
pub(super) fn sync(s: &Rc<Studio>) {
    let host = s.host.borrow().clone();
    let cfg = (host.current)();
    let lang = cfg.system.language;
    *s.cfg.borrow_mut() = cfg;
    if lang != s.lang.get() {
        if !s.rebuild_pending.replace(true) {
            unsafe {
                let _ = PostMessageW(Some(s.hwnd.get()), WM_REBUILD, WPARAM(0), LPARAM(0));
            }
        }
        return;
    }
    pane::sync(s);
}

fn select(s: &Rc<Studio>, section: Section) {
    if s.section.get() == section {
        return;
    }
    s.section.set(section);
    // While the list shows search results it keeps the picked result selected.
    if !find::active(s) {
        send(s.nav.get(), LB_SETCURSEL, section.index(), 0);
    }
    // A page without a sidebar row turns the list's focus outline off (and back on).
    unsafe {
        let _ = InvalidateRect(Some(s.nav.get()), None, false);
    }
    s.ui.borrow_mut().scroll = 0;
    arm_resources(s);
    pane::build(s);
    pane::layout(s);
    pane::sync(s);
}

// ------------------------------------------------------------------ own resource use

thread_local! {
    /// The sampler runs, and its last reading: (CPU time in 100 ns units, when).
    static SAMPLER: std::cell::Cell<(bool, Option<(u64, std::time::Instant)>)> = const { std::cell::Cell::new((false, None)) };
}

/// Sample while the About page shows in a window that is not minimized; stop otherwise
/// (and forget the reading, so a later visit starts fresh).
fn arm_resources(s: &Studio) {
    let hwnd = s.hwnd.get();
    let want = !hwnd.0.is_null() && s.section.get() == Section::About && unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() };
    let (running, _) = SAMPLER.with(|c| c.get());
    if want && !running {
        SAMPLER.with(|c| c.set((true, None)));
        unsafe {
            SetTimer(Some(hwnd), RESOURCES_TIMER, RESOURCES_MS, None);
        }
        sample_resources();
    } else if !want && running {
        SAMPLER.with(|c| c.set((false, None)));
        if !hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(Some(hwnd), RESOURCES_TIMER);
            }
        }
        crate::model::set_resources(None);
    }
}

/// Read this process's CPU time and working set; CPU % is the share of the whole machine
/// since the previous sample.
fn sample_resources() {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let ft = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    let (mut created, mut exited, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    let mut mem = PROCESS_MEMORY_COUNTERS { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    let (cpu_ok, mem_ok) = unsafe {
        let me = GetCurrentProcess();
        (GetProcessTimes(me, &mut created, &mut exited, &mut kernel, &mut user).is_ok(), GetProcessMemoryInfo(me, &mut mem, mem.cb).is_ok())
    };
    let now = std::time::Instant::now();
    let busy = cpu_ok.then(|| ft(kernel) + ft(user));
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let (running, last) = SAMPLER.with(|c| c.get());
    let cpu = match (busy, last) {
        (Some(b), Some((b0, t0))) => {
            let wall = now.duration_since(t0).as_secs_f64();
            (wall > 0.0).then(|| (b.saturating_sub(b0) as f64 * 1e-7) / wall / cores * 100.0)
        }
        _ => None,
    };
    SAMPLER.with(|c| c.set((running, busy.map(|b| (b, now)))));
    crate::model::set_resources(Some(crate::model::Resources { cpu, ram: if mem_ok { mem.WorkingSetSize as u64 } else { 0 } }));
}

/// The sections, or (while the search field holds text) the rows it found.
pub(super) fn fill_nav(s: &Studio) {
    let nav = s.nav.get();
    send(nav, WM_SETREDRAW, 0, 0);
    send(nav, LB_RESETCONTENT, 0, 0);
    let searching = find::active(s);
    if searching {
        let f = s.find.borrow();
        if f.hits.is_empty() {
            let t = wide(dyn_settings::i18n::t_in(s.lang.get(), "studio.search.none"));
            send(nav, LB_ADDSTRING, 0, t.as_ptr() as isize);
        }
        for h in &f.hits {
            // The item's text is what screen readers say.
            let t = wide(&format!("{}, {}", h.title, h.path));
            send(nav, LB_ADDSTRING, 0, t.as_ptr() as isize);
        }
    } else {
        for sec in Section::ALL {
            let t = wide(sec.title(s.lang.get()));
            send(nav, LB_ADDSTRING, 0, t.as_ptr() as isize);
        }
        send(nav, LB_SETCURSEL, s.section.get().index(), 0);
    }
    let fonts = s.fonts.borrow().clone();
    send(nav, WM_SETFONT, fonts.nav.0 as usize, 1);
    send(nav, LB_SETITEMHEIGHT, 0, scale(if searching { NAV_HIT_H } else { NAV_ITEM_H }, s.dpi.get()) as isize);
    send(nav, WM_SETREDRAW, 1, 0);
    unsafe {
        let _ = InvalidateRect(Some(nav), None, true);
    }
}

/// Open search result `i`: its page, then ring its row for a moment.
pub(super) fn jump(s: &Rc<Studio>, i: usize) {
    let Some(t) = find::target(s, i) else { return };
    select(s, t.section);
    pane::flash_row(s, (t.group, t.row));
}

/// The search field's painted box (client pixels).
fn search_box(s: &Studio) -> RECT {
    let dpi = s.dpi.get();
    let pad = scale(8, dpi);
    let sb = scale(SIDEBAR_W, dpi);
    RECT { left: pad + scale(2, dpi), top: pad, right: sb - pad - scale(2, dpi), bottom: pad + scale(SEARCH_H, dpi) }
}

/// Position the nav and the pane; extend the glass under the nav strip.
fn apply_layout(s: &Studio) {
    let hwnd = s.hwnd.get();
    let (nav, pane_h) = (s.nav.get(), s.pane.get());
    if hwnd.0.is_null() || nav.0.is_null() || pane_h.0.is_null() {
        return;
    }
    let dpi = s.dpi.get();
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    let sb = scale(SIDEBAR_W, dpi);
    let pad = scale(8, dpi);
    let footer = scale(36, dpi);
    let b = search_box(s);
    let search = s.search.get();
    if !search.0.is_null() {
        // One line of text in the middle of the painted box.
        let fonts = s.fonts.borrow().clone();
        let lh = fonts.line_height(fonts.nav);
        let inset = scale(10, dpi);
        unsafe {
            let _ = SetWindowPos(search, None, b.left + inset, b.top + (b.bottom - b.top - lh) / 2, b.right - b.left - 2 * inset, lh, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
    let top = b.bottom + scale(8, dpi);
    unsafe {
        let _ = SetWindowPos(nav, None, pad, top, sb - 2 * pad, (rc.bottom - top - footer).max(scale(NAV_ITEM_H, dpi)), SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = SetWindowPos(pane_h, None, sb, 0, (rc.right - sb).max(1), rc.bottom.max(1), SWP_NOZORDER | SWP_NOACTIVATE);
        let margins = MARGINS { cxLeftWidth: sb, cxRightWidth: 0, cyTopHeight: 0, cyBottomHeight: 0 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        let _ = InvalidateRect(Some(hwnd), None, true);
    }
}

/// Language / DPI change: new strings, fonts and controls.
fn rebuild(s: &Rc<Studio>) {
    let cfg = s.cfg.borrow().clone();
    s.lang.set(cfg.system.language);
    let focus = pane::focused_row(s);
    let title = wide(&window_title(s.lang.get()));
    unsafe {
        let _ = SetWindowTextW(s.hwnd.get(), PCWSTR(title.as_ptr()));
    }
    find::relabel(s);
    find::rerun(s);
    fill_nav(s);
    apply_layout(s);
    pane::build(s);
    pane::layout(s);
    pane::sync(s);
    match focus {
        Some(key) => pane::focus_row(s, key),
        // The setup moved a step: the keyboard stays on its Continue.
        None => {
            pane::focus_primary(s);
        }
    }
}

// ------------------------------------------------------------------ navigation drawing

fn draw_nav_item(s: &Studio, dis: &DRAWITEMSTRUCT) {
    if dis.itemID == u32::MAX {
        return;
    }
    let dpi = s.dpi.get();
    let q = |v: i32| scale(v, dpi);
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    let selected = dis.itemState.0 & ODS_SELECTED.0 != 0;
    // A page without a sidebar row (the setup, What's New) leaves the list neutral:
    // no selection, and no focus outline on its first row.
    let neutral = s.section.get().index() == usize::MAX && !find::active(s);
    let focused = dis.itemState.0 & ODS_FOCUS.0 != 0 && !neutral;
    let searching = find::active(s);
    let section = Section::ALL.get(dis.itemID as usize).copied();
    if !searching && section.is_none() {
        return;
    }
    unsafe {
        // Black is transparent on the glass strip.
        FillRect(hdc, &rc, HBRUSH(GetStockObject(BLACK_BRUSH).0));
        let pill = RECT { left: rc.left + q(2), top: rc.top + q(2), right: rc.right - q(2), bottom: rc.bottom - q(2) };
        if selected {
            let brush = CreateSolidBrush(pal::NAV_SELECTED);
            let old_b = SelectObject(hdc, brush.into());
            let old_p = SelectObject(hdc, GetStockObject(NULL_PEN));
            let _ = RoundRect(hdc, pill.left, pill.top, pill.right, pill.bottom, q(10), q(10));
            SelectObject(hdc, old_b);
            SelectObject(hdc, old_p);
            let _ = DeleteObject(brush.into());
            // Accent bar.
            let bar = CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x00FF_C24C));
            let r = RECT { left: pill.left, top: rc.top + (rc.bottom - rc.top - q(16)) / 2, right: pill.left + q(3), bottom: rc.top + (rc.bottom - rc.top + q(16)) / 2 };
            FillRect(hdc, &r, bar);
            let _ = DeleteObject(bar.into());
        }
        if focused {
            let pen = CreatePen(PS_SOLID, 1, pal::NAV_TEXT_DIM);
            let old_b = SelectObject(hdc, GetStockObject(NULL_BRUSH));
            let old_p = SelectObject(hdc, pen.into());
            let _ = RoundRect(hdc, pill.left, pill.top, pill.right, pill.bottom, q(10), q(10));
            SelectObject(hdc, old_b);
            SelectObject(hdc, old_p);
            let _ = DeleteObject(pen.into());
        }
        let fonts = s.fonts.borrow().clone();
        let old_font = SelectObject(hdc, fonts.nav.into());
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, if selected { pal::NAV_TEXT } else { pal::NAV_TEXT_DIM });
        let flags = DT_LEFT | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        if searching {
            // Title over "Page › Group"; "No results" alone and dim.
            let f = s.find.borrow();
            match f.hits.get(dis.itemID as usize) {
                Some(hit) => {
                    let mid = rc.top + (rc.bottom - rc.top) / 2;
                    let mut title: Vec<u16> = hit.title.encode_utf16().collect();
                    let mut r = RECT { left: pill.left + q(16), top: rc.top + q(4), right: pill.right - q(8), bottom: mid + q(1) };
                    DrawTextW(hdc, &mut title, &mut r, flags | DT_BOTTOM);
                    SelectObject(hdc, fonts.nav_small.into());
                    SetTextColor(hdc, pal::NAV_TEXT_DIM);
                    let mut path: Vec<u16> = hit.path.encode_utf16().collect();
                    let mut r = RECT { left: pill.left + q(16), top: mid + q(2), right: pill.right - q(8), bottom: rc.bottom - q(4) };
                    DrawTextW(hdc, &mut path, &mut r, flags | DT_TOP);
                }
                None => {
                    SetTextColor(hdc, pal::NAV_TEXT_DIM);
                    let mut text: Vec<u16> = dyn_settings::i18n::t_in(s.lang.get(), "studio.search.none").encode_utf16().collect();
                    let mut r = RECT { left: pill.left + q(16), top: rc.top, right: pill.right - q(8), bottom: rc.bottom };
                    DrawTextW(hdc, &mut text, &mut r, flags | DT_VCENTER);
                }
            }
        } else if let Some(section) = section {
            let mut text: Vec<u16> = section.title(s.lang.get()).encode_utf16().collect();
            let mut r = RECT { left: pill.left + q(16), top: rc.top, right: pill.right - q(8), bottom: rc.bottom };
            DrawTextW(hdc, &mut text, &mut r, flags | DT_VCENTER);
        }
        SelectObject(hdc, old_font);
    }
}

fn paint_main(s: &Studio, hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let dpi = s.dpi.get();
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        // The search field's box; its edge lights up while the field has the keyboard.
        if !s.search.get().0.is_null() {
            let b = search_box(s);
            let focused = windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() == s.search.get();
            let pen = CreatePen(PS_SOLID, scale(1, dpi), if focused { pal::NAV_TEXT_DIM } else { pal::SEARCH_EDGE });
            let old_b = SelectObject(hdc, s.brushes.search.into());
            let old_p = SelectObject(hdc, pen.into());
            let _ = RoundRect(hdc, b.left, b.top, b.right, b.bottom, scale(10, dpi), scale(10, dpi));
            SelectObject(hdc, old_b);
            SelectObject(hdc, old_p);
            let _ = DeleteObject(pen.into());
        }
        let fonts = s.fonts.borrow().clone();
        let old_font = SelectObject(hdc, fonts.nav_small.into());
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, pal::NAV_TEXT_DIM);
        let mut text: Vec<u16> = format!("v{}", env!("CARGO_PKG_VERSION")).encode_utf16().collect();
        let sb = scale(SIDEBAR_W, dpi);
        let mut r = RECT { left: scale(22, dpi), top: rc.bottom - scale(32, dpi), right: sb - scale(8, dpi), bottom: rc.bottom - scale(10, dpi) };
        DrawTextW(hdc, &mut text, &mut r, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(hdc, old_font);
        let _ = EndPaint(hwnd, &ps);
    }
}

// ------------------------------------------------------------------ window procedure

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let Some(s) = studio() else {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    match msg {
        WM_NCCREATE => {
            s.hwnd.set(hwnd);
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SIZE => {
            apply_layout(&s);
            // Minimized: no sampling; restored: again.
            arm_resources(&s);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == RESOURCES_TIMER => {
            sample_resources();
            pane::sync(&s);
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            let dpi = s.dpi.get();
            let style = WINDOW_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32);
            let mut r = RECT { left: 0, top: 0, right: scale(MIN_W, dpi), bottom: scale(MIN_H, dpi) };
            unsafe {
                let _ = AdjustWindowRectExForDpi(&mut r, style, false, WS_EX_APPWINDOW, dpi);
            }
            info.ptMinTrackSize = POINT { x: r.right - r.left, y: r.bottom - r.top };
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = (wparam.0 & 0xFFFF) as u32;
            s.dpi.set(dpi);
            *s.fonts.borrow_mut() = Rc::new(Fonts::new(dpi));
            let r = unsafe { &*(lparam.0 as *const RECT) };
            unsafe {
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            rebuild(&s);
            LRESULT(0)
        }
        WM_ERASEBKGND => {
            // Black = transparent glass under the nav strip; the pane covers the rest.
            let hdc = HDC(wparam.0 as *mut c_void);
            let mut rc = RECT::default();
            unsafe {
                let _ = GetClientRect(hwnd, &mut rc);
                FillRect(hdc, &rc, HBRUSH(GetStockObject(BLACK_BRUSH).0));
            }
            LRESULT(1)
        }
        WM_PAINT => {
            paint_main(&s, hwnd);
            LRESULT(0)
        }
        WM_CTLCOLORLISTBOX => LRESULT(unsafe { GetStockObject(BLACK_BRUSH) }.0 as isize),
        WM_CTLCOLOREDIT if HWND(lparam.0 as *mut c_void) == s.search.get() => {
            let hdc = HDC(wparam.0 as *mut c_void);
            unsafe {
                SetTextColor(hdc, pal::NAV_TEXT);
                SetBkColor(hdc, pal::SEARCH_BG);
            }
            LRESULT(s.brushes.search.0 as isize)
        }
        WM_MEASUREITEM => {
            let m = unsafe { &mut *(lparam.0 as *mut MEASUREITEMSTRUCT) };
            m.itemHeight = scale(if find::active(&s) { NAV_HIT_H } else { NAV_ITEM_H }, s.dpi.get()) as u32;
            LRESULT(1)
        }
        WM_DRAWITEM => {
            let dis = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
            draw_nav_item(&s, dis);
            LRESULT(1)
        }
        WM_COMMAND => {
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let id = wparam.0 & 0xFFFF;
            let from = HWND(lparam.0 as *mut c_void);
            if from == s.nav.get() && code == LBN_SELCHANGE {
                let i = usize::try_from(send(s.nav.get(), LB_GETCURSEL, 0, 0).0).ok();
                if find::active(&s) {
                    if let Some(i) = i {
                        jump(&s, i);
                    }
                } else if let Some(sec) = i.and_then(|i| Section::ALL.get(i)) {
                    select(&s, *sec);
                }
            } else if from == s.search.get() && !from.0.is_null() {
                match code {
                    EN_CHANGE => find::on_change(&s),
                    EN_SETFOCUS | EN_KILLFOCUS => {
                        // The box's edge follows the focus.
                        let b = search_box(&s);
                        unsafe {
                            let _ = InvalidateRect(Some(hwnd), Some(&b), true);
                        }
                    }
                    _ => {}
                }
            } else if id == IDCANCEL.0 as usize && lparam.0 == 0 {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_REBUILD => {
            s.rebuild_pending.set(false);
            rebuild(&s);
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            keys::remove(&s);
            // The timer dies with the window; the next window starts afresh.
            SAMPLER.with(|c| c.set((false, None)));
            crate::model::set_resources(None);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            s.hwnd.set(HWND::default());
            let r = unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            // Dropped once the last handler clone returns: fonts, brushes, GDI+.
            set_studio(None);
            r
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
