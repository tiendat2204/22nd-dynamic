//! The system calendar on Windows (`Windows.ApplicationModel.Appointments`):
//! the events around now, as `Event::Calendar` (`dyn_core::calendar`). Local
//! stores only — the accounts the user added to Windows; no network of ours.
//!
//! Windows gives the appointment store only to apps with package identity
//! (the `appointments` capability lives in the package manifest). This app
//! ships as a plain exe, so [`has_package_identity`] is false and
//! [`CalendarWatch::start`] reports `Access::Unavailable` without asking; the
//! Studio says so and keeps the switch off. A packaged build takes the same
//! path through `AppointmentManager::RequestStoreAsync(AllCalendarsReadOnly)`.
//!
//! One thread owns the store: it reads on `StoreChanged`, on
//! [`CalendarWatch::refresh`] and at least every `REFETCH_SECS`, and blocks
//! in between.

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dyn_core::calendar::{Access, CalendarUpdate, Links, Meeting, REFETCH_SECS};
use dyn_core::{Event, EventSink};
use windows::ApplicationModel::Appointments::{
    Appointment, AppointmentManager, AppointmentParticipantResponse, AppointmentProperties, AppointmentStore,
    AppointmentStoreAccessType, AppointmentStoreChangedEventArgs, FindAppointmentsOptions,
};
use windows::Foundation::{DateTime, TimeSpan, TypedEventHandler};

/// The window read around now: from this long ago (ongoing meetings)…
const BEFORE_SECS: i64 = 12 * 3600;
/// …this long in all (to now + 24 h).
const SPAN_SECS: i64 = 36 * 3600;
/// Most appointments read per refresh.
const MAX_COUNT: u32 = 200;
/// `DateTime` ticks (100 ns) between 1601-01-01 and 1970-01-01.
const EPOCH_TICKS: i64 = 116_444_736_000_000_000;

/// Whether this process runs with package identity (MSIX / sparse package):
/// only then can it open the appointment store.
pub fn has_package_identity() -> bool {
    use windows::Win32::Foundation::{APPMODEL_ERROR_NO_PACKAGE, ERROR_INSUFFICIENT_BUFFER};
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
    let mut len = 0u32;
    // SAFETY: a length query (no buffer); the result says whether there is a package.
    let r = unsafe { GetCurrentPackageFullName(&mut len, None) };
    r != APPMODEL_ERROR_NO_PACKAGE && (r == ERROR_INSUFFICIENT_BUFFER || r.is_ok())
}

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
    /// Start reading (asks Windows for the store). Reports right away, then on every change.
    pub fn start(sink: EventSink) -> Option<CalendarWatch> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let ping = tx.clone();
        let thread = std::thread::Builder::new()
            .name("dyn-win-calendar".into())
            .spawn(move || {
                let _com = crate::audio::ComGuard::new();
                if !has_package_identity() {
                    sink(Event::Calendar(CalendarUpdate { access: Access::Unavailable, ..Default::default() }));
                    let _ = rx.recv();
                    return;
                }
                let store = match open_store() {
                    Ok(s) => s,
                    Err(e) => {
                        eprintln!("22nd Dynamic: calendar: no appointment store: {e}");
                        sink(Event::Calendar(CalendarUpdate { access: Access::Denied, ..Default::default() }));
                        let _ = rx.recv();
                        return;
                    }
                };
                let token = watch(&store, ping);
                'run: loop {
                    sink(Event::Calendar(read(&store)));
                    match rx.recv_timeout(Duration::from_secs(REFETCH_SECS as u64)) {
                        Ok(Msg::Refresh) | Err(RecvTimeoutError::Timeout) => {
                            // Coalesce a burst of store changes into one read.
                            while let Ok(m) = rx.recv_timeout(Duration::from_millis(250)) {
                                if matches!(m, Msg::Stop) {
                                    break 'run;
                                }
                            }
                        }
                        Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break 'run,
                    }
                }
                if let Some(t) = token {
                    let _ = store.RemoveStoreChanged(t);
                }
            })
            .ok()?;
        drop(thread);
        Some(CalendarWatch { tx })
    }

    /// Read again now.
    pub fn refresh(&self) {
        let _ = self.tx.send(Msg::Refresh);
    }
}

impl Drop for CalendarWatch {
    fn drop(&mut self) {
        // Signal and detach: never wait on the UI thread for the store.
        let _ = self.tx.send(Msg::Stop);
    }
}

fn open_store() -> windows::core::Result<AppointmentStore> {
    AppointmentManager::RequestStoreAsync(AppointmentStoreAccessType::AllCalendarsReadOnly)?.join()
}

/// `StoreChanged` → a refresh (the change tracker must be on for it to fire).
fn watch(store: &AppointmentStore, tx: Sender<Msg>) -> Option<i64> {
    if let Ok(t) = store.ChangeTracker() {
        let _ = t.Enable();
    }
    let tx = std::sync::Mutex::new(tx);
    let handler = TypedEventHandler::<AppointmentStore, AppointmentStoreChangedEventArgs>::new(move |_, _| {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(Msg::Refresh);
        }
        Ok(())
    });
    store.StoreChanged(&handler).ok()
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn to_unix(d: DateTime) -> i64 {
    (d.UniversalTime - EPOCH_TICKS).div_euclid(10_000_000)
}

/// The appointments overlapping [now − 12 h, now + 24 h].
fn read(store: &AppointmentStore) -> CalendarUpdate {
    match read_inner(store) {
        Ok(u) => u,
        Err(e) => {
            eprintln!("22nd Dynamic: calendar: read failed: {e}");
            CalendarUpdate { access: Access::Denied, ..Default::default() }
        }
    }
}

fn read_inner(store: &AppointmentStore) -> windows::core::Result<CalendarUpdate> {
    let start = DateTime { UniversalTime: (unix_now() - BEFORE_SECS) * 10_000_000 + EPOCH_TICKS };
    let span = TimeSpan { Duration: SPAN_SECS * 10_000_000 };
    let opts = FindAppointmentsOptions::new()?;
    opts.SetMaxCount(MAX_COUNT)?;
    let props = opts.FetchProperties()?;
    for p in [
        AppointmentProperties::Subject()?,
        AppointmentProperties::StartTime()?,
        AppointmentProperties::Duration()?,
        AppointmentProperties::AllDay()?,
        AppointmentProperties::Location()?,
        AppointmentProperties::Details()?,
        AppointmentProperties::Uri()?,
        AppointmentProperties::OnlineMeetingLink()?,
        AppointmentProperties::IsCanceledMeeting()?,
        AppointmentProperties::UserResponse()?,
    ] {
        props.Append(&p)?;
    }
    let found = store.FindAppointmentsAsyncWithOptions(start, span, &opts)?.join()?;
    let mut names: Vec<(String, String)> = Vec::new();
    for c in store.FindAppointmentCalendarsAsync()?.join()? {
        names.push((c.LocalId()?.to_string(), c.DisplayName()?.to_string()));
    }
    let meetings = found.into_iter().filter_map(|a| meeting(&a, &names).ok()).collect();
    let mut calendars: Vec<String> = names.into_iter().map(|(_, n)| n).collect();
    calendars.sort();
    calendars.dedup();
    Ok(CalendarUpdate { access: Access::Granted, meetings, calendars })
}

fn meeting(a: &Appointment, names: &[(String, String)]) -> windows::core::Result<Meeting> {
    let start = to_unix(a.StartTime()?);
    let end = start + a.Duration()?.Duration.div_euclid(10_000_000);
    let calendar_id = a.CalendarId()?.to_string();
    let calendar = names.iter().find(|(id, _)| *id == calendar_id).map(|(_, n)| n.clone()).unwrap_or_default();
    let text = |r: windows::core::Result<windows::core::HSTRING>| r.ok().map(|s| s.to_string()).filter(|s| !s.is_empty());
    let (conference, location, notes) = (text(a.OnlineMeetingLink()), text(a.Location()), text(a.Details()));
    let url = a.Uri().ok().and_then(|u| u.AbsoluteUri().ok()).map(|s| s.to_string());
    Ok(Meeting::from_fields(
        format!("{}@{start}", a.LocalId()?),
        a.Subject()?.to_string(),
        (start, end),
        a.AllDay()?,
        a.IsCanceledMeeting().unwrap_or(false),
        a.UserResponse().is_ok_and(|r| r == AppointmentParticipantResponse::Declined),
        calendar,
        Links { conference: conference.as_deref(), url: url.as_deref(), location: location.as_deref(), notes: notes.as_deref() },
    ))
}
