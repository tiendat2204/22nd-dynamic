//! The island's windows: a fixed-size, never-activated popup at the top
//! centre of the primary monitor, rendered only by Composition, plus an
//! invisible "hit" window that takes the island's clicks.
//!
//! The panel is as big as the largest island state (× the maximum island
//! scale), like the macOS `PANEL`; the island moves and morphs inside it.
//!
//! ## Click-through
//!
//! Answering `WM_NCHITTEST` with `HTTRANSPARENT` only passes a click on to
//! windows of the *same thread*: measured on Windows 11, a click outside the
//! pill still landed on the panel, never on another app's window below. So:
//!
//! - the panel is `WS_EX_LAYERED | WS_EX_TRANSPARENT`: the system skips it for
//!   all mouse input, across processes;
//! - a content-less `WS_EX_NOREDIRECTIONBITMAP` window, owned by the panel (so
//!   always just above it), covers exactly the island's rect
//!   ([`HitWindow::set_rect`]) and receives the island's mouse input. It
//!   draws nothing; a window is hit-tested by its rect, not its pixels.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, COLORREF, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT,
    RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::Graphics::Gdi::{
    CreateRoundRectRgn, DeleteObject, GetMonitorInfoW, MonitorFromPoint, SetWindowRgn, MONITORINFO,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{RegisterPowerSettingNotification, UnregisterPowerSettingNotification, HPOWERNOTIFY};
use windows::Win32::System::SystemServices::GUID_POWER_SAVING_STATUS;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer, LoadCursorW,
    MsgWaitForMultipleObjects, PeekMessageW, PostQuitMessage, RegisterClassW, SetLayeredWindowAttributes,
    SetTimer, SetWindowPos, ShowWindow, TranslateMessage, HWND_TOPMOST, IDC_ARROW, LWA_ALPHA, PM_REMOVE,
    QS_ALLINPUT, DEVICE_NOTIFY_WINDOW_HANDLE, MA_NOACTIVATE, MSG, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER,
    SW_HIDE, SW_SHOWNOACTIVATE, CS_DBLCLKS, WINDOW_EX_STYLE, WM_APP, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_MOUSEACTIVATE,
    WM_POWERBROADCAST, WM_SETTINGCHANGE, WM_SYSCOLORCHANGE, WM_THEMECHANGED, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::System::DispatcherQueueController;

/// Window size in DIPs: the largest island state at the maximum island scale
/// (1.25×), plus room for the shadow — the macOS `PANEL`.
pub use crate::layout::PANEL;

/// Posted to the panel when Composition replaced the rendering device
/// (see `render`): every surface has to be drawn again.
pub const WM_DEVICE_REPLACED: u32 = WM_APP + 1;

/// Something the app has to react to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelEvent {
    /// A one-shot timer started with [`Panel::start_timer`] fired.
    Timer(usize),
    /// DPI, display or work area may have changed: call [`Panel::anchor`];
    /// if it moved or resized the panel, re-apply the composition scale and
    /// the hit rect.
    Relayout,
    /// Transparency / power / animation settings may have changed: re-check
    /// the material and reduce motion.
    Material,
    /// The rendering device was replaced: redraw all content surfaces.
    DeviceReplaced,
}

type Handler = Box<dyn FnMut(PanelEvent)>;

thread_local! {
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
}

/// Opt the process into per-monitor-v2 DPI awareness (before any window exists).
pub fn set_dpi_awareness() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// A DispatcherQueue on the current (UI) thread; Composition needs one. Keep
/// the controller alive for the life of the thread.
pub fn dispatcher_queue() -> Result<DispatcherQueueController> {
    unsafe {
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })
    }
}

/// Holds the single-instance mutex for the life of the process.
pub struct SingleInstance(HANDLE);

impl Drop for SingleInstance {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// `None` when another instance already runs (in this session).
pub fn single_instance() -> Option<SingleInstance> {
    unsafe {
        // Debug builds: `DYN_INSTANCE=<tag>` runs a second instance next to a running one.
        let tag = if cfg!(debug_assertions) { std::env::var("DYN_INSTANCE").unwrap_or_default() } else { String::new() };
        let name: Vec<u16> = format!("Local\\22ndDynamic.SingleInstance{tag}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let handle = CreateMutexW(None, false, PCWSTR(name.as_ptr())).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(SingleInstance(handle))
    }
}

/// Drop the event handler (and whatever it captured). Call after
/// [`run_loop`] returns, before tearing down the windows.
pub fn clear_handler() {
    let old = HANDLER.with(|h| h.borrow_mut().take());
    drop(old);
    // The input sink and whatever island reference it holds.
    crate::input::clear();
}

/// Shut the thread's DispatcherQueue down: let it drain (pumping messages,
/// at most ~1 s), then release the controller.
pub fn shutdown_queue(controller: DispatcherQueueController) {
    let Ok(action) = controller.ShutdownQueueAsync() else { return };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    unsafe {
        // AsyncStatus::Started == 0 (the enum lives in windows-future, not re-exported).
        while action.Status().is_ok_and(|s| s.0 == 0) && std::time::Instant::now() < deadline {
            MsgWaitForMultipleObjects(None, false, 10, QS_ALLINPUT);
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    drop(controller);
}

/// Pump messages until `WM_QUIT`. The DispatcherQueue of this thread is
/// serviced by the same loop.
pub fn run_loop() {
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// The island's top-level window. Dropping it destroys both windows.
pub struct Panel {
    hwnd: HWND,
    /// Takes the island's mouse input; owned by `hwnd`. Shared (weakly) with the
    /// one-shot that settles the hit rect after a spring ([`Panel::hit_window`]).
    hit: Rc<HitWindow>,
    /// DIP → pixel factor of the monitor the panel sits on.
    scale: Cell<f32>,
    /// Panel's size, pixels.
    size: Cell<(i32, i32)>,
    /// Energy Saver changes are posted to the panel (`WM_POWERBROADCAST`); unregistered on drop.
    power_notify: Option<HPOWERNOTIFY>,
}

/// The invisible window over the island that takes its mouse input, and what
/// placing it needs. Lives as long as the [`Panel`] (which destroys it).
pub struct HitWindow {
    hwnd: HWND,
    /// The panel's top-left on screen, pixels (hit rects are panel-relative).
    origin: Cell<POINT>,
    /// The window's shape (width, height, corner radius), pixels: the region is
    /// only rebuilt when it changes.
    shape: Cell<(i32, i32, i32)>,
}

/// `DYN_DEBUG` set: log hit-window placements to stderr (release builds too).
fn debug_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("DYN_DEBUG").is_some())
}

impl HitWindow {
    /// The island's rect in panel (client) pixels, with its corner radius. Only this
    /// rounded rect takes clicks; everything else on the panel, the corners
    /// included, passes them to the window below.
    pub fn set_rect(&self, rect: RECT, corner: i32) {
        let o = self.origin.get();
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        if debug_on() {
            let ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() % 1_000_000);
            eprintln!(
                "t={ms:06} hit: ({}, {})-({}, {}) {w}x{h} corner {corner}",
                rect.left, rect.top, rect.right, rect.bottom
            );
        }
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                o.x + rect.left,
                o.y + rect.top,
                w,
                h,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
            );
        }
        if self.shape.replace((w, h, corner)) != (w, h, corner) {
            self.cut(w, h, corner);
        }
    }

    /// Cut the window to a rounded rect (none = the plain rect, for an empty or
    /// square window).
    fn cut(&self, w: i32, h: i32, corner: i32) {
        unsafe {
            let region = (w > 0 && h > 0 && corner > 0).then(|| {
                // GDI leaves out the right and bottom edge of a round-rect region.
                CreateRoundRectRgn(0, 0, w + 1, h + 1, corner * 2, corner * 2)
            });
            // On success the window owns the region; on failure it is ours to free.
            if SetWindowRgn(self.hwnd, region, false) == 0 {
                if let Some(r) = region {
                    let _ = DeleteObject(r.into());
                }
            }
        }
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            if let Some(n) = self.power_notify.take() {
                let _ = UnregisterPowerSettingNotification(n);
            }
            let _ = DestroyWindow(self.hit.hwnd);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

type WndProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

unsafe fn create(
    hinstance: HINSTANCE,
    ex_style: WINDOW_EX_STYLE,
    class: PCWSTR,
    proc: WndProc,
    owner: Option<HWND>,
) -> Result<HWND> {
    RegisterClassW(&WNDCLASSW {
        // WM_LBUTTONDBLCLK for double-click (activate the source app).
        style: CS_DBLCLKS,
        lpfnWndProc: Some(proc),
        hInstance: hinstance,
        lpszClassName: class,
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        ..Default::default()
    });
    CreateWindowExW(ex_style, class, w!("22nd Dynamic"), WS_POPUP, 0, 0, 0, 0, owner, None, Some(hinstance), None)
}

impl Panel {
    /// Create the (hidden) panel and anchor it to the primary monitor.
    pub fn create() -> Result<Panel> {
        unsafe {
            let hinstance: HINSTANCE = GetModuleHandleW(None)?.into();
            let common = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let hwnd = create(
                hinstance,
                common | WS_EX_LAYERED | WS_EX_TRANSPARENT,
                w!("22ndDynamic.Island"),
                panel_proc,
                None,
            )?;
            // A layered window shows nothing until its alpha is set; fully opaque
            // here (the composition content carries its own transparency).
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
            // Lets Composition's host backdrop brush sample what is behind the window.
            let on: i32 = 1;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                &on as *const i32 as *const _,
                std::mem::size_of::<i32>() as u32,
            )?;
            let hit = create(hinstance, common, w!("22ndDynamic.IslandHit"), hit_proc, Some(hwnd))?;
            let panel = Panel {
                hwnd,
                hit: Rc::new(HitWindow { hwnd: hit, origin: Cell::new(POINT::default()), shape: Cell::new((0, 0, 0)) }),
                scale: Cell::new(1.0),
                size: Cell::new((0, 0)),
                // Windows drops the blur while Energy Saver is on: tell us when it flips.
                // Unavailable = the next settings change still re-checks the material.
                power_notify: RegisterPowerSettingNotification(
                    hwnd.into(),
                    &GUID_POWER_SAVING_STATUS,
                    DEVICE_NOTIFY_WINDOW_HANDLE,
                )
                .ok(),
            };
            panel.anchor();
            Ok(panel)
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// The hit window (the island's rect; takes its mouse input).
    pub fn hit_hwnd(&self) -> HWND {
        self.hit.hwnd
    }

    /// DIP → pixel factor (1.0 at 96 DPI).
    pub fn scale(&self) -> f32 {
        self.scale.get()
    }

    /// Route window events to `handler` (one handler per thread).
    pub fn on_event(&self, handler: impl FnMut(PanelEvent) + 'static) {
        HANDLER.with(|h| *h.borrow_mut() = Some(Box::new(handler)));
    }

    pub fn show(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(self.hit.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    /// Take both windows off screen (fullscreen auto-hide); [`Panel::show`] brings them back.
    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hit.hwnd, SW_HIDE);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    /// Size the panel for the primary monitor's DPI and put it at the top
    /// centre of that monitor's work area. Returns whether the scale,
    /// position or size changed.
    pub fn anchor(&self) -> bool {
        unsafe {
            let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return false;
            }
            let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_err() {
                dpi_x = 96;
            }
            let scale = scale_override().unwrap_or(dpi_x as f32 / 96.0);
            let w = (PANEL.0 * scale).round() as i32;
            let h = (PANEL.1 * scale).round() as i32;
            let work = info.rcWork;
            let origin = POINT { x: work.left + (work.right - work.left - w) / 2, y: work.top };
            let changed = scale != self.scale.get() || origin != self.hit.origin.get() || (w, h) != self.size.get();
            self.scale.set(scale);
            self.hit.origin.set(origin);
            self.size.set((w, h));
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                origin.x,
                origin.y,
                w,
                h,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
            changed
        }
    }

    /// The hit window, to place it ([`HitWindow::set_rect`]), also later from a
    /// one-shot timer without holding the panel: it is gone once the panel is.
    pub fn hit_window(&self) -> Weak<HitWindow> {
        Rc::downgrade(&self.hit)
    }

    /// Fire [`PanelEvent::Timer`]`(id)` once, after `ms` milliseconds.
    pub fn start_timer(&self, id: usize, ms: u32) {
        unsafe {
            SetTimer(Some(self.hwnd), id, ms, None);
        }
    }
}

/// `DYN_SCALE=1.5` (development aid): lay the island out and draw it as on a
/// monitor at that scale, whatever the real DPI — for checking 100 / 150 /
/// 200 % rendering on one screen. Debug builds only: a release build ignores it.
fn scale_override() -> Option<f32> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var("DYN_SCALE").ok()?.parse::<f32>().ok().filter(|s| (0.5..=4.0).contains(s))
}

/// Call the app's handler. It is taken out while it runs, so a message sent
/// re-entrantly from inside it (e.g. by `SetWindowPos`) can't double-borrow.
fn dispatch(event: PanelEvent) {
    let Some(mut handler) = HANDLER.with(|h| h.borrow_mut().take()) else { return };
    handler(event);
    HANDLER.with(|h| {
        let mut slot = h.borrow_mut();
        if slot.is_none() {
            *slot = Some(handler);
        }
    });
}

extern "system" fn panel_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER => {
            // One-shot: the app re-arms if it wants another tick.
            unsafe {
                let _ = KillTimer(Some(hwnd), wparam.0);
            }
            dispatch(PanelEvent::Timer(wparam.0));
            LRESULT(0)
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            // We always sit on the primary monitor: ignore the suggested rect
            // and re-anchor (size for the new DPI, top centre of the work area).
            dispatch(PanelEvent::Relayout);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            // Work area (taskbar moved / resized), transparency or High Contrast toggled.
            dispatch(PanelEvent::Relayout);
            dispatch(PanelEvent::Material);
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            // A contrast theme was switched on, off or changed (its colours).
            dispatch(PanelEvent::Material);
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_POWERBROADCAST => {
            // Energy Saver on/off (`PBT_POWERSETTINGCHANGE` for `GUID_POWER_SAVING_STATUS`,
            // registered in `Panel::create`) and the power source changing.
            dispatch(PanelEvent::Material);
            LRESULT(1)
        }
        WM_DEVICE_REPLACED => {
            dispatch(PanelEvent::DeviceReplaced);
            LRESULT(0)
        }
        crate::accessibility::WM_ACCESSIBILITY => {
            // Animation or transparency effects switched (`UISettings`).
            dispatch(PanelEvent::Material);
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The hit window: takes the island's clicks without activating. Mouse
/// handling (hover, click, scroll) is in `input::hit_message`, UI
/// Automation in `uia::message`.
extern "system" fn hit_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Screen readers find the island here (`WM_GETOBJECT`, see `uia`).
    if let Some(r) = crate::uia::message(hwnd, msg, wparam, lparam) {
        return r;
    }
    if let Some(r) = crate::input::hit_message(hwnd, msg, wparam, lparam) {
        return r;
    }
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    use windows::Win32::Graphics::Gdi::{CreateRectRgn, GetWindowRgn, PtInRegion, HRGN, RGN_ERROR};
    use windows::Win32::System::Power::POWERBROADCAST_SETTING;
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, PBT_POWERSETTINGCHANGE};

    /// `None` = the hit window has no region (a plain rect).
    fn region_has(panel: &Panel, x: i32, y: i32) -> Option<bool> {
        unsafe {
            let probe: HRGN = CreateRectRgn(0, 0, 0, 0);
            let has = GetWindowRgn(panel.hit_hwnd(), probe) != RGN_ERROR;
            let inside = PtInRegion(probe, x, y).as_bool();
            let _ = DeleteObject(probe.into());
            has.then_some(inside)
        }
    }

    #[test]
    fn hit_window_is_cut_to_the_islands_rounded_corners() {
        let panel = Panel::create().expect("panel");
        // The expanded card at 100 %: 420 x 216 px, 36 px corners.
        panel.hit.set_rect(RECT { left: 100, top: 10, right: 520, bottom: 226 }, 36);
        // The whole straight run of every edge takes clicks ...
        for (x, y) in [(210, 0), (210, 215), (0, 100), (419, 100), (36, 36), (210, 108)] {
            assert_eq!(region_has(&panel, x, y), Some(true), "({x}, {y})");
        }
        // ... the four corners (and anything outside the window) pass them on.
        for (x, y) in [(0, 0), (419, 0), (0, 215), (419, 215), (2, 2), (-1, 100), (420, 100)] {
            assert_eq!(region_has(&panel, x, y), Some(false), "({x}, {y})");
        }
    }

    #[test]
    fn energy_saver_changes_re_check_the_material() {
        let panel = Panel::create().expect("panel");
        assert!(panel.power_notify.is_some(), "Energy Saver notification registered");
        let seen = Rc::new(Cell::new(0));
        let counter = seen.clone();
        panel.on_event(move |e| {
            if e == PanelEvent::Material {
                counter.set(counter.get() + 1);
            }
        });
        let setting = POWERBROADCAST_SETTING { PowerSetting: GUID_POWER_SAVING_STATUS, DataLength: 1, Data: [1] };
        let sent = unsafe {
            SendMessageW(
                panel.hwnd(),
                WM_POWERBROADCAST,
                Some(WPARAM(PBT_POWERSETTINGCHANGE as usize)),
                Some(LPARAM(&setting as *const POWERBROADCAST_SETTING as isize)),
            )
        };
        assert_eq!(sent, LRESULT(1));
        assert_eq!(seen.get(), 1);
    }

    #[test]
    fn square_or_empty_hit_window_has_no_region() {
        let panel = Panel::create().expect("panel");
        panel.hit.set_rect(RECT { left: 100, top: 10, right: 520, bottom: 226 }, 36);
        assert!(region_has(&panel, 10, 100).is_some());
        panel.hit.set_rect(RECT { left: 100, top: 10, right: 520, bottom: 226 }, 0);
        assert_eq!(region_has(&panel, 0, 0), None, "no corner: the plain rect");
        panel.hit.set_rect(RECT { left: 100, top: 10, right: 520, bottom: 226 }, 36);
        // Tucked: nothing to hit.
        panel.hit.set_rect(RECT { left: 100, top: 0, right: 100, bottom: 0 }, 17);
        assert_eq!(region_has(&panel, 0, 0), None);
    }
}
