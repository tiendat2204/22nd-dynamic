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
//!
//! Layout / look checks (screenshots are taken by a script from outside):
//!
//! * `--min` opens at the smallest size the window allows, `--width W [--height H]` at an
//!   outer size of W x H pixels (top-left of the screen);
//! * `--hover N` / `--press N` keep the N-th switch hovered / pressed (our own window only);
//! * `--tab N` presses Tab N times from the navigation list (keyboard focus ring);
//! * `--keys` runs the keyboard / label-click / focus-hand-off checks on the Lyrics page;
//! * `--slide-probe` flips the first switch and prints where its knob is over time;
//! * `--off` / `--disable-switches` turn some switches off / disable them (look checks);
//! * `--section welcome --step N` shows the setup's step N (0–3); `--whats-new` fills What's
//!   New with five items;
//! * `--search TEXT [--pick N]` types TEXT into the search field (the list shows the rows
//!   found) and opens result N (its page, the row ringed for a moment).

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
            action: Box::new(|name| println!("action {name}")),
        });

        if let Some(n) = arg("--step").and_then(|s| s.parse::<usize>().ok()) {
            let all = dyn_onboard::Step::ALL;
            dyn_win_studio::set_onboarding_step(all[n.min(all.len() - 1)]);
        }
        if flag("--whats-new") {
            dyn_win_studio::set_whats_new_text(
                [
                    "Studio search: find any setting by name, in every language",
                    "Export and import your settings from Studio \u{203A} About",
                    "Two activities side by side in the island, or the bubble",
                    "Rex cards with Later and Mute when Remote Control is on",
                    "Faster lyrics matching for browser players and fewer wake-ups while idle",
                ]
                .iter()
                .map(|i| format!("\u{2022} {i}"))
                .collect::<Vec<_>>()
                .join("\n"),
            );
        }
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
        fit_window(HWND(hwnd as *mut c_void));
        std::thread::spawn(move || {
            let hwnd = HWND(hwnd as *mut c_void);
            if flag("--keys") {
                std::thread::sleep(Duration::from_millis(800));
                keys_check(hwnd);
            }
            if flag("--slide-probe") {
                std::thread::sleep(Duration::from_millis(900));
                slide_probe(hwnd);
            }
            if let Some(n) = arg("--tab").and_then(|s| s.parse::<usize>().ok()) {
                std::thread::sleep(Duration::from_millis(500));
                for _ in 0..n {
                    unsafe {
                        let _ = PostMessageW(Some(focus_hwnd(hwnd)), WM_KEYDOWN, WPARAM(0x09), LPARAM(0));
                    }
                    pump_wait(150);
                }
            }
            if flag("--off") {
                // Click every second switch once: a mix of on and off.
                std::thread::sleep(Duration::from_millis(500));
                for sw in switches(hwnd).into_iter().step_by(2) {
                    send(sw, BM_CLICK, 0, 0);
                }
            }
            if flag("--disable-switches") {
                std::thread::sleep(Duration::from_millis(500));
                for sw in switches(hwnd).into_iter().step_by(3) {
                    unsafe {
                        let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(sw, false);
                    }
                }
            }
            if let Some(i) = arg("--hover").and_then(|s| s.parse::<usize>().ok()) {
                std::thread::sleep(Duration::from_millis(500));
                if let Some(sw) = switches(hwnd).get(i).copied() {
                    // Our own control only. The system re-arms "mouse leave" while the real
                    // pointer is elsewhere, so keep telling the control the pointer is on it.
                    let raw = sw.0 as isize;
                    std::thread::spawn(move || loop {
                        unsafe {
                            let _ = PostMessageW(Some(HWND(raw as *mut c_void)), WM_MOUSEMOVE, WPARAM(0), LPARAM(20 | (12 << 16)));
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    });
                }
            }
            if let Some(i) = arg("--click").and_then(|s| s.parse::<usize>().ok()) {
                // A mouse click (down + up) on the switch: it takes focus, but no focus ring
                // should appear until the keyboard is used.
                std::thread::sleep(Duration::from_millis(500));
                if let Some(sw) = switches(hwnd).get(i).copied() {
                    send(sw, WM_LBUTTONDOWN, 1, 20 | (12 << 16));
                    send(sw, WM_LBUTTONUP, 0, 20 | (12 << 16));
                }
            }
            if let Some(i) = arg("--press").and_then(|s| s.parse::<usize>().ok()) {
                std::thread::sleep(Duration::from_millis(500));
                if let Some(sw) = switches(hwnd).get(i).copied() {
                    // Button down, never released: the pressed look (the demo closes the window).
                    send(sw, WM_LBUTTONDOWN, 1, 20 | (12 << 16));
                }
            }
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
            if let Some(q) = arg("--search") {
                std::thread::sleep(Duration::from_millis(600));
                search(hwnd, &q, arg("--pick").and_then(|s| s.parse::<usize>().ok()));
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
            action: Box::new(|_| {}),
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
            // Flip the switches and close mid-slide: the knob timers must not outlive the window.
            if let Some(main) = dyn_win_studio::hwnd() {
                for sw in switches(HWND(main as *mut c_void)) {
                    send(sw, BM_CLICK, 0, 0);
                }
            }
            pump_for(40);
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

    /// Type `q` into the search field (a direct child `Edit` of the window), then
    /// pick result `pick` the way a click in the list does.
    fn search(main: HWND, q: &str, pick: Option<usize>) {
        let edit = unsafe { FindWindowExW(Some(main), None, windows::core::w!("Edit"), None) }.unwrap_or_default();
        let nav = unsafe { FindWindowExW(Some(main), None, windows::core::w!("ListBox"), None) }.unwrap_or_default();
        if edit.0.is_null() || nav.0.is_null() {
            println!("search: no field / list");
            return;
        }
        let text: Vec<u16> = q.encode_utf16().chain([0]).collect();
        send(edit, WM_SETTEXT, 0, text.as_ptr() as isize);
        println!("search {q:?}: {} items", send(nav, LB_GETCOUNT, 0, 0));
        if let Some(i) = pick {
            std::thread::sleep(Duration::from_millis(500));
            send(nav, LB_SETCURSEL, i, 0);
            let id = unsafe { GetDlgCtrlID(nav) } as usize;
            send(main, WM_COMMAND, id | ((LBN_SELCHANGE as usize) << 16), nav.0 as isize);
            println!("picked result {i}");
        }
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

    /// `--min` / `--width` / `--height`: resize our own window for the layout screenshots.
    fn fit_window(main: HWND) {
        use windows::Win32::Foundation::{POINT, RECT};
        let mut rc = RECT::default();
        unsafe {
            let _ = GetWindowRect(main, &mut rc);
        }
        let (mut w, mut h) = (rc.right - rc.left, rc.bottom - rc.top);
        let mut changed = false;
        if flag("--min") {
            let mut mmi = MINMAXINFO::default();
            send(main, WM_GETMINMAXINFO, 0, &mut mmi as *mut MINMAXINFO as isize);
            let POINT { x, .. } = mmi.ptMinTrackSize;
            w = x;
            changed = true;
        }
        if let Some(v) = arg("--width").and_then(|s| s.parse().ok()) {
            w = v;
            changed = true;
        }
        if let Some(v) = arg("--height").and_then(|s| s.parse().ok()) {
            h = v;
            changed = true;
        }
        if changed {
            unsafe {
                let _ = SetWindowPos(main, None, 0, 0, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            pump_for(300);
            println!("window outer size {w} x {h}");
        }
    }

    /// The pane's switches (auto check boxes), in tab order.
    fn switches(main: HWND) -> Vec<HWND> {
        let Some(pane) = children(main).into_iter().find(|h| class_of(*h) == "DynStudioPane") else { return vec![] };
        let mut v: Vec<HWND> = children(pane)
            .into_iter()
            .filter(|c| class_of(*c) == "Button" && unsafe { GetWindowLongPtrW(*c, GWL_STYLE) } as u32 & 0xF == BS_AUTOCHECKBOX as u32)
            .collect();
        // EnumChildWindows walks Z order = creation order = tab order.
        v.dedup();
        v
    }

    fn text_of(h: HWND) -> String {
        title_of(h)
    }

    fn post_key(target: HWND, vk: usize) {
        unsafe {
            let _ = PostMessageW(Some(target), WM_KEYDOWN, WPARAM(vk), LPARAM(1));
            let _ = PostMessageW(Some(target), WM_KEYUP, WPARAM(vk), LPARAM(0xC000_0001u32 as isize));
        }
        pump_wait(200);
    }

    /// Flip the first switch and sample where its knob is on screen over time (the knob
    /// must travel gradually, then rest at the far end).
    fn slide_probe(main: HWND) {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Gdi::*;
        let Some(sw) = switches(main).first().copied() else { return };
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(sw, &mut r);
        }
        let (cy, w) = ((r.top + r.bottom) / 2, r.right - r.left);
        let knob_x = || -> Option<f32> {
            unsafe {
                // One blit of the strip through the middle of the switch, then read it back.
                let screen = GetDC(None);
                let mem = CreateCompatibleDC(Some(screen));
                let bmp = CreateCompatibleBitmap(screen, w, 1);
                let old = SelectObject(mem, bmp.into());
                let _ = BitBlt(mem, 0, 0, w, 1, Some(screen), r.left, cy, SRCCOPY);
                let (mut sum, mut n) = (0i32, 0i32);
                for x in 0..w {
                    let c = GetPixel(mem, x, 0).0;
                    // The knob of an off switch is light grey; the outline and track are darker.
                    if (c & 0xFF) > 0xB8 && ((c >> 8) & 0xFF) > 0xB8 {
                        sum += x;
                        n += 1;
                    }
                }
                SelectObject(mem, old);
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(mem);
                ReleaseDC(None, screen);
                (n > 0).then(|| sum as f32 / n as f32)
            }
        };
        println!("slide: before click knob x = {:?} of {w}", knob_x());
        send(sw, BM_CLICK, 0, 0); // on -> off: the knob travels right to left
        let t0 = std::time::Instant::now();
        let mut line = String::from("slide: knob x over time:");
        for _ in 0..14 {
            line += &format!(" {}ms={:.0}", t0.elapsed().as_millis(), knob_x().unwrap_or(-1.0));
            std::thread::sleep(Duration::from_millis(12));
        }
        println!("{line}");
        std::thread::sleep(Duration::from_millis(300));
        println!("slide: resting knob x = {:?}", knob_x());
    }

    /// Keyboard, label click and the focus hand-off, on the Lyrics page.
    fn keys_check(main: HWND) {
        let Some(nav) = children(main).into_iter().find(|h| class_of(*h) == "ListBox") else { return };
        send(nav, LB_SETCURSEL, 2, 0);
        send(main, WM_COMMAND, (LBN_SELCHANGE as usize) << 16, nav.0 as isize);
        pump_wait(400);
        let pane = children(main).into_iter().find(|h| class_of(*h) == "DynStudioPane").unwrap_or_default();
        let first = switches(main).first().copied().unwrap_or_default();

        // Tab from the nav list reaches the first switch.
        unsafe {
            let _ = PostMessageW(Some(nav), WM_KEYDOWN, WPARAM(0x09), LPARAM(0));
        }
        pump_wait(300);
        println!("keys: focus after Tab is the first switch = {}", focus_hwnd(main) == first);
        let state = |h: HWND| send(h, BM_GETCHECK, 0, 0);
        let before = state(first);
        post_key(focus_hwnd(main), 0x0D); // Enter
        println!("keys: Enter toggles: {before} -> {}", state(first));
        let before = state(first);
        post_key(focus_hwnd(main), 0x20); // Space
        println!("keys: Space toggles: {before} -> {}", state(first));

        // A click on the row's label (left of the switch) toggles it.
        let (mut r, mut origin) = (windows::Win32::Foundation::RECT::default(), windows::Win32::Foundation::RECT::default());
        unsafe {
            let _ = GetWindowRect(first, &mut r);
            let _ = GetWindowRect(pane, &mut origin);
        }
        let (x, y) = (r.left - origin.left - 200, (r.top + r.bottom) / 2 - origin.top);
        let before = state(first);
        unsafe {
            let _ = PostMessageW(Some(pane), WM_LBUTTONDOWN, WPARAM(1), LPARAM((x | (y << 16)) as isize));
            let _ = PostMessageW(Some(pane), WM_LBUTTONUP, WPARAM(0), LPARAM((x | (y << 16)) as isize));
        }
        pump_wait(300);
        println!("keys: label click toggles: {before} -> {}", state(first));

        // Tab to the per-track "Clear" button and press it: its focus must move on.
        let mut guard = 0;
        while text_of(focus_hwnd(main)) != "Clear" && guard < 30 {
            unsafe {
                let _ = PostMessageW(Some(focus_hwnd(main)), WM_KEYDOWN, WPARAM(0x09), LPARAM(0));
            }
            pump_wait(120);
            guard += 1;
        }
        let clear = focus_hwnd(main);
        println!("keys: reached '{}' after {guard} Tabs, enabled = {}", text_of(clear), unsafe { IsWindowEnabled(clear).as_bool() });
        post_key(clear, 0x20);
        let f = focus_hwnd(main);
        println!(
            "keys: after Clear: Clear enabled = {}, focus = {} '{}' (enabled = {}), focus is Clear = {}",
            unsafe { IsWindowEnabled(clear).as_bool() },
            class_of(f),
            text_of(f),
            unsafe { IsWindowEnabled(f).as_bool() },
            f == clear
        );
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
