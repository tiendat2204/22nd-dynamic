//! Opens the Studio over an in-memory `Config`, prints every change, and closes itself.
//!
//! ```text
//! cargo run -p dyn-win-studio --example studio_demo -- [--section lyrics] [--lang vi|zh]
//!                                                       [--seconds 5] [--exercise]
//! ```
//!
//! `--exercise` drives every control from a helper thread (clicks check boxes, moves
//! trackbars, picks combo items, switches sections and the language) to prove each one
//! reaches `StudioHost::update`.

#[cfg(not(windows))]
fn main() {
    eprintln!("studio_demo is Windows-only");
}

#[cfg(windows)]
fn main() {
    demo::run();
}

#[cfg(windows)]
mod demo {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::rc::Rc;
    use std::time::Duration;

    use dyn_settings::config::{Config, Language};
    use dyn_win_studio::StudioHost;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows::Win32::UI::WindowsAndMessaging::*;

    fn arg(name: &str) -> Option<String> {
        let args: Vec<String> = std::env::args().collect();
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
    }

    fn flag(name: &str) -> bool {
        std::env::args().any(|a| a == name)
    }

    pub fn run() {
        let mut initial = Config::default();
        match arg("--lang").as_deref() {
            Some("vi") => initial.system.language = Language::Vi,
            Some("zh") => initial.system.language = Language::Zh,
            _ => {}
        }
        initial.lyrics.per_track_offsets.insert("m83 — midnight city".into(), 0.4);
        let cfg = Rc::new(RefCell::new(initial));
        let host = Rc::new(StudioHost {
            current: Box::new({
                let cfg = cfg.clone();
                move || cfg.borrow().clone()
            }),
            update: Box::new({
                let cfg = cfg.clone();
                move |f| {
                    let before = cfg.borrow().clone();
                    let mut next = before.clone();
                    f(&mut next);
                    next.clamp();
                    if next == before {
                        return;
                    }
                    report(&before, &next);
                    *cfg.borrow_mut() = next;
                    // The app would do this from its settings subscription.
                    dyn_win_studio::refresh();
                }
            }),
        });

        if let Some(n) = arg("--cycles").and_then(|s| s.parse::<usize>().ok()) {
            cycles(&host, n);
            return;
        }
        dyn_win_studio::open(host, arg("--section").as_deref());
        let Some(hwnd) = dyn_win_studio::hwnd() else {
            eprintln!("studio did not open");
            return;
        };
        println!("opened, is_open = {}", dyn_win_studio::is_open());

        let seconds: u64 = arg("--seconds").and_then(|s| s.parse().ok()).unwrap_or(5);
        let exercise = flag("--exercise");
        let wheel: i32 = arg("--wheel").and_then(|s| s.parse().ok()).unwrap_or(0);
        std::thread::spawn(move || {
            let hwnd = HWND(hwnd as *mut c_void);
            if wheel != 0 {
                // Posted (not sent) so it travels through the host's loop like a real wheel tick.
                std::thread::sleep(Duration::from_millis(600));
                for _ in 0..wheel.abs() {
                    let delta = if wheel > 0 { -120i16 } else { 120i16 };
                    let w = (delta as u16 as usize) << 16;
                    unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_MOUSEWHEEL, WPARAM(w), LPARAM(0));
                    }
                    std::thread::sleep(Duration::from_millis(40));
                }
            }
            if flag("--dropdown") {
                std::thread::sleep(Duration::from_millis(600));
                if let Some(pane) = children(hwnd).into_iter().find(|h| class_of(*h) == "DynStudioPane") {
                    if let Some(combo) = children(pane).into_iter().find(|h| class_of(*h) == "ComboBox") {
                        send(combo, CB_SHOWDROPDOWN, 1, 0);
                    }
                }
            }
            if exercise {
                std::thread::sleep(Duration::from_millis(800));
                exercise_all(hwnd);
            }
            std::thread::sleep(Duration::from_secs(seconds));
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        });

        let mut msg = MSG::default();
        unsafe {
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if !dyn_win_studio::is_open() {
                    break;
                }
            }
        }
        println!("closed, is_open = {}", dyn_win_studio::is_open());

        // Open again: a closed Studio is recreated from scratch.
        let host2 = Rc::new(StudioHost {
            current: Box::new({
                let cfg = cfg.clone();
                move || cfg.borrow().clone()
            }),
            update: Box::new(|_| {}),
        });
        dyn_win_studio::open(host2, Some("about"));
        println!("reopened, is_open = {}", dyn_win_studio::is_open());
        if let Some(h) = dyn_win_studio::hwnd() {
            unsafe {
                let _ = PostMessageW(Some(HWND(h as *mut c_void)), WM_CLOSE, WPARAM(0), LPARAM(0));
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                    if !dyn_win_studio::is_open() {
                        break;
                    }
                }
            }
        }
        println!("closed again, is_open = {}", dyn_win_studio::is_open());
    }

    fn gui_counts() -> (u32, u32) {
        use windows::Win32::System::Threading::{GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS, GR_USEROBJECTS};
        unsafe {
            let p = GetCurrentProcess();
            (GetGuiResources(p, GR_GDIOBJECTS), GetGuiResources(p, GR_USEROBJECTS))
        }
    }

    fn pump_for(ms: u64) {
        let end = std::time::Instant::now() + Duration::from_millis(ms);
        let mut msg = MSG::default();
        while std::time::Instant::now() < end {
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Open and close the Studio `n` times and compare GDI / USER object counts.
    fn cycles(host: &Rc<StudioHost>, n: usize) {
        let sections = ["glass", "island", "lyrics", "media", "system", "about"];
        dyn_win_studio::open(host.clone(), Some("glass"));
        pump_for(300);
        close_and_wait();
        let (g0, u0) = gui_counts();
        for i in 0..n {
            dyn_win_studio::open(host.clone(), Some(sections[i % sections.len()]));
            pump_for(120);
            close_and_wait();
        }
        let (g1, u1) = gui_counts();
        println!("cycles: {n} open/close, GDI objects {g0} -> {g1}, USER objects {u0} -> {u1}");
    }

    fn close_and_wait() {
        if let Some(h) = dyn_win_studio::hwnd() {
            unsafe {
                let _ = PostMessageW(Some(HWND(h as *mut c_void)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        let mut n = 0;
        while dyn_win_studio::is_open() && n < 200 {
            pump_for(10);
            n += 1;
        }
    }

    fn report(before: &Config, after: &Config) {
        if before.glass != after.glass {
            println!("change glass: {:?}", after.glass);
        }
        if before.accent != after.accent {
            println!("change accent: {:?}", after.accent);
        }
        if before.island != after.island {
            println!("change island: {:?}", after.island);
        }
        if before.lyrics != after.lyrics {
            println!("change lyrics: {:?}", after.lyrics);
        }
        if before.media != after.media {
            println!("change media: {:?}", after.media);
        }
        if before.system != after.system {
            println!("change system: {:?}", after.system);
        }
    }

    // ---------------------------------------------------------- driving the controls

    fn class_of(h: HWND) -> String {
        let mut buf = [0u16; 64];
        let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
        String::from_utf16_lossy(&buf[..n])
    }

    fn children(parent: HWND) -> Vec<HWND> {
        unsafe extern "system" fn each(h: HWND, lparam: LPARAM) -> BOOL {
            let v = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
            v.push(h);
            BOOL(1)
        }
        let mut v: Vec<HWND> = Vec::new();
        unsafe {
            let _ = EnumChildWindows(Some(parent), Some(each), LPARAM(&mut v as *mut _ as isize));
        }
        v
    }

    fn send(h: HWND, msg: u32, w: usize, l: isize) -> isize {
        unsafe { SendMessageW(h, msg, Some(WPARAM(w)), Some(LPARAM(l))).0 }
    }

    fn pump_wait(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    fn exercise_all(main: HWND) {
        let nav = children(main).into_iter().find(|h| class_of(*h) == "ListBox");
        let Some(nav) = nav else {
            println!("exercise: no nav list");
            return;
        };
        for section in 0..6usize {
            send(nav, LB_SETCURSEL, section, 0);
            send(main, WM_COMMAND, (LBN_SELCHANGE as usize) << 16, nav.0 as isize);
            pump_wait(250);
            println!("exercise: section {section}");
            let pane = children(main).into_iter().find(|h| class_of(*h) == "DynStudioPane");
            let Some(pane) = pane else { continue };
            for c in children(pane) {
                let class = class_of(c);
                let enabled = unsafe { IsWindowEnabled(c).as_bool() };
                match class.as_str() {
                    "Button" => {
                        let style = unsafe { GetWindowLongPtrW(c, GWL_STYLE) } as u32;
                        let is_check = style & 0xF == BS_AUTOCHECKBOX as u32;
                        if is_check {
                            send(c, BM_CLICK, 0, 0);
                            send(c, BM_CLICK, 0, 0); // and back
                        } else if enabled && section == 2 {
                            // "Clear" per-track offsets
                            send(c, BM_CLICK, 0, 0);
                        }
                    }
                    "msctls_trackbar32" if enabled => {
                        let max = send(c, 0x0400 + 2, 0, 0); // TBM_GETRANGEMAX
                        send(c, 0x0400 + 5, 1, max / 2 + 1); // TBM_SETPOS
                        send(pane, WM_HSCROLL, 4 /* TB_THUMBPOSITION */, c.0 as isize);
                    }
                    "ComboBox" => {
                        let n = send(c, CB_GETCOUNT, 0, 0);
                        if n > 1 && section != 4 {
                            send(c, CB_SETCURSEL, 1, 0);
                            send(pane, WM_COMMAND, (CBN_SELCHANGE as usize) << 16, c.0 as isize);
                        }
                    }
                    _ => {}
                }
            }
            pump_wait(250);
        }
        // Language: System → Language combo → Vietnamese, then back.
        send(nav, LB_SETCURSEL, 4, 0);
        send(main, WM_COMMAND, (LBN_SELCHANGE as usize) << 16, nav.0 as isize);
        pump_wait(300);
        if let Some(pane) = children(main).into_iter().find(|h| class_of(*h) == "DynStudioPane") {
            if let Some(combo) = children(pane).into_iter().find(|h| class_of(*h) == "ComboBox") {
                send(combo, CB_SETCURSEL, 1, 0);
                send(pane, WM_COMMAND, (CBN_SELCHANGE as usize) << 16, combo.0 as isize);
                pump_wait(600);
                println!("exercise: relabelled, title = {}, nav[0] = {}", title_of(main), nav_text(nav, 0));
                if let Some(pane) = children(main).into_iter().find(|h| class_of(*h) == "DynStudioPane") {
                    if let Some(combo) = children(pane).into_iter().find(|h| class_of(*h) == "ComboBox") {
                        send(combo, CB_SETCURSEL, 0, 0);
                        send(pane, WM_COMMAND, (CBN_SELCHANGE as usize) << 16, combo.0 as isize);
                        pump_wait(500);
                    }
                }
            }
        }

        // Keyboard: Tab from the nav list moves focus into the pane (via the thread hook).
        send(nav, LB_SETCURSEL, 0, 0);
        send(main, WM_COMMAND, (LBN_SELCHANGE as usize) << 16, nav.0 as isize);
        pump_wait(300);
        unsafe {
            let _ = PostMessageW(Some(nav), WM_KEYDOWN, WPARAM(0x09), LPARAM(0));
        }
        pump_wait(300);
        println!("exercise: focus after Tab = {}", focus_class(main));
        unsafe {
            let _ = PostMessageW(Some(focus_hwnd(main)), WM_KEYDOWN, WPARAM(0x09), LPARAM(0));
        }
        pump_wait(300);
        println!("exercise: focus after Tab = {}", focus_class(main));

        // A DPI change (150%): the window re-lays itself out without crashing.
        unsafe {
            let mut r = windows::Win32::Foundation::RECT::default();
            let _ = GetWindowRect(main, &mut r);
            r.right = r.left + (r.right - r.left) * 6 / 5;
            r.bottom = r.top + (r.bottom - r.top) * 6 / 5;
            SendMessageW(main, WM_DPICHANGED, Some(WPARAM(0x0090_0090)), Some(LPARAM(&r as *const _ as isize)));
        }
        pump_wait(400);
        println!("exercise: survived WM_DPICHANGED");
    }

    fn focus_hwnd(main: HWND) -> HWND {
        unsafe {
            let tid = GetWindowThreadProcessId(main, None);
            let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
            let _ = GetGUIThreadInfo(tid, &mut info);
            info.hwndFocus
        }
    }

    fn focus_class(main: HWND) -> String {
        unsafe {
            let tid = GetWindowThreadProcessId(main, None);
            let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
            if GetGUIThreadInfo(tid, &mut info).is_ok() && !info.hwndFocus.0.is_null() {
                class_of(info.hwndFocus)
            } else {
                "(none)".to_string()
            }
        }
    }

    fn nav_text(nav: HWND, i: usize) -> String {
        let mut buf = [0u16; 128];
        let n = send(nav, LB_GETTEXT, i, buf.as_mut_ptr() as isize).max(0) as usize;
        String::from_utf16_lossy(&buf[..n.min(buf.len())])
    }

    fn title_of(h: HWND) -> String {
        let mut buf = [0u16; 128];
        let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
        String::from_utf16_lossy(&buf[..n])
    }
}
