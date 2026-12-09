//! Prints HUD events for ~5 seconds without swallowing them.
//! Press volume / brightness keys (or Caps Lock) while it runs.
#[cfg(target_os = "macos")]
use dyn_core::{Event, HudKind};
#[cfg(target_os = "macos")]
use dyn_mac_hud::{accessibility_trusted, input_monitoring_granted, read_level, HudInterceptor};
#[cfg(target_os = "macos")]
use std::sync::Arc;
#[cfg(target_os = "macos")]
use std::time::Duration;

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    println!(
        "accessibility trusted: {}, input monitoring: {}",
        accessibility_trusted(false),
        input_monitoring_granted()
    );
    for kind in [HudKind::Volume, HudKind::Brightness, HudKind::KeyboardBacklight, HudKind::CapsLock] {
        println!("{kind:?}: {:?}", read_level(kind));
    }
    let sink = Arc::new(|e: Event| {
        if let Event::Hud(s) = e {
            println!("{:?} level={:.3} muted={}", s.kind, s.level, s.muted);
        }
    });
    match HudInterceptor::start(sink, false) {
        Ok(hud) => {
            hud.set_caps_lock_hud(true);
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
