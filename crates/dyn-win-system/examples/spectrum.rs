//! Prints the loopback spectrum of whatever is playing (read-only: nothing is played or
//! changed). `cargo run -p dyn-win-system --example spectrum [secs]`
//!
//! Active for the first half of the run, parked for the second half (no events expected then).

#[cfg(not(windows))]
fn main() {
    eprintln!("dyn-win-system is Windows only");
}

#[cfg(windows)]
fn main() {
    use dyn_core::{Event, EventSink};
    use dyn_win_system::SpectrumMonitor;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let secs: f32 = std::env::args().skip(1).find_map(|a| a.parse().ok()).unwrap_or(6.0);
    let t0 = Instant::now();
    let frames = Arc::new(AtomicUsize::new(0));
    let f = frames.clone();
    let sink: EventSink = Arc::new(move |e: Event| {
        if let Event::Spectrum(b) = e {
            let n = f.fetch_add(1, Relaxed);
            if n.is_multiple_of(6) {
                let bars: String = b
                    .iter()
                    .map(|v| format!("{:<10}", "#".repeat((v * 10.0).round() as usize)))
                    .collect::<Vec<_>>()
                    .join("|");
                println!("[{:6.2}s] {bars} {b:.2?}", t0.elapsed().as_secs_f32());
            }
        }
    });

    let mon = SpectrumMonitor::start(sink);
    mon.set_active(true);
    std::thread::sleep(Duration::from_secs_f32(secs / 2.0));
    let active_frames = frames.load(Relaxed);
    mon.set_active(false);
    std::thread::sleep(Duration::from_millis(100));
    let at_park = frames.load(Relaxed);
    std::thread::sleep(Duration::from_secs_f32(secs / 2.0));
    let parked = frames.load(Relaxed) - at_park;
    println!(
        "active {:.1}s: {active_frames} frames ({:.1}/s); parked: {parked} frames",
        secs / 2.0,
        active_frames as f32 / (secs / 2.0)
    );
    let t = Instant::now();
    drop(mon);
    println!("stopped in {:?}", t.elapsed());
}
