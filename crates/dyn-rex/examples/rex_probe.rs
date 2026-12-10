//! Hand check of the Rex watcher, read-only: `cargo run -p dyn-rex --example rex_probe [seconds]`.
//! Prints only event kinds, counts, states and durations: never labels,
//! command names or program text (terminal content may hold secrets).

use std::sync::Arc;
use std::time::Duration;

use dyn_core::dev::DevEvent;
use dyn_core::Event;

fn main() {
    let secs: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(20);
    println!("rex cli: {}", if dyn_rex::find_rex().is_some() { "found" } else { "not found" });
    let sink: dyn_core::EventSink = Arc::new(|ev: Event| {
        if let Event::Dev(d) = ev {
            match d {
                DevEvent::RexRunning(b) => println!("running: {} block(s)", b.len()),
                DevEvent::RexStatus(ch) => println!("status: {:?}", ch.state),
                DevEvent::CommandDone(c) => println!("done: duration_ms={:?} exit={:?}", c.duration_ms, c.exit),
                DevEvent::RexOnScreen(b) => println!("on screen: {} block(s)", b.len()),
                DevEvent::RexGone => println!("gone"),
            }
        }
    });
    // Treat Rex as running for the probe (the app follows NSWorkspace).
    let w = dyn_rex::start(sink);
    w.set_rex_running(true);
    std::thread::sleep(Duration::from_secs(secs));
    w.stop();
}
