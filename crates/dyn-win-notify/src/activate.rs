//! Bringing a banner's source window (and browser tab) to the front on click.

use crate::tabs::{collect_browser_windows, UiaTabScanner};
use crate::text::contains_ascii_ci;
use dyn_core::BannerTarget;
use std::collections::HashMap;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, EnumWindows, GetForegroundWindow, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SetForegroundWindow, ShowWindow,
    SwitchToThisWindow, ASFW_ANY, SW_RESTORE,
};

/// Brings the banner's source to the front on a helper thread: the known window (then the
/// tab matching the hint), else a window whose title contains the hint, else the browser
/// window that has a tab matching the hint.
pub fn activate_notification_target(target: &BannerTarget) {
    let target = target.clone();
    let _ = std::thread::Builder::new()
        .name("dyn-win-notify-activate".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            run(&target);
            if com {
                unsafe { CoUninitialize() };
            }
        });
}

fn run(target: &BannerTarget) {
    let hint = target.hint.as_str();
    if target.window != 0 {
        let hwnd = HWND(target.window as *mut _);
        if unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            unsafe { bring_to_front(hwnd) };
            if let Some(s) = UiaTabScanner::new() {
                s.select_tab(hwnd, hint);
            }
            return;
        }
    }
    if hint.is_empty() {
        return;
    }
    if let Some(hwnd) = find_window_titled(hint) {
        unsafe { bring_to_front(hwnd) };
        return;
    }
    let Some(scanner) = UiaTabScanner::new() else { return };
    let mut wins = Vec::with_capacity(4);
    collect_browser_windows(&mut wins, &mut HashMap::new());
    if let Some(hwnd) = wins.into_iter().find(|&h| scanner.select_tab(h, hint)) {
        unsafe { bring_to_front(hwnd) };
    }
}

/// First visible top-level window whose title contains `needle` (ASCII case-insensitive).
fn find_window_titled(needle: &str) -> Option<HWND> {
    struct Ctx<'a> {
        needle: &'a str,
        found: Option<HWND>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut Ctx<'_>) };
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let len = GetWindowTextLengthW(hwnd);
            if len <= 1 || len > 300 {
                return BOOL(1);
            }
            let mut buf = [0u16; 304];
            let n = GetWindowTextW(hwnd, &mut buf);
            if n > 0 && contains_ascii_ci(&String::from_utf16_lossy(&buf[..n as usize]), ctx.needle) {
                ctx.found = Some(hwnd);
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut ctx = Ctx { needle, found: None };
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.found
}

/// Restores and foregrounds `hwnd`, working around the foreground lock (the island is a
/// no-activate window) by briefly attaching to the foreground thread's input queue.
unsafe fn bring_to_front(hwnd: HWND) {
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return;
        }
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        SwitchToThisWindow(hwnd, true);
        let fg = GetForegroundWindow();
        let fg_thread = if fg.is_invalid() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let this_thread = GetCurrentThreadId();
        let attached =
            fg_thread != 0 && fg_thread != this_thread && AttachThreadInput(this_thread, fg_thread, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(this_thread, fg_thread, false);
        }
    }
}
