//! The quiet layer: what a system Focus (a macOS Focus filter, a Windows Focus
//! session) holds back, applied over the settings without writing them.
//!
//! - [`QuietLayer`]: island cards (all / important only / none), track peeks,
//!   lyrics, sounds. [`QuietLayer::OFF`] holds nothing.
//! - [`filter`]: one card kind against a layer → [`Verdict::Show`] or
//!   [`Verdict::Suppress`]. *Important* cards: an agent's permission ask, the
//!   timer done, a meeting starting now, a critical battery.
//! - [`gate`]: an incoming [`Event`] under a layer (dropped, rewritten or passed);
//!   [`allows_kind`]: an arbiter push under a layer.
//!
//! Never held: HUDs (a system control), feedback for the user's own action
//! (charger, Bluetooth, USB) and ongoing activities (media, the timer, a
//! download ring, the meeting countdown, running commands). Held cards are
//! dropped, not queued.
//!
//! The layer in force is process-wide ([`current`] / [`set_current`]): the
//! host sets it from its Focus source, the island's push paths read it.

use crate::activity::Kind;
use crate::agent::{Decision, Phase};
use crate::download::DownloadState;
use crate::notice::SysNotice;
use crate::Event;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

/// Which island cards show while the layer is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cards {
    All,
    /// Only [`Card::is_important`] cards.
    #[default]
    Important,
    None,
}

impl Cards {
    pub const ALL: [Cards; 3] = [Cards::All, Cards::Important, Cards::None];

    /// i18n key of the choice's name.
    pub fn key(self) -> &'static str {
        match self {
            Cards::All => "focus.cards.all",
            Cards::Important => "focus.cards.important",
            Cards::None => "focus.cards.none",
        }
    }

    fn code(self) -> u32 {
        match self {
            Cards::All => 0,
            Cards::Important => 1,
            Cards::None => 2,
        }
    }

    fn from_code(c: u32) -> Cards {
        match c {
            1 => Cards::Important,
            2 => Cards::None,
            _ => Cards::All,
        }
    }
}

/// What the island holds back while a Focus is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct QuietLayer {
    pub cards: Cards,
    /// "Up Next" peeks on a track change.
    pub peeks: bool,
    /// The lyric pill / row.
    pub lyrics: bool,
    /// The island's sounds (timer done).
    pub sounds: bool,
}

impl Default for QuietLayer {
    fn default() -> Self {
        QuietLayer::OFF
    }
}

impl QuietLayer {
    /// Nothing held (no Focus).
    pub const OFF: QuietLayer = QuietLayer { cards: Cards::All, peeks: true, lyrics: true, sounds: true };
    /// A Focus filter's values when it is added (and the Windows preset's default):
    /// important cards only, no peeks, lyrics on, no sounds.
    pub const FOCUS_DEFAULT: QuietLayer = QuietLayer { cards: Cards::Important, peeks: false, lyrics: true, sounds: false };

    /// Something is held.
    pub fn is_quiet(&self) -> bool {
        *self != QuietLayer::OFF
    }

    /// The layer while a system Focus is `on`: `preset` when the user lets the
    /// island follow Focus, else nothing held.
    pub fn for_focus(on: bool, follow: bool, preset: QuietLayer) -> QuietLayer {
        if on && follow {
            preset
        } else {
            QuietLayer::OFF
        }
    }

    fn pack(self) -> u32 {
        self.cards.code() | u32::from(self.peeks) << 2 | u32::from(self.lyrics) << 3 | u32::from(self.sounds) << 4
    }

    fn unpack(v: u32) -> QuietLayer {
        QuietLayer { cards: Cards::from_code(v & 3), peeks: v & 4 != 0, lyrics: v & 8 != 0, sounds: v & 16 != 0 }
    }
}

/// What would show on the island, for [`filter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Card {
    // ---- important
    /// An agent asks to use a tool (Allow / Deny): it blocks the agent.
    AgentAsk,
    /// The focus timer finished.
    TimerDone,
    /// A meeting starts now (its card with Join).
    MeetingNow,
    /// The battery reached its critical level (10 % or less).
    BatteryCritical,
    // ---- held unless cards = All
    /// A notification banner (a toast, a social tab).
    Notification,
    /// A system notice (output, mic, network, charger, quota, mixer).
    Notice,
    /// "Downloaded" (a download finished).
    DownloadDone,
    /// An agent at work, waiting (no buttons) or done.
    AgentWorking,
    AgentWaiting,
    AgentDone,
    /// A Rex block waits / finished, a long command finished, a port opened.
    DevStatus,
    /// Who just started using the camera / mic (the short pill; the dots stay).
    PrivacyCue,
    /// A process stayed hot.
    HotProcess,
    // ---- never held
    /// Volume / brightness / backlight / lock keys.
    Hud,
    /// The user's own action: charger plugged in, Bluetooth connected, USB device.
    Feedback,
    /// Media, the timer, a download ring, the meeting countdown, running commands.
    Ongoing,
}

impl Card {
    /// Shown under [`Cards::Important`].
    pub fn is_important(self) -> bool {
        matches!(self, Card::AgentAsk | Card::TimerDone | Card::MeetingNow | Card::BatteryCritical)
    }

    /// Not a card a Focus holds (shown under every layer).
    pub fn is_exempt(self) -> bool {
        matches!(self, Card::Hud | Card::Feedback | Card::Ongoing)
    }

    /// The card an arbiter push of `kind` is. [`Kind::Notice`] is decided where the
    /// notice is made ([`gate`] holds the ones a layer holds), so it maps to
    /// [`Card::Ongoing`] here.
    pub fn of_kind(kind: Kind) -> Card {
        match kind {
            Kind::Volume | Kind::Brightness | Kind::KeyboardBacklight | Kind::LockKey => Card::Hud,
            Kind::Charging | Kind::Bluetooth | Kind::Device => Card::Feedback,
            Kind::FocusDone => Card::TimerDone,
            Kind::Notification => Card::Notification,
            Kind::Notice | Kind::Download | Kind::Meeting | Kind::DevRunning => Card::Ongoing,
            Kind::DevStatus => Card::DevStatus,
            Kind::Agent => Card::AgentWorking,
            Kind::AgentWaiting => Card::AgentWaiting,
            Kind::AgentAsk => Card::AgentAsk,
            Kind::AgentDone => Card::AgentDone,
        }
    }

    /// The card a system notice is.
    pub fn of_notice(n: &SysNotice) -> Card {
        match n {
            SysNotice::BatteryLow { threshold, .. } if *threshold <= CRITICAL_BATTERY => Card::BatteryCritical,
            _ => Card::Notice,
        }
    }
}

/// A battery notice at or under this threshold (percent) is critical.
pub const CRITICAL_BATTERY: u8 = 10;

/// What a layer does with a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Show,
    Suppress,
}

/// `card` under `layer`.
pub fn filter(card: Card, layer: &QuietLayer) -> Verdict {
    let show = card.is_exempt()
        || match layer.cards {
            Cards::All => true,
            Cards::Important => card.is_important(),
            Cards::None => false,
        };
    if show {
        Verdict::Show
    } else {
        Verdict::Suppress
    }
}

/// An arbiter push of `kind` shows under `layer`.
pub fn allows_kind(kind: Kind, layer: &QuietLayer) -> bool {
    filter(Card::of_kind(kind), layer) == Verdict::Show
}

/// `card` shows under the layer in force.
pub fn allows(card: Card) -> bool {
    filter(card, &current()) == Verdict::Show
}

/// An incoming event under `layer`: `None` = dropped (a waiting agent request is
/// answered "pass", so the agent asks in its terminal), else the event to fold,
/// possibly rewritten so only its card goes (a finished download leaves the
/// ring as if cancelled). State-carrying events always pass.
pub fn gate(ev: Event, layer: &QuietLayer) -> Option<Event> {
    if !layer.is_quiet() {
        return Some(ev);
    }
    let held = |card| filter(card, layer) == Verdict::Suppress;
    match ev {
        Event::Notification(_) if held(Card::Notification) => None,
        Event::Notice(ref n) if held(Card::of_notice(n)) => None,
        Event::HotProcess(_) if held(Card::HotProcess) => None,
        Event::Download(mut d) if d.state == DownloadState::Done && held(Card::DownloadDone) => {
            d.state = DownloadState::Cancelled;
            Some(Event::Download(d))
        }
        Event::Agent(a) if a.msg.phase == Phase::Ask && held(Card::AgentAsk) => {
            if let Some(r) = a.reply {
                r.respond(Decision::Pass);
            }
            None
        }
        other => Some(other),
    }
}

// ---------------------------------------------------------------- in force

static LAYER: AtomicU32 = AtomicU32::new(0b11100); // QuietLayer::OFF packed
/// The system's Focus: 0 unknown / unsupported, 1 off, 2 on.
static SYSTEM: AtomicU8 = AtomicU8::new(0);

/// The layer in force.
pub fn current() -> QuietLayer {
    QuietLayer::unpack(LAYER.load(Ordering::Relaxed))
}

/// Put `layer` in force. Returns whether it changed.
pub fn set_current(layer: QuietLayer) -> bool {
    LAYER.swap(layer.pack(), Ordering::Relaxed) != layer.pack()
}

/// Record what the system says about Focus (`None`: it cannot say), for status lines.
pub fn set_system_focus(on: Option<bool>) {
    SYSTEM.store(on.map_or(0, |o| 1 + u8::from(o)), Ordering::Relaxed);
}

/// What the system last said about Focus.
pub fn system_focus() -> Option<bool> {
    match SYSTEM.load(Ordering::Relaxed) {
        0 => None,
        v => Some(v == 2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{AgentEvent, AgentMsg, Responder};
    use crate::download::DownloadEvent;
    use crate::{Banner, BannerTarget};
    use std::sync::{Arc, Mutex};

    const IMPORTANT: QuietLayer = QuietLayer::FOCUS_DEFAULT;
    const NONE: QuietLayer = QuietLayer { cards: Cards::None, ..QuietLayer::FOCUS_DEFAULT };

    fn banner() -> Event {
        Event::Notification(Banner {
            id: 1,
            app: "Slack".into(),
            title: "t".into(),
            body: String::new(),
            icon: None,
            accent: 0,
            badge: "S",
            unread: 0,
            target: BannerTarget::default(),
            otp: None,
            join: None,
            update: false,
        })
    }

    fn ask(answer: &Arc<Mutex<Option<Decision>>>) -> Event {
        let a = answer.clone();
        Event::Agent(AgentEvent {
            msg: AgentMsg { phase: Phase::Ask, session: "s".into(), ..Default::default() },
            reply: Some(Responder::new(move |d| *a.lock().unwrap() = Some(d))),
        })
    }

    #[test]
    fn off_shows_everything() {
        assert!(!QuietLayer::OFF.is_quiet());
        for c in [Card::Notification, Card::AgentDone, Card::DevStatus, Card::PrivacyCue, Card::AgentAsk] {
            assert_eq!(filter(c, &QuietLayer::OFF), Verdict::Show, "{c:?}");
        }
    }

    #[test]
    fn important_only_keeps_the_four_important_cards() {
        for c in [Card::AgentAsk, Card::TimerDone, Card::MeetingNow, Card::BatteryCritical] {
            assert_eq!(filter(c, &IMPORTANT), Verdict::Show, "{c:?}");
        }
        for c in [
            Card::Notification,
            Card::Notice,
            Card::DownloadDone,
            Card::AgentWorking,
            Card::AgentWaiting,
            Card::AgentDone,
            Card::DevStatus,
            Card::PrivacyCue,
            Card::HotProcess,
        ] {
            assert_eq!(filter(c, &IMPORTANT), Verdict::Suppress, "{c:?}");
        }
    }

    #[test]
    fn none_holds_every_card_but_huds_feedback_and_ongoing() {
        for c in [Card::AgentAsk, Card::TimerDone, Card::BatteryCritical, Card::Notification] {
            assert_eq!(filter(c, &NONE), Verdict::Suppress, "{c:?}");
        }
        for c in [Card::Hud, Card::Feedback, Card::Ongoing] {
            assert_eq!(filter(c, &NONE), Verdict::Show, "{c:?}");
        }
    }

    #[test]
    fn kinds_map_to_cards() {
        assert!(allows_kind(Kind::Volume, &NONE));
        assert!(allows_kind(Kind::Charging, &NONE));
        assert!(allows_kind(Kind::Download, &NONE));
        assert!(allows_kind(Kind::Meeting, &NONE));
        assert!(allows_kind(Kind::FocusDone, &IMPORTANT));
        assert!(!allows_kind(Kind::FocusDone, &NONE));
        assert!(allows_kind(Kind::AgentAsk, &IMPORTANT));
        assert!(!allows_kind(Kind::AgentDone, &IMPORTANT));
        assert!(!allows_kind(Kind::Agent, &IMPORTANT));
        assert!(!allows_kind(Kind::DevStatus, &IMPORTANT));
        assert!(allows_kind(Kind::DevRunning, &IMPORTANT));
        // Notices are decided by `gate`, where the notice is known.
        assert!(allows_kind(Kind::Notice, &NONE));
    }

    #[test]
    fn battery_at_ten_percent_is_critical() {
        assert_eq!(Card::of_notice(&SysNotice::BatteryLow { percent: 10, threshold: 10 }), Card::BatteryCritical);
        assert_eq!(Card::of_notice(&SysNotice::BatteryLow { percent: 20, threshold: 20 }), Card::Notice);
        assert_eq!(Card::of_notice(&SysNotice::MicMuted(true)), Card::Notice);
    }

    #[test]
    fn gate_drops_held_cards_and_keeps_state() {
        assert!(gate(banner(), &IMPORTANT).is_none());
        assert!(gate(banner(), &QuietLayer::OFF).is_some());
        assert!(gate(Event::Notice(SysNotice::Network { online: false }), &IMPORTANT).is_none());
        let critical = Event::Notice(SysNotice::BatteryLow { percent: 9, threshold: 10 });
        assert!(gate(critical.clone(), &IMPORTANT).is_some());
        assert!(gate(critical, &NONE).is_none());
        assert!(gate(Event::Fullscreen(true), &NONE).is_some());
        assert!(gate(Event::Privacy(Default::default()), &NONE).is_some());
    }

    #[test]
    fn a_finished_download_leaves_like_a_cancelled_one() {
        let done = DownloadEvent { name: "a.pdf".into(), progress: Some(1.0), bytes: 9, state: DownloadState::Done };
        match gate(Event::Download(done.clone()), &IMPORTANT) {
            Some(Event::Download(d)) => {
                assert_eq!(d.state, DownloadState::Cancelled);
                assert_eq!(d.name, "a.pdf");
            }
            other => panic!("{other:?}"),
        }
        let running = DownloadEvent { state: DownloadState::Progress, ..done };
        assert!(matches!(gate(Event::Download(running), &NONE), Some(Event::Download(d)) if d.state == DownloadState::Progress));
    }

    #[test]
    fn a_held_agent_ask_is_passed_back_to_the_terminal() {
        let answer = Arc::new(Mutex::new(None));
        assert!(gate(ask(&answer), &IMPORTANT).is_some());
        assert_eq!(*answer.lock().unwrap(), None, "important: the card shows, nothing answered");
        assert!(gate(ask(&answer), &NONE).is_none());
        assert_eq!(*answer.lock().unwrap(), Some(Decision::Pass));
    }

    #[test]
    fn focus_follows_the_preset_only_when_asked() {
        assert_eq!(QuietLayer::for_focus(true, true, NONE), NONE);
        assert_eq!(QuietLayer::for_focus(true, false, NONE), QuietLayer::OFF);
        assert_eq!(QuietLayer::for_focus(false, true, NONE), QuietLayer::OFF);
    }

    #[test]
    fn packing_round_trips() {
        assert_eq!(QuietLayer::OFF.pack(), 0b11100);
        for cards in Cards::ALL {
            for bits in 0..8u8 {
                let l = QuietLayer { cards, peeks: bits & 1 != 0, lyrics: bits & 2 != 0, sounds: bits & 4 != 0 };
                assert_eq!(QuietLayer::unpack(l.pack()), l);
            }
        }
    }

    #[test]
    fn the_layer_in_force_starts_off() {
        // Other tests never set it: the process-wide layer holds nothing.
        assert_eq!(current(), QuietLayer::OFF);
        assert_eq!(system_focus(), None);
    }
}
