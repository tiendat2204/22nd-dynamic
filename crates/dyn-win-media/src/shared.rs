//! State shared between the controller handle, the session worker and the
//! command worker.

use dyn_core::{Event, EventSink, NowPlaying};
use dyn_media::Deduper;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Mutex;

/// Messages for the session worker.
pub(crate) enum Msg {
    /// Something changed; re-read the sessions. `props`: a media-properties
    /// (title / artist / artwork) change, so those must be re-fetched too.
    Refresh { props: bool },
    Stop,
}

pub(crate) struct Shared {
    sink: EventSink,
    stop: AtomicBool,
    /// Last full snapshot (with artwork), for activation.
    pub current: Mutex<Option<NowPlaying>>,
    /// AUMID of the session the island shows; commands go there by default.
    pub active: Mutex<Option<String>>,
    /// Wakes the session worker.
    pub wake: Sender<Msg>,
}

impl Shared {
    pub fn new(sink: EventSink, wake: Sender<Msg>) -> Self {
        Shared {
            sink,
            stop: AtomicBool::new(false),
            current: Mutex::new(None),
            active: Mutex::new(None),
            wake,
        }
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.wake.send(Msg::Stop);
    }

    /// Asks the session worker to re-read everything (e.g. after a command).
    pub fn refresh(&self) {
        let _ = self.wake.send(Msg::Refresh { props: false });
    }

    /// Records `np` as the current snapshot and emits it unless the deduper
    /// finds nothing meaningful changed.
    pub fn publish(&self, dedup: &mut Deduper, np: Option<NowPlaying>) {
        *self.current.lock().unwrap() = np.clone();
        if let Some(ev) = dedup.filter(np) {
            if !self.stopped() {
                (self.sink)(Event::NowPlaying(ev));
            }
        }
    }

    pub fn active_aumid(&self) -> Option<String> {
        self.active.lock().unwrap().clone()
    }

    pub fn set_active_aumid(&self, id: Option<String>) {
        *self.active.lock().unwrap() = id;
    }
}
