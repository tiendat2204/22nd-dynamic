//! Prints now-playing events for a few seconds.
//!
//! `cargo run -p dyn-media --example stream [seconds]`

use dyn_core::Event;
use std::sync::Arc;
use std::time::Duration;

fn main() {
    let secs: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(5);
    println!("helper dir: {}", dyn_media::helper_dir().display());
    let ctl = dyn_media::MediaController::start(Arc::new(|ev: Event| match ev {
        Event::NowPlaying(Some(np)) => println!(
            "NowPlaying: {:?} by {:?} [{}] {:.1}/{:.1}s playing={} rate={} artwork={} id={:?} noise={}",
            np.title,
            np.artist,
            np.bundle_id,
            np.elapsed,
            np.duration,
            np.is_playing,
            np.playback_rate,
            np.artwork.as_ref().map_or("none".to_string(), |a| format!("{} bytes", a.len())),
            np.artwork_id,
            dyn_media::is_noise(&np),
        ),
        Event::NowPlaying(None) => println!("NowPlaying: None"),
        other => println!("{other:?}"),
    }));
    std::thread::sleep(Duration::from_secs(secs));
    println!("using adapter: {}", ctl.using_adapter());
    drop(ctl);
    std::thread::sleep(Duration::from_millis(200));
}
