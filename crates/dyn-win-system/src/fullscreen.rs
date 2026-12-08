//! Fullscreen app detection for the island's monitor.

use std::ffi::c_void;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect, IsIconic, IsWindowVisible,
    GWL_STYLE, WS_CAPTION, WS_THICKFRAME,
};

/// Shell / desktop window classes that never count as a fullscreen app.
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/system.rs, modified 2026-12-08
pub(crate) fn is_shell_window_class(class: &str) -> bool {
    matches!(
        class,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "TaskListThumbnailWnd"
            | "Windows.UI.Core.CoreWindow"
    )
}

/// Whether the foreground window rectangle `win` is a true fullscreen window on the monitor
/// `mon` (work area `work`): it covers the whole monitor, and when no taskbar is reserved
/// (`work == mon`, i.e. auto-hide) it must be borderless (no caption or no thick frame) so a
/// plain maximized window does not count.
pub(crate) fn is_fullscreen_geometry(
    win: RECT,
    mon: RECT,
    work: RECT,
    has_caption: bool,
    has_thickframe: bool,
) -> bool {
    // Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/system.rs, modified 2026-12-08
    let covers_mon = win.left <= mon.left + 2
        && win.top <= mon.top + 2
        && win.right >= mon.right - 2
        && win.bottom >= mon.bottom - 2;
    if !covers_mon {
        return false;
    }
    let taskbar_reserved = work.left != mon.left
        || work.top != mon.top
        || work.right != mon.right
        || work.bottom != mon.bottom;
    if taskbar_reserved {
        // Covering the taskbar area cleanly means true fullscreen (game / video / presentation).
        return true;
    }
    // Auto-hide taskbar: tell true fullscreen from a plain maximized window by its frame.
    !has_caption || !has_thickframe
}

/// Makes this thread per-monitor-DPI aware (v2) for its lifetime, so that window rectangles,
/// monitor rectangles and DWM frame bounds are all in physical pixels even when the host
/// process is DPI-unaware (DWM always reports physical pixels, the others get virtualized).
/// A no-op for processes that already are per-monitor aware.
struct PhysicalPixels(DPI_AWARENESS_CONTEXT);

impl PhysicalPixels {
    fn enter() -> Self {
        // SAFETY: switches the calling thread's DPI context; restored in Drop.
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for PhysicalPixels {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            // SAFETY: restores the context returned by the switch in `enter`.
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

/// Whether a fullscreen game / video / presentation is the foreground window on the monitor
/// the island lives on. `self_hwnd` is the island's own window (`0` = the primary monitor); the
/// island itself is never a "fullscreen app". Call it on foreground changes.
// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/system.rs, modified 2026-12-08
pub fn is_fullscreen_app_active(self_hwnd: isize) -> bool {
    let me = HWND(self_hwnd as *mut c_void);
    let _px = PhysicalPixels::enter();
    // SAFETY: read-only window / monitor queries with valid out-pointers.
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == me {
            return false;
        }
        if !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return false;
        }

        // Desktop, taskbar and shell host windows are never "fullscreen apps".
        let mut cls = [0u16; 64];
        let n = GetClassNameW(fg, &mut cls);
        if n > 0 && is_shell_window_class(&String::from_utf16_lossy(&cls[..n as usize])) {
            return false;
        }

        // Cloaked windows (e.g. UWP in the background) are not on screen.
        let mut cloaked = 0i32;
        if DwmGetWindowAttribute(
            fg,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut i32).cast(),
            std::mem::size_of::<i32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return false;
        }

        // Only a fullscreen app on the island's own monitor matters.
        let self_mon = if me.0.is_null() {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        } else {
            MonitorFromWindow(me, MONITOR_DEFAULTTONEAREST)
        };
        let fg_mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        if self_mon != fg_mon {
            return false;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(fg_mon, &mut mi).as_bool() {
            return false;
        }

        let mut rc = RECT::default();
        if DwmGetWindowAttribute(
            fg,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rc as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
            && GetWindowRect(fg, &mut rc).is_err()
        {
            return false;
        }

        let style = GetWindowLongW(fg, GWL_STYLE) as u32;
        is_fullscreen_geometry(
            rc,
            mi.rcMonitor,
            mi.rcWork,
            style & WS_CAPTION.0 == WS_CAPTION.0,
            style & WS_THICKFRAME.0 != 0,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn r(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    const MON: RECT = r(0, 0, 1920, 1080);
    const WORK_WITH_TASKBAR: RECT = r(0, 0, 1920, 1040);

    #[test]
    fn shell_classes() {
        for c in ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow"] {
            assert!(is_shell_window_class(c), "{c}");
        }
        assert!(!is_shell_window_class("Chrome_WidgetWin_1"));
        assert!(!is_shell_window_class(""));
    }

    #[test]
    fn covering_the_taskbar_is_fullscreen() {
        assert!(is_fullscreen_geometry(MON, MON, WORK_WITH_TASKBAR, true, true));
        // Slop of a couple of pixels either way.
        assert!(is_fullscreen_geometry(r(-1, -1, 1921, 1081), MON, WORK_WITH_TASKBAR, true, true));
        assert!(is_fullscreen_geometry(r(2, 2, 1918, 1078), MON, WORK_WITH_TASKBAR, true, true));
    }

    #[test]
    fn maximized_with_visible_taskbar_is_not_fullscreen() {
        assert!(!is_fullscreen_geometry(WORK_WITH_TASKBAR, MON, WORK_WITH_TASKBAR, true, true));
        assert!(!is_fullscreen_geometry(r(100, 100, 900, 700), MON, WORK_WITH_TASKBAR, true, true));
    }

    #[test]
    fn auto_hide_taskbar_needs_borderless() {
        // work == mon: a maximized framed window is not fullscreen, a borderless one is.
        assert!(!is_fullscreen_geometry(MON, MON, MON, true, true));
        assert!(is_fullscreen_geometry(MON, MON, MON, false, true));
        assert!(is_fullscreen_geometry(MON, MON, MON, true, false));
        assert!(is_fullscreen_geometry(MON, MON, MON, false, false));
    }

    #[test]
    fn offset_monitor() {
        let mon = r(1920, 0, 3840, 1080);
        assert!(is_fullscreen_geometry(mon, mon, r(1920, 0, 3840, 1040), true, true));
        assert!(!is_fullscreen_geometry(MON, mon, r(1920, 0, 3840, 1040), true, true));
    }
}
