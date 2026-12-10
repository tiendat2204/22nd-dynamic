//! The next meeting on the island (`calendar.*`): the countdown pill from
//! the lead time and the meeting card with Join a minute before the start.
//! `dyn_core::calendar::Board` decides what shows when; this module turns
//! its `View` into arbiter pushes (`Kind::Meeting` for the pill, a
//! banner-rank card) and arms one one-shot timer at the next change.
//!
//! Fed by `Event::Calendar` (the EventKit watcher in `backends`) or, with
//! `--demo-calendar`, by [`demo`]'s fake store (no EventKit, no prompt).

use std::cell::{Cell, RefCell};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dyn_core::activity::Kind;
use dyn_core::calendar::{phase, Access, Board, CalendarUpdate, Countdown, Meeting};
use dyn_style::calendar as style;

use crate::controller;
use crate::island::{self, Activity, CardButtons};

#[derive(Default)]
struct State {
    board: Board,
    /// The countdown pill's arbiter entry and its meeting.
    pill: Option<(u64, String)>,
    /// The meeting card's arbiter entry, its meeting and the subtitle shown.
    card: Option<(u64, Meeting, String)>,
    /// `--demo-calendar`: the fake store, on regardless of the setting.
    demo: bool,
}

thread_local! {
    static S: RefCell<State> = RefCell::new(State::default());
    /// Cancels a stale one-shot.
    static GEN: Cell<u64> = const { Cell::new(0) };
}

fn enabled() -> bool {
    S.with(|s| s.borrow().demo) || crate::settings::read(|c| c.calendar.enabled)
}

/// Wall clock, Unix seconds.
fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn clock(t: i64) -> String {
    crate::app::clock_at(UNIX_EPOCH + Duration::from_secs(t.max(0) as u64))
}

/// A backend report.
pub fn on_update(u: CalendarUpdate) {
    if !enabled() {
        return;
    }
    let changed = S.with(|s| {
        let mut s = s.borrow_mut();
        let changed = *s.board.update() != u;
        s.board.set(u);
        changed
    });
    tick();
    if changed {
        crate::settings::refresh_studio();
    }
}

/// Re-read and re-schedule when the wall clock jumps: wake from sleep, the
/// clock set, the time zone changed (the one-shot was armed for the old clock).
/// Observers live as long as the app; they run on the main queue.
pub fn observe_clock() {
    use objc2_foundation::{NSNotification, NSNotificationCenter, NSOperationQueue, NSSystemClockDidChangeNotification, NSSystemTimeZoneDidChangeNotification};
    let block = block2::RcBlock::new(|_n: std::ptr::NonNull<NSNotification>| clock_changed());
    let main = NSOperationQueue::mainQueue();
    let workspace = objc2_app_kit::NSWorkspace::sharedWorkspace().notificationCenter();
    let default = NSNotificationCenter::defaultCenter();
    unsafe {
        let names = [
            (&workspace, objc2_app_kit::NSWorkspaceDidWakeNotification),
            (&default, NSSystemClockDidChangeNotification),
            (&default, NSSystemTimeZoneDidChangeNotification),
        ];
        for (center, name) in names {
            std::mem::forget(center.addObserverForName_object_queue_usingBlock(Some(name), None, Some(&main), &block));
        }
    }
}

fn clock_changed() {
    if enabled() {
        controller::action("calendar-refresh");
        tick();
    }
}

/// Settings changed (lead time, calendars, off).
pub fn on_settings(cfg: &crate::settings::Config) {
    if cfg.calendar.enabled || S.with(|s| s.borrow().demo) {
        tick();
    } else {
        S.with(|s| s.borrow_mut().board.clear());
        take_down(true, true);
    }
}

/// Remove the pill and / or the card from the island.
fn take_down(pill: bool, card: bool) {
    let ids: Vec<u64> = S.with(|s| {
        let mut s = s.borrow_mut();
        let mut ids = Vec::new();
        if pill {
            ids.extend(s.pill.take().map(|p| p.0));
        }
        if card {
            ids.extend(s.card.take().map(|c| c.0));
        }
        ids
    });
    for id in ids {
        controller::remove_activity(id);
        island::with(|i| i.close_card(Some(id)));
    }
}

/// Show what the board says now and arm the next change.
fn tick() {
    GEN.with(|g| g.set(g.get() + 1));
    if !enabled() {
        return;
    }
    let t = now();
    let (prefs, lang) = crate::settings::read(|c| (c.calendar.prefs(), c.system.language));
    let view = S.with(|s| s.borrow().board.view(t as i64, &prefs));
    let lead = i64::from(prefs.lead_min.max(1)) * 60;
    // The countdown pill: re-pushed at every change, lasting until the next one.
    match &view.pill {
        Some((m, c)) => {
            let texts = style::texts(m, *c, lang, clock);
            let secs = view.next_change.map_or(60.0, |n| n as f64 - t + 1.0).max(1.0);
            // Side by side, the countdown is the slot's value (`5m`).
            let slot_value = dyn_core::pair::SlotContent::meeting(*c).value;
            let a = Activity { icon: style::GLYPH.into(), text: texts.pill, tint: style::TINT, speech: Some(texts.speech), slot_value, ..Default::default() };
            let id = controller::push_activity(Kind::Meeting, a, secs);
            S.with(|s| s.borrow_mut().pill = Some((id, m.id.clone())));
        }
        None => take_down(true, false),
    }
    // The card: once per meeting; while it shows, its words follow the countdown.
    let showing = S.with(|s| s.borrow().card.as_ref().map(|(id, m, sub)| (*id, m.clone(), sub.clone())));
    let due = view.card.clone().map(|m| (m, true)).or_else(|| {
        let (id, m, _) = showing.as_ref()?;
        (controller::activity_live(*id) && dyn_core::calendar::card_due(m, t as i64)).then(|| (m.clone(), false))
    });
    match due {
        Some((m, fresh)) => {
            let c = Countdown::of(phase(&m, t as i64, lead)).unwrap_or(Countdown::Now);
            let texts = style::texts(&m, c, lang, clock);
            if fresh || showing.as_ref().is_some_and(|(_, _, sub)| *sub != texts.subtitle) {
                let secs = (m.start + dyn_core::calendar::NOW_SECS) as f64 - t;
                let id = controller::push_activity(Kind::Notification, card(&m, &texts, secs), secs.max(1.0));
                S.with(|s| {
                    let mut s = s.borrow_mut();
                    s.board.card_shown(&m.id);
                    s.card = Some((id, m, texts.subtitle));
                });
            }
        }
        None => take_down(false, true),
    }
    if let Some(at) = view.next_change {
        let gen = GEN.with(|g| g.get());
        island::dispatch_after((at as f64 - now()).max(0.0) + 0.05, move || {
            if GEN.with(|g| g.get()) == gen {
                tick();
            }
        });
    }
}

/// The meeting card: Rex's blocked status (attention blue, bounce), the
/// title over "10:00 – 10:30 · in 1 min", Join (with a link) and ×.
fn card(m: &Meeting, texts: &style::Texts, secs: f64) -> Activity {
    let (r, g, b, _) = style::CARD_STATUS.tint();
    let t = crate::settings::t;
    Activity {
        icon: style::card_glyph(m).into(),
        text: texts.title.clone(),
        detail: Some(texts.subtitle.clone()),
        tint: (r, g, b),
        status: Some(style::CARD_STATUS),
        buttons: Some(CardButtons {
            primary: m.join.as_ref().map(|_| t("calendar.join").to_string()),
            // The camera and the word on a green capsule (as Windows).
            glyph: Some(dyn_style::calendar::JOIN_GLYPH.into()),
            fill: Some(dyn_style::look::SYSTEM_GREEN),
            on_primary: "calendar-join".into(),
            close_label: t("calendar.dismiss").into(),
            on_close: "calendar-dismiss".into(),
        }),
        dwell: Some(secs.max(1.0)),
        ..Default::default()
    }
}

/// `calendar-join` / `calendar-dismiss`; `true` when `name` was one.
pub fn action(name: &str) -> bool {
    match name {
        "calendar-join" => {
            let link = S.with(|s| {
                let s = s.borrow();
                s.card.as_ref().and_then(|(_, m, _)| m.join.clone())
            });
            if let Some(url) = link {
                open(&url);
            }
            take_down(false, true);
            true
        }
        "calendar-dismiss" => {
            let id = S.with(|s| {
                let s = s.borrow();
                s.card.as_ref().map(|c| c.1.id.clone()).or_else(|| s.pill.as_ref().map(|p| p.1.clone()))
            });
            if let Some(id) = id {
                S.with(|s| s.borrow_mut().board.dismiss(&id));
            }
            take_down(true, true);
            tick();
            true
        }
        _ => false,
    }
}

/// An activity was swiped away: the pill's meeting is dismissed; the card
/// just goes (the pill stays).
pub fn swiped(entry: u64) {
    let meeting = S.with(|s| {
        let mut s = s.borrow_mut();
        if s.card.as_ref().is_some_and(|c| c.0 == entry) {
            s.card = None;
        }
        s.pill.as_ref().filter(|p| p.0 == entry).map(|p| p.1.clone())
    });
    if let Some(id) = meeting {
        S.with(|s| {
            let mut s = s.borrow_mut();
            s.board.dismiss(&id);
            s.pill = None;
        });
    }
}

/// Open a join link with its default handler (Zoom, Teams, the browser).
/// `DYN_OPEN_DRY_RUN` set: only log it.
fn open(url: &str) {
    // Only meeting apps and the browser (`meeting_link::JOIN_SCHEMES`), checked again here.
    if !dyn_core::meeting_link::safe_join_url(url) {
        eprintln!("22nd Dynamic: calendar: not opening a link with an unsafe scheme");
        return;
    }
    if std::env::var_os("DYN_OPEN_DRY_RUN").is_some() {
        eprintln!("22nd Dynamic: (dry run) would open {url}");
        return;
    }
    match objc2_foundation::NSURL::URLWithString(&objc2_foundation::NSString::from_str(url)) {
        Some(u) => {
            objc2_app_kit::NSWorkspace::sharedWorkspace().openURL(&u);
        }
        None => eprintln!("22nd Dynamic: calendar: not a URL: {url}"),
    }
}

/// Studio's status line: off, access, or the next meeting.
pub fn status_text() -> String {
    let t = crate::settings::t;
    if !enabled() {
        return t("calendar.status.off").into();
    }
    let (access, next) = S.with(|s| {
        let s = s.borrow();
        let prefs = crate::settings::read(|c| c.calendar.prefs());
        (s.board.access(), s.board.view(now() as i64, &prefs).next)
    });
    match access {
        Access::Unknown => t("calendar.status.asking").into(),
        Access::Denied => t("calendar.status.denied").into(),
        Access::Unavailable => t("calendar.status.unavailable").into(),
        Access::Granted => match next {
            Some(m) => {
                let title = style::texts(&m, Countdown::Now, crate::settings::language(), clock).title;
                t("calendar.status.next").replace("{n}", &format!("{title} · {}", clock(m.start)))
            }
            None => t("calendar.status.none").into(),
        },
    }
}

/// Calendar names the store reported (Studio's picker).
pub fn calendars() -> Vec<String> {
    S.with(|s| s.borrow().board.update().calendars.clone())
}

/// `--demo-calendar[=secs]`: a fake store with a Zoom meeting starting in
/// `secs` (default 75: the pill, then the card 15 s in) and one an hour
/// later. Never touches EventKit.
pub fn demo(secs: i64) {
    S.with(|s| s.borrow_mut().demo = true);
    let t = now() as i64;
    let meeting = |id: &str, title: &str, start: i64, mins: i64, join: Option<&str>| Meeting {
        id: id.into(),
        title: title.into(),
        start,
        end: start + mins * 60,
        calendar: "Work".into(),
        join: join.map(Into::into),
        ..Default::default()
    };
    on_update(CalendarUpdate {
        access: Access::Granted,
        meetings: vec![
            meeting("standup", "Design standup", t + secs, 15, Some("https://us02web.zoom.us/j/5551112222?pwd=demo")),
            meeting("review", "Quarterly review", t + secs + 3600, 60, None),
        ],
        calendars: vec!["Work".into(), "Family".into()],
    });
}
