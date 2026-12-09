//! Prints system HUD events (read-only): Caps / Num Lock toggles, laptop brightness changes
//! and USB devices plugged in / removed.
//! `cargo run -p dyn-win-system --example system_huds [secs]`
//!
//! Press Caps Lock / Num Lock, change the brightness or plug a USB stick while it runs.

#[cfg(not(windows))]
fn main() {
    eprintln!("dyn-win-system is Windows only");
}

#[cfg(windows)]
fn main() {
    use dyn_core::{Event, EventSink};
    use dyn_win_system::{read_laptop_brightness, SystemMonitor};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let secs: u64 = std::env::args().skip(1).find_map(|a| a.parse().ok()).unwrap_or(30);
    println!("laptop brightness now: {:?}", read_laptop_brightness());

    let t0 = Instant::now();
    let sink: EventSink = Arc::new(move |e: Event| {
        let t = t0.elapsed().as_secs_f32();
        match e {
            Event::Hud(h) => println!("[{t:6.2}s] Hud {:?} level={:.2}", h.kind, h.level),
            Event::Device(d) => println!(
                "[{t:6.2}s] Device {:?} {} \"{}\"",
                d.kind,
                if d.connected { "connected" } else { "removed" },
                d.name
            ),
            _ => {} // Power / Audio / Privacy: see the system_events example
        }
    });
    let mon = SystemMonitor::start(sink);
    mon.set_system_huds(true);
    println!("--- system HUD events ({secs}s) ---");
    std::thread::sleep(Duration::from_secs(secs));
    mon.set_system_huds(false);
    let t = Instant::now();
    drop(mon);
    println!("stopped in {:?}", t.elapsed());
}
