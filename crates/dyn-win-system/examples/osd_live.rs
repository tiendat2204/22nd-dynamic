//! Live check of "Replace Windows volume flyout" (changes the volume for a moment and puts it
//! back exactly; leaves Windows' flyout as it found it).
//!
//! `cargo run -p dyn-win-system --example osd_live -- check`  lists Explorer's flyout hosts
//! `cargo run -p dyn-win-system --example osd_live -- clean`  hide, then turn the option off
//! `cargo run -p dyn-win-system --example osd_live -- crash`  hide, then abort: the guard restores
//!
//! The volume step is asked of Explorer through `WM_APPCOMMAND` on a window of this process
//! (the same path as a volume key), so Windows shows its flyout.

#[cfg(not(windows))]
fn main() {
    eprintln!("dyn-win-system is Windows only");
}

#[cfg(windows)]
fn main() {
    use dyn_win_system::osd;
    use std::sync::Arc;
    use std::time::Duration;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SendMessageW, WM_APPCOMMAND, WNDCLASSW, WS_POPUP,
    };

    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(pid) = args.iter().position(|a| a == dyn_win_system::OSD_GUARD_FLAG).and_then(|i| args.get(i + 1)) {
        std::process::exit(osd::osd_guard(pid));
    }
    let mode = args.first().map(String::as_str).unwrap_or("check");
    println!("flyouts now:");
    report();
    if mode == "check" {
        return;
    }

    let (volume, muted) = dyn_win_system::read_volume().expect("an output device");
    println!("volume before: {volume:.4} muted={muted}");
    let mon = dyn_win_system::SystemMonitor::start(Arc::new(|_| {}));
    std::thread::sleep(Duration::from_millis(500));
    mon.set_replace_windows_osd(true);

    unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> windows::Win32::Foundation::LRESULT {
        unsafe { DefWindowProcW(h, m, wp, lp) }
    }
    let hwnd = unsafe {
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), lpszClassName: w!("DynOsdLive"), ..Default::default() };
        RegisterClassW(&wc);
        CreateWindowExW(Default::default(), w!("DynOsdLive"), w!("osd live"), WS_POPUP, 0, 0, 1, 1, None, None, None, None).unwrap()
    };
    // APPCOMMAND_VOLUME_UP = 10, in the high word of lParam.
    unsafe { SendMessageW(hwnd, WM_APPCOMMAND, Some(WPARAM(hwnd.0 as usize)), Some(LPARAM(10 << 16))) };
    std::thread::sleep(Duration::from_millis(1200));
    println!("after the volume step (option on):");
    report();
    // The volume exactly as it was (this crate's own change shows no flyout and no HUD).
    let _ = dyn_win_system::set_volume(volume);
    let _ = dyn_win_system::set_muted(muted);
    std::thread::sleep(Duration::from_millis(300));
    println!("volume after: {:?}", dyn_win_system::read_volume());
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    match mode {
        "crash" => {
            println!("aborting without cleanup; the guard restores");
            std::process::abort();
        }
        _ => {
            mon.set_replace_windows_osd(false);
            drop(mon);
            println!("after turning the option off:");
            report();
        }
    }

    fn report() {
        use windows::Win32::UI::WindowsAndMessaging::{
            FindWindowExW, GetLayeredWindowAttributes, GetPropW, GetWindowLongW, GetWindowThreadProcessId, IsWindowVisible,
            GWL_EXSTYLE, LAYERED_WINDOW_ATTRIBUTES_FLAGS,
        };
        unsafe {
            let shell = windows::Win32::UI::WindowsAndMessaging::GetShellWindow();
            let mut explorer = 0;
            GetWindowThreadProcessId(shell, Some(&mut explorer));
            for class in osd::FLYOUT_CLASSES {
                let mut after = None;
                while let Ok(h) = FindWindowExW(None, after, class, PCWSTR::null()) {
                    after = Some(h);
                    let mut pid = 0;
                    GetWindowThreadProcessId(h, Some(&mut pid));
                    if pid != explorer {
                        continue;
                    }
                    let style = GetWindowLongW(h, GWL_EXSTYLE) as u32;
                    let mut alpha = 255u8;
                    let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
                    let layered = GetLayeredWindowAttributes(h, None, Some(&mut alpha), Some(&mut flags)).is_ok();
                    println!(
                        "  {:#x} {} visible={} exstyle={style:#010x} marked={} alpha={}",
                        h.0 as usize,
                        class.to_string().unwrap_or_default(),
                        IsWindowVisible(h).as_bool(),
                        !GetPropW(h, osd::PROP).is_invalid(),
                        if layered { alpha.to_string() } else { "-".into() }
                    );
                }
            }
        }
    }
}
