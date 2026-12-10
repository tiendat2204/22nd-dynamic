//! Which activities the island shows, and where: the split island's
//! *attached* (in the island) and *detached* (the minimal bubble beside it)
//! slots, replacing the controllers' single last-wins activity slot.
//!
//! Pure and platform-free: the app feeds it media / timer state and transient
//! events with a clock in seconds (any monotonic epoch), asks [`Arbiter::shown`]
//! what to draw, and arms one one-shot timer at [`Arbiter::next_deadline`] that
//! calls [`Arbiter::expire`]. A stale timer is harmless (expire is idempotent).
//!
//! ## Ranking (Apple "two activities", adapted)
//!
//! Apple orders concurrent Live Activities by relevance and attaches the most
//! relevant one; an *alert* briefly takes over in the expanded presentation and
//! then the island settles back. Ties go to the newest (the order in which each
//! appears). We rank, highest first:
//!
//! 1. **Alert** — a system HUD (volume, brightness, keyboard backlight) or
//!    "Focus complete": takes the attached spot for its short life, then the
//!    island returns to what it showed. The HUD needs the wide pill (level
//!    bar), "Focus complete" its text, so neither is meant for the bubble —
//!    with one exception: the two alerts can coexist (a HUD pushed during
//!    "Focus complete"), and then the newest is attached and the other is
//!    the bubble (icon only, its text not shown) until one expires.
//!    Just under them, a **system notice** — output changed, mic muted,
//!    battery, network, a finished download (`Kind::Notice`) — over banners
//!    and media, one at a time.
//! 2. **Notification banner** — another app's notification: over media and
//!    the timer, under a HUD (a HUD pushed during a banner takes the island
//!    and the banner waits in the bubble until the HUD ends). The app sets
//!    its life ([`Arbiter::push_for`]) and may stretch or cut it while it
//!    shows ([`Arbiter::set_deadline`]: hovered, or queued banners waiting).
//! 3. **Playing media.**
//! 4. **A running focus timer.**
//! 5. **Paused media** (still present, but the counting timer is more relevant),
//!    tied with a **running download** (`Kind::Download`; pushed, so it wins)
//!    and the **next meeting's countdown** (`Kind::Meeting`).
//! 6. **Transient** — charging, Bluetooth / AirPods: with anything ongoing it
//!    becomes the bubble; alone it is attached.
//!
//! Within a rank the newest wins. The top entry is attached, the second
//! detached; anything below stays alive (until it expires) but hidden, so a
//! transient covered by a HUD comes back to the bubble when the HUD ends.
//!
//! **Developer** activities (`Kind::DevRunning`, `Kind::DevStatus`) are low
//! priority: they rank as a running download, so playing media or the timer
//! keeps the island and they sit in the bubble. `DevStatus` takes *keyed*
//! slots ([`Arbiter::push_keyed_for`]): one live entry per Rex block or per
//! finished command, so several coexist.
//!
//! **AI agents** (`Kind::Agent*`) take keyed slots too: one live entry per
//! agent session. A permission request (`AgentAsk`) ranks just under the
//! alerts (over system notices); "waiting for you" (`AgentWaiting`) ranks as
//! a banner; a working session (`Agent`) as a running download; "done" /
//! "error" (`AgentDone`) as a transient (the completion bubble beside media).
//!
//! Like today, each push gets a fresh id (a repeated identical HUD is re-shown)
//! and a push of the same *slot* replaces the previous one (all HUD kinds share
//! one slot; key repeat updates it in place). [`Push::arrival`] is true when
//! the slot was empty or held another kind — the cue for the attention bounce,
//! which level ticks must not re-fire.

/// Seconds a transient activity (charging, Bluetooth) stays (both apps today).
pub const ACTIVITY_SECS: f64 = 2.2;
/// Seconds a HUD (volume, brightness, keyboard backlight) stays.
pub const HUD_SECS: f64 = 1.4;
/// Seconds the "Focus complete" alert stays.
pub const FOCUS_DONE_SECS: f64 = 3.0;
/// Default seconds a notification banner stays (the app passes the user's setting).
pub const NOTIFICATION_SECS: f64 = 5.0;
/// Seconds a system notice (output changed, mic muted, battery, network) stays.
pub const NOTICE_SECS: f64 = 3.5;
/// A running download stays this long after its last progress (a stalled one goes).
pub const DOWNLOAD_SECS: f64 = 30.0;
/// A meeting countdown entry's default life; the apps re-push it at every
/// change (`calendar::View::next_change`) with the time to that change.
pub const MEETING_SECS: f64 = 60.0;

/// The Rex "commands running" pill stays this long without news (re-pushed
/// on every change, removed when nothing runs).
pub const DEV_RUNNING_SECS: f64 = 3600.0;
/// A Rex block waiting for the user ("waiting for you") stays this long.
pub const DEV_WAITING_SECS: f64 = 45.0;
/// A finished / failed command or Rex block ("done", "error") stays this long.
pub const DEV_DONE_SECS: f64 = 6.0;

/// A working agent session stays this long after its last hook event (a
/// crashed session goes).
pub const AGENT_WORKING_SECS: f64 = 600.0;
/// "Waiting for you" (an idle prompt, a question) stays this long.
pub const AGENT_WAITING_SECS: f64 = 45.0;
/// The completion bubble ("done", "error", a script's message).
pub const AGENT_DONE_SECS: f64 = 4.0;
/// A permission request's default life (the app passes the user's timeout).
pub const AGENT_ASK_SECS: f64 = 60.0;

/// A one-shot timer may fire this early (seconds) and still expire its entry.
pub const EXPIRE_SLACK: f64 = 0.005;

/// What a pushed activity is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Volume,
    Brightness,
    KeyboardBacklight,
    Charging,
    Bluetooth,
    FocusDone,
    /// Caps / Num Lock turned on or off: a HUD (shares the HUD slot).
    LockKey,
    /// A removable (USB) device plugged in or removed: a transient.
    Device,
    /// A notification banner (Windows toasts, social-tab messages).
    Notification,
    /// A system notice (`Event::Notice`, a finished download): under a HUD,
    /// over banners and media; one at a time.
    Notice,
    /// A download in progress: ongoing, under playing media and the timer,
    /// over paused media and transients.
    Download,
    /// The next meeting's countdown (`dyn_core::calendar`): ongoing and low,
    /// like a download — media wins the island, the meeting takes the bubble.
    Meeting,
    /// Developer: commands running in Rex (one aggregated pill, a count).
    /// Ranks as a running download.
    DevRunning,
    /// Developer: a Rex block waits for the user, finished or failed, or a
    /// long command finished (keyed: one per block / command). Ranks as a
    /// running download.
    DevStatus,
    /// An AI-agent session at work (keyed per session): ranks as a download.
    Agent,
    /// An agent session waits for the user (no buttons): ranks as a banner.
    AgentWaiting,
    /// An agent asks for a tool permission (Allow / Deny): just under the
    /// alerts, over everything else.
    AgentAsk,
    /// An agent session finished or failed, or a script's message: the
    /// brief completion bubble (ranks as a transient).
    AgentDone,
}

/// Replacement slot: a push replaces the live entry of the same slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotKey {
    Hud,
    Charging,
    Bluetooth,
    FocusDone,
    Device,
    Notification,
    Notice,
    Download,
    Meeting,
    DevRunning,
    /// One per Rex block / finished command (its key).
    Dev(u64),
    /// One per agent session (its key).
    Agent(u64),
}

impl Kind {
    /// How long this kind stays by default.
    pub fn secs(self) -> f64 {
        match self {
            Kind::Volume | Kind::Brightness | Kind::KeyboardBacklight | Kind::LockKey => HUD_SECS,
            Kind::Charging | Kind::Bluetooth | Kind::Device => ACTIVITY_SECS,
            Kind::FocusDone => FOCUS_DONE_SECS,
            Kind::Notification => NOTIFICATION_SECS,
            Kind::Notice => NOTICE_SECS,
            Kind::Download => DOWNLOAD_SECS,
            Kind::Meeting => MEETING_SECS,
            Kind::DevRunning => DEV_RUNNING_SECS,
            Kind::DevStatus => DEV_DONE_SECS,
            Kind::Agent => AGENT_WORKING_SECS,
            Kind::AgentWaiting => AGENT_WAITING_SECS,
            Kind::AgentAsk => AGENT_ASK_SECS,
            Kind::AgentDone => AGENT_DONE_SECS,
        }
    }

    /// An AI-agent kind (keyed per session).
    pub fn is_agent(self) -> bool {
        matches!(self, Kind::Agent | Kind::AgentWaiting | Kind::AgentAsk | Kind::AgentDone)
    }

    /// The run in this slot is over (done, or waiting for the user): the
    /// next push of the slot starts a new one ([`Entry::since`]).
    pub fn ends_run(self) -> bool {
        matches!(self, Kind::AgentDone | Kind::AgentWaiting)
    }

    /// A keyed kind ([`Arbiter::push_keyed_for`]): one slot per key.
    pub fn is_keyed(self) -> bool {
        matches!(self, Kind::DevStatus) || self.is_agent()
    }

    /// An alert takes the attached spot over everything else.
    pub fn is_alert(self) -> bool {
        !matches!(self, Kind::Charging | Kind::Bluetooth | Kind::Device | Kind::Notification | Kind::Notice | Kind::Download | Kind::Meeting)
            && !matches!(self, Kind::DevRunning | Kind::DevStatus)
            && !self.is_agent()
    }

    fn slot(self, key: u64) -> SlotKey {
        match self {
            Kind::Volume | Kind::Brightness | Kind::KeyboardBacklight | Kind::LockKey => SlotKey::Hud,
            Kind::Charging => SlotKey::Charging,
            Kind::Bluetooth => SlotKey::Bluetooth,
            Kind::FocusDone => SlotKey::FocusDone,
            Kind::Device => SlotKey::Device,
            Kind::Notification => SlotKey::Notification,
            Kind::Notice => SlotKey::Notice,
            Kind::Download => SlotKey::Download,
            Kind::Meeting => SlotKey::Meeting,
            Kind::DevRunning => SlotKey::DevRunning,
            Kind::DevStatus => SlotKey::Dev(key),
            Kind::Agent | Kind::AgentWaiting | Kind::AgentAsk | Kind::AgentDone => SlotKey::Agent(key),
        }
    }

    fn rank(self) -> u8 {
        match self {
            _ if self.is_alert() => RANK_ALERT,
            Kind::AgentAsk => RANK_ASK,
            Kind::Notice => RANK_NOTICE,
            Kind::Notification | Kind::AgentWaiting => RANK_BANNER,
            Kind::Download | Kind::DevRunning | Kind::DevStatus | Kind::Agent => RANK_DOWNLOAD,
            Kind::Meeting => RANK_MEETING,
            _ => RANK_TRANSIENT,
        }
    }
}

const RANK_ALERT: u8 = 8;
/// An agent's permission request: under a HUD, over everything else.
const RANK_ASK: u8 = 7;
const RANK_NOTICE: u8 = 6;
const RANK_BANNER: u8 = 5;
const RANK_PLAYING: u8 = 4;
const RANK_TIMER: u8 = 3;
const RANK_PAUSED: u8 = 2;
/// Same rank as paused media; the download (pushed, newer) wins the tie.
const RANK_DOWNLOAD: u8 = 2;
/// A meeting's countdown: with paused media and downloads (newest wins).
const RANK_MEETING: u8 = 2;
const RANK_TRANSIENT: u8 = 1;

/// Media as far as the arbiter cares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Media {
    #[default]
    None,
    Paused,
    Playing,
}

/// One live transient / alert activity.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry<T> {
    pub kind: Kind,
    /// Fresh per push.
    pub id: u64,
    pub payload: T,
    /// Slot key ([`Arbiter::push_keyed_for`]; 0 for unkeyed kinds).
    pub key: u64,
    /// Clock time (seconds) the entry disappears.
    pub deadline: f64,
    /// Clock time (seconds) this run began: a push that replaces a live
    /// entry of its slot keeps that entry's start (an agent session's next
    /// hook event, Rex running's next count), unless the replaced entry
    /// ended the run ([`Kind::ends_run`]). Side by side shows it as the
    /// elapsed minutes (`crate::pair::started`).
    pub since: f64,
    /// Push order, for "newest wins" within a rank.
    seq: u64,
}

/// What a slot of the island shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Media,
    Timer,
    /// A pushed activity, by [`Entry::id`].
    Activity(u64),
}

/// The arbiter's answer: attached to the island and detached in the bubble.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub attached: Option<Slot>,
    pub detached: Option<Slot>,
}

/// Result of [`Arbiter::push`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Push {
    pub id: u64,
    /// New arrival (empty slot or a different kind), not a level tick.
    pub arrival: bool,
}

/// Primary / secondary activity arbiter (see the module doc).
#[derive(Clone, Debug)]
pub struct Arbiter<T> {
    media: Media,
    timer: bool,
    entries: Vec<Entry<T>>,
    seq: u64,
}

impl<T> Default for Arbiter<T> {
    fn default() -> Self {
        Arbiter { media: Media::None, timer: false, entries: Vec::new(), seq: 0 }
    }
}

impl<T> Arbiter<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_media(&mut self, media: Media) {
        self.media = media;
    }

    pub fn media(&self) -> Media {
        self.media
    }

    /// A focus timer is running (counting or paused mid-session). Either way
    /// it ranks above paused media (ruling: the session is the live thing).
    pub fn set_timer(&mut self, running: bool) {
        self.timer = running;
    }

    pub fn timer(&self) -> bool {
        self.timer
    }

    /// Push an activity at `now` for its kind's default duration.
    pub fn push(&mut self, kind: Kind, payload: T, now: f64) -> Push {
        self.push_for(kind, payload, now, kind.secs())
    }

    /// Push an activity at `now` that stays `secs` seconds.
    pub fn push_for(&mut self, kind: Kind, payload: T, now: f64, secs: f64) -> Push {
        self.push_keyed_for(kind, 0, payload, now, secs)
    }

    /// [`Arbiter::push_for`] into the slot `key` of a keyed kind
    /// ([`Kind::is_keyed`]): it replaces only that key's live entry, so
    /// several coexist. Unkeyed kinds ignore `key`.
    pub fn push_keyed_for(&mut self, kind: Kind, key: u64, payload: T, now: f64, secs: f64) -> Push {
        let key = if kind.is_keyed() { key } else { 0 };
        let slot = kind.slot(key);
        self.seq += 1;
        let id = self.seq;
        let mut entry = Entry { kind, id, payload, key, deadline: now + secs.max(0.0), since: now, seq: self.seq };
        let arrival = match self.entries.iter().position(|e| e.kind.slot(e.key) == slot && e.deadline > now) {
            Some(i) => {
                let old = &self.entries[i];
                let same = old.kind == kind;
                if !old.kind.ends_run() {
                    entry.since = old.since;
                }
                self.entries[i] = entry;
                !same
            }
            None => {
                self.entries.retain(|e| e.kind.slot(e.key) != slot);
                self.entries.push(entry);
                true
            }
        };
        Push { id, arrival }
    }

    /// Drop every entry due at `now` (within [`EXPIRE_SLACK`], so a one-shot
    /// timer firing a little early still clears it). Returns whether anything
    /// was removed. After **every** call, re-arm the one-shot at
    /// [`Arbiter::next_deadline`] (if any): a timer that fired too early for an
    /// entry, or for an entry pushed since, must not be the last one armed.
    pub fn expire(&mut self, now: f64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.deadline > now + EXPIRE_SLACK);
        self.entries.len() != before
    }

    /// When the next entry expires (arm one one-shot timer for it).
    pub fn next_deadline(&self) -> Option<f64> {
        self.entries.iter().map(|e| e.deadline).min_by(f64::total_cmp)
    }

    /// Move a live entry's deadline (hold a hovered banner, cut one short for
    /// the next). Re-arm the one-shot after it. Returns whether it was live.
    pub fn set_deadline(&mut self, id: u64, deadline: f64) -> bool {
        match self.entries.iter_mut().find(|e| e.id == id) {
            Some(e) => {
                e.deadline = deadline;
                true
            }
            None => false,
        }
    }

    /// Remove an entry early (e.g. dismissed). Returns whether it was live.
    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() != before
    }

    /// Replace a live entry's payload in place: same id, recency and
    /// deadline (a running command's output update must not jump ahead of
    /// what arrived since). Returns whether it was live.
    pub fn update_payload(&mut self, id: u64, payload: T) -> bool {
        match self.entries.iter_mut().find(|e| e.id == id) {
            Some(e) => {
                e.payload = payload;
                true
            }
            None => false,
        }
    }

    /// The live entry with this id.
    pub fn get(&self, id: u64) -> Option<&Entry<T>> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// The live agent entry of session `key`, if any.
    pub fn agent_entry(&self, key: u64) -> Option<&Entry<T>> {
        self.entries.iter().find(|e| e.kind.is_agent() && e.key == key)
    }

    /// Live entries in push order.
    pub fn entries(&self) -> &[Entry<T>] {
        &self.entries
    }

    /// What the island shows now: the best-ranked candidate attached, the
    /// second detached (call [`Arbiter::expire`] first so due entries are gone).
    pub fn shown(&self) -> Shown {
        let mut it = self.ranked().into_iter().map(|(_, s)| s);
        Shown { attached: it.next(), detached: it.next() }
    }

    /// Every candidate with its rank, best first (rank, then newest):
    /// [`Arbiter::shown`] is its first two; `crate::pair` reads the rest.
    pub fn ranked(&self) -> Vec<(u8, Slot)> {
        // (rank, recency, slot); ongoing sources rank below every push of their rank.
        let mut c: Vec<(u8, u64, Slot)> = self.entries.iter().map(|e| (e.kind.rank(), e.seq, Slot::Activity(e.id))).collect();
        match self.media {
            Media::Playing => c.push((RANK_PLAYING, 0, Slot::Media)),
            Media::Paused => c.push((RANK_PAUSED, 0, Slot::Media)),
            Media::None => {}
        }
        if self.timer {
            c.push((RANK_TIMER, 0, Slot::Timer));
        }
        c.sort_by_key(|a| std::cmp::Reverse((a.0, a.1)));
        c.into_iter().map(|(r, _, s)| (r, s)).collect()
    }

    /// The attached slot holds a pushed activity (the island is in its
    /// activity presentation).
    pub fn attached_activity(&self) -> Option<&Entry<T>> {
        match self.shown().attached {
            Some(Slot::Activity(id)) => self.get(id),
            _ => None,
        }
    }

    /// The detached bubble holds a pushed activity.
    pub fn detached_activity(&self) -> Option<&Entry<T>> {
        match self.shown().detached {
            Some(Slot::Activity(id)) => self.get(id),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type A = Arbiter<&'static str>;

    fn shown(a: Option<Slot>, d: Option<Slot>) -> Shown {
        Shown { attached: a, detached: d }
    }

    #[test]
    fn empty_shows_nothing() {
        let a = A::new();
        assert_eq!(a.shown(), Shown::default());
        assert_eq!(a.next_deadline(), None);
    }

    #[test]
    fn media_alone_is_attached() {
        let mut a = A::new();
        a.set_media(Media::Playing);
        assert_eq!(a.shown(), shown(Some(Slot::Media), None));
        a.set_media(Media::Paused);
        assert_eq!(a.shown(), shown(Some(Slot::Media), None));
    }

    #[test]
    fn transient_alone_is_attached_like_today() {
        let mut a = A::new();
        let p = a.push(Kind::Charging, "85%", 0.0);
        assert!(p.arrival);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(p.id)), None));
        assert_eq!(a.attached_activity().unwrap().payload, "85%");
    }

    #[test]
    fn playing_media_keeps_the_island_and_the_transient_goes_to_the_bubble() {
        let mut a = A::new();
        a.set_media(Media::Playing);
        let c = a.push(Kind::Charging, "85%", 0.0);
        assert_eq!(a.shown(), shown(Some(Slot::Media), Some(Slot::Activity(c.id))));
        assert_eq!(a.detached_activity().unwrap().kind, Kind::Charging);
        let b = a.push(Kind::Bluetooth, "AirPods", 0.5);
        // Newest transient takes the bubble; the older one is hidden, alive.
        assert_eq!(a.shown(), shown(Some(Slot::Media), Some(Slot::Activity(b.id))));
        assert!(a.get(c.id).is_some());
    }

    #[test]
    fn hud_takes_the_island_then_returns() {
        let mut a = A::new();
        a.set_media(Media::Playing);
        let h = a.push(Kind::Volume, "62", 0.0);
        // Alert attached, media art in the bubble (today's HUD + bubble look).
        assert_eq!(a.shown(), shown(Some(Slot::Activity(h.id)), Some(Slot::Media)));
        assert_eq!(a.next_deadline(), Some(HUD_SECS));
        assert!(!a.expire(HUD_SECS - 0.01));
        assert!(a.expire(HUD_SECS));
        assert_eq!(a.shown(), shown(Some(Slot::Media), None));
        assert!(!a.expire(10.0), "expire is idempotent");
    }

    #[test]
    fn transient_covered_by_a_hud_comes_back_to_the_bubble() {
        let mut a = A::new();
        a.set_media(Media::Playing);
        let c = a.push(Kind::Charging, "85%", 0.0);
        let h = a.push(Kind::Volume, "62", 0.1);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(h.id)), Some(Slot::Media)));
        assert_eq!(a.next_deadline(), Some(0.1 + HUD_SECS));
        a.expire(0.1 + HUD_SECS);
        assert_eq!(a.shown(), shown(Some(Slot::Media), Some(Slot::Activity(c.id))));
        a.expire(ACTIVITY_SECS);
        assert_eq!(a.shown(), shown(Some(Slot::Media), None));
    }

    #[test]
    fn two_transients_newest_attached_older_in_the_bubble() {
        let mut a = A::new();
        let c = a.push(Kind::Charging, "85%", 0.0);
        let b = a.push(Kind::Bluetooth, "AirPods", 1.0);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(b.id)), Some(Slot::Activity(c.id))));
        // Charging expires first; AirPods stays alone.
        a.expire(ACTIVITY_SECS);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(b.id)), None));
    }

    #[test]
    fn hud_over_two_transients_hides_the_older() {
        let mut a = A::new();
        let c = a.push(Kind::Charging, "85%", 0.0);
        let b = a.push(Kind::Bluetooth, "AirPods", 0.1);
        let h = a.push(Kind::Brightness, "50", 0.2);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(h.id)), Some(Slot::Activity(b.id))));
        assert!(a.get(c.id).is_some());
    }

    #[test]
    fn timer_ranks_between_playing_and_paused_media() {
        let mut a = A::new();
        a.set_timer(true);
        assert_eq!(a.shown(), shown(Some(Slot::Timer), None));
        a.set_media(Media::Playing);
        assert_eq!(a.shown(), shown(Some(Slot::Media), Some(Slot::Timer)));
        a.set_media(Media::Paused);
        assert_eq!(a.shown(), shown(Some(Slot::Timer), Some(Slot::Media)));
        // A transient with media + timer is hidden behind both…
        let c = a.push(Kind::Charging, "85%", 0.0);
        assert_eq!(a.shown(), shown(Some(Slot::Timer), Some(Slot::Media)));
        // …and takes the bubble once one of them goes.
        a.set_media(Media::None);
        assert_eq!(a.shown(), shown(Some(Slot::Timer), Some(Slot::Activity(c.id))));
    }

    #[test]
    fn focus_done_is_an_alert() {
        let mut a = A::new();
        a.set_media(Media::Playing);
        let f = a.push(Kind::FocusDone, "Focus complete", 0.0);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(f.id)), Some(Slot::Media)));
        assert_eq!(a.next_deadline(), Some(FOCUS_DONE_SECS));
    }

    #[test]
    fn newest_alert_wins() {
        let mut a = A::new();
        let f = a.push(Kind::FocusDone, "done", 0.0);
        let h = a.push(Kind::Volume, "10", 0.5);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(h.id)), Some(Slot::Activity(f.id))));
    }

    #[test]
    fn hud_ticks_replace_in_place_and_only_arrivals_bounce() {
        let mut a = A::new();
        let p1 = a.push(Kind::Volume, "50", 0.0);
        let p2 = a.push(Kind::Volume, "56", 0.3);
        assert!(p1.arrival);
        assert!(!p2.arrival, "a level tick is not an arrival");
        assert_ne!(p1.id, p2.id, "fresh id per event, like today");
        assert_eq!(a.entries().len(), 1);
        // The tick extends the life.
        assert_eq!(a.next_deadline(), Some(0.3 + HUD_SECS));
        // Volume → brightness shares the HUD slot but is a kind change.
        let p3 = a.push(Kind::Brightness, "40", 0.4);
        assert!(p3.arrival);
        assert_eq!(a.entries().len(), 1);
        assert_eq!(a.shown().attached, Some(Slot::Activity(p3.id)));
        // After it expired, the same kind arrives anew.
        a.expire(10.0);
        assert!(a.push(Kind::Brightness, "40", 10.0).arrival);
    }

    #[test]
    fn same_kind_after_expiry_but_before_expire_call_is_an_arrival() {
        let mut a = A::new();
        a.push(Kind::Charging, "a", 0.0);
        // The one-shot hasn't fired yet, but the old entry is past its deadline.
        let p = a.push(Kind::Charging, "b", ACTIVITY_SECS + 1.0);
        assert!(p.arrival);
        assert_eq!(a.entries().len(), 1);
    }

    #[test]
    fn push_for_custom_duration_and_remove() {
        let mut a = A::new();
        let p = a.push_for(Kind::Bluetooth, "x", 1.0, 5.0);
        assert_eq!(a.next_deadline(), Some(6.0));
        assert!(a.remove(p.id));
        assert!(!a.remove(p.id));
        assert_eq!(a.shown(), Shown::default());
        // Negative durations clamp to "due now".
        a.push_for(Kind::Bluetooth, "y", 2.0, -1.0);
        assert!(a.expire(2.0));
    }

    #[test]
    fn an_early_timer_still_expires() {
        let mut a = A::new();
        a.push(Kind::Volume, "v", 0.0);
        assert!(a.expire(HUD_SECS - 0.004));
        a.push(Kind::Volume, "v", 10.0);
        assert!(!a.expire(10.0 + HUD_SECS - 0.02), "too early: keep it, re-arm");
        assert_eq!(a.next_deadline(), Some(10.0 + HUD_SECS));
    }

    #[test]
    fn same_rank_same_time_is_deterministic() {
        for _ in 0..3 {
            let mut a = A::new();
            let c = a.push(Kind::Charging, "c", 1.0);
            let b = a.push(Kind::Bluetooth, "b", 1.0);
            // Push order breaks the tie: the later push is newer.
            assert_eq!(a.shown(), shown(Some(Slot::Activity(b.id)), Some(Slot::Activity(c.id))));
            let mut a = A::new();
            let b = a.push(Kind::Bluetooth, "b", 1.0);
            let c = a.push(Kind::Charging, "c", 1.0);
            assert_eq!(a.shown(), shown(Some(Slot::Activity(c.id)), Some(Slot::Activity(b.id))));
        }
    }

    #[test]
    fn next_deadline_is_the_earliest() {
        let mut a = A::new();
        a.push(Kind::Charging, "c", 0.0);
        a.push(Kind::Volume, "v", 0.0);
        assert_eq!(a.next_deadline(), Some(HUD_SECS));
    }

    #[test]
    fn banner_ranks_over_media_and_timer_under_a_hud() {
        let mut a = A::new();
        a.set_media(Media::Playing);
        a.set_timer(true);
        let n = a.push_for(Kind::Notification, "msg", 0.0, 5.0);
        assert!(n.arrival);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(n.id)), Some(Slot::Media)));
        let h = a.push(Kind::Volume, "62", 1.0);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(h.id)), Some(Slot::Activity(n.id))));
        a.expire(1.0 + HUD_SECS);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(n.id)), Some(Slot::Media)));
        // A transient waits under the banner.
        let c = a.push(Kind::Charging, "85%", 2.0);
        assert_eq!(a.shown().attached, Some(Slot::Activity(n.id)));
        a.expire(5.0);
        assert_eq!(a.shown(), shown(Some(Slot::Media), Some(Slot::Timer)));
        assert!(a.get(c.id).is_none(), "the charge expired meanwhile");
    }

    #[test]
    fn a_new_banner_replaces_the_shown_one_without_a_bounce() {
        let mut a = A::new();
        let p1 = a.push_for(Kind::Notification, "a", 0.0, 5.0);
        let p2 = a.push_for(Kind::Notification, "b", 1.0, 5.0);
        assert!(p1.arrival && !p2.arrival);
        assert_eq!(a.entries().len(), 1);
        assert_eq!(a.attached_activity().unwrap().payload, "b");
        assert_eq!(Kind::Notification.secs(), NOTIFICATION_SECS);
        assert!(!Kind::Notification.is_alert());
    }

    #[test]
    fn set_deadline_moves_a_live_entry() {
        let mut a = A::new();
        let n = a.push_for(Kind::Notification, "a", 0.0, 5.0);
        assert!(a.set_deadline(n.id, 9.0));
        assert_eq!(a.next_deadline(), Some(9.0));
        assert!(!a.expire(5.0));
        assert!(a.set_deadline(n.id, 6.0));
        assert!(a.expire(6.0));
        assert!(!a.set_deadline(n.id, 7.0), "gone");
    }

    #[test]
    fn durations_match_the_apps() {
        assert_eq!((ACTIVITY_SECS, HUD_SECS, FOCUS_DONE_SECS), (2.2, 1.4, 3.0));
        assert_eq!(Kind::Volume.secs(), HUD_SECS);
        assert_eq!(Kind::KeyboardBacklight.secs(), HUD_SECS);
        assert_eq!(Kind::Charging.secs(), ACTIVITY_SECS);
        assert_eq!(Kind::Bluetooth.secs(), ACTIVITY_SECS);
        assert_eq!(Kind::FocusDone.secs(), FOCUS_DONE_SECS);
        assert!(Kind::Volume.is_alert() && Kind::FocusDone.is_alert());
        assert!(!Kind::Charging.is_alert() && !Kind::Bluetooth.is_alert());
        assert_eq!((Kind::LockKey.secs(), Kind::Device.secs()), (HUD_SECS, ACTIVITY_SECS));
        assert!(Kind::LockKey.is_alert() && !Kind::Device.is_alert());
    }

    #[test]
    fn a_lock_key_replaces_the_hud_and_a_device_keeps_its_own_slot() {
        let mut a: Arbiter<&str> = Arbiter::new();
        a.push(Kind::Volume, "vol", 0.0);
        let caps = a.push(Kind::LockKey, "caps", 0.1);
        assert!(caps.arrival, "another kind in the HUD slot");
        assert_eq!(a.entries().len(), 1, "the lock key took the volume HUD's slot");
        let usb = a.push(Kind::Device, "usb", 0.2);
        let bt = a.push(Kind::Bluetooth, "airpods", 0.3);
        assert_eq!(a.entries().len(), 3, "device and Bluetooth do not replace each other");
        // The lock key is an alert: attached over the newer transients.
        assert_eq!(a.attached_activity().unwrap().id, caps.id);
        a.expire(0.1 + HUD_SECS);
        assert_eq!(a.attached_activity().unwrap().id, bt.id, "newest transient");
        assert_eq!(a.detached_activity().unwrap().id, usb.id);
    }

    #[test]
    fn a_system_notice_ranks_under_a_hud_over_banners_and_media() {
        let mut a = A::new();
        a.set_media(Media::Playing);
        let b = a.push(Kind::Notification, "msg", 0.0);
        let n = a.push(Kind::Notice, "Mic muted", 0.1);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(n.id)), Some(Slot::Activity(b.id))));
        let h = a.push(Kind::Volume, "62", 0.2);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(h.id)), Some(Slot::Activity(n.id))));
        assert_eq!(Kind::Notice.secs(), NOTICE_SECS);
        // One notice at a time: the next replaces it.
        let n2 = a.push(Kind::Notice, "Offline", 0.3);
        assert!(a.get(n.id).is_none() && a.get(n2.id).is_some());
    }

    #[test]
    fn a_download_runs_under_playing_media_and_the_timer_over_paused_media() {
        let mut a = A::new();
        let d = a.push(Kind::Download, "report.pdf", 0.0);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(d.id)), None));
        a.set_media(Media::Paused);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(d.id)), Some(Slot::Media)));
        let c = a.push(Kind::Charging, "85%", 0.1);
        assert_eq!(a.shown().attached, Some(Slot::Activity(d.id)), "a transient doesn't cover it");
        assert!(a.get(c.id).is_some());
        a.set_media(Media::Playing);
        assert_eq!(a.shown(), shown(Some(Slot::Media), Some(Slot::Activity(d.id))));
        a.set_media(Media::None);
        a.set_timer(true);
        assert_eq!(a.shown(), shown(Some(Slot::Timer), Some(Slot::Activity(d.id))));
        // Progress ticks update in place (no new arrival).
        assert!(!a.push(Kind::Download, "report.pdf 40%", 0.5).arrival);
    }

    #[test]
    fn a_meeting_countdown_is_low_media_wins_it_takes_the_bubble() {
        let mut a = A::new();
        let m = a.push_for(Kind::Meeting, "Standup · in 5 min", 0.0, 60.0);
        assert!(m.arrival);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(m.id)), None));
        a.set_media(Media::Playing);
        assert_eq!(a.shown(), shown(Some(Slot::Media), Some(Slot::Activity(m.id))));
        // Its own card (a banner-rank notice) goes over the media.
        let card = a.push(Kind::Notification, "Standup", 1.0);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(card.id)), Some(Slot::Media)));
        a.remove(card.id);
        // A minute tick updates in place: no bounce.
        let tick = a.push_for(Kind::Meeting, "Standup · in 4 min", 2.0, 60.0);
        assert!(!tick.arrival && a.get(m.id).is_none());
        assert!(!Kind::Meeting.is_alert());
        // A HUD covers it; a download keeps its own slot.
        let d = a.push(Kind::Download, "x.zip", 3.0);
        assert!(a.get(d.id).is_some() && a.get(tick.id).is_some());
    }

    #[test]
    fn developer_kinds_are_low_priority_and_keyed() {
        let mut a = A::new();
        a.set_media(Media::Playing);
        let run = a.push(Kind::DevRunning, "2", 0.0);
        // Playing media keeps the island; the Rex pill is the bubble.
        assert_eq!(a.shown(), shown(Some(Slot::Media), Some(Slot::Activity(run.id))));
        // Two blocks finish: two keyed entries live side by side.
        let b1 = a.push_keyed_for(Kind::DevStatus, 11, "build done", 1.0, DEV_DONE_SECS);
        let b2 = a.push_keyed_for(Kind::DevStatus, 22, "test failed", 1.5, DEV_DONE_SECS);
        assert!(b1.arrival && b2.arrival);
        assert!(a.get(b1.id).is_some() && a.get(b2.id).is_some());
        assert_eq!(a.shown(), shown(Some(Slot::Media), Some(Slot::Activity(b2.id))));
        // The same key replaces in place (no new arrival).
        let b1b = a.push_keyed_for(Kind::DevStatus, 11, "build done again", 2.0, DEV_DONE_SECS);
        assert!(!b1b.arrival);
        assert!(a.get(b1.id).is_none());
        assert_eq!(a.entries().iter().filter(|e| e.kind == Kind::DevStatus).count(), 2);
        // Alone, it takes the island.
        a.set_media(Media::None);
        assert_eq!(a.shown().attached, Some(Slot::Activity(b1b.id)));
        // A HUD, a banner or the timer outrank it.
        a.set_timer(true);
        assert_eq!(a.shown().attached, Some(Slot::Timer));
        let n = a.push(Kind::Notification, "msg", 3.0);
        assert_eq!(a.shown().attached, Some(Slot::Activity(n.id)));
        assert!(!Kind::DevRunning.is_alert() && !Kind::DevStatus.is_alert());
        assert!(Kind::DevStatus.is_keyed() && !Kind::DevRunning.is_keyed() && !Kind::Notification.is_keyed());
    }

    #[test]
    fn unkeyed_kinds_ignore_the_key() {
        let mut a = A::new();
        let x = a.push_keyed_for(Kind::Charging, 1, "a", 0.0, 2.0);
        let y = a.push_keyed_for(Kind::Charging, 2, "b", 0.1, 2.0);
        assert!(a.get(x.id).is_none() && a.get(y.id).is_some());
        assert_eq!(a.get(y.id).unwrap().key, 0);
    }
    #[test]
    fn agent_sessions_take_keyed_slots() {
        let mut a = A::new();
        let s1 = a.push_keyed_for(Kind::Agent, 1, "s1 working", 0.0, AGENT_WORKING_SECS);
        let s2 = a.push_keyed_for(Kind::Agent, 2, "s2 working", 0.1, AGENT_WORKING_SECS);
        assert!(s1.arrival && s2.arrival);
        assert_eq!(a.entries().len(), 2, "two sessions coexist");
        assert_eq!(a.shown(), shown(Some(Slot::Activity(s2.id)), Some(Slot::Activity(s1.id))));
        // The same session's next phase replaces its own entry only.
        let ask = a.push_keyed_for(Kind::AgentAsk, 1, "s1 asks", 0.2, 30.0);
        assert!(ask.arrival, "another kind in the slot");
        assert_eq!(a.entries().len(), 2);
        assert_eq!(a.agent_entry(1).unwrap().id, ask.id);
        assert_eq!(a.agent_entry(2).unwrap().id, s2.id);
        assert_eq!(a.shown().attached, Some(Slot::Activity(ask.id)));
        // A tick of the same kind is not an arrival.
        assert!(!a.push_keyed_for(Kind::Agent, 2, "s2 still", 0.3, AGENT_WORKING_SECS).arrival);
        assert!(a.agent_entry(3).is_none());
    }

    #[test]
    fn agent_ranks() {
        let mut a = A::new();
        a.set_media(Media::Playing);
        // Working: under playing media (the bubble).
        let w = a.push_keyed_for(Kind::Agent, 1, "w", 0.0, AGENT_WORKING_SECS);
        assert_eq!(a.shown(), shown(Some(Slot::Media), Some(Slot::Activity(w.id))));
        // Done: the brief completion bubble.
        let d = a.push_keyed_for(Kind::AgentDone, 1, "d", 0.1, AGENT_DONE_SECS);
        assert_eq!(a.shown(), shown(Some(Slot::Media), Some(Slot::Activity(d.id))));
        // Waiting: a banner, over media.
        let wt = a.push_keyed_for(Kind::AgentWaiting, 2, "wt", 0.2, AGENT_WAITING_SECS);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(wt.id)), Some(Slot::Media)));
        // A notice goes over the waiting banner, an ask over the notice…
        let n = a.push(Kind::Notice, "n", 0.3);
        assert_eq!(a.shown().attached, Some(Slot::Activity(n.id)));
        let ask = a.push_keyed_for(Kind::AgentAsk, 3, "ask", 0.4, AGENT_ASK_SECS);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(ask.id)), Some(Slot::Activity(n.id))));
        // …and a HUD over the ask, which comes back after it.
        let h = a.push(Kind::Volume, "v", 0.5);
        assert_eq!(a.shown(), shown(Some(Slot::Activity(h.id)), Some(Slot::Activity(ask.id))));
        a.expire(0.5 + HUD_SECS);
        assert_eq!(a.shown().attached, Some(Slot::Activity(ask.id)));
        for k in [Kind::Agent, Kind::AgentWaiting, Kind::AgentAsk, Kind::AgentDone] {
            assert!(k.is_agent() && !k.is_alert(), "{k:?}");
        }
        assert_eq!(
            [Kind::Agent.secs(), Kind::AgentWaiting.secs(), Kind::AgentAsk.secs(), Kind::AgentDone.secs()],
            [AGENT_WORKING_SECS, AGENT_WAITING_SECS, AGENT_ASK_SECS, AGENT_DONE_SECS]
        );
    }

    #[test]
    fn payload_updates_keep_their_place() {
        let mut a = A::new();
        let run = a.push_keyed_for(Kind::DevStatus, 1, "run", 0.0, 100.0);
        let done = a.push_keyed_for(Kind::DevStatus, 2, "done", 1.0, 10.0);
        // An update of the older entry: in place, the newer one still shows.
        assert!(a.update_payload(run.id, "run 2"));
        assert_eq!(a.shown().attached, Some(Slot::Activity(done.id)));
        assert_eq!(a.get(run.id).map(|e| (e.payload, e.deadline)), Some(("run 2", 100.0)));
        assert!(a.remove(run.id));
        assert!(!a.update_payload(run.id, "gone"));
    }

    #[test]
    fn a_run_keeps_its_start_across_re_pushes() {
        let mut a = A::new();
        let w = a.push_keyed_for(Kind::Agent, 1, "w", 10.0, AGENT_WORKING_SECS);
        assert_eq!(a.get(w.id).unwrap().since, 10.0);
        // Each hook event re-pushes the session: the run started at 10.
        let w2 = a.push_keyed_for(Kind::Agent, 1, "w2", 70.0, AGENT_WORKING_SECS);
        assert_eq!(a.get(w2.id).unwrap().since, 10.0);
        // An ask in between belongs to the same run.
        a.push_keyed_for(Kind::AgentAsk, 1, "ask", 80.0, AGENT_ASK_SECS);
        let w3 = a.push_keyed_for(Kind::Agent, 1, "w3", 90.0, AGENT_WORKING_SECS);
        assert_eq!(a.get(w3.id).unwrap().since, 10.0);
        // Another session has its own start.
        let o = a.push_keyed_for(Kind::Agent, 2, "o", 95.0, AGENT_WORKING_SECS);
        assert_eq!(a.get(o.id).unwrap().since, 95.0);
        // Done, or waiting for the user, ends the run: the next one starts over.
        a.push_keyed_for(Kind::AgentDone, 1, "d", 100.0, AGENT_DONE_SECS);
        let w4 = a.push_keyed_for(Kind::Agent, 1, "w4", 101.0, AGENT_WORKING_SECS);
        assert_eq!(a.get(w4.id).unwrap().since, 101.0);
        a.push_keyed_for(Kind::AgentWaiting, 1, "wt", 102.0, AGENT_WAITING_SECS);
        let w5 = a.push_keyed_for(Kind::Agent, 1, "w5", 103.0, AGENT_WORKING_SECS);
        assert_eq!(a.get(w5.id).unwrap().since, 103.0);
        // Rex running: re-pushed on every change, one start while it lives.
        let r = a.push(Kind::DevRunning, "1", 200.0);
        let r2 = a.push(Kind::DevRunning, "2", 260.0);
        assert_eq!((a.get(r.id), a.get(r2.id).unwrap().since), (None, 200.0));
        a.remove(r2.id);
        let r3 = a.push(Kind::DevRunning, "3", 300.0);
        assert_eq!(a.get(r3.id).unwrap().since, 300.0, "gone in between: a new run");
        // An expired entry does not lend its start.
        let r4 = a.push(Kind::DevRunning, "4", 300.0 + DEV_RUNNING_SECS + 1.0);
        assert_eq!(a.get(r4.id).unwrap().since, 300.0 + DEV_RUNNING_SECS + 1.0);
    }
}
