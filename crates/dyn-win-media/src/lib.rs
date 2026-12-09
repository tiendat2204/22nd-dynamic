//! Windows now-playing backend: Global System Media Transport Controls (GSMTC)
//! -> `dyn_core::Event::NowPlaying`, plus playback commands.
//!
//! Mirrors `dyn_media::MediaController` (macOS): [`MediaController::start`]
//! with an `EventSink`, then [`send`](MediaController::send) /
//! [`send_to`](MediaController::send_to) /
//! [`activate`](MediaController::activate). The source app's AUMID is the
//! `bundle_id` of every `NowPlaying`; [`app_name`] and [`is_browser_aumid`]
//! interpret it. Empty on non-Windows targets.
//!
//! Event-driven: a background MTA thread sleeps until GSMTC reports a session,
//! media, playback or timeline change. Position is carried as
//! `elapsed` + `timestamp` + `playback_rate`, so consumers extrapolate and no
//! per-second updates are needed.
#![cfg(windows)]

mod activate;
mod commands;
mod names;
mod queue;
mod select;
mod shared;
mod thumb;
mod timeline;
mod winrt;
mod worker;
mod youtube;

pub use names::{app_name, is_browser_aumid};
/// The YouTube video id of the browser tab playing a track (blocking).
pub use youtube::video_id as youtube_video_id;

use dyn_core::{EventSink, MediaCommand, NowPlaying};
use queue::Job;
use shared::Shared;
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::thread;

/// Publishes now-playing from Windows media sessions and executes commands.
pub struct MediaController {
    shared: Arc<Shared>,
    /// Commands run one at a time, in order, on a dedicated thread.
    commands: Sender<Job>,
}

impl MediaController {
    /// Starts the background workers. Events go to `sink` from a background
    /// thread.
    pub fn start(sink: EventSink) -> Self {
        let (wake_tx, wake_rx) = channel();
        let shared = Arc::new(Shared::new(sink, wake_tx));

        let s = Arc::clone(&shared);
        thread::Builder::new()
            .name("dyn-win-media".into())
            .spawn(move || worker::run(s, wake_rx))
            .expect("spawn dyn-win-media worker");

        let (tx, rx) = channel::<Job>();
        let s = Arc::clone(&shared);
        thread::Builder::new()
            .name("dyn-win-media-cmd".into())
            .spawn(move || commands::run(s, rx))
            .expect("spawn dyn-win-media command worker");

        MediaController { shared, commands: tx }
    }

    /// Sends a playback command to the session the island shows (non-blocking).
    /// Commands execute sequentially in send order; queued seeks collapse to
    /// the latest one, so an older seek can never land after a newer one.
    pub fn send(&self, cmd: MediaCommand) {
        let _ = self.commands.send(Job { cmd, target: None });
    }

    /// Sends `cmd` to the session of the app with this AUMID (the `bundle_id`
    /// of the `NowPlaying` the island shows); falls back to the current session
    /// when that app has none open.
    pub fn send_to(&self, app_id: &str, cmd: MediaCommand) {
        let _ = self.commands.send(Job { cmd, target: Some(app_id.to_owned()) });
    }

    /// Brings a specific track's app to the front; for browsers, the window
    /// showing the track. Best effort, non-blocking.
    pub fn activate(&self, np: &NowPlaying) {
        let (aumid, title) = (np.bundle_id.clone(), np.title.clone());
        thread::spawn(move || activate::activate(&aumid, &title));
    }

    /// Brings the source app of the current track to the front.
    pub fn activate_source_app(&self) {
        let current = self.shared.current.lock().unwrap().clone();
        if let Some(np) = current {
            self.activate(&np);
        }
    }
}

impl Drop for MediaController {
    fn drop(&mut self) {
        self.shared.request_stop();
    }
}
