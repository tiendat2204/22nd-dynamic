//! Glue between feature crates (background threads) and the island (main thread).

use std::cell::RefCell;
use std::sync::Arc;

use dyn_core::{Event, EventSink, MediaCommand, NowPlaying};
use dyn_media::MediaController;
use objc2::rc::Retained;
use objc2::AllocAnyThread;
use objc2_app_kit::NSImage;
use objc2_foundation::NSData;

use crate::island::{self, Display};

#[derive(Default)]
struct State {
    media: Option<MediaController>,
    now: Option<NowPlaying>,
    artwork_id: Option<String>,
    artwork: Option<Retained<NSImage>>,
    /// Web Browsing Mode: hide short social / web clips.
    web_filter: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State { web_filter: true, ..Default::default() });
}

/// Sink that hops every event onto the main queue.
fn main_sink() -> EventSink {
    Arc::new(|ev: Event| {
        dispatch2::DispatchQueue::main().exec_async(move || handle(ev));
    })
}

pub fn start() {
    let media = MediaController::start(main_sink());
    STATE.with(|s| s.borrow_mut().media = Some(media));
    tick_progress();
}

fn handle(ev: Event) {
    match ev {
        Event::NowPlaying(np) => on_now_playing(np),
        _ => {}
    }
}

fn on_now_playing(np: Option<NowPlaying>) {
    let np = np.filter(|n| !STATE.with(|s| s.borrow().web_filter) || !dyn_media::is_noise(n));
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(n) = &np {
            if n.artwork_id != s.artwork_id {
                s.artwork_id = n.artwork_id.clone();
                s.artwork = n.artwork.as_ref().and_then(|b| decode_image(b));
            }
        } else {
            s.artwork_id = None;
            s.artwork = None;
        }
        s.now = np;
    });
    let art = STATE.with(|s| s.borrow().artwork.clone());
    island::with(|i| i.set_artwork(art.as_deref()));
    refresh();
}

fn decode_image(bytes: &[u8]) -> Option<Retained<NSImage>> {
    let data = NSData::with_bytes(bytes);
    NSImage::initWithData(NSImage::alloc(), &data)
}

/// Push current state into the island.
pub fn refresh() {
    let now = STATE.with(|s| s.borrow().now.clone());
    island::with(|i| {
        let mut d: Display = i.display_snapshot();
        match &now {
            Some(n) => {
                d.has_media = true;
                d.title = n.title.clone();
                d.artist = n.artist.clone();
                d.source = app_name(&n.bundle_id);
                d.playing = n.is_playing;
                d.position = n.position_now();
                d.duration = n.duration;
            }
            None => {
                d.has_media = false;
                d.playing = false;
                d.title.clear();
                d.artist.clear();
                d.source.clear();
                d.position = 0.0;
                d.duration = 0.0;
            }
        }
        i.set_display(d);
    });
}

/// Keep the progress bar moving while expanded and playing (1 Hz, otherwise idle).
fn tick_progress() {
    let busy = island::with(|i| i.mode() == island::Mode::Expanded).unwrap_or(false)
        && STATE.with(|s| s.borrow().now.as_ref().is_some_and(|n| n.is_playing));
    if busy {
        refresh();
    }
    island::dispatch_after(if busy { 0.5 } else { 1.0 }, tick_progress);
}

pub fn action(name: &str) {
    let cmd = match name {
        "prev" => Some(MediaCommand::Previous),
        "next" => Some(MediaCommand::Next),
        "toggle" => Some(MediaCommand::TogglePlayPause),
        _ => None,
    };
    STATE.with(|s| {
        let s = s.borrow();
        let Some(media) = s.media.as_ref() else { return };
        match (cmd, name) {
            (Some(c), _) => media.send(c),
            (None, "activate-source") => media.activate_source_app(),
            _ => {}
        }
    });
}

fn app_name(bundle_id: &str) -> String {
    let known = [
        ("com.spotify.client", "Spotify"),
        ("com.apple.Music", "Music"),
        ("com.apple.Safari", "Safari"),
        ("com.google.Chrome", "Chrome"),
        ("company.thebrowser.Browser", "Arc"),
        ("com.brave.Browser", "Brave"),
        ("com.microsoft.edgemac", "Edge"),
        ("org.mozilla.firefox", "Firefox"),
        ("com.apple.podcasts", "Podcasts"),
        ("org.videolan.vlc", "VLC"),
    ];
    if let Some((_, n)) = known.iter().find(|(id, _)| id.eq_ignore_ascii_case(bundle_id)) {
        return n.to_string();
    }
    // Ask the system for the app's display name.
    objc2_app_kit::NSWorkspace::sharedWorkspace()
        .URLForApplicationWithBundleIdentifier(&objc2_foundation::NSString::from_str(bundle_id))
        .and_then(|u| u.lastPathComponent())
        .map(|n| n.to_string().trim_end_matches(".app").to_string())
        .unwrap_or_else(|| bundle_id.rsplit('.').next().unwrap_or(bundle_id).to_string())
}
