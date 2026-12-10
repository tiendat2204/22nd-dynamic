//! Hand check of the Rex watcher, read-only:
//! `cargo run -p dyn-rex --example rex_probe [seconds] [host-label...]`
//! (each label also watches that remote Rex host; `--hosts` lists them).
//! Prints only event kinds, counts, states and durations: never labels,
//! command names or program text (terminal content may hold secrets).

use std::sync::Arc;
use std::time::Duration;

use dyn_core::dev::DevEvent;
use dyn_core::Event;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    println!("rex cli: {}", if dyn_rex::find_rex().is_some() { "found" } else { "not found" });
    if args.first().is_some_and(|a| a == "--hosts") {
        println!("hosts: {:?}", dyn_rex::list_hosts());
        return;
    }
    let secs: u64 = args.first().and_then(|s| s.parse().ok()).unwrap_or(20);
    let hosts: Vec<String> = args.iter().skip(1).cloned().collect();
    let sink: dyn_core::EventSink = Arc::new(|ev: Event| {
        if let Event::Dev(d) = ev {
            match d {
                DevEvent::RexRunning(b) => println!("running: {} block(s)", b.len()),
                DevEvent::RexStatus(ch) => println!("status: {:?}", ch.state),
                DevEvent::CommandDone(c) => println!("done: duration_ms={:?} exit={:?}", c.duration_ms, c.exit),
                DevEvent::RexOnScreen(b) => println!("on screen: {} block(s)", b.len()),
                DevEvent::RexGone => println!("gone"),
                DevEvent::PortOpened(c) => println!("port opened: {} (remote: {})", c.port, c.host.is_some()),
                DevEvent::PortClosed { port, .. } => println!("port closed: {port}"),
                DevEvent::RexNotice(n) => println!("notice {}: {} {} (bell {})", n.label, n.title, n.body, n.bell),
                DevEvent::RexQuickTerminal => println!("quick terminal toggled"),
            }
        }
    });
    // Treat Rex as running for the probe (the app follows NSWorkspace).
    let mut hub = dyn_rex::Hub::new(sink);
    hub.start_local();
    hub.set_rex_running(true);
    hub.set_remotes(&hosts);
    std::thread::sleep(Duration::from_secs(secs));
    hub.stop();
}
