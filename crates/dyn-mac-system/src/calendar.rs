//! The system calendar (EventKit): the events around now, as
//! `Event::Calendar` (`dyn_core::calendar`). Local stores only — whatever
//! accounts the user added to Calendar.app; no network of our own.
//!
//! One thread owns the `EKEventStore`. It asks for full access once
//! (macOS 14+ `requestFullAccessToEventsWithCompletion`; the prompt needs
//! `NSCalendarsFullAccessUsageDescription` in the bundle, so without it —
//! a bare `cargo run` — it reports `Access::Unavailable` instead of asking),
//! then reads on `EKEventStoreChangedNotification`, on [`CalendarWatch::refresh`]
//! and at least every `REFETCH_SECS`. It blocks in between (no polling).

use std::ptr::NonNull;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::Duration;

use dyn_core::calendar::{Access, CalendarUpdate, Links, Meeting, REFETCH_SECS};
use dyn_core::{Event, EventSink};
use objc2::rc::Retained;
use objc2::runtime::{Bool, ProtocolObject};
use objc2_event_kit::{EKAuthorizationStatus, EKEntityType, EKEvent, EKEventStatus, EKEventStore, EKParticipantStatus};
use objc2_foundation::{NSBundle, NSDate, NSError, NSNotification, NSNotificationCenter, NSObjectProtocol, NSString};

/// The window read around now: from this long ago (ongoing meetings)…
const BEFORE_SECS: f64 = 12.0 * 3600.0;
/// …to this far ahead.
const AHEAD_SECS: f64 = 24.0 * 3600.0;
/// The Info.plist key the access prompt needs.
const USAGE_KEY: &str = "NSCalendarsFullAccessUsageDescription";

enum Msg {
    Refresh,
    Stop,
}

/// Reads the calendar while alive; dropping it tells the thread to stop
/// and returns at once (the thread finishes a read in progress, then exits).
pub struct CalendarWatch {
    tx: Sender<Msg>,
}

impl CalendarWatch {
    /// Start reading (asks for access the first time). Reports right away
    /// (`Access::Unknown` while the prompt is up), then on every change.
    pub fn start(sink: EventSink) -> Option<CalendarWatch> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let tx2 = tx.clone();
        let thread = std::thread::Builder::new()
            .name("dyn-mac-calendar".into())
            .spawn(move || {
                let store = unsafe { EKEventStore::new() };
                let ping = tx2.clone();
                let observer = observe_changes(&store, move || {
                    let _ = ping.send(Msg::Refresh);
                });
                if status() == EKAuthorizationStatus::NotDetermined {
                    if has_usage_string() {
                        let ping = tx2.clone();
                        let done = block2::RcBlock::new(move |_granted: Bool, _err: *mut NSError| {
                            let _ = ping.send(Msg::Refresh);
                        });
                        unsafe { store.requestFullAccessToEventsWithCompletion(block2::RcBlock::as_ptr(&done)) };
                    } else {
                        eprintln!("22nd Dynamic: calendar: no {USAGE_KEY} in the bundle; not asking for access");
                    }
                }
                loop {
                    // Each read's Objective-C temporaries are freed before the thread blocks.
                    let update = objc2::rc::autoreleasepool(|_| read(&store));
                    sink(Event::Calendar(update));
                    match rx.recv_timeout(Duration::from_secs(REFETCH_SECS as u64)) {
                        Ok(Msg::Refresh) | Err(RecvTimeoutError::Timeout) => {
                            // Coalesce a burst of change notifications into one read.
                            while let Ok(m) = rx.recv_timeout(Duration::from_millis(250)) {
                                if matches!(m, Msg::Stop) {
                                    return remove(observer);
                                }
                            }
                        }
                        Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return remove(observer),
                    }
                }
            })
            .ok()?;
        drop(thread);
        Some(CalendarWatch { tx })
    }

    /// Read again now (the countdown's meeting ended, the window moved).
    pub fn refresh(&self) {
        let _ = self.tx.send(Msg::Refresh);
    }
}

impl Drop for CalendarWatch {
    fn drop(&mut self) {
        // Signal and detach: never wait on the main thread for EventKit.
        let _ = self.tx.send(Msg::Stop);
    }
}

type Observer = Retained<ProtocolObject<dyn NSObjectProtocol>>;

fn observe_changes(store: &EKEventStore, on_change: impl Fn() + 'static) -> Observer {
    let block = block2::RcBlock::new(move |_n: NonNull<NSNotification>| on_change());
    let center = NSNotificationCenter::defaultCenter();
    unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(objc2_event_kit::EKEventStoreChangedNotification),
            Some(store),
            None,
            &block,
        )
    }
}

fn remove(observer: Observer) {
    unsafe { NSNotificationCenter::defaultCenter().removeObserver(observer.as_ref()) };
}

fn status() -> EKAuthorizationStatus {
    unsafe { EKEventStore::authorizationStatusForEntityType(EKEntityType::Event) }
}

/// The access prompt would crash the process without its usage string.
fn has_usage_string() -> bool {
    NSBundle::mainBundle().objectForInfoDictionaryKey(&NSString::from_str(USAGE_KEY)).is_some()
}

/// What the system says about access, as the shared vocabulary.
fn access() -> Access {
    match status() {
        EKAuthorizationStatus::FullAccess => Access::Granted,
        EKAuthorizationStatus::Denied | EKAuthorizationStatus::Restricted | EKAuthorizationStatus::WriteOnly => Access::Denied,
        _ if !has_usage_string() => Access::Unavailable,
        _ => Access::Unknown,
    }
}

/// Access and the events overlapping [now − 12 h, now + 24 h].
fn read(store: &EKEventStore) -> CalendarUpdate {
    let access = access();
    if access != Access::Granted {
        return CalendarUpdate { access, ..Default::default() };
    }
    let now = NSDate::now().timeIntervalSince1970();
    let (from, to) = (NSDate::dateWithTimeIntervalSince1970(now - BEFORE_SECS), NSDate::dateWithTimeIntervalSince1970(now + AHEAD_SECS));
    let events = unsafe {
        let p = store.predicateForEventsWithStartDate_endDate_calendars(&from, &to, None);
        store.eventsMatchingPredicate(&p)
    };
    let calendars = unsafe { store.calendarsForEntityType(EKEntityType::Event) };
    let mut names: Vec<String> = calendars.iter().map(|c| unsafe { c.title() }.to_string()).collect();
    names.sort();
    names.dedup();
    CalendarUpdate { access, meetings: events.iter().map(|e| meeting(&e)).collect(), calendars: names }
}

fn meeting(e: &EKEvent) -> Meeting {
    unsafe {
        let start = e.startDate().timeIntervalSince1970().floor() as i64;
        let end = e.endDate().timeIntervalSince1970().ceil() as i64;
        let id = format!("{}@{start}", e.eventIdentifier().map(|s| s.to_string()).unwrap_or_default());
        let declined = e
            .attendees()
            .is_some_and(|a| a.iter().any(|p| p.isCurrentUser() && p.participantStatus() == EKParticipantStatus::Declined));
        let calendar = e.calendar().map(|c| c.title().to_string()).unwrap_or_default();
        let (location, notes, url) =
            (e.location().map(|s| s.to_string()), e.notes().map(|s| s.to_string()), e.URL().and_then(|u| u.absoluteString()).map(|s| s.to_string()));
        Meeting::from_fields(
            id,
            e.title().to_string(),
            (start, end),
            e.isAllDay(),
            e.status() == EKEventStatus::Canceled,
            declined,
            calendar,
            Links { conference: None, url: url.as_deref(), location: location.as_deref(), notes: notes.as_deref() },
        )
    }
}
