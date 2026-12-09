//! Prints `NowPlaying` events for 30 s (manual check of the GSMTC backend).
//!
//!     cargo run -p dyn-win-media --example now_playing [-- <cmd> [<aumid>]]
//!
//! With `<cmd>` (play | pause | toggle | next | prev | seek=<secs>) the command
//! is sent 5 s in, to the shown session or to the session of `<aumid>`.
//! Start something playing first, e.g.
//! `start msedge https://www.youtube.com/watch?v=jfKfPfyJRdk`.

#[cfg(windows)]
fn main() {
    use dyn_core::{Event, MediaCommand};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let started = Instant::now();
    let sink: dyn_core::EventSink = Arc::new(move |ev| {
        let t = started.elapsed().as_secs_f32();
        match ev {
            Event::NowPlaying(Some(np)) => println!(
                "[{t:6.2}s] {} - {} ({}) | dur {:.1}s elapsed {:.1}s (now {:.1}s) rate {} playing {} | shuffle {:?} repeat {:?} | {} = {} | art {} bytes id {:?}",
                np.artist,
                np.title,
                np.album,
                np.duration,
                np.elapsed,
                np.position_now(),
                np.playback_rate,
                np.is_playing,
                np.shuffle,
                np.repeat,
                np.bundle_id,
                dyn_win_media::app_name(&np.bundle_id),
                np.artwork.as_ref().map_or(0, |a| a.len()),
                np.artwork_id,
            ),
            Event::NowPlaying(None) => println!("[{t:6.2}s] nothing playing"),
            other => println!("[{t:6.2}s] {other:?}"),
        }
    });
    let media = dyn_win_media::MediaController::start(sink);

    let target = std::env::args().nth(2);
    let cmd = std::env::args().nth(1).and_then(|a| match a.as_str() {
        "play" => Some(MediaCommand::Play),
        "pause" => Some(MediaCommand::Pause),
        "toggle" => Some(MediaCommand::TogglePlayPause),
        "next" => Some(MediaCommand::Next),
        "prev" => Some(MediaCommand::Previous),
        s => s.strip_prefix("seek=").and_then(|v| v.parse().ok()).map(MediaCommand::Seek),
    });
    if let Some(cmd) = cmd {
        std::thread::sleep(Duration::from_secs(5));
        println!("[{:6.2}s] sending {cmd:?} to {target:?}", started.elapsed().as_secs_f32());
        match &target {
            Some(aumid) => media.send_to(aumid, cmd),
            None => media.send(cmd),
        }
        std::thread::sleep(Duration::from_secs(25));
    } else {
        std::thread::sleep(Duration::from_secs(30));
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("now_playing is Windows-only");
}
