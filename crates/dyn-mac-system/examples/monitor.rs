//! Prints system events for a few seconds: `cargo run -p dyn-mac-system --example monitor [secs]`.

#[cfg(target_os = "macos")]
use dyn_core::{Event, EventSink};
#[cfg(target_os = "macos")]
use dyn_mac_system::SystemMonitor;
#[cfg(target_os = "macos")]
use std::sync::Arc;
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    let secs: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);
    let t0 = Instant::now();
    let sink: EventSink = Arc::new(move |e: Event| {
        let t = t0.elapsed().as_secs_f32();
        match e {
            Event::Load(l) => println!(
                "[{t:5.2}s] Load cpu={:.1}% mem={:.2}/{:.2} GiB",
                l.cpu * 100.0,
                l.mem_used_bytes as f64 / (1u64 << 30) as f64,
                l.mem_total_bytes as f64 / (1u64 << 30) as f64
            ),
            other => println!("[{t:5.2}s] {other:?}"),
        }
    });
    let mon = SystemMonitor::start(sink);
    // Exercise the control path without changing anything: write back current values.
    let a = dyn_mac_system::read_audio_state();
    println!(
        "control round-trip: set_volume({:.3}) -> {:?}, set_muted({}) -> {:?}",
        a.volume,
        mon.set_volume(a.volume),
        a.muted,
        mon.set_muted(a.muted)
    );
    mon.set_load_sampling(true);
    std::thread::sleep(Duration::from_millis(300));
    println!("bluetooth status: {:?}", mon.bluetooth_status());
    println!(
        "fullscreen app active: {}",
        dyn_mac_system::is_fullscreen_app_active()
    );
    std::thread::sleep(Duration::from_secs(secs).saturating_sub(Duration::from_millis(300)));
    println!("bluetooth status at end: {:?}", mon.bluetooth_status());
    let t = Instant::now();
    drop(mon);
    println!("stopped in {:?}", t.elapsed());
}
