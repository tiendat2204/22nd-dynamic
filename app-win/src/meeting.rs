//! The next meeting on the island (`calendar.*`), the Windows half of
//! `app/src/meeting.rs`: `dyn_core::calendar::Board` decides what shows
//! when; this turns its view into the countdown pill (`Kind::Meeting`) and
//! the meeting card — a banner with a Join button (`Banner::join`) and the
//! × — and arms one one-shot at the next change.
//!
//! Fed by `Event::Calendar` from `dyn_win_system::CalendarWatch`. An
//! unpackaged build gets `Access::Unavailable` (Windows keeps the appointment
//! store to packaged apps) and the Studio says so; debug builds can try the
//! look with the `calendar-demo[:secs]` action (a fake store).

use std::cell::RefCell;
use std::time::{SystemTime, UNIX_EPOCH};

use dyn_core::calendar::{card_due, phase, Access, Board, CalendarUpdate, Countdown, Meeting, NOW_SECS};
use dyn_core::{Banner, BannerTarget};
use dyn_settings::Language;
use dyn_style::calendar as style;

use crate::island::Activity;
use crate::settings;
use crate::ui::OneShot;

/// The card banner's target hint: `meeting:<id>` (a banner of the same
/// meeting updates in place).
const HINT: &str = "meeting:";
/// The badge: the calendar glyph (`icons`, `dyn_style::calendar::GLYPH`),
/// drawn in the icon font by the banner.
fn badge() -> &'static str {
    static BADGE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    BADGE.get_or_init(|| Box::leak(crate::icons::glyph_str(style::GLYPH).into_boxed_str()))
}


#[derive(Default)]
struct State {
    board: Board,
    /// The pill's arbiter entry and its meeting.
    pill: Option<(u64, String)>,
    /// The card's meeting and the subtitle shown.
    card: Option<(Meeting, String)>,
    /// Banner ids for the cards (from the top of the range, clear of toasts').
    next_id: u64,
    /// `calendar-demo`: the fake store, on regardless of the setting.
    demo: bool,
}

thread_local! {
    static S: RefCell<State> = RefCell::new(State { next_id: u64::MAX / 2, ..Default::default() });
    static TICK_T: OneShot = const { OneShot::new() };
}

fn enabled() -> bool {
    S.with(|s| s.borrow().demo) || settings::read(|c| c.calendar.enabled)
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// Unix time `t` as the user's local time of day ("09:30", "9:30 AM"),
/// converted with the offset in force at `t` (a meeting after a DST change
/// reads right).
fn clock(t: i64) -> String {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    // 100 ns ticks since 1601-01-01.
    let ticks = (t.max(0) as u64) * 10_000_000 + 116_444_736_000_000_000;
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: plain conversions between stack values.
    let ok = unsafe { FileTimeToSystemTime(&ft, &mut utc).is_ok() && SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_ok() };
    let (h, m) = if ok { (u32::from(local.wHour), u32::from(local.wMinute)) } else { (0, 0) };
    dyn_settings::format_clock(h, m, settings::read(|c| c.island.clock_24h))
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
        crate::controller::publish_live();
    }
}

/// The PC woke or its clock / time zone changed: re-read the store and
/// re-schedule from the new wall clock.
pub fn clock_changed() {
    if enabled() {
        crate::controller::action("calendar-refresh");
        tick();
    }
}

/// Settings changed (lead time, calendars, off).
pub fn on_settings(cfg: &settings::Config) {
    if cfg.calendar.enabled || S.with(|s| s.borrow().demo) {
        tick();
    } else {
        S.with(|s| s.borrow_mut().board.clear());
        take_down(true, true);
        TICK_T.with(OneShot::cancel);
    }
}

fn take_down(pill: bool, card: bool) {
    let (pill, card) = S.with(|s| {
        let mut s = s.borrow_mut();
        (if pill { s.pill.take() } else { None }, if card { s.card.take() } else { None })
    });
    if let Some((id, _)) = pill {
        crate::controller::with_system(|sys| (sys.dismiss(id), ()));
    }
    if card.is_some() && card_shown_now() {
        crate::controller::with_system(|sys| (sys.dismiss_banner(), ()));
    }
}

/// The shown banner is our meeting card.
fn card_shown_now() -> bool {
    crate::controller::with_system(|sys| (crate::system::Reaction::default(), sys.banner().is_some_and(|b| b.target.hint.starts_with(HINT))))
}

/// The island shows the meeting card (its clicks join / dismiss).
pub fn card_shown() -> bool {
    S.with(|s| s.borrow().card.is_some()) && card_shown_now()
}

/// Show what the board says now and arm the next change.
fn tick() {
    if !enabled() {
        return;
    }
    let t = now();
    let (prefs, lang) = settings::read(|c| (c.calendar.prefs(), c.system.language));
    let view = S.with(|s| s.borrow().board.view(t as i64, &prefs));
    let lead = i64::from(prefs.lead_min.max(1)) * 60;
    match &view.pill {
        Some((m, c)) => {
            let texts = style::texts(m, *c, lang, clock);
            let secs = view.next_change.map_or(60.0, |n| n as f64 - t + 1.0).max(1.0);
            let a = Activity { icon: style::GLYPH.into(), text: texts.pill, level: None, tint: style::TINT, command: None, id: 0 };
            let id = crate::controller::with_system(|sys| sys.push_meeting(a, secs));
            S.with(|s| s.borrow_mut().pill = Some((id, m.id.clone())));
        }
        None => take_down(true, false),
    }
    let showing = S.with(|s| s.borrow().card.clone());
    let due = view.card.clone().map(|m| (m, true)).or_else(|| {
        let (m, _) = showing.as_ref()?;
        (card_shown_now() && card_due(m, t as i64)).then(|| (m.clone(), false))
    });
    match due {
        Some((m, fresh)) => {
            let c = Countdown::of(phase(&m, t as i64, lead)).unwrap_or(Countdown::Now);
            let texts = style::texts(&m, c, lang, clock);
            if fresh || showing.as_ref().is_some_and(|(_, sub)| *sub != texts.subtitle) {
                let secs = ((m.start + NOW_SECS) as f64 - t).max(1.0);
                let b = card(&m, &texts, lang);
                crate::controller::with_system(|sys| (sys.offer_card(b, secs), ()));
                S.with(|s| {
                    let mut s = s.borrow_mut();
                    s.board.card_shown(&m.id);
                    s.card = Some((m, texts.subtitle));
                });
            }
        }
        None => {
            S.with(|s| s.borrow_mut().card = None);
        }
    }
    match view.next_change {
        Some(at) => TICK_T.with(|o| o.schedule((at as f64 - now()).max(0.0) + 0.05, tick)),
        None => TICK_T.with(OneShot::cancel),
    }
}

/// The meeting card as a banner: "CALENDAR · now", the title, "10:00 · in 1 min",
/// Join (with a link) and ×.
fn card(m: &Meeting, texts: &style::Texts, lang: Language) -> Banner {
    let id = S.with(|s| {
        let mut s = s.borrow_mut();
        s.next_id += 1;
        s.next_id
    });
    Banner {
        id,
        app: dyn_settings::i18n::t_in(lang, "calendar.app").to_string(),
        title: texts.title.clone(),
        body: texts.subtitle.clone(),
        icon: None,
        accent: style::tint_rgb24(),
        badge: badge(),
        unread: 0,
        target: BannerTarget { window: 0, hint: format!("{HINT}{}", m.id) },
        otp: None,
        join: m.join.clone(),
        update: false,
    }
}

/// `calendar-join`, `calendar-dismiss` (and `calendar-demo[:secs]` in debug
/// builds); `true` when `name` was one.
pub fn action(name: &str) -> bool {
    match name {
        "calendar-join" => {
            let link = S.with(|s| s.borrow().card.as_ref().and_then(|(m, _)| m.join.clone()));
            if let Some(url) = link {
                open(&url);
            }
            take_down(false, true);
            true
        }
        "calendar-dismiss" => {
            let id = S.with(|s| {
                let s = s.borrow();
                s.card.as_ref().map(|c| c.0.id.clone()).or_else(|| s.pill.as_ref().map(|p| p.1.clone()))
            });
            if let Some(id) = id {
                S.with(|s| s.borrow_mut().board.dismiss(&id));
            }
            take_down(true, true);
            tick();
            true
        }
        #[cfg(debug_assertions)]
        _ if name.starts_with("calendar-demo") => {
            demo(name.strip_prefix("calendar-demo:").and_then(|s| s.parse().ok()).unwrap_or(75));
            true
        }
        _ => false,
    }
}

/// The pill was swiped away: its meeting is dismissed.
pub fn swiped(entry: u64) {
    let meeting = S.with(|s| s.borrow().pill.as_ref().filter(|p| p.0 == entry).map(|p| p.1.clone()));
    if let Some(id) = meeting {
        S.with(|s| {
            let mut s = s.borrow_mut();
            s.board.dismiss(&id);
            s.pill = None;
        });
    }
}

/// Open a join link with its default handler. `DYN_OPEN_DRY_RUN`: only log it.
fn open(url: &str) {
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    // Only meeting apps and the browser (`meeting_link::JOIN_SCHEMES`), checked again here.
    if !dyn_core::meeting_link::safe_join_url(url) {
        eprintln!("22nd Dynamic: calendar: not opening a link with an unsafe scheme");
        return;
    }
    if std::env::var_os("DYN_OPEN_DRY_RUN").is_some() {
        eprintln!("22nd Dynamic: (dry run) would open {url}");
        return;
    }
    let wide: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
    // SAFETY: a NUL-terminated string that outlives the call.
    unsafe { ShellExecuteW(None, w!("open"), PCWSTR(wide.as_ptr()), None, None, SW_SHOWNORMAL) };
}

/// The Studio's status line while the calendar is on (`None` = waiting for access).
pub fn status_line(lang: Language) -> Option<String> {
    let t = |k: &'static str| dyn_settings::i18n::t_in(lang, k);
    let (access, next) = S.with(|s| {
        let s = s.borrow();
        let prefs = settings::read(|c| c.calendar.prefs());
        (s.board.access(), s.board.view(now() as i64, &prefs).next)
    });
    match access {
        Access::Unknown => None,
        Access::Denied => Some(t("calendar.status.denied").into()),
        Access::Unavailable => Some(t("calendar.status.unavailable").into()),
        Access::Granted => Some(match next {
            Some(m) => {
                let title = style::texts(&m, Countdown::Now, lang, clock).title;
                t("calendar.status.next").replace("{n}", &format!("{title} · {}", clock(m.start)))
            }
            None => t("calendar.status.none").into(),
        }),
    }
}

/// A fake store with a Zoom meeting `secs` from now (debug builds).
#[cfg(debug_assertions)]
fn demo(secs: i64) {
    S.with(|s| s.borrow_mut().demo = true);
    let t = now() as i64;
    on_update(CalendarUpdate {
        access: Access::Granted,
        meetings: vec![Meeting {
            id: "standup".into(),
            title: "Design standup".into(),
            start: t + secs,
            end: t + secs + 900,
            calendar: "Work".into(),
            join: Some("https://us02web.zoom.us/j/5551112222?pwd=demo".into()),
            ..Default::default()
        }],
        calendars: vec!["Work".into()],
    });
}
