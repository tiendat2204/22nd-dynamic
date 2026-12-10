//! The next meeting from the system calendar: which one, its countdown, and
//! when the island shows it (a pill from the lead time, the alert card with
//! Join a minute before the start).
//!
//! Pure and platform-free. The calendar backends (macOS EventKit, Windows
//! `AppointmentStore`) read the system stores only — no accounts, no network —
//! and report a [`CalendarUpdate`]; the apps keep a [`Board`], ask it for a
//! [`View`] at the wall clock, and arm one one-shot timer at
//! [`View::next_change`] (nothing runs between changes).
//!
//! Times are Unix seconds (wall clock: a meeting starts at a time of day).

use crate::meeting_link;

/// Seconds before the start the alert card (title, time, Join) appears.
pub const ALERT_SECS: i64 = 60;
/// The card and the "now" countdown last this long after the start.
pub const NOW_SECS: i64 = 60;
/// Meetings further out than this are not considered (Studio's "Next" line).
pub const HORIZON_SECS: i64 = 12 * 3600;
/// An ongoing meeting gives way to the next one this close to its start.
pub const HANDOVER_SECS: i64 = 5 * 60;
/// Lead-time choices (minutes) for the countdown pill.
pub const LEAD_CHOICES: [u32; 4] = [5, 10, 15, 30];
/// Default lead time (minutes).
pub const DEFAULT_LEAD_MIN: u32 = 10;
/// The backends re-read the store at least this often (seconds), so a
/// meeting that moves into the window is seen without a store change.
pub const REFETCH_SECS: i64 = 30 * 60;

/// One event from the system calendar, as the backend read it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meeting {
    /// Stable per occurrence (event id + start for recurring events).
    pub id: String,
    pub title: String,
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub cancelled: bool,
    /// The user declined it.
    pub declined: bool,
    /// The calendar's name ("Work", "Family").
    pub calendar: String,
    /// The join link ([`meeting_link::detect`]), if any.
    pub join: Option<String>,
}

impl Meeting {
    /// Build one from the event's text fields, finding its join link.
    #[allow(clippy::too_many_arguments)]
    pub fn from_fields(
        id: String,
        title: String,
        (start, end): (i64, i64),
        all_day: bool,
        cancelled: bool,
        declined: bool,
        calendar: String,
        links: Links<'_>,
    ) -> Meeting {
        // Never a link the system would hand to something other than a meeting app or browser.
        let join = meeting_link::detect(links.conference, links.url, links.location, links.notes)
            .map(|l| l.url)
            .filter(|u| meeting_link::safe_join_url(u));
        Meeting { id, title, start, end, all_day, cancelled, declined, calendar, join }
    }
}

/// Where an event's join link may hide (all optional).
#[derive(Clone, Copy, Debug, Default)]
pub struct Links<'a> {
    pub conference: Option<&'a str>,
    pub url: Option<&'a str>,
    pub location: Option<&'a str>,
    pub notes: Option<&'a str>,
}

/// What the system said about calendar access.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Access {
    /// Not asked yet (or the backend is starting).
    #[default]
    Unknown,
    Granted,
    /// The user said no (System Settings › Privacy › Calendars).
    Denied,
    /// This build cannot read the calendar at all (Windows: an unpackaged
    /// app gets no appointment store).
    Unavailable,
}

/// A backend's report: access and the events around now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CalendarUpdate {
    pub access: Access,
    pub meetings: Vec<Meeting>,
    /// Names of the calendars the store has (for Studio).
    pub calendars: Vec<String>,
}

/// The settings that shape the view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    /// Minutes before the start the pill appears.
    pub lead_min: u32,
    /// Calendar names to use; empty = all.
    pub calendars: Vec<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { lead_min: DEFAULT_LEAD_MIN, calendars: Vec::new() }
    }
}

/// Whether `m` counts at all: not all-day, cancelled or declined, in a
/// chosen calendar, and with a length — a zero-length (or inverted) event is
/// a marker or reminder, not a meeting to count down to.
pub fn counts(m: &Meeting, calendars: &[String]) -> bool {
    !m.all_day && !m.cancelled && !m.declined && m.end > m.start && (calendars.is_empty() || calendars.contains(&m.calendar))
}

/// The meeting to show at `now`: an ongoing one until its end (the latest
/// started), unless another starts within [`HANDOVER_SECS`]; else the next
/// to start within [`HORIZON_SECS`]. Ties go to the earlier end.
pub fn pick<'a>(meetings: &'a [Meeting], now: i64, calendars: &[String]) -> Option<&'a Meeting> {
    let live = meetings.iter().filter(|m| counts(m, calendars));
    let next = live
        .clone()
        .filter(|m| m.start > now && m.start - now <= HORIZON_SECS)
        .min_by(|a, b| (a.start, a.end, &a.title).cmp(&(b.start, b.end, &b.title)));
    let ongoing = live.filter(|m| m.start <= now && now < m.end).max_by_key(|m| (m.start, std::cmp::Reverse(m.end)));
    match (ongoing, next) {
        (Some(_), Some(n)) if n.start - now <= HANDOVER_SECS => Some(n),
        (Some(o), _) => Some(o),
        (None, n) => n,
    }
}

/// Where a meeting stands at `now`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Further out than the lead time.
    Later,
    /// Within the lead time: seconds to the start.
    Soon(i64),
    /// The first [`NOW_SECS`] after the start.
    Now,
    /// Running: seconds to the end.
    Ongoing(i64),
    /// Over.
    Over,
}

pub fn phase(m: &Meeting, now: i64, lead_secs: i64) -> Phase {
    if now >= m.end {
        Phase::Over
    } else if now < m.start {
        let left = m.start - now;
        if left > lead_secs {
            Phase::Later
        } else {
            Phase::Soon(left)
        }
    } else if now < m.start + NOW_SECS {
        Phase::Now
    } else {
        Phase::Ongoing(m.end - now)
    }
}

/// The countdown words: "in 5 min", "now", "ends in 10 min".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Countdown {
    /// Minutes to the start (rounded up: 4 min 10 s is "in 5 min").
    In(u32),
    Now,
    /// Minutes to the end (rounded up).
    EndsIn(u32),
}

fn minutes_up(secs: i64) -> u32 {
    u32::try_from((secs.max(1) + 59) / 60).unwrap_or(u32::MAX)
}

impl Countdown {
    pub fn of(p: Phase) -> Option<Countdown> {
        match p {
            Phase::Soon(s) => Some(Countdown::In(minutes_up(s))),
            Phase::Now => Some(Countdown::Now),
            Phase::Ongoing(s) => Some(Countdown::EndsIn(minutes_up(s))),
            Phase::Later | Phase::Over => None,
        }
    }

    /// i18n key; `{n}` in it stands for [`Countdown::n`].
    pub const fn key(self) -> &'static str {
        match self {
            Countdown::In(_) => "calendar.in",
            Countdown::Now => "calendar.now",
            Countdown::EndsIn(_) => "calendar.ends_in",
        }
    }

    pub const fn n(self) -> u32 {
        match self {
            Countdown::In(n) | Countdown::EndsIn(n) => n,
            Countdown::Now => 0,
        }
    }

    /// The words in the UI language (`t` looks a key up).
    pub fn text(self, t: impl Fn(&'static str) -> String) -> String {
        t(self.key()).replace("{n}", &self.n().to_string())
    }
}

/// What the island shows for the calendar at one moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    /// The countdown pill: the meeting and its words.
    pub pill: Option<(Meeting, Countdown)>,
    /// The alert card is due for this meeting (once: see [`Board::card_shown`]).
    pub card: Option<Meeting>,
    /// When the card's time is over (Unix seconds), with `card`.
    pub card_until: i64,
    /// The next meeting within the horizon, shown or not (Studio's line).
    pub next: Option<Meeting>,
    /// When anything above changes next (arm one timer for it).
    pub next_change: Option<i64>,
}

/// The calendar's state in an app: the latest report and what the user
/// already saw or dismissed.
#[derive(Clone, Debug, Default)]
pub struct Board {
    update: CalendarUpdate,
    /// Meetings whose card was shown (one card per meeting).
    carded: Vec<String>,
    /// Meetings the user dismissed (no pill, no card).
    dismissed: Vec<String>,
}

impl Board {
    /// Take a backend's report (ids seen or dismissed stay remembered while
    /// their meetings are still reported).
    pub fn set(&mut self, u: CalendarUpdate) {
        let live = |id: &String| u.meetings.iter().any(|m| m.id == *id);
        self.carded.retain(live);
        self.dismissed.retain(live);
        self.update = u;
    }

    pub fn update(&self) -> &CalendarUpdate {
        &self.update
    }

    pub fn access(&self) -> Access {
        self.update.access
    }

    /// Forget everything (calendar turned off).
    pub fn clear(&mut self) {
        *self = Board::default();
    }

    /// The card for `id` was put up.
    pub fn card_shown(&mut self, id: &str) {
        if !self.carded.iter().any(|c| c == id) {
            self.carded.push(id.to_string());
        }
    }

    /// The user dismissed meeting `id`: no more pill or card for it.
    pub fn dismiss(&mut self, id: &str) {
        if !self.dismissed.iter().any(|c| c == id) {
            self.dismissed.push(id.to_string());
        }
    }

    /// What to show at `now`.
    pub fn view(&self, now: i64, prefs: &Prefs) -> View {
        let usable: Vec<Meeting> =
            self.update.meetings.iter().filter(|m| !self.dismissed.contains(&m.id)).cloned().collect();
        let next = pick(&usable, now, &prefs.calendars).cloned();
        let lead = i64::from(prefs.lead_min.max(1)) * 60;
        let pill = next.as_ref().and_then(|m| Countdown::of(phase(m, now, lead)).map(|c| (m.clone(), c)));
        let card = next.as_ref().filter(|m| card_due(m, now) && !self.carded.contains(&m.id)).cloned();
        let card_until = card.as_ref().map_or(0, |m| m.start + NOW_SECS);
        let next_change = next.as_ref().and_then(|m| change_after(m, now, lead));
        View { pill, card, card_until, next, next_change }
    }
}

/// The card's window: from [`ALERT_SECS`] before the start to [`NOW_SECS`] after.
pub fn card_due(m: &Meeting, now: i64) -> bool {
    now >= m.start - ALERT_SECS && now < m.start + NOW_SECS
}

/// The first moment after `now` at which `m`'s view changes: the lead time
/// starts, a countdown minute ticks over, the card is due, the meeting
/// starts, "now" ends, it ends. Ongoing minutes tick at `end - 60·k`,
/// upcoming ones at `start - 60·k`.
pub fn change_after(m: &Meeting, now: i64, lead: i64) -> Option<i64> {
    let mut at: Vec<i64> = vec![m.start - lead, m.start - ALERT_SECS, m.start, m.start + NOW_SECS, m.end];
    // Minute boundaries of the running countdown.
    if now < m.start {
        if now >= m.start - lead {
            at.push(m.start - ((m.start - now - 1) / 60) * 60);
        }
    } else if now < m.end {
        at.push(m.end - ((m.end - now - 1) / 60) * 60);
    }
    at.into_iter().filter(|&t| t > now).min()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_800_000_000;

    fn m(id: &str, start: i64, mins: i64) -> Meeting {
        Meeting { id: id.into(), title: id.into(), start, end: start + mins * 60, calendar: "Work".into(), ..Default::default() }
    }

    fn en(k: &'static str) -> String {
        match k {
            "calendar.in" => "in {n} min",
            "calendar.now" => "now",
            _ => "ends in {n} min",
        }
        .into()
    }

    #[test]
    fn picks_the_next_skipping_all_day_declined_cancelled() {
        let mut all_day = m("holiday", T + 60, 24 * 60);
        all_day.all_day = true;
        let mut declined = m("declined", T + 120, 30);
        declined.declined = true;
        let mut cancelled = m("cancelled", T + 180, 30);
        cancelled.cancelled = true;
        let ms = [all_day, declined, cancelled, m("standup", T + 600, 15), m("later", T + 3600, 30)];
        assert_eq!(pick(&ms, T, &[]).map(|m| m.id.as_str()), Some("standup"));
        // Beyond the horizon: nothing.
        assert_eq!(pick(&[m("tomorrow", T + HORIZON_SECS + 1, 30)], T, &[]), None);
        // Calendar filter.
        let mut fam = m("family", T + 300, 30);
        fam.calendar = "Family".into();
        let ms = [fam, m("standup", T + 600, 15)];
        assert_eq!(pick(&ms, T, &["Work".into()]).map(|m| m.id.as_str()), Some("standup"));
        assert_eq!(pick(&ms, T, &[]).map(|m| m.id.as_str()), Some("family"));
    }

    #[test]
    fn zero_length_events_are_not_meetings() {
        let point = Meeting { end: T + 600, ..m("marker", T + 600, 0) };
        let inverted = Meeting { end: T + 500, ..m("bad", T + 600, 0) };
        assert!(!counts(&point, &[]) && !counts(&inverted, &[]));
        assert_eq!(pick(&[point, inverted, m("real", T + 900, 15)], T, &[]).map(|m| m.id.as_str()), Some("real"));
    }

    #[test]
    fn an_ongoing_meeting_holds_until_its_end_or_the_next_is_close() {
        let ms = [m("design", T - 600, 60), m("standup", T + 1800, 15)];
        assert_eq!(pick(&ms, T, &[]).map(|m| m.id.as_str()), Some("design"));
        assert_eq!(pick(&ms, T + 1800 - HANDOVER_SECS, &[]).map(|m| m.id.as_str()), Some("standup"));
        // Both running: the latest started.
        assert_eq!(pick(&ms, T + 2000, &[]).map(|m| m.id.as_str()), Some("standup"));
        // That one over: back to the longer one, then nothing.
        assert_eq!(pick(&ms, T + 2700, &[]).map(|m| m.id.as_str()), Some("design"));
        assert_eq!(pick(&ms, T + 3000, &[]), None);
    }

    #[test]
    fn countdown_words() {
        let x = m("x", T, 30);
        let c = |now| Countdown::of(phase(&x, now, 600)).map(|c| c.text(en));
        assert_eq!(c(T - 601), None, "before the lead time");
        assert_eq!(c(T - 600).as_deref(), Some("in 10 min"));
        assert_eq!(c(T - 250).as_deref(), Some("in 5 min"), "rounded up");
        assert_eq!(c(T - 1).as_deref(), Some("in 1 min"));
        assert_eq!(c(T).as_deref(), Some("now"));
        assert_eq!(c(T + 59).as_deref(), Some("now"));
        assert_eq!(c(T + 20 * 60).as_deref(), Some("ends in 10 min"));
        assert_eq!(c(T + 30 * 60), None, "over");
    }

    #[test]
    fn changes_are_scheduled_not_polled() {
        let x = m("x", T, 30);
        let lead = 600;
        assert_eq!(change_after(&x, T - 3600, lead), Some(T - 600), "sleeps until the lead time");
        assert_eq!(change_after(&x, T - 600, lead), Some(T - 540), "then each minute");
        assert_eq!(change_after(&x, T - 250, lead), Some(T - 240));
        assert_eq!(change_after(&x, T - 61, lead), Some(T - 60), "the card");
        assert_eq!(change_after(&x, T - 30, lead), Some(T));
        assert_eq!(change_after(&x, T + 10, lead), Some(T + 60));
        assert_eq!(change_after(&x, T + 60, lead), Some(T + 120));
        assert_eq!(change_after(&x, T + 29 * 60 + 30, lead), Some(T + 30 * 60), "the end");
        assert_eq!(change_after(&x, T + 30 * 60, lead), None);
    }

    #[test]
    fn the_card_comes_once_and_dismiss_hides_the_meeting() {
        let mut b = Board::default();
        b.set(CalendarUpdate { access: Access::Granted, meetings: vec![m("standup", T, 15)], calendars: vec!["Work".into()] });
        let p = Prefs::default();
        let v = b.view(T - 300, &p);
        assert_eq!(v.pill.as_ref().map(|(_, c)| *c), Some(Countdown::In(5)));
        assert_eq!(v.card, None);
        let v = b.view(T - 60, &p);
        assert_eq!(v.card.as_ref().map(|m| m.id.as_str()), Some("standup"));
        assert_eq!(v.card_until, T + NOW_SECS);
        b.card_shown("standup");
        assert_eq!(b.view(T - 30, &p).card, None, "once");
        assert!(b.view(T - 30, &p).pill.is_some());
        b.dismiss("standup");
        let v = b.view(T + 120, &p);
        assert_eq!((v.pill, v.next), (None, None));
        // A fresh report keeps the dismissal while the meeting is reported.
        b.set(CalendarUpdate { access: Access::Granted, meetings: vec![m("standup", T, 15)], calendars: vec![] });
        assert_eq!(b.view(T + 120, &p).pill, None);
        b.set(CalendarUpdate::default());
        b.set(CalendarUpdate { access: Access::Granted, meetings: vec![m("standup", T, 15)], calendars: vec![] });
        assert!(b.view(T + 120, &p).pill.is_some(), "forgotten once it left the report");
    }

    #[test]
    fn a_late_start_still_cards_until_a_minute_in() {
        let mut b = Board::default();
        b.set(CalendarUpdate { access: Access::Granted, meetings: vec![m("x", T, 30)], calendars: vec![] });
        assert!(b.view(T + 30, &Prefs::default()).card.is_some());
        assert!(b.view(T + 60, &Prefs::default()).card.is_none());
    }

    #[test]
    fn from_fields_finds_the_join_link() {
        let x = Meeting::from_fields(
            "1".into(),
            "Standup".into(),
            (T, T + 900),
            false,
            false,
            false,
            "Work".into(),
            Links { location: Some("Room 4 / https://us02web.zoom.us/j/123?pwd=abc"), notes: Some("<p>hi</p>"), ..Default::default() },
        );
        assert_eq!(x.join.as_deref(), Some("https://us02web.zoom.us/j/123?pwd=abc"));
        let unsafe_link = Meeting::from_fields(
            "2".into(),
            "Phish".into(),
            (T, T + 900),
            false,
            false,
            false,
            "Work".into(),
            Links { conference: Some("ms-msdt:/id PCWDiagnostic"), ..Default::default() },
        );
        assert_eq!(unsafe_link.join, None);
    }
}
