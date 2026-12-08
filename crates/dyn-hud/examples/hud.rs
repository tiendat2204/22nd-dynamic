//! Prints HUD events for ~5 seconds without swallowing them.
//! Press volume / brightness keys while it runs.
use dyn_core::{Event, HudKind};
use dyn_hud::{accessibility_trusted, input_monitoring_granted, read_level, HudInterceptor};
use std::sync::Arc;
use std::time::Duration;

fn main() {
    println!(
        "accessibility trusted: {}, input monitoring: {}",
        accessibility_trusted(false),
        input_monitoring_granted()
    );
    for kind in [HudKind::Volume, HudKind::Brightness, HudKind::KeyboardBacklight] {
        println!("{kind:?}: {:?}", read_level(kind));
    }
    let sink = Arc::new(|e: Event| {
        if let Event::Hud(s) = e {
            println!("{:?} level={:.3} muted={}", s.kind, s.level, s.muted);
        }
    });
    match HudInterceptor::start(sink, false) {
        Ok(hud) => {
            println!("tap running (can swallow: {}); press HUD keys…", hud.can_swallow());
            std::thread::sleep(Duration::from_secs(5));
            drop(hud);
            println!("stopped");
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}
