//! Scheduled cards (`22nd-notify schedule --at 15:30 "text"` / `--in 10m`):
//! a card that shows on the island at a time, as a normal notice.
//!
//! Pure and platform-free. The island owns the list ([`Schedule`]) and keeps
//! it in a small JSON file next to its config (`schedule.json`, [`FILE`]),
//! so it survives a restart; it arms **one** one-shot timer at
//! [`Schedule::next_at`] and, when it fires, shows what [`Schedule::take_due`]
//! returns. Nothing polls. The bridge sends [`ScheduleOp`]s over the local
//! IPC and reads the file for `list`.
//!
//! Times are Unix seconds (UTC); the bridge turns `--at HH:MM` into one with
//! the local UTC offset ([`parse_at`]).

use serde::{Deserialize, Serialize};

/// The file next to `config.json`.
pub const FILE: &str = "schedule.json";
/// At most this many cards wait at once (more are refused).
pub const MAX_ITEMS: usize = 64;
/// Longest card text kept (characters).
pub const TEXT_MAX: usize = 200;
/// Longest title kept (characters).
pub const TITLE_MAX: usize = 60;
/// Longest id (characters, ASCII letters and digits).
pub const ID_MAX: usize = 16;
/// Furthest ahead a card may be scheduled (seconds): a week.
pub const AHEAD_MAX: i64 = 7 * 24 * 3600;
/// A card whose time passed while the island was not running still shows
/// at the next start when it is at most this late (seconds); older ones go.
pub const LATE_MAX: i64 = 6 * 3600;

/// One scheduled card.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scheduled {
    /// Short id the bridge made (`list`, `cancel`).
    pub id: String,
    /// When it shows (Unix seconds).
    pub at: i64,
    pub text: String,
    /// Optional title (the island says "Reminder" without one).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
}

impl Scheduled {
    /// The card with its text, title and id cleaned and capped; `None` when
    /// it has no text or no valid id.
    pub fn sanitized(self) -> Option<Scheduled> {
        let text = crate::agent::clean(&self.text, TEXT_MAX);
        let title = crate::agent::clean(&self.title, TITLE_MAX);
        (valid_id(&self.id) && !text.trim().is_empty()).then_some(Scheduled { text, title, ..self })
    }
}

/// What the bridge asks the island to do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleOp {
    Add(Scheduled),
    Cancel { id: String },
}

/// An id the bridge may use: 1–[`ID_MAX`] ASCII letters / digits.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= ID_MAX && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Why an add was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Empty text or a bad id.
    Invalid,
    /// In the past, or further than [`AHEAD_MAX`].
    BadTime,
    /// [`MAX_ITEMS`] already wait.
    Full,
}

/// The waiting cards, soonest first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    #[serde(default)]
    pub items: Vec<Scheduled>,
}

impl Schedule {
    /// Read the file's JSON (bad or missing: empty). Invalid entries drop.
    pub fn from_json(s: &str) -> Schedule {
        let mut sch: Schedule = serde_json::from_str(s).unwrap_or_default();
        sch.items = sch.items.into_iter().filter_map(Scheduled::sanitized).collect();
        sch.items.truncate(MAX_ITEMS);
        sch.sort();
        sch
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into())
    }

    fn sort(&mut self) {
        self.items.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
    }

    /// Apply an op at `now`. `Ok(true)` when the list changed.
    pub fn apply(&mut self, op: ScheduleOp, now: i64) -> Result<bool, Refused> {
        match op {
            ScheduleOp::Add(item) => self.add(item, now).map(|_| true),
            ScheduleOp::Cancel { id } => Ok(self.cancel(&id)),
        }
    }

    /// Add (or replace, same id) a card.
    pub fn add(&mut self, item: Scheduled, now: i64) -> Result<(), Refused> {
        let item = item.sanitized().ok_or(Refused::Invalid)?;
        if item.at < now - 60 || item.at > now + AHEAD_MAX {
            return Err(Refused::BadTime);
        }
        self.items.retain(|i| i.id != item.id);
        if self.items.len() >= MAX_ITEMS {
            return Err(Refused::Full);
        }
        self.items.push(item);
        self.sort();
        Ok(())
    }

    /// Remove the card `id`. Returns whether it waited.
    pub fn cancel(&mut self, id: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|i| i.id != id);
        self.items.len() != before
    }

    /// Take every card due at `now`: the ones to show (at most
    /// [`LATE_MAX`] late, soonest first) — older ones are dropped unseen.
    pub fn take_due(&mut self, now: i64) -> Vec<Scheduled> {
        let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.items).into_iter().partition(|i| i.at <= now);
        self.items = rest;
        due.into_iter().filter(|i| now - i.at <= LATE_MAX).collect()
    }

    /// When the next card is due (arm one one-shot for it).
    pub fn next_at(&self) -> Option<i64> {
        self.items.first().map(|i| i.at)
    }
}

/// The file's path (`<data dir>/schedule.json`).
pub fn path() -> Option<std::path::PathBuf> {
    Some(crate::paths::data_dir()?.join(FILE))
}

/// Read the island's list (missing or bad: empty).
pub fn load() -> Schedule {
    path().and_then(|p| std::fs::read_to_string(p).ok()).map(|s| Schedule::from_json(&s)).unwrap_or_default()
}

/// Write the list (a temporary file renamed over the old one).
pub fn save(s: &Schedule) -> std::io::Result<()> {
    let p = path().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no data folder"))?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, s.to_json())?;
    std::fs::rename(&tmp, &p)
}

/// The card for what came due together: the first one's title (or
/// `fallback`, "Reminder") and its text, `+n` when more came with it.
pub fn card(due: &[Scheduled], fallback: &str) -> Option<(String, String)> {
    let first = due.first()?;
    let title = if first.title.is_empty() { fallback.to_string() } else { first.title.clone() };
    let text = match due.len() {
        1 => first.text.clone(),
        n => format!("{} (+{})", first.text, n - 1),
    };
    Some((title, text))
}

/// Seconds until the one-shot for `next` (Unix seconds) should fire at
/// `now`: at most an hour, so a clock change or sleep is caught up with.
pub fn wait_for(next: i64, now: i64) -> f64 {
    (next - now).clamp(0, 3600) as f64
}

/// A fresh id not used in `taken`: base-36 of `seed` (the bridge passes the
/// time in milliseconds), 4–6 characters.
pub fn new_id(seed: u64, taken: &[Scheduled]) -> String {
    let mut n = seed % 36u64.pow(6);
    loop {
        let id = base36(n);
        if !taken.iter().any(|i| i.id == id) {
            return id;
        }
        n = (n + 1) % 36u64.pow(6);
    }
}

fn base36(mut n: u64) -> String {
    const D: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    while n > 0 || out.len() < 4 {
        out.push(D[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// `--in` durations: `10m`, `90s`, `2h`, `1h30m`, a bare number is minutes.
/// Seconds, at least 1; `None` for anything else.
pub fn parse_in(s: &str) -> Option<i64> {
    let s = s.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    if let Ok(m) = s.parse::<i64>() {
        return (m > 0).then(|| m.checked_mul(60)).flatten();
    }
    let (mut total, mut num) = (0i64, String::new());
    for c in s.chars() {
        if c.is_ascii_digit() {
            num.push(c);
            continue;
        }
        let unit = match c {
            'h' => 3600,
            'm' => 60,
            's' => 1,
            _ => return None,
        };
        let n: i64 = num.parse().ok()?;
        total = total.checked_add(n.checked_mul(unit)?)?;
        num.clear();
    }
    (num.is_empty() && total > 0).then_some(total)
}

/// `--at HH:MM` (24-hour, or `3:30pm`): the next such local time after
/// `now` (Unix seconds), today or tomorrow, with the local UTC offset in
/// seconds. `None` for anything else.
pub fn parse_at(s: &str, now: i64, utc_offset: i64) -> Option<i64> {
    let s = s.trim().to_ascii_lowercase();
    let (clock, pm) = match (s.strip_suffix("pm"), s.strip_suffix("am")) {
        (Some(c), _) => (c.trim(), Some(true)),
        (_, Some(c)) => (c.trim(), Some(false)),
        _ => (s.as_str(), None),
    };
    let (h, m) = clock.split_once(':').unwrap_or((clock, "0"));
    let (mut h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
    if m >= 60 || h < 0 || m < 0 {
        return None;
    }
    match pm {
        Some(pm) => {
            if !(1..=12).contains(&h) {
                return None;
            }
            h = h % 12 + if pm { 12 } else { 0 };
        }
        None if h >= 24 => return None,
        None => {}
    }
    let local_now = now + utc_offset;
    let day = local_now.div_euclid(86_400) * 86_400;
    let mut at = day + h * 3600 + m * 60 - utc_offset;
    if at <= now {
        at += 86_400;
    }
    Some(at)
}

/// `HH:MM` local for a Unix time (the bridge's `list`).
pub fn local_hhmm(at: i64, utc_offset: i64) -> String {
    let secs = (at + utc_offset).rem_euclid(86_400);
    format!("{:02}:{:02}", secs / 3600, secs % 3600 / 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-11 10:00:00 UTC.
    const NOW: i64 = 1_796_983_200;

    fn item(id: &str, at: i64) -> Scheduled {
        Scheduled { id: id.into(), at, text: format!("card {id}"), title: String::new() }
    }

    #[test]
    fn durations() {
        assert_eq!(parse_in("10m"), Some(600));
        assert_eq!(parse_in("90s"), Some(90));
        assert_eq!(parse_in("2h"), Some(7200));
        assert_eq!(parse_in("1h30m"), Some(5400));
        assert_eq!(parse_in(" 5 "), Some(300), "a bare number is minutes");
        for bad in ["", "0", "-5", "10x", "m", "10m5", "1.5h"] {
            assert_eq!(parse_in(bad), None, "{bad}");
        }
    }

    #[test]
    fn clock_times_are_the_next_local_one() {
        // UTC+7 (Hanoi): 10:00 UTC is 17:00 local.
        let off = 7 * 3600;
        assert_eq!(local_hhmm(NOW, off), "17:00");
        let at = parse_at("17:30", NOW, off).unwrap();
        assert_eq!((at - NOW, local_hhmm(at, off)), (1800, "17:30".to_string()));
        // Already past today: tomorrow.
        let at = parse_at("15:30", NOW, off).unwrap();
        assert_eq!(at - NOW, 22 * 3600 + 1800);
        assert_eq!(parse_at("17:00", NOW, off).unwrap() - NOW, 86_400, "now itself is tomorrow's");
        assert_eq!(parse_at("5:45pm", NOW, off).unwrap() - NOW, 2700);
        assert_eq!(parse_at("12am", NOW, off).map(|a| local_hhmm(a, off)), Some("00:00".into()));
        assert_eq!(parse_at("12:15pm", NOW, off).map(|a| local_hhmm(a, off)), Some("12:15".into()));
        assert_eq!(parse_at("9", NOW, 0).map(|a| local_hhmm(a, 0)), Some("09:00".into()));
        // A negative offset (UTC−5).
        assert_eq!(parse_at("6:00", NOW, -5 * 3600).unwrap() - NOW, 3600);
        for bad in ["24:00", "12:60", "13pm", "x", "", "-1:00"] {
            assert_eq!(parse_at(bad, NOW, off), None, "{bad}");
        }
    }

    #[test]
    fn add_cancel_and_the_next_time() {
        let mut s = Schedule::default();
        assert_eq!(s.next_at(), None);
        s.add(item("b", NOW + 600), NOW).unwrap();
        s.add(item("a", NOW + 60), NOW).unwrap();
        assert_eq!(s.next_at(), Some(NOW + 60), "soonest first");
        // Same id: replaced.
        s.add(Scheduled { text: "moved".into(), ..item("a", NOW + 900) }, NOW).unwrap();
        assert_eq!((s.items.len(), s.next_at()), (2, Some(NOW + 600)));
        assert_eq!(s.apply(ScheduleOp::Cancel { id: "b".into() }, NOW), Ok(true));
        assert_eq!(s.apply(ScheduleOp::Cancel { id: "b".into() }, NOW), Ok(false));
        assert_eq!(s.items[0].text, "moved");
        // Refusals.
        assert_eq!(s.add(item("c", NOW - 3600), NOW), Err(Refused::BadTime));
        assert_eq!(s.add(item("c", NOW + AHEAD_MAX + 1), NOW), Err(Refused::BadTime));
        assert_eq!(s.add(item("bad id", NOW + 60), NOW), Err(Refused::Invalid));
        assert_eq!(s.add(Scheduled { text: " \n".into(), ..item("c", NOW + 60) }, NOW), Err(Refused::Invalid));
        for i in 0..MAX_ITEMS {
            let _ = s.add(item(&format!("x{i}"), NOW + 60), NOW);
        }
        assert_eq!(s.items.len(), MAX_ITEMS);
        assert_eq!(s.add(item("over", NOW + 60), NOW), Err(Refused::Full));
    }

    #[test]
    fn due_cards_show_once_and_stale_ones_go() {
        let mut s = Schedule { items: vec![item("old", NOW - LATE_MAX - 1), item("late", NOW - 120), item("now", NOW), item("later", NOW + 60)] };
        let due = s.take_due(NOW);
        assert_eq!(due.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["late", "now"]);
        assert_eq!(s.items, vec![item("later", NOW + 60)]);
        assert!(s.take_due(NOW).is_empty());
    }

    #[test]
    fn the_file_round_trips_and_is_cleaned() {
        let mut s = Schedule::default();
        s.add(Scheduled { title: "Stand-up".into(), ..item("a1", NOW + 60) }, NOW).unwrap();
        s.add(item("b2", NOW + 30), NOW).unwrap();
        assert_eq!(Schedule::from_json(&s.to_json()), s);
        assert!(!s.to_json().contains("\"title\": \"\""), "an empty title is left out");
        let rlo = char::from_u32(0x202e).unwrap();
        let dirty = serde_json::json!({"items": [{"id": "ok", "at": NOW, "text": format!("a\u{7}b{rlo}")}, {"id": "no way", "at": 1, "text": "x"}]}).to_string();
        let read = Schedule::from_json(&dirty);
        assert_eq!(read.items.len(), 1);
        assert_eq!(read.items[0].text, "a b", "controls become spaces, direction marks go");
        assert_eq!(Schedule::from_json("not json"), Schedule::default());
        let op = ScheduleOp::Add(item("z", NOW));
        assert_eq!(serde_json::from_str::<ScheduleOp>(&serde_json::to_string(&op).unwrap()).unwrap(), op);
    }

    #[test]
    fn cards_due_together_show_as_one() {
        assert_eq!(card(&[], "Reminder"), None);
        let one = card(&[item("a", NOW)], "Reminder").unwrap();
        assert_eq!(one, ("Reminder".to_string(), "card a".to_string()));
        let titled = Scheduled { title: "Stand-up".into(), ..item("a", NOW) };
        assert_eq!(card(&[titled, item("b", NOW)], "Reminder").unwrap(), ("Stand-up".to_string(), "card a (+1)".to_string()));
        assert_eq!(wait_for(NOW + 30, NOW), 30.0);
        assert_eq!(wait_for(NOW + 86_400, NOW), 3600.0, "re-checked hourly");
        assert_eq!(wait_for(NOW - 5, NOW), 0.0);
    }

    #[test]
    fn ids_are_short_and_fresh() {
        let id = new_id(0, &[]);
        assert_eq!(id, "0000");
        assert!(valid_id(&id));
        let taken = vec![item(&new_id(1234, &[]), NOW)];
        let next = new_id(1234, &taken);
        assert_ne!(next, taken[0].id);
        assert!(valid_id(&new_id(u64::MAX, &[])) && new_id(u64::MAX, &[]).len() <= 6);
    }
}
