//! Short system alerts (`Event::Notice`): the output device changed, the microphone was
//! muted, the battery is low or full, the charger's wattage, the internet went away or came
//! back.
//!
//! Two sources:
//! - **derived** by [`NoticeGate`] from the `Audio` / `Power` events the system monitors
//!   already send (output changed, battery low / full), so no extra listener runs;
//! - **raw** `Event::Notice`s from platform listeners (mic mute, network, charger watts), sent
//!   only on a change after their first reading (the baseline).
//!
//! [`gated`] wraps an [`EventSink`]: it passes every event through, adds the derived
//! notices, and drops the notices of the groups that are off ([`NoticeKinds`]).

use crate::{AudioState, Event, EventSink, PowerState};
use std::sync::{Arc, Mutex};

/// One system alert.
#[derive(Debug, Clone, PartialEq)]
pub enum SysNotice {
    /// The default output device changed to `name` (headphones plugged in, AirPods, a
    /// display, a choice in the system's sound menu).
    OutputChanged { name: String },
    /// The default microphone was muted (`true`) or unmuted.
    MicMuted(bool),
    /// On battery, the level reached `threshold` (20 or 10) %.
    BatteryLow { percent: u8, threshold: u8 },
    /// On the charger, the battery reached 100 % (once per charge).
    BatteryFull,
    /// The charger's power (macOS: the adapter's rating; Windows: the battery's charge rate),
    /// shortly after it was plugged in, when the system reports it.
    ChargingWatts(u32),
    /// The internet went away (`false`) or came back.
    Network { online: bool },
    /// An AI usage window crossed a threshold or reset (`ai_quota.alerts`; gated where it is
    /// made, so every [`NoticeKinds`] passes it).
    Quota(crate::quota::QuotaNotice),
    /// macOS per-app volume: an app whose saved level is muted (or at most
    /// `mixer::QUIET_CUE_LEVEL`) started playing with that level applied
    /// (`mixer::QuietCues`). Always shown while the mixer is on.
    MixerQuiet { name: String, muted: bool },
}

/// The glyph (SF Symbol name) for the "output changed" notice: the same
/// earbuds / headphones mark the Bluetooth alert and the output button use
/// for such a device, else the speaker.
pub fn output_symbol(name: &str) -> &'static str {
    let n = name.to_lowercase();
    if ["airpods", "buds", "earbuds", "earphones"].iter().any(|k| n.contains(k)) {
        "airpods"
    } else if ["headphone", "headset", "wh-", "wf-", "beats", "hands-free"].iter().any(|k| n.contains(k)) {
        "headphones"
    } else {
        "hifispeaker.fill"
    }
}

/// Which alert groups are on (`system.notify_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NoticeKinds {
    pub output: bool,
    pub mic: bool,
    /// Low / full battery and the charger's wattage.
    pub battery: bool,
    pub network: bool,
}

impl NoticeKinds {
    pub const ALL: NoticeKinds = NoticeKinds { output: true, mic: true, battery: true, network: true };

    pub fn allows(&self, n: &SysNotice) -> bool {
        match n {
            SysNotice::OutputChanged { .. } => self.output,
            SysNotice::MicMuted(_) => self.mic,
            SysNotice::BatteryLow { .. } | SysNotice::BatteryFull | SysNotice::ChargingWatts(_) => self.battery,
            SysNotice::Network { .. } => self.network,
            SysNotice::Quota(_) => true,
            // The mixer's own cue (the feature is on), not a system group.
            SysNotice::MixerQuiet { .. } => true,
        }
    }
}

/// Low-battery thresholds, highest first.
pub const LOW_THRESHOLDS: [u8; 2] = [20, 10];
/// After "full", the level must drop below this (or the charger go) before it can fire again.
const FULL_REARM_BELOW: u8 = 95;

/// Low / full battery from successive power states, each alert once. The first state is the
/// baseline: starting at 15 % on battery says nothing until 10 %.
#[derive(Debug, Default)]
pub struct BatteryAlerts {
    seen: bool,
    /// Lowest threshold already announced on this discharge.
    low: Option<u8>,
    full: bool,
}

impl BatteryAlerts {
    pub fn observe(&mut self, p: &PowerState) -> Vec<SysNotice> {
        if !p.has_battery {
            return Vec::new();
        }
        let baseline = !self.seen;
        self.seen = true;
        let mut out = Vec::new();
        if p.on_ac || p.charging {
            self.low = None;
        } else {
            match LOW_THRESHOLDS.iter().rev().copied().find(|t| p.percent <= *t) {
                Some(t) if self.low.is_none_or(|f| t < f) => {
                    self.low = Some(t);
                    if !baseline {
                        out.push(SysNotice::BatteryLow { percent: p.percent, threshold: t });
                    }
                }
                Some(_) => {}
                // Back above every threshold on battery (a calibration jump): start over.
                None => self.low = None,
            }
        }
        if p.on_ac && p.percent >= 100 {
            if !self.full {
                self.full = true;
                if !baseline {
                    out.push(SysNotice::BatteryFull);
                }
            }
        } else if !p.on_ac || p.percent < FULL_REARM_BELOW {
            self.full = false;
        }
        out
    }
}

/// The new default output's name when the default output changed from `prev` to `next`;
/// `None` for the first state (the baseline), the same device, or no default.
pub fn output_change(prev: Option<&AudioState>, next: &AudioState) -> Option<String> {
    let prev = prev?;
    let id = next.default_output?;
    if prev.default_output == Some(id) {
        return None;
    }
    next.outputs.iter().find(|d| d.id == id).map(|d| d.name.trim().to_string())
}

/// The alert state behind [`gated`].
#[derive(Debug, Default)]
pub struct NoticeGate {
    kinds: NoticeKinds,
    battery: BatteryAlerts,
    audio: Option<AudioState>,
}

impl NoticeGate {
    pub fn new(kinds: NoticeKinds) -> NoticeGate {
        NoticeGate { kinds, ..Default::default() }
    }

    pub fn kinds(&self) -> NoticeKinds {
        self.kinds
    }

    pub fn set_kinds(&mut self, kinds: NoticeKinds) {
        self.kinds = kinds;
    }

    /// The notices to send after `ev` (derived ones; `ev` itself when it is an allowed
    /// notice is passed by the caller). Baselines follow every event, even for groups that
    /// are off, so turning a group on never fires a stale alert.
    pub fn derive(&mut self, ev: &Event) -> Vec<SysNotice> {
        let found = match ev {
            Event::Power(p) => self.battery.observe(p),
            Event::Audio(a) => {
                let n = output_change(self.audio.as_ref(), a);
                self.audio = Some(a.clone());
                n.map(|name| SysNotice::OutputChanged { name }).into_iter().collect()
            }
            _ => Vec::new(),
        };
        found.into_iter().filter(|n| self.kinds.allows(n)).collect()
    }
}

/// Shared handle to a [`gated`] sink's state: change the groups with
/// [`NoticeGate::set_kinds`].
pub type NoticeHandle = Arc<Mutex<NoticeGate>>;

/// Wrap `inner`: every event passes; `Notice`s of groups that are off are dropped; derived
/// notices follow the event they came from. Starts with every group off.
pub fn gated(inner: EventSink) -> (EventSink, NoticeHandle) {
    let gate: NoticeHandle = Arc::new(Mutex::new(NoticeGate::default()));
    let g = gate.clone();
    let sink: EventSink = Arc::new(move |ev: Event| {
        let (pass, derived) = {
            let mut g = g.lock().unwrap_or_else(|e| e.into_inner());
            match &ev {
                Event::Notice(n) => (g.kinds.allows(n), Vec::new()),
                other => (true, g.derive(other)),
            }
        };
        if pass {
            inner(ev);
        }
        for n in derived {
            inner(Event::Notice(n));
        }
    });
    (sink, gate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioDevice, AudioDeviceKind};

    #[test]
    fn the_output_notice_uses_the_devices_own_mark() {
        assert_eq!(output_symbol("AirPods Pro"), "airpods");
        assert_eq!(output_symbol("Galaxy Buds2"), "airpods");
        assert_eq!(output_symbol("Headphones (WH-1000XM5)"), "headphones");
        assert_eq!(output_symbol("Speakers (Realtek Audio)"), "hifispeaker.fill");
        assert_eq!(output_symbol(""), "hifispeaker.fill");
    }

    fn bat(percent: u8, on_ac: bool) -> PowerState {
        PowerState { has_battery: true, percent, charging: on_ac && percent < 100, on_ac, minutes_remaining: None }
    }

    fn run(a: &mut BatteryAlerts, steps: &[(u8, bool)]) -> Vec<SysNotice> {
        steps.iter().flat_map(|&(p, ac)| a.observe(&bat(p, ac))).collect()
    }

    #[test]
    fn low_battery_fires_once_per_threshold() {
        let mut a = BatteryAlerts::default();
        let out = run(&mut a, &[(25, false), (21, false), (20, false), (19, false), (15, false), (10, false), (9, false)]);
        assert_eq!(
            out,
            [SysNotice::BatteryLow { percent: 20, threshold: 20 }, SysNotice::BatteryLow { percent: 10, threshold: 10 }]
        );
    }

    #[test]
    fn a_jump_past_both_thresholds_fires_only_the_lower() {
        let mut a = BatteryAlerts::default();
        assert_eq!(run(&mut a, &[(30, false), (8, false)]), [SysNotice::BatteryLow { percent: 8, threshold: 10 }]);
    }

    #[test]
    fn the_charger_rearms_low_battery() {
        let mut a = BatteryAlerts::default();
        let out = run(&mut a, &[(25, false), (20, false), (20, true), (20, false), (19, false)]);
        assert_eq!(out, [SysNotice::BatteryLow { percent: 20, threshold: 20 }, SysNotice::BatteryLow { percent: 20, threshold: 20 }]);
    }

    #[test]
    fn the_first_reading_is_the_baseline() {
        let mut a = BatteryAlerts::default();
        assert!(run(&mut a, &[(15, false)]).is_empty());
        assert_eq!(run(&mut a, &[(12, false), (10, false)]), [SysNotice::BatteryLow { percent: 10, threshold: 10 }]);
        let mut b = BatteryAlerts::default();
        assert!(run(&mut b, &[(100, true), (100, true)]).is_empty(), "already full at launch");
    }

    #[test]
    fn full_fires_once_per_charge() {
        let mut a = BatteryAlerts::default();
        let out = run(&mut a, &[(97, true), (99, true), (100, true), (100, true), (99, true), (100, true)]);
        assert_eq!(out, [SysNotice::BatteryFull], "hovering 99-100 on the charger is one alert");
        // Unplugged and plugged again: a new charge.
        assert_eq!(run(&mut a, &[(100, false), (99, true), (100, true)]), [SysNotice::BatteryFull]);
        // Dropped below 95 % on the charger (a heavy load): a new charge too.
        assert_eq!(run(&mut a, &[(94, true), (100, true)]), [SysNotice::BatteryFull]);
    }

    #[test]
    fn desktops_have_no_battery_alerts() {
        let mut a = BatteryAlerts::default();
        let p = PowerState { has_battery: false, percent: 0, charging: false, on_ac: true, minutes_remaining: None };
        assert!(a.observe(&p).is_empty());
        assert!(a.observe(&p).is_empty());
    }

    fn audio(default: Option<u32>) -> AudioState {
        let dev = |id, name: &str| AudioDevice { id, name: name.into(), kind: AudioDeviceKind::Other, ..Default::default() };
        AudioState { default_output: default, outputs: vec![dev(1, "Speakers"), dev(2, " AirPods Pro ")], volume: 0.5, muted: false }
    }

    #[test]
    fn output_change_names_the_new_default() {
        assert_eq!(output_change(None, &audio(Some(1))), None, "baseline");
        assert_eq!(output_change(Some(&audio(Some(1))), &audio(Some(1))), None);
        assert_eq!(output_change(Some(&audio(Some(1))), &audio(Some(2))).as_deref(), Some("AirPods Pro"));
        assert_eq!(output_change(Some(&audio(None)), &audio(Some(1))).as_deref(), Some("Speakers"));
        assert_eq!(output_change(Some(&audio(Some(1))), &audio(None)), None);
    }

    #[test]
    fn the_gated_sink_derives_and_filters() {
        let seen: Arc<Mutex<Vec<Event>>> = Arc::default();
        let s = seen.clone();
        let (sink, gate) = gated(Arc::new(move |e| s.lock().unwrap().push(e)));
        // Everything off: baselines still follow, raw notices are dropped.
        sink(Event::Audio(audio(Some(1))));
        sink(Event::Notice(SysNotice::MicMuted(true)));
        sink(Event::Audio(audio(Some(2))));
        assert_eq!(seen.lock().unwrap().len(), 2, "the two Audio events only");
        gate.lock().unwrap().set_kinds(NoticeKinds { output: true, mic: true, ..Default::default() });
        sink(Event::Audio(audio(Some(1))));
        sink(Event::Notice(SysNotice::MicMuted(false)));
        sink(Event::Notice(SysNotice::Network { online: false }));
        let ev = seen.lock().unwrap();
        let notices: Vec<&SysNotice> = ev.iter().filter_map(|e| if let Event::Notice(n) = e { Some(n) } else { None }).collect();
        assert_eq!(notices, [&SysNotice::OutputChanged { name: "Speakers".into() }, &SysNotice::MicMuted(false)]);
        assert!(matches!(ev[2], Event::Audio(_)) && matches!(ev[3], Event::Notice(_)), "the notice follows its event");
    }

    #[test]
    fn kinds_gate_their_groups() {
        let k = NoticeKinds { battery: true, ..Default::default() };
        assert!(k.allows(&SysNotice::ChargingWatts(65)) && k.allows(&SysNotice::BatteryFull));
        assert!(!k.allows(&SysNotice::Network { online: true }));
        assert!(NoticeKinds::ALL.allows(&SysNotice::MicMuted(true)));
    }
}
