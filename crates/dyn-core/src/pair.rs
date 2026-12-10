//! Two activities in one island ("side by side", the iPhone 18 Pro rule):
//! which activity holds the island's **leading** side, which its
//! **trailing** side, and what each side shows. The alternative is
//! [`crate::activity`]'s detached bubble (iPhone 14–17), kept as a setting.
//!
//! Pure and platform-free. After every arbiter change (push, expire, media,
//! timer) the app calls [`PairState::update`] with the [`Arbiter`] and draws
//! the returned [`View`]; [`changes`] says, per side, what moved.
//!
//! ## Rules
//!
//! - **The pair** is the arbiter's best two *pairable* candidates
//!   ([`Role::Pair`]: media, the timer, a download, the meeting countdown,
//!   Rex running, agents at work), by rank then recency.
//! - **Sticky sides.** The activity already on screen keeps the leading side
//!   and a newcomer takes the trailing side. While both live they never swap,
//!   whatever their ranks do (play / pause moves media between 4 and 2
//!   against the timer's 3).
//! - **A third** that outranks a member replaces the *lower-ranked* member in
//!   that member's slot; the survivor stays put. Third and later are hidden,
//!   alive, with no cycling.
//! - **One member ends:** the survivor becomes the single compact (it is the
//!   leading one from then on, so the next newcomer is trailing).
//! - **Agent sessions** at work fold into one slot, with a `×n` count.
//! - **Whole-island kinds** ([`Role::Whole`]: HUDs, Focus complete, notices,
//!   banners, agent asks / waiting cards, Rex status cards) take the island
//!   while they are the best candidate ([`View::Takeover`]); the pair waits
//!   and comes back **on the same sides**.
//! - **Transients** ([`Role::Transient`]: charging, Bluetooth, a device,
//!   agent done) borrow the trailing slot next to an ongoing activity for
//!   their short life (the trailing member is hidden meanwhile); alone, the
//!   newest is the single compact. A whole-island kind ranked under a
//!   pairable (a Rex status card under playing media) borrows the same way.
//!
//! What a side shows is a [`SlotContent`] (glyph, optional ring, a value of
//! at most 5 characters, the media equalizer, an `×n` badge, and how often
//! the value changes on its own: [`SlotContent::needs_1hz`] is true only
//! while a running timer's digits show).

use crate::activity::{Arbiter, Kind, Slot};
use crate::calendar::Countdown;

/// A side of the paired island.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Leading,
    Trailing,
}

/// How a kind uses the island side by side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// An ongoing activity: holds a side of the pair.
    Pair,
    /// Short-lived: borrows the trailing slot, alone it is the compact.
    Transient,
    /// Needs the whole island (a level bar, a card, text): the pair waits.
    Whole,
}

/// The side-by-side role of a pushed kind (media and the timer are [`Role::Pair`]).
pub fn role(kind: Kind) -> Role {
    match kind {
        Kind::Download | Kind::Meeting | Kind::DevRunning | Kind::Agent => Role::Pair,
        Kind::Charging | Kind::Bluetooth | Kind::Device | Kind::AgentDone => Role::Transient,
        Kind::Volume
        | Kind::Brightness
        | Kind::KeyboardBacklight
        | Kind::LockKey
        | Kind::FocusDone
        | Kind::Notification
        | Kind::Notice
        | Kind::AgentAsk
        | Kind::AgentWaiting
        | Kind::DevStatus => Role::Whole,
    }
}

/// Who holds a side: stable across re-pushes (a download's progress push
/// gets a fresh entry id but stays the same member).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Member {
    Media,
    Timer,
    /// Every agent session at work, folded into one slot.
    Agents,
    /// A pushed activity by kind and key (0 for unkeyed kinds).
    Activity(Kind, u64),
}

/// What one side shows: the member, the arbiter slot to read its state from
/// (`Slot::Activity(id)` → `Arbiter::get(id)`), and the folded count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Occupant {
    pub member: Member,
    pub slot: Slot,
    /// Agent sessions folded into this slot (`×n` when > 1); 1 otherwise.
    pub count: u8,
}

/// What the island presents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Empty,
    /// One activity: today's compact.
    Single(Occupant),
    /// Two activities side by side.
    Pair { leading: Occupant, trailing: Occupant },
    /// A whole-island kind (its entry id); the pair waits on its sides.
    Takeover(u64),
}

impl View {
    /// Who holds `side` (a single compact is the leading side).
    pub fn at(&self, side: Side) -> Option<Occupant> {
        match (*self, side) {
            (View::Single(o), Side::Leading) => Some(o),
            (View::Pair { leading, .. }, Side::Leading) => Some(leading),
            (View::Pair { trailing, .. }, Side::Trailing) => Some(trailing),
            _ => None,
        }
    }

    pub fn is_pair(&self) -> bool {
        matches!(self, View::Pair { .. })
    }
}

/// One ranked candidate ([`candidates`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cand {
    pub rank: u8,
    pub slot: Slot,
    /// The pushed kind; `None` for media and the timer.
    pub kind: Option<Kind>,
    /// The entry's key (keyed kinds), 0 otherwise.
    pub key: u64,
}

/// The arbiter's candidates, best first.
pub fn candidates<T>(arbiter: &Arbiter<T>) -> Vec<Cand> {
    arbiter
        .ranked()
        .into_iter()
        .map(|(rank, slot)| {
            let entry = match slot {
                Slot::Activity(id) => arbiter.get(id),
                Slot::Media | Slot::Timer => None,
            };
            Cand { rank, slot, kind: entry.map(|e| e.kind), key: entry.map_or(0, |e| e.key) }
        })
        .collect()
}

/// Candidates as occupants with their roles, agents at work folded into the
/// best-placed one.
fn occupants(cands: &[Cand]) -> Vec<(Role, Occupant)> {
    let mut out: Vec<(Role, Occupant)> = Vec::with_capacity(cands.len());
    let mut agents: Option<usize> = None;
    for c in cands {
        let (role, member) = match (c.kind, c.slot) {
            (None, Slot::Timer) => (Role::Pair, Member::Timer),
            (None, _) => (Role::Pair, Member::Media),
            (Some(Kind::Agent), _) => (Role::Pair, Member::Agents),
            (Some(k), _) => (role(k), Member::Activity(k, c.key)),
        };
        if member == Member::Agents {
            if let Some(i) = agents {
                out[i].1.count = out[i].1.count.saturating_add(1);
                continue;
            }
            agents = Some(out.len());
        }
        out.push((role, Occupant { member, slot: c.slot, count: 1 }));
    }
    out
}

/// Sticky side assignment (see the module doc). Feed it after every arbiter
/// change; it remembers the members on each side, also through a takeover.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PairState {
    leading: Option<Member>,
    trailing: Option<Member>,
    view: View,
}

impl PairState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Recompute from the arbiter (call `Arbiter::expire` first).
    pub fn update<T>(&mut self, arbiter: &Arbiter<T>) -> View {
        self.update_from(&candidates(arbiter))
    }

    /// Recompute from ranked candidates, best first.
    pub fn update_from(&mut self, cands: &[Cand]) -> View {
        let occ = occupants(cands);
        let view = match occ.first() {
            None => {
                self.leading = None;
                self.trailing = None;
                View::Empty
            }
            Some(&(Role::Whole, Occupant { slot: Slot::Activity(id), .. })) => View::Takeover(id),
            Some(_) => self.place(&occ),
        };
        self.view = view;
        view
    }

    fn place(&mut self, occ: &[(Role, Occupant)]) -> View {
        let pairs: Vec<Occupant> = occ.iter().filter(|o| o.0 == Role::Pair).map(|o| o.1).take(2).collect();
        let borrow = occ.iter().find(|o| o.0 != Role::Pair).map(|o| o.1);
        let find = |m: Option<Member>| m.and_then(|m| pairs.iter().copied().find(|o| o.member == m));
        let mut lead = find(self.leading);
        let mut trail = find(self.trailing);
        for o in &pairs {
            if lead.is_some_and(|l| l.member == o.member) || trail.is_some_and(|t| t.member == o.member) {
                continue;
            }
            // A newcomer takes a vacated side in place: the leading one only
            // when its member left, else the trailing one.
            if lead.is_none() {
                lead = Some(*o);
            } else if trail.is_none() {
                trail = Some(*o);
            }
        }
        if lead.is_none() {
            // The survivor becomes the single compact (no newcomer for the
            // vacated leading side).
            (lead, trail) = (trail, None);
        }
        self.leading = lead.map(|o| o.member);
        self.trailing = trail.map(|o| o.member);
        match (lead, trail, borrow) {
            (Some(leading), _, Some(trailing)) => View::Pair { leading, trailing },
            (Some(leading), Some(trailing), None) => View::Pair { leading, trailing },
            (Some(o), None, None) | (None, _, Some(o)) => View::Single(o),
            (None, _, None) => View::Empty,
        }
    }

    /// The last [`View`] returned.
    pub fn view(&self) -> View {
        self.view
    }

    /// The members remembered on each side (kept through a takeover).
    pub fn sides(&self) -> (Option<Member>, Option<Member>) {
        (self.leading, self.trailing)
    }
}

/// How one side changed between two views.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Same member (its content may update: a value roll, not a transition).
    Same,
    /// The side opens: `content_about(trailing edge)` in; the divider with it.
    In,
    /// The side closes: content out.
    Out,
    /// Another member in place: a content cross-fade in the slot.
    Replaced,
}

/// Per side (leading, trailing), how `next` differs from `prev`. A takeover
/// is a mode change, not a slot change: both sides read [`Change::Out`]
/// going in and [`Change::In`] coming back.
pub fn changes(prev: View, next: View) -> (Change, Change) {
    let side = |s: Side| match (prev.at(s), next.at(s)) {
        (None, None) => Change::Same,
        (None, Some(_)) => Change::In,
        (Some(_), None) => Change::Out,
        (Some(a), Some(b)) if a.member == b.member => Change::Same,
        (Some(_), Some(_)) => Change::Replaced,
    };
    (side(Side::Leading), side(Side::Trailing))
}

// ------------------------------------------------------------------ content

/// A slot's glyph (20 pt).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glyph {
    /// Media artwork (radius 5, concentric); `dim` = paused (60 % alpha).
    Art { dim: bool },
    /// A symbol (SF Symbol name; Windows maps it in `icons.rs`).
    Symbol(&'static str),
    /// A progress ring Ø20 (2 pt stroke) at `fraction`, with an optional
    /// small symbol inside (the download arrow).
    Ring { fraction: f32, symbol: Option<&'static str> },
}

/// How often a slot's value changes on its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tick {
    /// Only on events (download progress, a battery reading).
    #[default]
    None,
    /// Once a minute (meeting countdown, elapsed minutes).
    Minute,
    /// Once a second (a running timer's digits).
    Second,
}

/// The download ring's inner arrow (`dyn_style::download::RING_ICON`).
pub const DOWNLOAD_SYMBOL: &str = "arrow.down";
pub const MEETING_SYMBOL: &str = "calendar";
/// Rex running (`dyn_style::dev::RUNNING_ICON`).
pub const DEV_SYMBOL: &str = "terminal.fill";
/// The longest value a slot shows.
pub const VALUE_MAX_CHARS: usize = 5;

/// What one side draws: glyph + value (or the equalizer), or the glyph only.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotContent {
    pub glyph: Glyph,
    /// At most [`VALUE_MAX_CHARS`] characters, monospaced digits.
    pub value: Option<String>,
    /// The 3-bar equalizer in the value's place (playing media).
    pub eq: bool,
    /// Folded agent sessions: the `×n` badge, when more than one.
    pub badge: Option<u8>,
    pub tick: Tick,
}

impl SlotContent {
    /// Glyph only.
    pub fn glyph(symbol: &'static str) -> Self {
        SlotContent { glyph: Glyph::Symbol(symbol), value: None, eq: false, badge: None, tick: Tick::None }
    }

    /// Media: art + equalizer while playing; dimmed art, nothing else, paused.
    pub fn media(playing: bool) -> Self {
        SlotContent { glyph: Glyph::Art { dim: !playing }, value: None, eq: playing, badge: None, tick: Tick::None }
    }

    /// The focus timer: the remaining-time ring and its digits (`12:04`,
    /// `65m` from an hour). Running, the digits change every second.
    pub fn timer(remaining_secs: f64, total_secs: f64, running: bool) -> Self {
        let fraction = if total_secs > 0.0 { (remaining_secs / total_secs) as f32 } else { 0.0 };
        SlotContent {
            glyph: Glyph::Ring { fraction: unit(fraction), symbol: None },
            value: Some(countdown_value(remaining_secs)),
            eq: false,
            badge: None,
            tick: if running { Tick::Second } else { Tick::None },
        }
    }

    /// A download: the progress ring with the arrow, and `42%` when the size
    /// is known.
    pub fn download(fraction: Option<f32>) -> Self {
        SlotContent {
            glyph: Glyph::Ring { fraction: unit(fraction.unwrap_or(0.0)), symbol: Some(DOWNLOAD_SYMBOL) },
            value: fraction.map(percent_value),
            eq: false,
            badge: None,
            tick: Tick::None,
        }
    }

    /// The meeting countdown: `5m` to the start or the end; glyph only "now".
    pub fn meeting(countdown: Countdown) -> Self {
        let value = match countdown {
            Countdown::In(m) | Countdown::EndsIn(m) => Some(minutes_value(u64::from(m))),
            Countdown::Now => None,
        };
        SlotContent { glyph: Glyph::Symbol(MEETING_SYMBOL), value, eq: false, badge: None, tick: Tick::Minute }
    }

    /// Something at work for a while (agent sessions, Rex running): its mark
    /// and the elapsed minutes (`3m`), with the `×n` badge for `count` > 1.
    pub fn working(symbol: &'static str, elapsed_secs: Option<f64>, count: u8) -> Self {
        SlotContent {
            glyph: Glyph::Symbol(symbol),
            value: elapsed_secs.map(elapsed_value),
            eq: false,
            badge: (count > 1).then_some(count),
            tick: if elapsed_secs.is_some() { Tick::Minute } else { Tick::None },
        }
    }

    /// A transient: its glyph and an optional value (`85%` battery).
    pub fn transient(symbol: &'static str, value: Option<String>) -> Self {
        SlotContent { value: value.map(|v| clip(&v)), ..Self::glyph(symbol) }
    }

    /// Glyph + value (or the equalizer): the wide trailing segment (72 pt)
    /// and the 70 pt notch wing; else glyph only (34 / 46).
    pub fn wide(&self) -> bool {
        self.value.is_some() || self.eq
    }

    /// Set the value text once a second (only while a running timer's
    /// digits show). Everything else is event-driven or on the compositor.
    pub fn needs_1hz(&self) -> bool {
        self.tick == Tick::Second && self.value.is_some()
    }
}

fn unit(f: f32) -> f32 {
    if f.is_finite() {
        f.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn clip(s: &str) -> String {
    s.chars().take(VALUE_MAX_CHARS).collect()
}

/// Whole seconds left, rounded up (a timer shows 0:01 until it is done).
fn secs_up(secs: f64) -> u64 {
    if secs.is_finite() && secs > 0.0 {
        secs.ceil() as u64
    } else {
        0
    }
}

/// A countdown: `m:ss` under an hour (`12:04`, `0:45`), then minutes (`65m`).
pub fn countdown_value(secs: f64) -> String {
    let s = secs_up(secs);
    if s < 3600 {
        format!("{}:{:02}", s / 60, s % 60)
    } else {
        minutes_value(s.div_ceil(60))
    }
}

/// Minutes: `5m`, `999m`, then hours (`17h`).
pub fn minutes_value(m: u64) -> String {
    if m < 1000 {
        format!("{m}m")
    } else {
        clip(&format!("{}h", m / 60))
    }
}

/// Elapsed time in whole minutes (`3m`; `<1m` in the first minute).
pub fn elapsed_value(secs: f64) -> String {
    let s = if secs.is_finite() && secs > 0.0 { secs as u64 } else { 0 };
    if s < 60 {
        "<1m".to_owned()
    } else {
        minutes_value(s / 60)
    }
}

/// When a working side's run began (clock seconds, the arbiter's
/// [`crate::activity::Entry::since`]): agents at work, the
/// longest-working session; Rex running, its pill's run. `None` for every
/// other side (no elapsed minutes).
pub fn started<T>(arbiter: &Arbiter<T>, o: &Occupant) -> Option<f64> {
    match o.member {
        Member::Agents => {
            arbiter.entries().iter().filter(|e| e.kind == Kind::Agent).map(|e| e.since).min_by(f64::total_cmp)
        }
        Member::Activity(Kind::DevRunning, _) => match o.slot {
            Slot::Activity(id) => arbiter.get(id).map(|e| e.since),
            _ => None,
        },
        _ => None,
    }
}

/// When the elapsed minutes of a run that began at `since` next change
/// ([`elapsed_value`]): arm one one-shot for it (no 1 Hz tick).
pub fn next_elapsed_change(since: f64, now: f64) -> f64 {
    let whole = ((now - since).max(0.0) / 60.0).floor();
    since + (whole + 1.0) * 60.0
}

/// A fraction as `42%` (0–100).
pub fn percent_value(f: f32) -> String {
    format!("{}%", (unit(f) * 100.0).round() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::{Media, ACTIVITY_SECS, HUD_SECS};

    type A = Arbiter<&'static str>;

    fn occ(member: Member, slot: Slot) -> Occupant {
        Occupant { member, slot, count: 1 }
    }
    const MEDIA: Occupant = Occupant { member: Member::Media, slot: Slot::Media, count: 1 };
    const TIMER: Occupant = Occupant { member: Member::Timer, slot: Slot::Timer, count: 1 };

    fn lead_trail(v: View) -> (Option<Member>, Option<Member>) {
        (v.at(Side::Leading).map(|o| o.member), v.at(Side::Trailing).map(|o| o.member))
    }

    #[test]
    fn roles_cover_every_kind() {
        assert_eq!(role(Kind::Download), Role::Pair);
        assert_eq!(role(Kind::Meeting), Role::Pair);
        assert_eq!(role(Kind::Agent), Role::Pair);
        assert_eq!(role(Kind::DevRunning), Role::Pair);
        for k in [Kind::Charging, Kind::Bluetooth, Kind::Device, Kind::AgentDone] {
            assert_eq!(role(k), Role::Transient, "{k:?}");
        }
        for k in [
            Kind::Volume,
            Kind::Brightness,
            Kind::KeyboardBacklight,
            Kind::LockKey,
            Kind::FocusDone,
            Kind::Notification,
            Kind::Notice,
            Kind::AgentAsk,
            Kind::AgentWaiting,
            Kind::DevStatus,
        ] {
            assert_eq!(role(k), Role::Whole, "{k:?}");
        }
    }

    #[test]
    fn nothing_is_empty_and_one_is_single() {
        let mut a = A::new();
        let mut p = PairState::new();
        assert_eq!(p.update(&a), View::Empty);
        a.set_media(Media::Playing);
        assert_eq!(p.update(&a), View::Single(MEDIA));
        assert_eq!(p.view(), View::Single(MEDIA));
    }

    #[test]
    fn incumbent_leads_newcomer_trails_even_when_it_outranks() {
        let mut a = A::new();
        let mut p = PairState::new();
        a.set_timer(true);
        p.update(&a);
        // Playing media (4) outranks the timer (3) but arrives second.
        a.set_media(Media::Playing);
        assert_eq!(p.update(&a), View::Pair { leading: TIMER, trailing: MEDIA });
        // The bubble rule would have attached media instead.
        assert_eq!(a.shown().attached, Some(Slot::Media));
    }

    #[test]
    fn play_pause_never_swaps_sides() {
        let mut a = A::new();
        let mut p = PairState::new();
        a.set_media(Media::Playing);
        p.update(&a);
        a.set_timer(true);
        let pair = View::Pair { leading: MEDIA, trailing: TIMER };
        assert_eq!(p.update(&a), pair);
        for m in [Media::Paused, Media::Playing, Media::Paused] {
            a.set_media(m);
            assert_eq!(p.update(&a), pair, "{m:?}");
        }
        assert_eq!(changes(pair, pair), (Change::Same, Change::Same));
    }

    #[test]
    fn a_third_replaces_the_lower_ranked_member_in_its_slot() {
        let mut a = A::new();
        let mut p = PairState::new();
        a.set_media(Media::Paused);
        p.update(&a);
        a.set_timer(true);
        let before = p.update(&a);
        assert_eq!(before, View::Pair { leading: MEDIA, trailing: TIMER });
        // A download (2, newer) beats paused media (2): it takes media's side.
        let d = a.push(Kind::Download, "42%", 0.0);
        let dl = occ(Member::Activity(Kind::Download, 0), Slot::Activity(d.id));
        let after = p.update(&a);
        assert_eq!(after, View::Pair { leading: dl, trailing: TIMER });
        assert_eq!(changes(before, after), (Change::Replaced, Change::Same));
        // A progress re-push (fresh id) is the same member, same side.
        let d2 = a.push(Kind::Download, "43%", 0.5);
        let v = p.update(&a);
        assert_eq!(v, View::Pair { leading: occ(dl.member, Slot::Activity(d2.id)), trailing: TIMER });
        assert_eq!(changes(after, v), (Change::Same, Change::Same));
        // Media plays again (4): it takes back the download's side, not the timer's.
        a.set_media(Media::Playing);
        assert_eq!(p.update(&a), View::Pair { leading: MEDIA, trailing: TIMER });
    }

    #[test]
    fn third_and_later_stay_hidden_without_cycling() {
        let mut a = A::new();
        let mut p = PairState::new();
        a.set_media(Media::Playing);
        a.set_timer(true);
        p.update(&a);
        a.push(Kind::Meeting, "5m", 0.0);
        a.push(Kind::DevRunning, "2", 0.1);
        for _ in 0..3 {
            assert_eq!(p.update(&a), View::Pair { leading: MEDIA, trailing: TIMER });
        }
    }

    #[test]
    fn survivor_becomes_single_and_leads_the_next_pair() {
        let mut a = A::new();
        let mut p = PairState::new();
        a.set_media(Media::Playing);
        p.update(&a);
        a.set_timer(true);
        let pair = p.update(&a);
        // The leading member ends: the trailing one is now the compact.
        a.set_media(Media::None);
        let single = p.update(&a);
        assert_eq!(single, View::Single(TIMER));
        assert_eq!(changes(pair, single), (Change::Replaced, Change::Out));
        assert_eq!(p.sides(), (Some(Member::Timer), None));
        // Media comes back: a newcomer, so trailing.
        a.set_media(Media::Playing);
        let again = p.update(&a);
        assert_eq!(again, View::Pair { leading: TIMER, trailing: MEDIA });
        assert_eq!(changes(single, again), (Change::Same, Change::In));
    }

    #[test]
    fn a_hidden_third_fills_a_vacated_side_in_place() {
        let mut a = A::new();
        let mut p = PairState::new();
        a.set_media(Media::Playing);
        p.update(&a);
        a.set_timer(true);
        p.update(&a);
        let d = a.push(Kind::Download, "10%", 0.0);
        // Media stops: the hidden download takes media's (leading) side.
        a.set_media(Media::None);
        let dl = occ(Member::Activity(Kind::Download, 0), Slot::Activity(d.id));
        assert_eq!(p.update(&a), View::Pair { leading: dl, trailing: TIMER });
    }

    #[test]
    fn whole_island_kinds_take_over_and_the_pair_returns_on_its_sides() {
        let mut a = A::new();
        let mut p = PairState::new();
        a.set_timer(true);
        p.update(&a);
        a.set_media(Media::Playing);
        let pair = p.update(&a);
        assert_eq!(pair, View::Pair { leading: TIMER, trailing: MEDIA });
        for (i, kind) in [Kind::Volume, Kind::Notice, Kind::Notification, Kind::AgentAsk, Kind::AgentWaiting, Kind::FocusDone]
            .into_iter()
            .enumerate()
        {
            let now = 10.0 * i as f64;
            let h = a.push_keyed_for(kind, 1, "x", now, 1.0);
            let v = p.update(&a);
            assert_eq!(v, View::Takeover(h.id), "{kind:?}");
            assert_eq!(changes(pair, v), (Change::Out, Change::Out));
            // Rank flips while hidden do not swap the sides either.
            a.set_media(Media::Paused);
            p.update(&a);
            a.set_media(Media::Playing);
            a.expire(now + 1.0);
            let back = p.update(&a);
            assert_eq!(back, pair, "{kind:?}");
            assert_eq!(changes(View::Takeover(h.id), back), (Change::In, Change::In));
        }
    }

    #[test]
    fn a_member_ending_under_a_takeover_leaves_the_survivor_single() {
        let mut a = A::new();
        let mut p = PairState::new();
        a.set_media(Media::Playing);
        p.update(&a);
        a.set_timer(true);
        p.update(&a);
        a.push(Kind::Volume, "50", 0.0);
        assert!(matches!(p.update(&a), View::Takeover(_)));
        a.set_media(Media::None);
        a.expire(HUD_SECS);
        assert_eq!(p.update(&a), View::Single(TIMER));
    }

    #[test]
    fn transients_borrow_the_trailing_slot_then_it_closes() {
        let mut a = A::new();
        let mut p = PairState::new();
        a.set_media(Media::Playing);
        a.set_timer(true);
        let pair = p.update(&a);
        assert_eq!(pair, View::Pair { leading: MEDIA, trailing: TIMER });
        // Hidden by the arbiter (under media and timer), shown here.
        let c = a.push(Kind::Charging, "85%", 0.0);
        let ch = occ(Member::Activity(Kind::Charging, 0), Slot::Activity(c.id));
        let borrowed = p.update(&a);
        assert_eq!(borrowed, View::Pair { leading: MEDIA, trailing: ch });
        assert_eq!(changes(pair, borrowed), (Change::Same, Change::Replaced));
        // The timer is remembered, not replaced.
        assert_eq!(p.sides(), (Some(Member::Media), Some(Member::Timer)));
        a.expire(ACTIVITY_SECS);
        assert_eq!(p.update(&a), pair);
        // Next to one ongoing activity: the slot opens and closes.
        a.set_timer(false);
        assert_eq!(p.update(&a), View::Single(MEDIA));
        let b = a.push(Kind::Bluetooth, "AirPods", 5.0);
        let bt = occ(Member::Activity(Kind::Bluetooth, 0), Slot::Activity(b.id));
        let open = p.update(&a);
        assert_eq!(open, View::Pair { leading: MEDIA, trailing: bt });
        assert_eq!(changes(View::Single(MEDIA), open), (Change::Same, Change::In));
        a.expire(5.0 + ACTIVITY_SECS);
        assert_eq!(p.update(&a), View::Single(MEDIA));
    }

    #[test]
    fn transients_alone_are_the_compact_newest_first() {
        let mut a = A::new();
        let mut p = PairState::new();
        let c = a.push(Kind::Charging, "85%", 0.0);
        assert_eq!(p.update(&a), View::Single(occ(Member::Activity(Kind::Charging, 0), Slot::Activity(c.id))));
        let b = a.push(Kind::Bluetooth, "AirPods", 1.0);
        assert_eq!(p.update(&a), View::Single(occ(Member::Activity(Kind::Bluetooth, 0), Slot::Activity(b.id))));
        a.expire(1.0 + ACTIVITY_SECS);
        assert_eq!(p.update(&a), View::Empty);
        assert_eq!(p.sides(), (None, None));
    }

    #[test]
    fn a_card_under_playing_media_borrows_the_trailing_slot() {
        let mut a = A::new();
        let mut p = PairState::new();
        a.set_media(Media::Playing);
        p.update(&a);
        let s = a.push_keyed_for(Kind::DevStatus, 7, "done", 0.0, 6.0);
        let card = occ(Member::Activity(Kind::DevStatus, 7), Slot::Activity(s.id));
        assert_eq!(p.update(&a), View::Pair { leading: MEDIA, trailing: card });
        // Alone, the card is the best candidate: it takes the island.
        a.set_media(Media::None);
        assert_eq!(p.update(&a), View::Takeover(s.id));
    }

    #[test]
    fn agent_sessions_fold_into_one_slot_with_a_count() {
        let mut a = A::new();
        let mut p = PairState::new();
        a.set_media(Media::Playing);
        p.update(&a);
        a.push_keyed_for(Kind::Agent, 1, "s1", 0.0, 600.0);
        let s2 = a.push_keyed_for(Kind::Agent, 2, "s2", 1.0, 600.0);
        let s3 = a.push_keyed_for(Kind::Agent, 3, "s3", 0.5, 600.0);
        let v = p.update(&a);
        // The newest session is shown; the slot counts all three.
        let View::Pair { leading, trailing } = v else { panic!("{v:?}") };
        assert_eq!(leading, MEDIA);
        assert_eq!(trailing.member, Member::Agents);
        assert_eq!(trailing.count, 3);
        assert_eq!(trailing.slot, Slot::Activity(s3.id), "s3 was pushed last");
        // Sessions coming and going keep the slot (no swap, no cycling).
        a.remove(s2.id);
        let v2 = p.update(&a);
        assert_eq!(v2.at(Side::Trailing).map(|o| (o.member, o.count)), Some((Member::Agents, 2)));
        assert_eq!(changes(v, v2), (Change::Same, Change::Same));
        // An agent finishing (AgentDone, same key) borrows the slot as a transient.
        a.push_keyed_for(Kind::AgentDone, 1, "done", 2.0, 4.0);
        let v3 = p.update(&a);
        assert_eq!(v3.at(Side::Trailing).map(|o| o.member), Some(Member::Activity(Kind::AgentDone, 1)));
    }

    #[test]
    fn a_new_pair_after_both_members_leave_ranks_fresh() {
        let mut a = A::new();
        let mut p = PairState::new();
        a.set_media(Media::Playing);
        a.set_timer(true);
        p.update(&a);
        a.set_media(Media::None);
        a.set_timer(false);
        let d = a.push(Kind::Download, "1%", 0.0);
        let m = a.push(Kind::Meeting, "5m", 0.1);
        let v = p.update(&a);
        // Both old members gone at once: best rank (newest meeting) leads.
        assert_eq!(
            lead_trail(v),
            (Some(Member::Activity(Kind::Meeting, 0)), Some(Member::Activity(Kind::Download, 0))),
            "{d:?} {m:?}"
        );
    }

    #[test]
    fn content_values_fit_five_characters() {
        assert_eq!(countdown_value(724.0), "12:04");
        assert_eq!(countdown_value(723.2), "12:04", "rounded up");
        assert_eq!(countdown_value(45.0), "0:45");
        assert_eq!(countdown_value(0.0), "0:00");
        assert_eq!(countdown_value(f64::NAN), "0:00");
        assert_eq!(countdown_value(3599.0), "59:59");
        assert_eq!(countdown_value(3600.0), "60m");
        assert_eq!(countdown_value(3900.0), "65m");
        assert_eq!(percent_value(0.42), "42%");
        assert_eq!(percent_value(1.7), "100%");
        assert_eq!(elapsed_value(30.0), "<1m");
        assert_eq!(elapsed_value(185.0), "3m");
        assert_eq!(minutes_value(5), "5m");
        assert_eq!(minutes_value(999), "999m");
        assert_eq!(minutes_value(1020), "17h");
        for s in [
            countdown_value(1e12),
            minutes_value(u64::MAX),
            elapsed_value(1e15),
            percent_value(f32::INFINITY),
            SlotContent::transient("battery.100", Some("100 percent".into())).value.unwrap(),
        ] {
            assert!(s.chars().count() <= VALUE_MAX_CHARS, "{s:?}");
        }
    }

    #[test]
    fn slot_contents_per_kind() {
        let playing = SlotContent::media(true);
        assert_eq!(playing.glyph, Glyph::Art { dim: false });
        assert!(playing.eq && playing.wide() && !playing.needs_1hz());
        let paused = SlotContent::media(false);
        assert_eq!(paused.glyph, Glyph::Art { dim: true });
        assert!(!paused.wide() && paused.tick == Tick::None);

        let t = SlotContent::timer(724.0, 1500.0, true);
        assert_eq!(t.value.as_deref(), Some("12:04"));
        assert_eq!(t.glyph, Glyph::Ring { fraction: (724.0 / 1500.0) as f32, symbol: None });
        assert!(t.needs_1hz() && t.wide());
        assert!(!SlotContent::timer(724.0, 1500.0, false).needs_1hz(), "paused digits stay");
        assert_eq!(SlotContent::timer(5.0, 0.0, true).glyph, Glyph::Ring { fraction: 0.0, symbol: None });

        let d = SlotContent::download(Some(0.42));
        assert_eq!(d.value.as_deref(), Some("42%"));
        assert_eq!(d.glyph, Glyph::Ring { fraction: 0.42, symbol: Some(DOWNLOAD_SYMBOL) });
        assert!(!d.needs_1hz());
        assert!(!SlotContent::download(None).wide());

        let m = SlotContent::meeting(Countdown::In(5));
        assert_eq!((m.value.as_deref(), m.tick), (Some("5m"), Tick::Minute));
        assert!(!m.needs_1hz());
        assert!(!SlotContent::meeting(Countdown::Now).wide());

        let w = SlotContent::working("claude", Some(200.0), 3);
        assert_eq!((w.value.as_deref(), w.badge, w.tick), (Some("3m"), Some(3), Tick::Minute));
        assert_eq!(SlotContent::working(DEV_SYMBOL, None, 1).badge, None);

        let b = SlotContent::transient("battery.100.bolt", Some(percent_value(0.85)));
        assert_eq!(b.value.as_deref(), Some("85%"));
        assert!(!SlotContent::transient("airpods", None).wide());
    }

    #[test]
    fn working_sides_count_from_the_start_of_the_run() {
        let mut a = A::new();
        let mut p = PairState::new();
        a.set_media(Media::Playing);
        a.push_keyed_for(Kind::Agent, 1, "a", 10.0, 600.0);
        a.push_keyed_for(Kind::Agent, 2, "b", 40.0, 600.0);
        // Session 1's next event: still the run from 10.
        a.push_keyed_for(Kind::Agent, 1, "a2", 50.0, 600.0);
        let v = p.update(&a);
        let agents = v.at(Side::Trailing).expect("agents trail");
        assert_eq!(agents.member, Member::Agents);
        assert_eq!(started(&a, &agents), Some(10.0), "the longest-working session");
        assert_eq!(started(&a, &MEDIA), None);
        a.push(Kind::DevRunning, "1", 70.0);
        let r = a.push(Kind::DevRunning, "2", 90.0);
        let rex = occ(Member::Activity(Kind::DevRunning, 0), Slot::Activity(r.id));
        assert_eq!(started(&a, &rex), Some(70.0));
        let d = a.push(Kind::Download, "d", 95.0);
        assert_eq!(started(&a, &occ(Member::Activity(Kind::Download, 0), Slot::Activity(d.id))), None, "not a working side");
    }

    #[test]
    fn the_elapsed_minutes_change_on_their_own_minute() {
        // Started at 10: "<1m" until 70, "1m" until 130 …
        assert_eq!(next_elapsed_change(10.0, 10.0), 70.0);
        assert_eq!(next_elapsed_change(10.0, 69.9), 70.0);
        assert_eq!(next_elapsed_change(10.0, 70.0), 130.0);
        assert_eq!(elapsed_value(129.9 - 10.0), "1m");
        assert_eq!(elapsed_value(130.0 - 10.0), "2m");
        // A clock before the start (rounding): the first change.
        assert_eq!(next_elapsed_change(10.0, 5.0), 70.0);
    }
}
