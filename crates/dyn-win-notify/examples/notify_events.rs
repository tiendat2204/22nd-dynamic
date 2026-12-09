//! Prints notification banners (toasts + social tabs) for 60 s (or the seconds given as
//! the first argument). Read-only: nothing is clicked or activated.
//!
//! `cargo run -p dyn-win-notify --example notify_events [-- <seconds>]`

#[cfg(windows)]
fn main() {
    use dyn_core::{Event, EventSink};
    use dyn_win_notify::NotificationMonitor;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let secs: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(60);
    let t0 = Instant::now();
    let sink: EventSink = Arc::new(move |e| {
        if let Event::Notification(b) = e {
            println!(
                "[{:6.2}s] #{} {} | {} | {} | unread={} accent=#{:06X} badge={} icon={} target=({:#x}, {:?})",
                t0.elapsed().as_secs_f32(),
                b.id,
                b.app,
                b.title,
                b.body,
                b.unread,
                b.accent,
                b.badge,
                b.icon.as_ref().map_or("none".to_string(), |i| format!("{} B", i.len())),
                b.target.window,
                b.target.hint,
            );
        }
    });
    let mon = NotificationMonitor::start(sink, true);
    println!("listening for {secs} s (existing toasts / unread tabs are only seeded, not printed)");
    let mut last = None;
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        let a = mon.access();
        if last != Some(a) {
            println!("[{:6.2}s] toast access: {a:?}", t0.elapsed().as_secs_f32());
            last = Some(a);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let stop = Instant::now();
    drop(mon);
    println!("stopped in {:?}", stop.elapsed());
}

#[cfg(not(windows))]
fn main() {
    eprintln!("dyn-win-notify is Windows-only");
}
