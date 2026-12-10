//! Side by side on macOS (`dyn_core::pair`, setting `island.multi_activity`
//! = Pair): what each side of the paired island draws, built from the
//! arbiter's [`View`]. The island (`island::pair_slots`) only draws it.
//!
//! Pure (no AppKit): unit-tested on every host.

use dyn_core::activity::{Kind, Shown, Slot};
use dyn_core::pair::{Change, Glyph, Member, Occupant, SlotContent, View};
use dyn_style::layout::Page;

/// A side's glyph (20 pt): the media artwork, a symbol, or a progress ring.
#[derive(Clone, Debug, PartialEq)]
pub enum PairGlyph {
    /// Artwork (radius 5); `dim` = paused (60 % alpha).
    Art { dim: bool },
    /// An SF Symbol / mark name (`island::symbol`).
    Symbol(String),
    /// A ring Ø20 at `fraction` (`None`: size unknown, the arc spins) with an
    /// optional small symbol inside.
    Ring { fraction: Option<f32>, symbol: Option<String> },
}

/// What one side of the pair draws, and what it does.
#[derive(Clone, Debug, PartialEq)]
pub struct PairSide {
    /// Who holds the side (stable across re-pushes): another member is a
    /// replacement (cross-fade), the same one an update in place.
    pub member: Member,
    pub glyph: PairGlyph,
    /// The symbol / ring tint (sRGB).
    pub tint: (f64, f64, f64),
    /// At most five characters (`12:04`, `42%`), monospaced digits.
    pub value: Option<String>,
    /// The equalizer in the value's place (playing media).
    pub eq: bool,
    /// Folded agent sessions (`×n`).
    pub badge: Option<u8>,
    /// The floating pill's leading line for a side that is not media (media
    /// keeps the compact title / lyric).
    pub lead: String,
    /// What VoiceOver says.
    pub label: String,
    /// A click on this side fires this action instead of opening the island.
    pub click: Option<String>,
    /// The page a click / hover opens on this side (`None`: the current one).
    pub page: Option<Page>,
    /// The arbiter entry (pushed activities) and whether it is the unspent
    /// arrival (bounce + announce once).
    pub id: Option<u64>,
    pub arrival: bool,
}

impl PairSide {
    /// Glyph + value (or the equalizer): the wide segment / wing.
    pub fn wide(&self) -> bool {
        self.value.is_some() || self.eq
    }

    pub fn is_media(&self) -> bool {
        self.member == Member::Media
    }
}

/// Two activities side by side.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    pub leading: PairSide,
    pub trailing: PairSide,
}

impl Pair {
    /// Either side shows a value (the notch's 70 pt wings).
    pub fn any_wide(&self) -> bool {
        self.leading.wide() || self.trailing.wide()
    }

    /// Media holds a side.
    pub fn has_media(&self) -> bool {
        self.leading.is_media() || self.trailing.is_media()
    }
}

/// The view as the arbiter's two slots: the leading side (or a takeover, or
/// a single activity) is "attached", the trailing side "detached". The
/// controller tracks arrivals and builds the attached activity from it, as
/// it does for the bubble.
pub fn shown(v: View) -> Shown {
    match v {
        View::Empty => Shown { attached: None, detached: None },
        View::Single(o) => Shown { attached: Some(o.slot), detached: None },
        View::Pair { leading, trailing } => Shown { attached: Some(leading.slot), detached: Some(trailing.slot) },
        View::Takeover(id) => Shown { attached: Some(Slot::Activity(id)), detached: None },
    }
}

/// How a side changed between two pairs (`dyn_core::pair::changes`, by member).
pub fn change(old: Option<&PairSide>, new: Option<&PairSide>) -> Change {
    match (old, new) {
        (None, None) => Change::Same,
        (None, Some(_)) => Change::In,
        (Some(_), None) => Change::Out,
        (Some(a), Some(b)) if a.member == b.member => Change::Same,
        (Some(_), Some(_)) => Change::Replaced,
    }
}

/// Media's state for its side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaNow<'a> {
    pub playing: bool,
    pub title: &'a str,
    pub artist: &'a str,
}

/// The focus timer's state for its side.
#[derive(Clone, Debug, PartialEq)]
pub struct TimerNow {
    pub remaining: f64,
    pub total: f64,
    pub running: bool,
    /// The compact countdown ("24:59"), for VoiceOver.
    pub text: String,
}

/// A pushed activity's payload, as much as a side needs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActivityNow {
    pub id: u64,
    pub arrival: bool,
    pub icon: String,
    pub text: String,
    pub tint: (f64, f64, f64),
    /// A level (battery): its percentage is the value.
    pub level: Option<f32>,
    /// A progress ring (a download): `Some(None)` = size unknown.
    pub ring: Option<Option<f32>>,
    /// The value the activity offers for a slot (the meeting's `5m`).
    pub slot_value: Option<String>,
    pub click: Option<String>,
    /// What VoiceOver says.
    pub label: String,
}

/// The timer's tint (the compact wing's orange, `look::SYSTEM_ORANGE`).
const TIMER_TINT: (f64, f64, f64) = dyn_style::look::SYSTEM_ORANGE;
/// Media's tint (the placeholder glyph's; the artwork has its own colours).
const MEDIA_TINT: (f64, f64, f64) = (1.0, 1.0, 1.0);

fn glyph(g: Glyph) -> PairGlyph {
    match g {
        Glyph::Art { dim } => PairGlyph::Art { dim },
        Glyph::Symbol(s) => PairGlyph::Symbol(s.to_owned()),
        Glyph::Ring { fraction, symbol } => PairGlyph::Ring { fraction: Some(fraction), symbol: symbol.map(str::to_owned) },
    }
}

fn from_content(member: Member, c: SlotContent, tint: (f64, f64, f64)) -> PairSide {
    PairSide {
        member,
        glyph: glyph(c.glyph),
        tint,
        value: c.value,
        eq: c.eq,
        badge: c.badge,
        lead: String::new(),
        label: String::new(),
        click: None,
        page: None,
        id: None,
        arrival: false,
    }
}

/// Media's side: art + equalizer while playing, dimmed art paused.
pub fn media_side(m: MediaNow) -> PairSide {
    PairSide {
        label: dyn_style::speech::media_name(m.title, m.artist, m.playing),
        lead: m.title.to_owned(),
        page: Some(Page::Media),
        ..from_content(Member::Media, SlotContent::media(m.playing), MEDIA_TINT)
    }
}

/// The timer's side: its ring and countdown.
pub fn timer_side(t: &TimerNow) -> PairSide {
    let c = SlotContent::timer(t.remaining, t.total, t.running);
    let value = c.value.clone().unwrap_or_default();
    PairSide {
        label: dyn_style::speech::timer_name(Some(&t.text)),
        lead: value,
        page: Some(Page::Timer),
        ..from_content(Member::Timer, c, TIMER_TINT)
    }
}

/// A pushed activity's side (`count`: folded agent sessions).
pub fn activity_side(member: Member, kind: Kind, a: &ActivityNow, count: u8) -> PairSide {
    let (glyph, value) = match a.ring {
        // A download: the ring with its glyph inside, `42%` once the size is known.
        Some(fraction) => {
            let c = SlotContent::download(fraction);
            (PairGlyph::Ring { fraction: fraction.map(|f| f.clamp(0.0, 1.0)), symbol: Some(a.icon.clone()) }, c.value)
        }
        None => {
            let value = a.slot_value.clone().or_else(|| a.level.map(dyn_core::pair::percent_value));
            let c = SlotContent::transient("", value);
            (PairGlyph::Symbol(a.icon.clone()), c.value)
        }
    };
    let lead = match (&value, a.ring.is_some()) {
        (Some(v), true) if !a.text.is_empty() => format!("{} · {v}", a.text),
        _ => a.text.clone(),
    };
    let page = match kind {
        Kind::Agent | Kind::AgentDone | Kind::DevRunning | Kind::DevStatus => Some(Page::Dev),
        _ => None,
    };
    PairSide {
        member,
        glyph,
        tint: a.tint,
        value,
        eq: false,
        badge: (count > 1).then_some(count),
        lead,
        label: a.label.clone(),
        click: a.click.clone(),
        page,
        id: Some(a.id),
        arrival: a.arrival,
    }
}

/// One occupant's side: media, the timer, or a pushed activity (`entry`
/// looks its payload up; `None` once it is gone).
pub fn side(o: Occupant, media: MediaNow, timer: Option<&TimerNow>, entry: impl Fn(u64) -> Option<(Kind, ActivityNow)>) -> Option<PairSide> {
    match (o.member, o.slot) {
        (Member::Media, _) => Some(media_side(media)),
        (Member::Timer, _) => timer.map(timer_side),
        (member, Slot::Activity(id)) => entry(id).map(|(kind, a)| activity_side(member, kind, &a, o.count)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEDIA: MediaNow = MediaNow { playing: true, title: "Midnight City", artist: "M83" };

    fn occ(member: Member, slot: Slot) -> Occupant {
        Occupant { member, slot, count: 1 }
    }

    fn act(id: u64) -> ActivityNow {
        ActivityNow { id, icon: "arrow.down".into(), text: "report.pdf".into(), label: "report.pdf".into(), ..Default::default() }
    }

    #[test]
    fn views_map_to_the_attached_and_detached_slots() {
        let m = occ(Member::Media, Slot::Media);
        let t = occ(Member::Timer, Slot::Timer);
        assert_eq!(shown(View::Empty), Shown::default());
        assert_eq!(shown(View::Single(t)), Shown { attached: Some(Slot::Timer), detached: None });
        assert_eq!(shown(View::Pair { leading: t, trailing: m }), Shown { attached: Some(Slot::Timer), detached: Some(Slot::Media) });
        assert_eq!(shown(View::Takeover(7)), Shown { attached: Some(Slot::Activity(7)), detached: None });
    }

    #[test]
    fn media_side_is_art_and_equalizer_while_playing() {
        let s = media_side(MEDIA);
        assert_eq!((s.glyph.clone(), s.eq, s.value.clone()), (PairGlyph::Art { dim: false }, true, None));
        assert!(s.wide() && s.is_media());
        assert_eq!(s.label, "Midnight City, M83");
        assert_eq!(s.page, Some(Page::Media));
        let paused = media_side(MediaNow { playing: false, ..MEDIA });
        assert_eq!(paused.glyph, PairGlyph::Art { dim: true });
        assert!(!paused.wide(), "paused media is the glyph only");
    }

    #[test]
    fn timer_side_shows_its_ring_and_countdown() {
        let t = TimerNow { remaining: 724.0, total: 1500.0, running: true, text: "12:04".into() };
        let s = timer_side(&t);
        assert_eq!(s.value.as_deref(), Some("12:04"));
        assert_eq!(s.lead, "12:04");
        assert!(matches!(s.glyph, PairGlyph::Ring { fraction: Some(f), symbol: None } if (f - 724.0 / 1500.0).abs() < 1e-6));
        assert_eq!(s.tint, TIMER_TINT);
        assert_eq!(s.page, Some(Page::Timer));
    }

    #[test]
    fn a_download_rings_with_its_percentage() {
        let mut a = act(3);
        a.ring = Some(Some(0.42));
        let s = activity_side(Member::Activity(Kind::Download, 0), Kind::Download, &a, 1);
        assert_eq!(s.glyph, PairGlyph::Ring { fraction: Some(0.42), symbol: Some("arrow.down".into()) });
        assert_eq!(s.value.as_deref(), Some("42%"));
        assert_eq!(s.lead, "report.pdf · 42%");
        assert_eq!((s.id, s.page), (Some(3), None));
        // Size unknown: the arc spins, glyph only.
        a.ring = Some(None);
        let s = activity_side(Member::Activity(Kind::Download, 0), Kind::Download, &a, 1);
        assert_eq!(s.glyph, PairGlyph::Ring { fraction: None, symbol: Some("arrow.down".into()) });
        assert!(!s.wide());
        assert_eq!(s.lead, "report.pdf");
    }

    #[test]
    fn levels_and_offered_values_fit_the_slot() {
        let mut a = act(1);
        a.level = Some(0.85);
        assert_eq!(activity_side(Member::Activity(Kind::Charging, 0), Kind::Charging, &a, 1).value.as_deref(), Some("85%"));
        a.level = None;
        a.slot_value = Some("125 minutes".into());
        let s = activity_side(Member::Activity(Kind::Meeting, 0), Kind::Meeting, &a, 1);
        assert_eq!(s.value.as_deref(), Some("125 m"), "clipped to five characters");
        a.slot_value = None;
        assert!(!activity_side(Member::Activity(Kind::Bluetooth, 0), Kind::Bluetooth, &a, 1).wide());
    }

    #[test]
    fn agents_fold_with_a_badge_and_open_the_dev_page() {
        let mut a = act(9);
        a.click = Some("rex-focus:1".into());
        a.arrival = true;
        let s = activity_side(Member::Agents, Kind::Agent, &a, 3);
        assert_eq!(s.badge, Some(3));
        assert_eq!(s.page, Some(Page::Dev));
        assert_eq!(s.click.as_deref(), Some("rex-focus:1"));
        assert!(s.arrival);
        assert_eq!(activity_side(Member::Agents, Kind::Agent, &a, 1).badge, None);
    }

    #[test]
    fn sides_resolve_each_member_and_drop_a_gone_entry() {
        let t = TimerNow { remaining: 60.0, total: 60.0, running: false, text: "1:00".into() };
        let entry = |id: u64| (id == 4).then(|| (Kind::Download, act(4)));
        assert!(side(occ(Member::Media, Slot::Media), MEDIA, None, entry).is_some_and(|s| s.is_media()));
        assert!(side(occ(Member::Timer, Slot::Timer), MEDIA, None, entry).is_none(), "no timer state");
        assert_eq!(side(occ(Member::Timer, Slot::Timer), MEDIA, Some(&t), entry).map(|s| s.member), Some(Member::Timer));
        let dl = Member::Activity(Kind::Download, 0);
        assert_eq!(side(occ(dl, Slot::Activity(4)), MEDIA, None, entry).and_then(|s| s.id), Some(4));
        assert!(side(occ(dl, Slot::Activity(5)), MEDIA, None, entry).is_none());
    }

    #[test]
    fn changes_follow_the_members() {
        let m = media_side(MEDIA);
        let t = timer_side(&TimerNow { remaining: 1.0, total: 2.0, running: true, text: "0:01".into() });
        assert_eq!(change(None, Some(&m)), Change::In);
        assert_eq!(change(Some(&m), None), Change::Out);
        assert_eq!(change(Some(&m), Some(&t)), Change::Replaced);
        let paused = media_side(MediaNow { playing: false, ..MEDIA });
        assert_eq!(change(Some(&m), Some(&paused)), Change::Same, "a state change is no transition");
        let pair = Pair { leading: t, trailing: m };
        assert!(pair.any_wide() && pair.has_media());
    }
}
