//! Registers a global hotkey (default Alt+Win+I), prints each press for a few seconds, then
//! unregisters it.
//! `cargo run -p dyn-win-system --example hotkey [secs] [hotkey]`

#[cfg(not(windows))]
fn main() {
    eprintln!("dyn-win-system is Windows only");
}

#[cfg(windows)]
fn main() {
    use dyn_core::hotkey::{default_text, Hotkey, HotkeyAction};
    use dyn_core::{Event, EventSink};
    use dyn_win_system::GlobalHotkey;
    use std::sync::Arc;
    use std::time::Duration;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let secs: u64 = args.first().and_then(|a| a.parse().ok()).unwrap_or(5);
    let text = args.get(1).cloned().unwrap_or_else(|| default_text().to_string());
    let hk = match Hotkey::parse(&text) {
        Ok(h) => h,
        Err(e) => return eprintln!("{text:?}: {e}"),
    };
    let sink: EventSink = Arc::new(|e: Event| println!("event: {e:?}"));
    match GlobalHotkey::register(hk, HotkeyAction::ToggleIsland, sink) {
        Ok(g) => {
            println!("registered {} for {secs} s", hk.label_windows());
            std::thread::sleep(Duration::from_secs(secs));
            drop(g);
            println!("unregistered");
            // Free again: a second registration works.
            let again = GlobalHotkey::register(hk, HotkeyAction::ToggleIsland, Arc::new(|_| {}));
            println!("re-register after drop: {}", if again.is_ok() { "ok" } else { "failed" });
        }
        Err(e) => println!("register failed: {e}"),
    }
}
