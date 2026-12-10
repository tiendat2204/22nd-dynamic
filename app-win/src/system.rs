//! System activities, idle-pill status and the fullscreen hook: the system
//! half of `app/src/controller.rs`, as a module the Windows controller embeds.
//!
//! Two parts:
//!
//! - **Pure** ([`SystemState`]): folds `dyn_core::Event::{Power, Audio,
//!   Bluetooth, Hud, Privacy, Load, Fullscreen}` and the Studio settings into
//!   (a) the activities to show (charging, Bluetooth, volume HUD, the
//!   controller's "Focus complete"), ranked with media and the focus timer by
//!   `dyn_core::activity::Arbiter` into the island's attached activity and
//!   the split bubble, with their one-shot expiry, (b) the idle pill `status` text and the privacy
//!   dots for [`Display`], the System page's data, (c) whether CPU/RAM sampling is wanted, and (d) the
//!   fullscreen auto-hide decision. No threads, no timers, no Win32: the
//!   controller owns the one-shot timer facility: it arms one at
//!   [`SystemState::next_deadline`] and calls [`SystemState::expire`] when it
//!   fires (then re-arms).
//! - **Windows** ([`SystemHooks`], [`nudge_volume`]): starts the
//!   `dyn_win_system::SystemMonitor` and the event-driven foreground hook that
//!   reports `Event::Fullscreen`; scroll-volume.
//!
//! Integration (the lines the controller adds) is described in the Task 6 report.

mod foreground;

use dyn_core::activity::{Arbiter, Kind, Media};
use dyn_core::status::{battery_label, load_label};
use dyn_core::{
    AudioState, Banner, BluetoothEvent, DeviceEvent, Event, EventSink, HudKind, HudState, LoadSample, PowerState,
    PrivacyState,
};
use dyn_core::download::{DownloadEvent, DownloadState};
use dyn_settings::config::Notifications;
use dyn_settings::i18n::t_in;
use dyn_settings::{Config, Language, MultiActivity};
use dyn_style::sysmon;

use crate::banner::{self, Change, Queue};

use crate::island::{Activity, Display, PairSlot};
use crate::split::{self, Split};

/// Seconds since 1970 (the AI quota countdowns).
pub fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// An agent message as an activity: the working pill shows the tool's mark
/// and "Claude · project"; the cards (`polish::alert_for`) read
/// "title · subtitle" under a status glyph; the ask card is drawn from
/// [`crate::island::AgentAskView`] instead.
pub fn agent_activity(kind: Kind, msg: &dyn_core::agent::AgentMsg, lang: Language, logos: bool) -> Activity {
    use dyn_style::agent as tok;
    let status = tok::status(msg.phase);
    let (r, g, b, _) = status.tint();
    let sub = tok::subtitle(msg).unwrap_or_else(|k| t_in(lang, k).to_string());
    let sub = sub.lines().next().unwrap_or("").to_string();
    let icon = tok::glyph(msg, logos);
    let text = match kind {
        Kind::Agent | Kind::AgentAsk => tok::title(msg),
        // A card under its status glyph: marked, so the title keeps "Claude · proj".
        _ if icon == status.symbol() => format!("{}{} · {}", crate::polish::AGENT_MARK, tok::title(msg), sub),
        _ => format!("{} · {}", tok::title(msg), sub),
    };
    Activity { icon: icon.to_string(), text, level: None, tint: (r, g, b), command: None, id: 0 }
}

/// Volume steps of scroll-volume (1/16 of the range, like macOS).
const VOLUME_STEP: f32 = 1.0 / 16.0;

/// The Studio settings this module reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// `system.charging_activity`: show an activity when the charger is plugged in.
    pub charging_activity: bool,
    /// `system.bluetooth_activity`: show an activity when a headset connects / disconnects.
    pub bluetooth_activity: bool,
    /// `island.show_battery`: battery in the idle pill.
    pub show_battery: bool,
    /// `island.show_cpu_ram`: CPU / RAM in the idle pill.
    pub show_cpu_ram: bool,
    /// `island.privacy_dots`: camera / microphone dots.
    pub privacy_dots: bool,
    /// `island.fullscreen_autohide`: hide the island while a fullscreen app is frontmost.
    pub fullscreen_autohide: bool,
    /// `system.system_huds`: Caps / Num Lock, laptop brightness and USB device activities.
    pub system_huds: bool,
    /// `system.language`: the activity texts.
    pub language: Language,
    /// `notifications.enabled`: notification banners.
    pub notifications: bool,
    /// `notifications.duration_ms`: a banner's life.
    pub notification_ms: u32,
    /// `system.downloads`: the download activity.
    pub downloads: bool,
    /// `weather.enabled`: the weather glance on the idle pill.
    pub weather: bool,
    /// `ai_quota.*`: which providers show (each already off while the feature is off) and
    /// the warning / critical percents.
    pub quota_claude: bool,
    pub quota_codex: bool,
    pub quota_warn: u8,
    pub quota_critical: u8,
    /// `developer.long_commands`: the "long command finished" card (its rules:
    /// [`SystemState::set_dev_rules`]).
    pub long_commands: bool,
    /// `agents.enabled`: AI-agent sessions and script messages.
    pub agents: bool,
    /// `agents.approvals`: answer permission requests from the island.
    pub approvals: bool,
    /// `agents.timeout_s`: how long a request waits.
    pub agent_timeout_s: u32,
    /// `agents.brand_logos`: the tools' marks (else plain glyphs).
    pub brand_logos: bool,
    /// `island.multi_activity`: a second activity side by side in the
    /// island (`dyn_core::pair`) or in the split bubble.
    pub multi_activity: MultiActivity,
}

impl Settings {
    /// `provider`'s AI usage shows.
    pub fn quota_wants(&self, provider: dyn_core::quota::Provider) -> bool {
        match provider {
            dyn_core::quota::Provider::Claude => self.quota_claude,
            dyn_core::quota::Provider::Codex => self.quota_codex,
        }
    }

    /// The warning / critical thresholds as fractions.
    pub fn quota_thresholds(&self) -> dyn_core::quota::Thresholds {
        dyn_settings::config::AiQuota { warn_percent: self.quota_warn, critical_percent: self.quota_critical, ..Default::default() }
            .thresholds()
    }

    /// A banner's life in seconds (clamped to the setting's range).
    pub fn banner_secs(&self) -> f64 {
        Notifications { enabled: self.notifications, duration_ms: self.notification_ms, ..Default::default() }.duration_secs()
    }
}

impl Settings {
    pub fn from_config(c: &Config) -> Settings {
        Settings {
            charging_activity: c.system.charging_activity,
            bluetooth_activity: c.system.bluetooth_activity,
            show_battery: c.island.show_battery,
            show_cpu_ram: c.island.show_cpu_ram,
            privacy_dots: c.island.privacy_dots,
            fullscreen_autohide: c.island.fullscreen_autohide,
            system_huds: c.system.system_huds,
            language: c.system.language,
            notifications: c.notifications.enabled,
            notification_ms: c.notifications.duration_ms,
            downloads: c.system.downloads,
            weather: c.weather.enabled,
            quota_claude: c.ai_quota.wants(dyn_core::quota::Provider::Claude),
            quota_codex: c.ai_quota.wants(dyn_core::quota::Provider::Codex),
            quota_warn: c.ai_quota.warn_percent,
            quota_critical: c.ai_quota.critical_percent,
            long_commands: c.developer.long_commands,
            agents: c.agents.enabled,
            approvals: c.agents.approvals,
            agent_timeout_s: c.agents.timeout_s,
            brand_logos: c.agents.brand_logos,
            multi_activity: c.island.multi_activity,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings::from_config(&Config::default())
    }
}

/// What the controller has to do after feeding the state an event or a setting.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reaction {
    /// What the island shows changed: push a fresh `Display` (`SystemState::apply_to`).
    pub refresh: bool,
    /// An activity was pushed: re-arm the one-shot expiry at
    /// [`SystemState::next_deadline`].
    pub rearm: bool,
    /// Hide (`true`) or show (`false`) the island for a fullscreen app (`Island::set_suppressed`).
    pub suppress: Option<bool>,
    /// The default output switched to / from a Bluetooth device (the lyric offset changes:
    /// reschedule lyrics).
    pub audio_route_changed: bool,
}

impl Reaction {
    /// Both reactions' work.
    pub fn or(self, o: Reaction) -> Reaction {
        Reaction {
            refresh: self.refresh || o.refresh,
            rearm: self.rearm || o.rearm,
            suppress: self.suppress.or(o.suppress),
            audio_route_changed: self.audio_route_changed || o.audio_route_changed,
        }
    }
}

/// A card that dwells its own time (`dyn_style::alert::DWELL`, hover holds
/// it): an alert card, or a compact command card (not the live running one,
/// which `crate::dev` turns into its pill).
fn dwells(a: &Activity) -> bool {
    crate::polish::alert_for(&a.icon, &a.text).is_some() || a.command.as_ref().is_some_and(|c| !c.live)
}

/// Everything the island derives from system events.
#[derive(Debug, Default)]
pub struct SystemState {
    settings: Settings,
    power: Option<PowerState>,
    load: Option<LoadSample>,
    privacy: PrivacyState,
    audio: Option<AudioState>,
    /// A fullscreen app is frontmost on the island's monitor.
    fullscreen: bool,
    /// Pushed activities ranked with media and the focus timer.
    arbiter: Arbiter<Activity>,
    /// Clock (seconds, any monotonic epoch) for pushes: set with [`SystemState::at`].
    now: f64,
    /// Id of the latest push that was an arrival (`Display::arrival`).
    arrival: Option<u64>,
    /// Notification banners: the shown one (an arbiter entry) and those waiting.
    banners: Queue,
    /// Arbiter id of the shown banner's entry.
    banner_entry: Option<u64>,
    /// The pointer is over the island (a due banner stays).
    hovered: bool,
    /// The alert card on show: its arbiter entry and dwell (paused while
    /// hovered, `dyn_style::alert`).
    alert: Option<(u64, dyn_style::alert::Dwell)>,
    /// Downloads running now, oldest first (the newest is on the pill).
    downloads: Vec<DownloadEvent>,
    /// The "Downloaded" card on show: its arbiter id and the file name (a
    /// click shows the file in its folder).
    download_done: Option<(u64, String)>,
    /// Keep Awake is on (the idle pill's cup).
    awake: dyn_core::awake::KeepAwakeState,
    /// The latest weather reading (`weather.enabled`).
    weather: Option<dyn_core::weather::WeatherNow>,
    /// The latest AI quota reading per provider (Claude, Codex; `ai_quota.*`).
    quota: [Option<dyn_core::quota::QuotaReading>; 2],
    /// AI-agent sessions' open permission requests (`dyn_core::agent`).
    agents: dyn_core::agent::AgentBoard,
    /// The ask cards' content, by arbiter entry id (pruned as entries go).
    asks: Vec<crate::island::AgentAskView>,
    /// Side by side: who holds which side (sticky, `dyn_core::pair`).
    pair: dyn_core::pair::PairState,
    /// The focus timer for the paired ring: (remaining s, total s, running).
    timer_ring: Option<(f64, f64, bool)>,
    /// When each paired member came on (clock seconds): elapsed minutes.
    since: Vec<(dyn_core::pair::Member, f64)>,
}

impl SystemState {
    pub fn new(settings: Settings) -> SystemState {
        // A request the card cannot show in full can never be allowed.
        let agents = dyn_core::agent::AgentBoard::new().with_fit(|d, t| dyn_style::agent::rows(d, t).full);
        SystemState { settings, agents, ..Default::default() }
    }

    #[cfg(test)]
    pub fn settings(&self) -> Settings {
        self.settings
    }

    /// Set the clock (seconds, monotonic) the next pushes are stamped with.
    pub fn at(&mut self, now: f64) -> &mut SystemState {
        self.now = now;
        self
    }

    /// The activity attached to the island (its activity presentation), with
    /// its id.
    pub fn activity(&self) -> Option<Activity> {
        self.split().activity
    }

    /// Latest audio state (default output, volume), for the lyric offset.
    pub fn audio(&self) -> Option<&AudioState> {
        self.audio.as_ref()
    }

    /// The island must stay hidden: a fullscreen app is frontmost and auto-hide is on.
    pub fn suppressed(&self) -> bool {
        self.fullscreen && self.settings.fullscreen_autohide
    }

    // ------------------------------------------------------------ settings

    /// Apply changed Studio settings (call at launch and on every change).
    pub fn apply_settings(&mut self, s: Settings) -> Reaction {
        let was_suppressed = self.suppressed();
        let old = self.settings;
        self.settings = s;
        if !s.show_cpu_ram {
            self.load = None;
        }
        let suppressed = self.suppressed();
        let mut r = Reaction {
            refresh: (old.show_battery, old.show_cpu_ram, old.privacy_dots, old.weather, old.language)
                != (s.show_battery, s.show_cpu_ram, s.privacy_dots, s.weather, s.language)
                || (old.quota_claude, old.quota_codex, old.quota_warn, old.quota_critical)
                    != (s.quota_claude, s.quota_codex, s.quota_warn, s.quota_critical),
            suppress: (suppressed != was_suppressed).then_some(suppressed),
            ..Default::default()
        };
        if !s.notifications || suppressed {
            r = r.or(self.clear_banners());
        }
        if !s.weather {
            self.weather = None;
        }
        for q in &mut self.quota {
            if q.as_ref().is_some_and(|r| !s.quota_wants(r.provider)) {
                *q = None;
            }
        }
        if !s.agents {
            self.agents.pass_all();
            self.asks.clear();
        }
        if !s.downloads && !self.downloads.is_empty() {
            self.downloads.clear();
            r = r.or(self.show_download());
        }
        r
    }

    // ------------------------------------------------------------ events

    /// Fold one event. Events this module does not care about (`NowPlaying`, `Lyrics`) are
    /// ignored (an empty [`Reaction`]).
    pub fn handle(&mut self, ev: &Event) -> Reaction {
        match ev {
            Event::Power(p) => self.on_power(*p),
            Event::Audio(a) => {
                let was = self.audio.as_ref().is_some_and(AudioState::default_is_bluetooth);
                self.audio = Some(a.clone());
                Reaction { audio_route_changed: was != a.default_is_bluetooth(), ..Default::default() }
            }
            Event::Bluetooth(b) => self.on_bluetooth(b),
            // Lock keys, laptop brightness and USB devices come from the monitor's system HUD
            // sources, behind `system.system_huds` (volume always shows).
            Event::Hud(h) if is_system_hud(h.kind) && !self.settings.system_huds => Reaction::default(),
            Event::Hud(h) if h.kind.is_lock_key() => {
                self.push(Kind::LockKey, lock_activity(*h, self.settings.language))
            }
            Event::Hud(h) => self.push(hud_kind(h.kind), hud_activity(*h)),
            Event::Device(d) if self.settings.system_huds => {
                self.push(Kind::Device, device_activity(d, self.settings.language))
            }
            Event::Fullscreen(on) => {
                self.fullscreen = *on;
                let r = Reaction { suppress: Some(self.suppressed()), ..Default::default() };
                // A fullscreen app hides the island: what it would have shown is stale after.
                if self.suppressed() {
                    r.or(self.clear_banners())
                } else {
                    r
                }
            }
            Event::Notification(b) => self.on_banner(b.clone()),
            Event::Privacy(p) => {
                let changed = self.privacy != *p;
                self.privacy = p.clone();
                Reaction { refresh: changed, ..Default::default() }
            }
            Event::Load(l) => {
                // Kept for the System page too (the idle pill's text still follows
                // `show_cpu_ram`, `status_text`); samples only come while one wants them.
                self.load = Some(*l);
                Reaction { refresh: true, ..Default::default() }
            }
            Event::Download(d) => self.on_download(d),
            // Already gated by `system.notify_*` (`backends`).
            Event::Notice(n) => self.push(Kind::Notice, crate::glance::notice_activity(n, self.settings.language)),
            Event::KeepAwake(k) => {
                let changed = self.awake != *k;
                self.awake = *k;
                Reaction { refresh: changed, ..Default::default() }
            }
            Event::Weather(w) if self.settings.weather => {
                let changed = self.weather.as_ref() != Some(w);
                self.weather = Some(w.clone());
                Reaction { refresh: changed, ..Default::default() }
            }
            // The meeting pill / card go through `crate::meeting` (`push_meeting`, `offer_card`).
            Event::Quota(r) => {
                let slot = &mut self.quota[r.provider as usize];
                // A refused login read has no windows but still has something to say.
                let keep = !r.windows.is_empty() || r.source == dyn_core::quota::Source::LoginRefused;
                let next = (self.settings.quota_wants(r.provider) && keep).then(|| r.clone());
                // Sent every poll so the countdowns follow; redraw each time it is shown.
                let refresh = slot.is_some() || next.is_some();
                *slot = next;
                Reaction { refresh, ..Default::default() }
            }
            Event::Agent(a) => self.on_agent(a.clone()),
            Event::NowPlaying(_)
            | Event::Calendar(_)
            | Event::Lyrics(_)
            | Event::Device(_)
            | Event::Spectrum(_)
            | Event::Hotkey(_)
            | Event::Mixer(_)
            | Event::Dev(_)
            | Event::HotProcess(_)
            | Event::Weather(_) => Reaction::default(),
        }
    }

    fn on_power(&mut self, p: PowerState) -> Reaction {
        let prev = self.power.replace(p);
        // The idle pill battery label.
        let refresh = prev.map(|o| (o.has_battery, o.percent, o.charging))
            != Some((p.has_battery, p.percent, p.charging));
        let plugged_in = p.has_battery
            && p.on_ac
            && prev.is_some_and(|o| !o.on_ac)
            && self.settings.charging_activity;
        if plugged_in {
            let mut r = self.push(Kind::Charging, power_activity(&p));
            r.refresh |= refresh;
            r
        } else {
            Reaction { refresh, ..Default::default() }
        }
    }

    fn on_bluetooth(&mut self, b: &BluetoothEvent) -> Reaction {
        // A device already connected at launch is reported for its battery only.
        if !b.announce || !self.settings.bluetooth_activity {
            return Reaction::default();
        }
        self.push(Kind::Bluetooth, bluetooth_activity(b))
    }

    // ------------------------------------------------------------ downloads

    /// A download started, grew, finished or was cancelled.
    fn on_download(&mut self, ev: &DownloadEvent) -> Reaction {
        if !self.settings.downloads {
            return Reaction::default();
        }
        // Chrome names the file late: its unnamed entry becomes this one.
        let at = self.downloads.iter().position(|d| d.name == ev.name).or_else(|| {
            (!ev.name.is_empty()).then(|| self.downloads.iter().position(|d| d.name.is_empty())).flatten()
        });
        let gone = at.map(|i| self.downloads.remove(i));
        match ev.state {
            DownloadState::Started | DownloadState::Progress => {
                self.downloads.push(ev.clone());
                self.show_download()
            }
            DownloadState::Done => {
                let r = self.show_download();
                let lang = self.settings.language;
                let r = r.or(self.push(Kind::Notice, crate::glance::download_done(ev, lang)));
                let id = self.arbiter.entries().iter().rev().find(|e| e.kind == Kind::Notice).map(|e| e.id);
                self.download_done = id.map(|id| (id, ev.name.clone()));
                r
            }
            DownloadState::Cancelled if gone.is_some() => self.show_download(),
            DownloadState::Cancelled => Reaction::default(),
        }
    }

    /// Put the newest running download on the pill (in place: progress ticks
    /// are no arrival), or take the pill away when none runs.
    fn show_download(&mut self) -> Reaction {
        let lang = self.settings.language;
        match self.downloads.last().and_then(|d| crate::glance::download_activity(d, lang)) {
            Some(a) => self.push(Kind::Download, a),
            None => {
                let ids: Vec<u64> = self.arbiter.entries().iter().filter(|e| e.kind == Kind::Download).map(|e| e.id).collect();
                let any = !ids.is_empty();
                for id in ids {
                    self.arbiter.remove(id);
                }
                Reaction { refresh: any, rearm: any, ..Default::default() }
            }
        }
    }

    /// The updater's download (`crate::update`): the download pill with
    /// its own words ("Updating to 0.3.0") and level, whatever
    /// `system.downloads` says; ticks update it in place.
    pub fn show_update_progress(&mut self, text: String, level: Option<f32>) -> Reaction {
        let a = Activity { icon: crate::glance::DOWNLOAD_ICON.into(), text, level, tint: dyn_style::download::TINT, command: None, id: 0 };
        self.push(Kind::Download, a)
    }

    /// The updater's download ended: the pill goes (or shows a browser
    /// download still running).
    pub fn end_update_progress(&mut self) -> Reaction {
        self.show_download()
    }

    /// The "Downloaded" card is attached: the file it names (to show in
    /// its folder on a click).
    pub fn download_done_shown(&self) -> Option<String> {
        let (id, name) = self.download_done.as_ref()?;
        (self.activity().map(|a| a.id) == Some(*id)).then(|| name.clone())
    }

    /// Take the "Downloaded" card away (it was clicked).
    pub fn dismiss_download_done(&mut self) -> Reaction {
        match self.download_done.take() {
            Some((id, _)) if self.arbiter.remove(id) => Reaction { refresh: true, rearm: true, ..Default::default() },
            _ => Reaction::default(),
        }
    }

    /// Keep Awake as last reported.
    pub fn keep_awake(&self) -> dyn_core::awake::KeepAwakeState {
        self.awake
    }

    /// The latest weather reading, while the glance is on.
    pub fn weather(&self) -> Option<&dyn_core::weather::WeatherNow> {
        self.weather.as_ref()
    }

    // ------------------------------------------------------------ activities

    /// Push `a` as a `kind` activity at the clock ([`SystemState::at`]) for the kind's
    /// `dyn_core` duration (the controller's own activities, e.g. "focus timer done", go
    /// through here too). Every push gets a fresh id (an identical HUD, volume already at
    /// 100%, is re-shown); a push of the same slot replaces the previous one.
    pub fn push(&mut self, kind: Kind, a: Activity) -> Reaction {
        if !dyn_core::focus::allows_kind(kind, &dyn_core::focus::current()) {
            return Reaction::default();
        }
        // Alert-worthy events show as the alert card for its dwell.
        let alert = dwells(&a);
        let p = if alert {
            self.arbiter.push_for(kind, a, self.now, dyn_style::alert::DWELL)
        } else {
            self.arbiter.push(kind, a, self.now)
        };
        if alert {
            let mut dwell = dyn_style::alert::Dwell::start(self.now, dyn_style::alert::DWELL);
            if self.hovered {
                dwell.pause(self.now);
                self.arbiter.set_deadline(p.id, f64::MAX);
            }
            self.alert = Some((p.id, dwell));
        }
        if p.arrival {
            self.arrival = Some(p.id);
        }
        Reaction { refresh: true, rearm: true, ..Default::default() }
    }

    /// The next meeting's countdown pill (`crate::meeting`): pushed for
    /// `secs` in place of the last one (no arrival after the first). Returns
    /// its arbiter id.
    pub fn push_meeting(&mut self, a: Activity, secs: f64) -> (Reaction, u64) {
        let p = self.arbiter.push_for(Kind::Meeting, a, self.now, secs);
        if p.arrival {
            self.arrival = Some(p.id);
        }
        (Reaction { refresh: true, rearm: true, ..Default::default() }, p.id)
    }

    /// The meeting card, as a banner that stays `secs`: shown whatever
    /// `notifications.enabled` says (the calendar has its own switch), not
    /// while a fullscreen app hides the island.
    pub fn offer_card(&mut self, b: Banner, secs: f64) -> Reaction {
        if self.suppressed() {
            return Reaction::default();
        }
        let ch = self.banners.offer(b, self.now, secs);
        self.sync_banner(ch)
    }

    /// [`SystemState::push`] into a keyed slot (one live entry per key) for `secs` (an alert card dwells its own
    /// time, hover holding it). Returns the arbiter id.
    pub fn push_keyed_for(&mut self, kind: Kind, key: u64, a: Activity, secs: f64) -> (Reaction, u64) {
        if !dyn_core::focus::allows_kind(kind, &dyn_core::focus::current()) {
            return (Reaction::default(), 0);
        }
        let alert = dwells(&a);
        let secs = if alert { dyn_style::alert::DWELL } else { secs };
        let p = self.arbiter.push_keyed_for(kind, key, a, self.now, secs);
        if alert {
            let mut dwell = dyn_style::alert::Dwell::start(self.now, dyn_style::alert::DWELL);
            if self.hovered {
                dwell.pause(self.now);
                self.arbiter.set_deadline(p.id, f64::MAX);
            }
            self.alert = Some((p.id, dwell));
        }
        if p.arrival {
            self.arrival = Some(p.id);
        }
        (Reaction { refresh: true, rearm: true, ..Default::default() }, p.id)
    }

    /// Replace the payload of the live entry `id` in place (same recency:
    /// it never takes the island from a newer activity, nothing re-arrives).
    pub fn update_activity(&mut self, id: u64, a: Activity) -> Reaction {
        if self.arbiter.get(id).is_some_and(|e| e.payload == a) || !self.arbiter.update_payload(id, a) {
            return Reaction::default();
        }
        Reaction { refresh: true, ..Default::default() }
    }

    /// The pointer is over the island.
    pub fn hovered(&self) -> bool {
        self.hovered
    }

    /// The entry `id` is still live.
    pub fn activity_live(&self, id: u64) -> bool {
        self.arbiter.get(id).is_some()
    }

    /// The one-shot fired: drop what is due at `now`. Returns whether anything went (refresh
    /// then). Re-arm at [`SystemState::next_deadline`] after **every** call.
    pub fn expire(&mut self, now: f64) -> bool {
        // The banner first: a hovered one stays, a gone one lets the next in.
        self.now = now;
        let secs = self.settings.banner_secs();
        let ch = self.banners.due(now, secs, self.hovered);
        let r = self.sync_banner(ch);
        let gone = self.arbiter.expire(now) | r.refresh;
        let next = self.sweep_agents();
        gone | next.refresh
    }

    // ------------------------------------------------------------ agents

    fn on_agent(&mut self, ev: dyn_core::agent::AgentEvent) -> Reaction {
        use dyn_core::agent::Decision;
        if !self.settings.agents {
            if let Some(r) = ev.reply {
                r.respond(Decision::Pass);
            }
            return Reaction::default();
        }
        let secs = dyn_settings::config::Agents { timeout_s: self.settings.agent_timeout_s, ..Default::default() }.timeout_secs();
        let step = self.agents.apply(ev, self.settings.approvals, secs);
        self.agent_step(step)
    }

    /// Show what the board says.
    fn agent_step(&mut self, step: dyn_core::agent::Step) -> Reaction {
        use dyn_core::agent::Step;
        match step {
            Step::None => Reaction::default(),
            Step::Remove { key } => self.remove_agent(key),
            // A Focus holds this card: the session's older one goes too.
            Step::Push { kind, key, .. } if !dyn_core::focus::allows_kind(kind, &dyn_core::focus::current()) => self.remove_agent(key),
            Step::Push { kind, key, secs, msg } => {
                let a = agent_activity(kind, &msg, self.settings.language, self.settings.brand_logos);
                let p = self.arbiter.push_keyed_for(kind, key, a, self.now, secs);
                if p.arrival {
                    self.arrival = Some(p.id);
                }
                self.asks.retain(|q| q.key != key);
                if kind == Kind::AgentAsk {
                    use dyn_style::agent as tok;
                    let rows = tok::rows(&msg.detail, msg.truncated);
                    self.asks.push(crate::island::AgentAskView {
                        id: p.id,
                        key,
                        icon: tok::glyph(&msg, self.settings.brand_logos).to_string(),
                        title: tok::ask_title(&msg),
                        ask_id: msg.ask_id,
                        always_rule: (msg.can_always && rows.full).then(|| msg.always_rule.clone()),
                        full: rows.full,
                        rows: rows.lines,
                    });
                }
                Reaction { refresh: true, rearm: true, ..Default::default() }
            }
        }
    }

    fn remove_agent(&mut self, key: u64) -> Reaction {
        let id = self.arbiter.agent_entry(key).map(|e| e.id);
        self.asks.retain(|q| q.key != key);
        match id {
            Some(id) if self.arbiter.remove(id) => Reaction { refresh: true, rearm: true, ..Default::default() },
            _ => Reaction::default(),
        }
    }

    /// The arbiter id of agent session `key`'s card, if one is up.
    pub fn agent_card(&self, key: u64) -> Option<u64> {
        self.arbiter.agent_entry(key).map(|e| e.id)
    }

    /// Request `ask_id` of session `key` still has its card.
    fn ask_live(arbiter: &Arbiter<Activity>, asks: &[crate::island::AgentAskView], key: u64, ask_id: u64) -> bool {
        arbiter.agent_entry(key).is_some_and(|e| e.kind == Kind::AgentAsk && asks.iter().any(|q| q.id == e.id && q.ask_id == ask_id))
    }

    /// Pass requests whose card went (timed out, swiped away); the next
    /// request of the session shows; forget gone views.
    fn sweep_agents(&mut self) -> Reaction {
        let steps = {
            let (arb, asks) = (&self.arbiter, &self.asks);
            self.agents.sweep(|k, id| Self::ask_live(arb, asks, k, id))
        };
        let arb = &self.arbiter;
        self.asks.retain(|q| arb.get(q.id).is_some());
        steps.into_iter().fold(Reaction::default(), |r, st| r.or(self.agent_step(st)))
    }

    /// Allow / Deny / Always (a button) or Pass (Esc) for request `ask_id`
    /// of session `key`: only the request on the card can be answered; its
    /// card goes or the session's next request takes it.
    /// Also returns whether no request of the session waits any more.
    pub fn answer_agent(&mut self, key: u64, ask_id: u64, d: dyn_core::agent::Decision) -> (Reaction, bool) {
        let live = Self::ask_live(&self.arbiter, &self.asks, key, ask_id);
        match self.agents.answer(key, ask_id, d) {
            None => (Reaction::default(), false),
            Some(dyn_core::agent::Step::Remove { key }) if live => (self.remove_agent(key), true),
            Some(dyn_core::agent::Step::Remove { .. }) => (Reaction::default(), true),
            Some(step) => (self.agent_step(step), false),
        }
    }

    /// The ask card attached now, if any.
    pub fn agent_ask(&self) -> Option<&crate::island::AgentAskView> {
        let id = self.split().activity.map(|a| a.id)?;
        self.asks.iter().find(|q| q.id == id)
    }

    // ------------------------------------------------------------ banners

    fn on_banner(&mut self, b: Banner) -> Reaction {
        if !self.settings.notifications || self.suppressed() {
            return Reaction::default();
        }
        let secs = self.settings.banner_secs();
        let ch = self.banners.offer(b, self.now, secs);
        self.sync_banner(ch)
    }

    /// The pointer entered / left the island at the clock: a due banner
    /// under it stays, an alert card's dwell pauses (and runs on after).
    /// Re-arm the expiry after it.
    pub fn set_hovered(&mut self, on: bool) {
        self.hovered = on;
        let now = self.now;
        let Some((id, mut dwell)) = self.alert else { return };
        if on {
            dwell.pause(now);
        } else {
            dwell.resume(now);
        }
        let live = self.arbiter.set_deadline(id, dwell.deadline().unwrap_or(f64::MAX));
        self.alert = live.then_some((id, dwell));
    }

    /// The activity `id` was swiped away at the clock: it goes now (the
    /// next one, if any, shows). A banner goes through [`SystemState::dismiss_banner`].
    pub fn dismiss(&mut self, id: u64) -> Reaction {
        if !self.arbiter.remove(id) {
            return Reaction::default();
        }
        if self.alert.is_some_and(|(a, _)| a == id) {
            self.alert = None;
        }
        let _ = self.sweep_agents();
        Reaction { refresh: true, rearm: true, ..Default::default() }
    }

    /// The banner on the island (or in the bubble under a HUD), if any.
    pub fn banner(&self) -> Option<&Banner> {
        self.banners.current().map(|c| &c.banner)
    }

    /// The shown banner was clicked or dismissed at the clock ([`SystemState::at`]): the next
    /// one comes, or none.
    pub fn dismiss_banner(&mut self) -> Reaction {
        let secs = self.settings.banner_secs();
        let ch = self.banners.dismiss(self.now, secs);
        self.sync_banner(ch)
    }

    /// Drop the shown banner and those waiting (banners off, island hidden).
    pub fn clear_banners(&mut self) -> Reaction {
        let ch = self.banners.clear();
        self.sync_banner(ch)
    }

    /// Mirror a queue change in the arbiter (the shown banner is its notification entry).
    fn sync_banner(&mut self, ch: Change) -> Reaction {
        let changed = Reaction { refresh: true, rearm: true, ..Default::default() };
        match ch {
            Change::None => Reaction::default(),
            Change::Show | Change::Update => {
                let Some(cur) = self.banners.current() else { return Reaction::default() };
                let (a, life) = (banner_activity(&cur.banner), cur.until - self.now);
                if ch == Change::Show {
                    // A new banner arrives afresh (bounce, announcement), even over the last.
                    if let Some(id) = self.banner_entry.take() {
                        self.arbiter.remove(id);
                    }
                }
                let p = self.arbiter.push_for(Kind::Notification, a, self.now, life);
                if p.arrival {
                    self.arrival = Some(p.id);
                }
                self.banner_entry = Some(p.id);
                changed
            }
            Change::Deadline => {
                if let (Some(id), Some(cur)) = (self.banner_entry, self.banners.current()) {
                    self.arbiter.set_deadline(id, cur.until);
                }
                Reaction { rearm: true, ..Default::default() }
            }
            Change::Gone => {
                if let Some(id) = self.banner_entry.take() {
                    self.arbiter.remove(id);
                }
                changed
            }
        }
    }

    /// When the next activity expires (clock seconds), if any.
    pub fn next_deadline(&self) -> Option<f64> {
        self.arbiter.next_deadline()
    }

    /// What else competes for the island: media (present / playing) and a running focus timer.
    /// Set before [`SystemState::apply_to`].
    pub fn set_sources(&mut self, media: Media, timer: bool) {
        self.arbiter.set_media(media);
        self.arbiter.set_timer(timer);
    }

    /// The focus timer's (remaining s, total s, running) while it is active:
    /// the paired island's ring and digits. Set before [`SystemState::apply_to`].
    pub fn set_timer_ring(&mut self, ring: Option<(f64, f64, bool)>) {
        self.timer_ring = ring;
    }

    /// Id of the latest push that was an arrival (ticks keep it): the island
    /// bounces / announces the activity with this id once.
    pub fn arrival(&self) -> Option<u64> {
        self.arrival
    }

    /// The arbiter's attached / detached slots in island terms (activities carry their ids).
    pub fn split(&self) -> Split<Activity> {
        split::split(&self.arbiter, |e| Activity { id: e.id, ..e.payload.clone() })
    }

    // ------------------------------------------------------------ display

    /// Idle pill status: the Keep Awake cup and the weather glance, then battery and / or
    /// "CPU x% · RAM y%", per the settings (empty = none).
    pub fn status_text(&self) -> String {
        let mut parts = crate::glance::idle_glance(self.awake.on, self.weather.as_ref());
        let th = self.settings.quota_thresholds();
        parts.extend(dyn_style::quota::idle_ring(&self.quota_readings(), &th, false).as_ref().map(crate::glance::quota_glance));
        if self.settings.show_battery {
            parts.extend(self.power.as_ref().and_then(battery_label));
        }
        if self.settings.show_cpu_ram {
            parts.extend(self.load.as_ref().map(load_label));
        }
        parts.join("  ")
    }

    /// (camera, microphone) in use, shown as dots when the setting is on.
    pub fn privacy_dots(&self) -> (bool, bool) {
        if self.settings.privacy_dots {
            (self.privacy.camera_in_use, self.privacy.mic_in_use)
        } else {
            (false, false)
        }
    }

    /// Write this module's share of the island content into `d`.
    pub fn apply_to(&mut self, d: &mut Display) {
        match self.settings.multi_activity {
            MultiActivity::Bubble => {
                let s = self.split();
                d.activity = s.activity;
                d.timer_attached = s.timer_attached;
                d.bubble = s.bubble;
                d.pair = None;
            }
            MultiActivity::Pair => self.apply_pair(d),
        }
        d.arrival = self.arrival;
        d.banner = self.banner().cloned();
        d.agent_ask = self.agent_ask().cloned();
        d.status = self.status_text();
        d.privacy = self.privacy_dots();
        d.monitor = self.monitor();
        d.quota_rows = self.quota_rows(unix_now());
    }

    /// Side by side (`dyn_core::pair`): the leading side is what the island
    /// shows today for one activity (its activity, or media / the timer over
    /// the compact pill), the trailing side a [`PairSlot`]; a whole-island
    /// kind takes the island alone (the pair waits on its sides). Never a
    /// bubble.
    fn apply_pair(&mut self, d: &mut Display) {
        use dyn_core::pair::{Member, Side, View};
        let view = self.pair.update(&self.arbiter);
        self.track_since();
        d.bubble = None;
        d.activity = None;
        d.timer_attached = false;
        d.pair = None;
        match view {
            View::Empty => {}
            View::Takeover(id) => d.activity = self.entry_activity(id),
            _ => {
                if let Some(o) = view.at(Side::Leading) {
                    d.activity = self.occupant_activity(&o);
                    d.timer_attached = o.member == Member::Timer && self.arbiter.media() != Media::None;
                }
                d.pair = view.at(Side::Trailing).map(|o| self.pair_slot(&o));
            }
        }
    }

    fn entry_activity(&self, id: u64) -> Option<Activity> {
        self.arbiter.get(id).map(|e| Activity { id: e.id, ..e.payload.clone() })
    }

    /// The activity behind an occupant (none for media and the timer); folded
    /// agent sessions say how many (`×2`).
    fn occupant_activity(&self, o: &dyn_core::pair::Occupant) -> Option<Activity> {
        let dyn_core::activity::Slot::Activity(id) = o.slot else { return None };
        let mut a = self.entry_activity(id)?;
        if o.count > 1 {
            a.text = format!("{} \u{d7}{}", a.text, o.count);
        }
        Some(a)
    }

    /// Remember when each member on a side came on; forget the others.
    fn track_since(&mut self) {
        let (lead, trail) = self.pair.sides();
        let now = self.now;
        self.since.retain(|(m, _)| Some(*m) == lead || Some(*m) == trail);
        for m in [lead, trail].into_iter().flatten() {
            if !self.since.iter().any(|(x, _)| *x == m) {
                self.since.push((m, now));
            }
        }
    }

    /// What the trailing side shows for `o`.
    fn pair_slot(&self, o: &dyn_core::pair::Occupant) -> PairSlot {
        use dyn_core::pair::{self as pr, Member, SlotContent};
        // A working side counts from its run's start (`Entry::since`).
        let since = dyn_core::pair::started(&self.arbiter, o).or_else(|| self.since.iter().find(|(m, _)| *m == o.member).map(|(_, t)| *t));
        let elapsed = since.map(|t| (self.now - t).max(0.0));
        let activity = self.occupant_activity(&dyn_core::pair::Occupant { count: 1, ..*o });
        let (icon, tint) = activity.as_ref().map_or((String::new(), (1.0, 1.0, 1.0)), |a| (a.icon.clone(), a.tint));
        let level = activity.as_ref().and_then(|a| a.level);
        let mut slot = PairSlot { member: o.member, content: SlotContent::glyph(""), icon, tint, ring_secs: None, since: None, activity };
        match o.member {
            Member::Media => slot.content = SlotContent::media(self.arbiter.media() == Media::Playing),
            Member::Timer => {
                let (left, total, running) = self.timer_ring.unwrap_or((0.0, 0.0, false));
                slot.content = SlotContent::timer(left, total, running);
                slot.icon = "timer".into();
                slot.tint = dyn_style::look::SYSTEM_ORANGE;
                slot.ring_secs = running.then_some(left);
            }
            Member::Agents => {
                slot.content = SlotContent::working(pr::DEV_SYMBOL, elapsed, o.count);
                slot.since = since;
            }
            Member::Activity(Kind::Download, _) => slot.content = SlotContent::download(level),
            Member::Activity(Kind::Meeting, _) => {
                let text = slot.activity.as_ref().map_or("", |a| a.text.as_str());
                slot.content = SlotContent::meeting(meeting_countdown(text));
            }
            Member::Activity(Kind::DevRunning, _) => {
                slot.content = SlotContent::working(pr::DEV_SYMBOL, elapsed, 1);
                slot.since = since;
            }
            Member::Activity(Kind::Charging, _) => slot.content = SlotContent::transient("", level.map(pr::percent_value)),
            Member::Activity(..) => {}
        }
        slot
    }

    /// The AI quota readings shown (Claude first).
    pub fn quota_readings(&self) -> Vec<dyn_core::quota::QuotaReading> {
        self.quota.iter().flatten().cloned().collect()
    }

    /// The System page's AI usage rows at `now` (Unix seconds).
    pub fn quota_rows(&self, now: i64) -> Vec<sysmon::Row> {
        dyn_style::quota::rows(&self.quota_readings(), &self.settings.quota_thresholds(), self.settings.language, now)
    }

    /// What the System page shows: the latest CPU / RAM sample and the battery (if the PC has one).
    pub fn monitor(&self) -> sysmon::Reading {
        sysmon::Reading {
            load: self.load.map(|l| sysmon::Load { cpu: l.cpu, mem_used: l.mem_used_bytes, mem_total: l.mem_total_bytes }),
            battery: self
                .power
                .filter(|p| p.has_battery)
                .map(|p| sysmon::Battery { percent: p.percent, charging: p.charging }),
        }
    }

    // ------------------------------------------------------------ load sampling

    /// CPU/RAM is sampled (every 2 s) only while something shows it: the floating idle pill
    /// with "CPU & RAM" on (`floating_idle_visible`), or the System page
    /// (`system_page_visible`) — and never while the island is hidden for a fullscreen app
    /// ([`sysmon::wants_load_sampling`]). Hand the answer to [`SystemHooks::set_load_sampling`]
    /// after every refresh; it forwards changes only.
    pub fn wants_load_sampling(&self, floating_idle_visible: bool, system_page_visible: bool) -> bool {
        sysmon::wants_load_sampling(
            self.settings.show_cpu_ram && floating_idle_visible,
            system_page_visible,
            self.suppressed(),
        )
    }
}

// ---------------------------------------------------------------- activity builders

/// The meeting pill's countdown from its words ("in 5 min", "ends in 10
/// min", "now"): the minutes are the only number in them.
fn meeting_countdown(words: &str) -> dyn_core::calendar::Countdown {
    let digits: String = words.chars().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).collect();
    digits.parse().map_or(dyn_core::calendar::Countdown::Now, dyn_core::calendar::Countdown::In)
}

/// Truncate to `max` characters, ending in an ellipsis.
pub fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max.saturating_sub(1)).collect::<String>())
    }
}

/// SF Symbol name of the volume glyph for a level (see `icons.rs`).
/// Slashed only when muted (as macOS); volume 0 is the low wave ("Volume 0%").
pub fn volume_icon(level: f32, muted: bool) -> &'static str {
    if muted {
        "speaker.slash.fill"
    } else if level < 0.34 {
        "speaker.wave.1.fill"
    } else if level < 0.67 {
        "speaker.wave.2.fill"
    } else {
        "speaker.wave.3.fill"
    }
}

/// The arbiter kind of a HUD.
pub fn hud_kind(k: HudKind) -> Kind {
    match k {
        HudKind::Volume => Kind::Volume,
        HudKind::Brightness => Kind::Brightness,
        HudKind::KeyboardBacklight => Kind::KeyboardBacklight,
        HudKind::CapsLock | HudKind::NumLock => Kind::LockKey,
    }
}

/// On Windows these HUDs come only from the monitor's system HUD sources
/// (`system.system_huds`): the lock keys and the laptop panel's brightness.
pub fn is_system_hud(k: HudKind) -> bool {
    k.is_lock_key() || k == HudKind::Brightness
}

/// Caps / Num Lock: the key's glyph and "Caps Lock on" / "… off", bright when
/// on, dim when off (`level` 1.0 = on).
pub fn lock_activity(h: HudState, lang: Language) -> Activity {
    let on = h.level >= 0.5;
    let (icon, key) = match (h.kind, on) {
        (HudKind::NumLock, true) => ("number.square.fill", "island.num_lock.on"),
        (HudKind::NumLock, false) => ("number.square", "island.num_lock.off"),
        (_, true) => ("capslock.fill", "island.caps_lock.on"),
        (_, false) => ("capslock", "island.caps_lock.off"),
    };
    Activity {
        icon: icon.into(),
        text: t_in(lang, key).into(),
        level: None,
        tint: if on { (1.0, 1.0, 1.0) } else { LOCK_OFF_TINT },
        command: None, id: 0,
    }
}

/// A lock key turned off: dimmed.
const LOCK_OFF_TINT: (f64, f64, f64) = (0.6, 0.6, 0.64);
/// A USB device plugged in (green) / removed (red).
const DEVICE_IN_TINT: (f64, f64, f64) = (0.2, 0.83, 0.6);
const DEVICE_OUT_TINT: (f64, f64, f64) = (0.97, 0.44, 0.44);

/// "SanDisk Cruzer connected" / "… removed" with the USB glyph.
pub fn device_activity(d: &DeviceEvent, lang: Language) -> Activity {
    let name = d.name.trim();
    let name = if name.is_empty() { t_in(lang, "island.device.unnamed").to_string() } else { short(name, 16) };
    let key = if d.connected { "island.device.connected" } else { "island.device.removed" };
    Activity {
        icon: if d.connected { "cable.connector".into() } else { "cable.connector.slash".into() },
        text: t_in(lang, key).replace("{n}", &name),
        level: None,
        tint: if d.connected { DEVICE_IN_TINT } else { DEVICE_OUT_TINT },
        command: None, id: 0,
    }
}

/// The HUD activity: icon + level bar, no text (id assigned by the arbiter on push).
pub fn hud_activity(h: HudState) -> Activity {
    let icon = match h.kind {
        HudKind::Volume => volume_icon(h.level, h.muted),
        HudKind::Brightness => "sun.max.fill",
        HudKind::KeyboardBacklight => "light.max",
        HudKind::CapsLock => "capslock.fill",
        HudKind::NumLock => "number.square.fill",
    };
    Activity {
        icon: icon.into(),
        // Not drawn (the bar replaces the text); tells a screen reader a
        // mute from volume 0 (`dyn_style::speech::speech`).
        text: if h.muted { dyn_style::speech::MUTED.into() } else { String::new() },
        level: Some(if h.muted { 0.0 } else { h.level }),
        tint: (1.0, 1.0, 1.0),
        command: None, id: 0,
    }
}

/// A notification banner's activity: the bell (its bubble glyph) in the brand
/// colour; the island draws the banner itself from `Display::banner`.
pub fn banner_activity(b: &Banner) -> Activity {
    Activity {
        icon: banner::ICON.into(),
        text: short(&format!("{}: {}", b.app, b.title), 60),
        level: None,
        tint: banner::accent_rgb(b.accent),
        command: None, id: 0,
    }
}

/// "85%" with the charging bolt, level bar at the charge.
pub fn power_activity(p: &PowerState) -> Activity {
    Activity {
        icon: if p.percent >= 100 { "battery.100.bolt".into() } else { "battery.75.bolt".into() },
        text: format!("{}%", p.percent),
        level: Some(f32::from(p.percent) / 100.0),
        tint: dyn_style::look::SYSTEM_GREEN,
        command: None, id: 0,
    }
}

/// "AirPods · 80%" / "AirPods" / "AirPods ✕", earbuds glyph for AirPods else headphones.
pub fn bluetooth_activity(b: &BluetoothEvent) -> Activity {
    let text = match (b.connected, b.battery) {
        (true, Some(pct)) => format!("{} · {pct}%", short(&b.name, 14)),
        (true, None) => short(&b.name, 18),
        (false, _) => format!("{} ✕", short(&b.name, 16)),
    };
    Activity {
        icon: if b.name.to_lowercase().contains("airpods") { "airpods".into() } else { "headphones".into() },
        text,
        level: None,
        tint: if b.connected { (0.35, 0.65, 1.0) } else { (0.7, 0.7, 0.75) },
        command: None, id: 0,
    }
}

/// The visualizer listens to the output (WASAPI loopback) only while a live
/// style's equalizer is on screen and moving: compact, playing, not hidden.
pub fn wants_spectrum(style: dyn_settings::VisualizerStyle, eq_running: bool) -> bool {
    style.is_live() && eq_running
}

/// Scroll-volume: from the live `volume` / `muted`, one step up or down on the 1/16 grid.
/// Returns the new level and whether the device is still muted afterwards (the volume
/// setter unmutes only when it raises the volume above zero, like macOS).
pub fn nudge_target(volume: f32, muted: bool, up: bool) -> (f32, bool) {
    let target = ((volume / VOLUME_STEP).round() * VOLUME_STEP + if up { VOLUME_STEP } else { -VOLUME_STEP })
        .clamp(0.0, 1.0);
    let unmutes = target > 0.0 && target > volume + 1e-4;
    (target, muted && !unmutes)
}

// ---------------------------------------------------------------- Windows part

/// The system observers: `SystemMonitor` (power, audio, Bluetooth, privacy, load) and the
/// event-driven fullscreen hook. Everything reports through the same `sink` (which hops to the
/// controller's thread); dropping stops both.
pub struct SystemHooks {
    // Field order is drop order: the hook thread first.
    _fullscreen: foreground::FullscreenWatcher,
    monitor: dyn_win_system::SystemMonitor,
    /// Loopback spectrum for the visualizer (parked until [`SystemHooks::set_spectrum`]).
    spectrum: dyn_win_system::SpectrumMonitor,
    /// Sampling as last told to the monitor (`None` = never told; it starts off).
    load_on: std::cell::Cell<Option<bool>>,
    /// System HUD sources as last told to the monitor (they start off).
    huds_on: std::cell::Cell<Option<bool>>,
}

impl SystemHooks {
    /// Start the monitor (initial `Power` / `Audio` / `Privacy` events arrive right away) and
    /// the foreground hook. `panel_hwnd` is the island window (`Panel::hwnd().0 as isize`):
    /// fullscreen means a fullscreen app on *its* monitor. The hook emits `Event::Fullscreen`
    /// on changes only (and once at start when a fullscreen app is already frontmost).
    pub fn start(sink: EventSink, panel_hwnd: isize) -> SystemHooks {
        let monitor = dyn_win_system::SystemMonitor::start(sink.clone());
        let spectrum = dyn_win_system::SpectrumMonitor::start(sink.clone());
        let fullscreen = foreground::FullscreenWatcher::start(sink, panel_hwnd);
        SystemHooks {
            _fullscreen: fullscreen,
            monitor,
            spectrum,
            load_on: std::cell::Cell::new(None),
            huds_on: std::cell::Cell::new(None),
        }
    }

    /// Caps / Num Lock, laptop brightness and USB device sources on or off
    /// (`system.system_huds`). Only a change reaches the monitor.
    pub fn set_system_huds(&self, on: bool) {
        if load_change(&self.huds_on, on) {
            self.monitor.set_system_huds(on);
        }
    }

    /// Listen to the output for the visualizer (`true`) or park the capture (`false`):
    /// only while a live style's equalizer is on screen and media plays (see
    /// [`wants_spectrum`]). Repeated calls are no-ops.
    pub fn set_spectrum(&self, on: bool) {
        if self.spectrum.is_active() != on {
            // One line per switch (the release log): shows the capture stops when it should.
            eprintln!("22nd Dynamic: visualizer: spectrum {}", if on { "on" } else { "off" });
            self.spectrum.set_active(on);
        }
    }

    /// `system.replace_windows_osd`: hide Windows' own volume / brightness flyout (a repeat of
    /// the same value costs nothing).
    pub fn set_replace_windows_osd(&self, on: bool) {
        self.monitor.set_replace_windows_osd(on);
    }

    /// Turn CPU/RAM sampling (every 2 s, `Event::Load`) on or off; see
    /// [`SystemState::wants_load_sampling`]. Only a change reaches the monitor.
    pub fn set_load_sampling(&self, on: bool) {
        if load_change(&self.load_on, on) {
            if std::env::var_os("DYN_DEBUG").is_some() {
                eprintln!("[load] sampling {}", if on { "on" } else { "off" });
            }
            self.monitor.set_load_sampling(on);
        }
    }
}

/// Record `on` as the sampling state; true if it differs from the last one (the monitor
/// starts with sampling off, so a first `false` is no change).
fn load_change(last: &std::cell::Cell<Option<bool>>, on: bool) -> bool {
    let was = last.replace(Some(on)).unwrap_or(false);
    was != on
}

/// Scroll over the island = volume, in 1/16 steps. Reads the *live* default device, sets the
/// new level and returns the HUD to show (route it through
/// `SystemState::handle(&Event::Hud(h))`: this app's own volume changes produce no `Hud`
/// event, only `Audio`). `None` when there is no output device or the change failed.
pub fn nudge_volume(up: bool) -> Option<HudState> {
    let (volume, muted) = dyn_win_system::read_volume()?;
    let (target, still_muted) = nudge_target(volume, muted, up);
    dyn_win_system::set_volume(target).ok()?;
    Some(HudState { kind: HudKind::Volume, level: target, muted: still_muted })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::split::Bubble;
    use dyn_core::activity::{ACTIVITY_SECS, FOCUS_DONE_SECS, HUD_SECS};
    use dyn_core::{AudioDevice, AudioDeviceKind};

    fn power(percent: u8, charging: bool, on_ac: bool, has_battery: bool) -> PowerState {
        PowerState { has_battery, percent, charging, on_ac, minutes_remaining: None }
    }

    fn on_battery(percent: u8) -> Event {
        Event::Power(power(percent, false, false, true))
    }

    fn plugged(percent: u8) -> Event {
        Event::Power(power(percent, true, true, true))
    }

    fn bt(name: &str, connected: bool, battery: Option<u8>) -> BluetoothEvent {
        BluetoothEvent { name: name.into(), connected, battery, announce: true }
    }

    fn state() -> SystemState {
        SystemState::new(Settings::default())
    }

    /// The split bubble for the second activity (`island.multi_activity`).
    fn bubble() -> SystemState {
        with(|c| c.multi_activity = MultiActivity::Bubble)
    }

    fn with(f: impl FnOnce(&mut Settings)) -> SystemState {
        let mut s = Settings::default();
        f(&mut s);
        SystemState::new(s)
    }

    fn audio(default: Option<u32>, kind: AudioDeviceKind, volume: f32) -> AudioState {
        AudioState {
            default_output: default,
            outputs: vec![AudioDevice { id: 1, name: "Out".into(), kind, ..Default::default() }],
            volume,
            muted: false,
        }
    }

    fn load(cpu: f32) -> Event {
        Event::Load(LoadSample { cpu, mem_used_bytes: 8 << 30, mem_total_bytes: 16 << 30 })
    }

    // ---- settings

    #[test]
    fn settings_follow_the_config_defaults() {
        let s = Settings::default();
        assert!(s.charging_activity && s.bluetooth_activity && s.show_battery);
        assert!(!s.show_cpu_ram);
        assert!(s.privacy_dots && s.fullscreen_autohide);
        let mut c = Config::default();
        c.system.charging_activity = false;
        c.island.show_cpu_ram = true;
        let s = Settings::from_config(&c);
        assert!(!s.charging_activity && s.show_cpu_ram);
    }

    // ---- volume HUD

    #[test]
    fn volume_icon_thresholds() {
        assert_eq!(volume_icon(0.0, false), "speaker.wave.1.fill", "volume 0 is not muted");
        assert_eq!(volume_icon(0.5, true), "speaker.slash.fill");
        assert_eq!(volume_icon(0.01, false), "speaker.wave.1.fill");
        assert_eq!(volume_icon(0.339, false), "speaker.wave.1.fill");
        assert_eq!(volume_icon(0.34, false), "speaker.wave.2.fill");
        assert_eq!(volume_icon(0.669, false), "speaker.wave.2.fill");
        assert_eq!(volume_icon(0.67, false), "speaker.wave.3.fill");
        assert_eq!(volume_icon(1.0, false), "speaker.wave.3.fill");
    }

    #[test]
    fn hud_activity_shapes() {
        let a = hud_activity(HudState { kind: HudKind::Volume, level: 0.62, muted: false });
        assert_eq!(a.icon, "speaker.wave.2.fill");
        assert_eq!(a.level, Some(0.62));
        assert_eq!(a.text, "");
        assert_eq!(a.tint, (1.0, 1.0, 1.0));
        // Muted: slash icon and an empty bar, whatever the stored level.
        let m = hud_activity(HudState { kind: HudKind::Volume, level: 0.62, muted: true });
        assert_eq!((m.icon.as_str(), m.level), ("speaker.slash.fill", Some(0.0)));
        assert_eq!(m.text, dyn_style::speech::MUTED, "spoken, not drawn");
        let b = hud_activity(HudState { kind: HudKind::Brightness, level: 0.3, muted: false });
        assert_eq!(b.icon, "sun.max.fill");
        let k = hud_activity(HudState { kind: HudKind::KeyboardBacklight, level: 0.3, muted: false });
        assert_eq!(k.icon, "light.max");
    }

    fn hud(level: f32) -> Event {
        Event::Hud(HudState { kind: HudKind::Volume, level, muted: false })
    }

    #[test]
    fn hud_event_shows_for_hud_secs_with_fresh_id() {
        let mut s = state();
        let r1 = s.at(10.0).handle(&hud(1.0));
        let id1 = s.activity().unwrap().id;
        assert!(r1.refresh && r1.rearm);
        assert_eq!(s.arrival(), Some(id1), "an arrival");
        assert_eq!(s.next_deadline(), Some(10.0 + HUD_SECS));
        // The same HUD again (volume already at 100%) is re-shown with a new id,
        // but it is a tick, not an arrival.
        let r2 = s.at(10.5).handle(&hud(1.0));
        let id2 = s.activity().unwrap().id;
        assert_ne!(id1, id2);
        assert!(r2.rearm);
        assert_eq!(s.arrival(), Some(id1), "a tick keeps the arrival id");
        assert_eq!(s.next_deadline(), Some(10.5 + HUD_SECS), "a tick extends the life");
    }

    #[test]
    fn an_activity_returning_from_under_a_hud_is_not_an_arrival() {
        let mut s = state();
        s.handle(&on_battery(85));
        s.at(0.0).handle(&plugged(85));
        let charging = s.activity().unwrap().id;
        assert_eq!(s.arrival(), Some(charging));
        s.at(0.3).handle(&hud(0.5));
        let hud_id = s.activity().unwrap().id;
        assert_eq!(s.arrival(), Some(hud_id));
        assert!(s.expire(0.3 + HUD_SECS));
        // Charging is attached again with its old id; the latest arrival is
        // still the HUD's, so the island neither bounces nor speaks it again.
        let mut d = Display::default();
        s.apply_to(&mut d);
        assert_eq!(d.activity.as_ref().map(|a| a.id), Some(charging));
        assert_eq!(d.arrival, Some(hud_id));
        let mut cues = crate::split::Cues::default();
        assert!(cues.take(Some(hud_id), Some(hud_id), None).attached, "the HUD bounced");
        assert_eq!(cues.take(d.arrival, Some(charging), None), crate::split::Cue::default());
    }

    #[test]
    fn a_swiped_away_activity_goes_at_once_and_the_next_shows() {
        let mut s = state();
        s.handle(&on_battery(85));
        s.at(0.0).handle(&plugged(85));
        let charging = s.activity().unwrap().id;
        s.at(0.3).handle(&hud(0.5));
        let hud_id = s.activity().unwrap().id;
        let r = s.at(0.4).dismiss(hud_id);
        assert!(r.refresh && r.rearm);
        assert_eq!(s.activity().map(|a| a.id), Some(charging), "the one under it comes back");
        assert_eq!(s.dismiss(hud_id), Reaction::default(), "already gone");
        s.dismiss(charging);
        assert!(s.activity().is_none());
    }

    #[test]
    fn hud_kinds_map_to_the_arbiter() {
        assert_eq!(hud_kind(HudKind::Volume), Kind::Volume);
        assert_eq!(hud_kind(HudKind::Brightness), Kind::Brightness);
        assert_eq!(hud_kind(HudKind::KeyboardBacklight), Kind::KeyboardBacklight);
        assert_eq!(hud_kind(HudKind::CapsLock), Kind::LockKey);
        assert_eq!(hud_kind(HudKind::NumLock), Kind::LockKey);
    }

    // ---- system HUDs (lock keys, brightness, USB)

    fn lock(kind: HudKind, on: bool) -> Event {
        Event::Hud(HudState { kind, level: if on { 1.0 } else { 0.0 }, muted: false })
    }

    fn usb(name: &str, connected: bool) -> Event {
        Event::Device(DeviceEvent { name: name.into(), kind: dyn_core::DeviceKind::Usb, connected })
    }

    #[test]
    fn lock_keys_show_glyph_and_on_off_text() {
        let on = lock_activity(HudState { kind: HudKind::CapsLock, level: 1.0, muted: false }, Language::En);
        assert_eq!((on.icon.as_str(), on.text.as_str(), on.level), ("capslock.fill", "Caps Lock on", None));
        assert_eq!(on.tint, (1.0, 1.0, 1.0));
        let off = lock_activity(HudState { kind: HudKind::CapsLock, level: 0.0, muted: false }, Language::En);
        assert_eq!((off.icon.as_str(), off.text.as_str()), ("capslock", "Caps Lock off"));
        assert_ne!(off.tint, on.tint, "dim when off");
        let num = lock_activity(HudState { kind: HudKind::NumLock, level: 1.0, muted: false }, Language::Vi);
        assert_eq!((num.icon.as_str(), num.text.as_str()), ("number.square.fill", "Num Lock bật"));
        let num = lock_activity(HudState { kind: HudKind::NumLock, level: 0.0, muted: false }, Language::Zh);
        assert_eq!((num.icon.as_str(), num.text.as_str()), ("number.square", "数字锁定已关闭"));
    }

    #[test]
    fn devices_show_their_name() {
        let d = DeviceEvent { name: " SanDisk Cruzer ".into(), kind: dyn_core::DeviceKind::Usb, connected: true };
        let a = device_activity(&d, Language::En);
        assert_eq!((a.icon.as_str(), a.text.as_str()), ("cable.connector", "SanDisk Cruzer connected"));
        let gone = device_activity(&DeviceEvent { connected: false, ..d.clone() }, Language::Vi);
        assert_eq!((gone.icon.as_str(), gone.text.as_str()), ("cable.connector.slash", "Đã tháo SanDisk Cruzer"));
        assert_ne!(a.tint, gone.tint);
        let long = DeviceEvent { name: "Generic Mass Storage Device Of Doom".into(), ..d.clone() };
        assert_eq!(device_activity(&long, Language::En).text, "Generic Mass St… connected");
        let unnamed = DeviceEvent { name: "  ".into(), ..d };
        assert_eq!(device_activity(&unnamed, Language::En).text, "USB device connected");
    }

    #[test]
    fn system_huds_go_through_the_arbiter_when_on() {
        let mut s = state();
        assert!(s.settings().system_huds, "on by default");
        let r = s.at(1.0).handle(&lock(HudKind::CapsLock, true));
        assert!(r.refresh && r.rearm);
        assert_eq!(s.activity().unwrap().text, "Caps Lock on");
        assert_eq!(s.next_deadline(), Some(1.0 + HUD_SECS));
        // A volume HUD replaces it (same HUD slot).
        s.at(1.2).handle(&hud(0.5));
        assert_eq!(s.activity().unwrap().icon, "speaker.wave.2.fill");
        assert!(s.expire(1.2 + HUD_SECS) && s.activity().is_none());
        s.at(5.0).handle(&usb("Kingston", true));
        assert_eq!(s.activity().unwrap().text, "Kingston connected");
        assert_eq!(s.next_deadline(), Some(5.0 + dyn_style::alert::DWELL), "an alert card");
        s.at(6.0).handle(&Event::Hud(HudState { kind: HudKind::Brightness, level: 0.4, muted: false }));
        assert_eq!(s.activity().unwrap().level, Some(0.4), "brightness: an alert over the device");
    }

    #[test]
    fn system_huds_off_shows_nothing_but_volume() {
        let mut s = with(|s| s.system_huds = false);
        for ev in [
            lock(HudKind::CapsLock, true),
            lock(HudKind::NumLock, false),
            usb("Kingston", true),
            Event::Hud(HudState { kind: HudKind::Brightness, level: 0.4, muted: false }),
        ] {
            assert_eq!(s.at(1.0).handle(&ev), Reaction::default(), "{ev:?}");
            assert!(s.activity().is_none());
        }
        s.at(1.0).handle(&hud(0.5));
        assert!(s.activity().is_some(), "volume is not a system HUD");
        assert!(!is_system_hud(HudKind::Volume) && !is_system_hud(HudKind::KeyboardBacklight));
    }

    #[test]
    fn hud_texts_follow_the_language() {
        let mut s = with(|s| s.language = Language::Vi);
        s.at(0.0).handle(&lock(HudKind::CapsLock, false));
        assert_eq!(s.activity().unwrap().text, "Caps Lock tắt");
    }

    // ---- visualizer

    #[test]
    fn spectrum_only_for_live_styles_on_screen() {
        use dyn_settings::VisualizerStyle as V;
        assert!(wants_spectrum(V::Bars, true) && wants_spectrum(V::Pulse, true));
        assert!(!wants_spectrum(V::Classic, true) && !wants_spectrum(V::Off, true));
        for style in V::ALL {
            assert!(!wants_spectrum(style, false), "{style:?}: not on screen / not playing");
        }
    }

    // ---- activities (arbiter)

    #[test]
    fn expiry_keeps_a_newer_tick_and_is_idempotent() {
        let mut s = state();
        s.at(0.0).handle(&hud(0.2));
        s.at(1.0).handle(&hud(0.4));
        // The timer armed for the first push fires: the tick extended the HUD.
        assert!(!s.expire(HUD_SECS));
        assert!(s.activity().is_some());
        assert_eq!(s.next_deadline(), Some(1.0 + HUD_SECS), "re-arm for the newer one");
        assert!(s.expire(1.0 + HUD_SECS));
        assert!(s.activity().is_none());
        assert_eq!(s.next_deadline(), None);
        // Firing twice does nothing.
        assert!(!s.expire(1.0 + HUD_SECS));
    }

    fn note(app: &str, title: &str) -> Event {
        Event::Notification(Banner {
            id: 1,
            app: app.into(),
            title: title.into(),
            body: String::new(),
            icon: None,
            accent: 0x0084FF,
            badge: "M",
            unread: 0,
            target: dyn_core::BannerTarget { window: 0, hint: app.into() },
            otp: None,
            join: None,
            update: false,
        })
    }

    #[test]
    fn a_banner_takes_the_island_over_media_for_its_duration() {
        let mut s = with(|c| {
            c.notification_ms = 4000;
            c.multi_activity = MultiActivity::Bubble;
        });
        s.set_sources(Media::Playing, false);
        let r = s.at(1.0).handle(&note("Messenger", "An"));
        assert!(r.refresh && r.rearm);
        let mut d = Display::default();
        s.apply_to(&mut d);
        assert_eq!(d.activity.as_ref().map(|a| a.icon.as_str()), Some(banner::ICON));
        assert_eq!(d.banner.as_ref().map(|b| b.title.as_str()), Some("An"));
        assert!(matches!(d.bubble, Some(Bubble::Media)), "media waits in the bubble");
        assert_eq!(d.arrival, d.activity.as_ref().map(|a| a.id));
        assert_eq!(s.next_deadline(), Some(5.0));
        assert!(s.expire(5.0));
        s.apply_to(&mut d);
        assert!(d.activity.is_none() && d.banner.is_none());
        assert_eq!(s.next_deadline(), None);
    }

    #[test]
    fn banners_queue_hover_holds_and_dismiss_shows_the_next() {
        let mut s = state();
        s.at(0.0).handle(&note("Zalo", "A"));
        s.at(0.5).handle(&note("Discord", "B"));
        assert_eq!(s.next_deadline(), Some(banner::MIN_SECS), "A cut short for B");
        s.set_hovered(true);
        assert!(!s.expire(banner::MIN_SECS), "hovered: A stays");
        assert_eq!(s.banner().unwrap().title, "A");
        assert_eq!(s.next_deadline(), Some(banner::MIN_SECS + banner::GRACE_SECS));
        s.set_hovered(false);
        let first = s.activity().unwrap().id;
        assert!(s.expire(banner::MIN_SECS + banner::GRACE_SECS));
        assert_eq!(s.banner().unwrap().title, "B");
        let second = s.activity().unwrap();
        assert_ne!(second.id, first);
        assert_eq!(s.arrival(), Some(second.id), "the next banner arrives afresh");
        let r = s.at(4.0).dismiss_banner();
        assert!(r.refresh);
        assert!(s.banner().is_none() && s.activity().is_none());
    }

    #[test]
    fn banners_respect_the_switch_and_fullscreen() {
        let mut s = with(|c| c.notifications = false);
        assert_eq!(s.at(0.0).handle(&note("Zalo", "A")), Reaction::default());
        assert!(s.banner().is_none());
        let mut s = state();
        s.at(0.0).handle(&note("Zalo", "A"));
        // Turning banners off drops the shown one.
        let r = s.apply_settings(Settings { notifications: false, ..Settings::default() });
        assert!(r.refresh && s.banner().is_none() && s.activity().is_none());
        // A fullscreen app (auto-hide on) drops it too, and later ones are ignored.
        let mut s = state();
        s.at(0.0).handle(&note("Zalo", "A"));
        s.handle(&Event::Fullscreen(true));
        assert!(s.banner().is_none());
        s.at(1.0).handle(&note("Zalo", "B"));
        assert!(s.banner().is_none());
        s.handle(&Event::Fullscreen(false));
        s.at(2.0).handle(&note("Zalo", "C"));
        assert_eq!(s.banner().unwrap().title, "C");
    }

    #[test]
    fn a_hud_covers_the_banner_which_comes_back() {
        let mut s = bubble();
        s.at(0.0).handle(&note("Zalo", "A"));
        s.at(0.5).handle(&hud(0.5));
        let mut d = Display::default();
        s.apply_to(&mut d);
        assert_ne!(d.activity.as_ref().unwrap().icon, banner::ICON);
        match &d.bubble {
            Some(Bubble::Activity(a)) => assert_eq!(a.icon, banner::ICON),
            b => panic!("bubble {b:?}"),
        }
        s.expire(0.5 + HUD_SECS);
        s.apply_to(&mut d);
        assert_eq!(d.activity.as_ref().unwrap().icon, banner::ICON);
    }

    #[test]
    fn an_alert_dwells_and_hover_pauses_it() {
        use dyn_style::alert::DWELL;
        let mut s = state();
        let done = crate::pages::focus_done_activity(Language::En, 0);
        s.at(2.0).push(Kind::FocusDone, done);
        assert_eq!(s.next_deadline(), Some(2.0 + DWELL), "the card's dwell");
        // Hovered after 1 s: held as long as the pointer stays.
        s.at(3.0).set_hovered(true);
        assert!(!s.expire(2.0 + DWELL + 10.0) && s.activity().is_some());
        // Left 10 s later: the remaining 2.5 s run from there.
        s.at(13.0).set_hovered(false);
        assert_eq!(s.next_deadline(), Some(13.0 + DWELL - 1.0));
        assert!(s.expire(13.0 + DWELL));
        assert!(s.activity().is_none());
        // A HUD is not an alert: its own duration.
        s.at(20.0).push(Kind::Volume, hud_activity(HudState { kind: HudKind::Volume, level: 0.5, muted: false }));
        assert_eq!(s.next_deadline(), Some(20.0 + HUD_SECS));
    }

    #[test]
    fn controller_activities_go_through_the_arbiter() {
        let mut s = state();
        let done = Activity {
            icon: "checkmark.circle.fill".into(),
            text: "Done".into(),
            level: None,
            tint: (1.0, 0.7, 0.25),
            command: None, id: 0,
        };
        let r = s.at(2.0).push(Kind::FocusDone, done);
        assert!(r.refresh && r.rearm);
        let _ = FOCUS_DONE_SECS;
        assert_eq!(s.next_deadline(), Some(2.0 + dyn_style::alert::DWELL), "an alert card");
        assert_eq!(s.activity().unwrap().text, "Done");
        assert_ne!(s.activity().unwrap().id, 0, "the id is assigned by the arbiter");
    }

    #[test]
    fn charging_with_music_playing_goes_to_the_bubble() {
        let mut s = bubble();
        s.set_sources(Media::Playing, false);
        s.handle(&on_battery(85));
        s.at(0.0).handle(&plugged(85));
        let mut d = Display::default();
        s.apply_to(&mut d);
        assert!(d.activity.is_none(), "media keeps the island");
        match &d.bubble {
            Some(Bubble::Activity(a)) => assert_eq!(a.text, "85%"),
            b => panic!("bubble {b:?}"),
        }
        // A HUD on top: attached, and the art takes the bubble; the charging
        // activity comes back to the bubble when the HUD ends.
        s.at(0.5).handle(&hud(0.5));
        s.apply_to(&mut d);
        assert!(d.activity.as_ref().is_some_and(|a| a.icon.starts_with("speaker")));
        assert_eq!(d.bubble, Some(Bubble::Media));
        assert!(s.expire(0.5 + HUD_SECS));
        s.apply_to(&mut d);
        assert!(d.activity.is_none());
        assert!(matches!(d.bubble, Some(Bubble::Activity(_))));
        assert!(s.expire(ACTIVITY_SECS + 1.0));
        s.apply_to(&mut d);
        assert_eq!(d.bubble, None);
    }

    #[test]
    fn paused_media_with_a_timer_attaches_the_timer() {
        let mut s = bubble();
        let mut d = Display::default();
        s.set_sources(Media::Paused, true);
        s.apply_to(&mut d);
        assert!(d.timer_attached);
        assert_eq!(d.bubble, Some(Bubble::Media));
        s.set_sources(Media::Playing, true);
        s.apply_to(&mut d);
        assert!(!d.timer_attached);
        assert_eq!(d.bubble, Some(Bubble::Timer));
    }

    // ---- side by side (`island.multi_activity = pair`)

    #[test]
    fn side_by_side_is_the_default_and_never_splits_a_bubble() {
        let mut s = state();
        assert_eq!(s.settings().multi_activity, MultiActivity::Pair);
        s.set_sources(Media::Playing, false);
        s.handle(&on_battery(85));
        s.at(0.0).handle(&plugged(85));
        let mut d = Display::default();
        s.apply_to(&mut d);
        assert!(d.activity.is_none(), "media keeps the leading side (the compact pill)");
        assert_eq!(d.bubble, None);
        let p = d.pair.expect("charging borrows the trailing side");
        assert!(p.activity.as_ref().is_some_and(|a| a.text == "85%"));
        assert_eq!(p.content.value.as_deref(), Some("85%"));
    }

    #[test]
    fn media_and_timer_pair_on_sticky_sides() {
        let mut s = state();
        let mut d = Display::default();
        s.set_sources(Media::Playing, false);
        s.apply_to(&mut d);
        assert!(d.pair.is_none() && d.activity.is_none());
        // The timer arrives: trailing, ring + digits, ticking once a second.
        s.set_sources(Media::Playing, true);
        s.set_timer_ring(Some((724.0, 1500.0, true)));
        s.apply_to(&mut d);
        let p = d.pair.clone().expect("paired");
        assert_eq!(p.member, dyn_core::pair::Member::Timer);
        assert_eq!(p.content.value.as_deref(), Some("12:04"));
        assert!(p.content.needs_1hz() && p.content.wide());
        assert_eq!(p.ring_secs, Some(724.0));
        assert!(!d.timer_attached, "media leads: the pill shows the media");
        // Paused media ranks under the timer: the sides stay put.
        s.set_sources(Media::Paused, true);
        s.set_timer_ring(Some((700.0, 1500.0, false)));
        s.apply_to(&mut d);
        let p = d.pair.clone().unwrap();
        assert_eq!(p.member, dyn_core::pair::Member::Timer);
        assert!(!p.content.needs_1hz() && p.ring_secs.is_none(), "a paused timer is still");
        // The media ends: the timer is the single compact.
        s.set_sources(Media::None, true);
        s.apply_to(&mut d);
        assert!(d.pair.is_none() && d.activity.is_none());
    }

    #[test]
    fn timer_first_keeps_leading_and_shows_over_the_media() {
        let mut s = state();
        let mut d = Display::default();
        s.set_sources(Media::None, true);
        s.set_timer_ring(Some((60.0, 300.0, true)));
        s.apply_to(&mut d);
        s.set_sources(Media::Playing, true);
        s.apply_to(&mut d);
        assert!(d.timer_attached, "the timer leads: the pill shows the countdown");
        let p = d.pair.unwrap();
        assert_eq!(p.member, dyn_core::pair::Member::Media);
        assert!(p.content.eq && p.content.wide());
    }

    #[test]
    fn a_hud_takes_the_whole_island_and_the_pair_returns_on_its_sides() {
        let mut s = state();
        let mut d = Display::default();
        s.set_sources(Media::Playing, false);
        s.apply_to(&mut d);
        let r = s.at(0.0).handle(&Event::Download(dyn_core::download::DownloadEvent {
            name: "a.zip".into(),
            progress: Some(0.42),
            bytes: 1,
            state: DownloadState::Progress,
        }));
        assert!(r.refresh);
        s.apply_to(&mut d);
        let p = d.pair.clone().expect("the download pairs beside the media");
        assert_eq!(p.content.value.as_deref(), Some("42%"));
        s.at(0.5).handle(&hud(0.5));
        s.apply_to(&mut d);
        assert!(d.pair.is_none() && d.bubble.is_none(), "the HUD alone");
        assert!(d.activity.as_ref().is_some_and(|a| a.icon.starts_with("speaker")));
        assert!(s.expire(0.5 + HUD_SECS));
        s.apply_to(&mut d);
        assert!(d.activity.is_none(), "media back on the leading side");
        assert_eq!(d.pair.map(|p| p.content.value), Some(Some("42%".into())), "the download back on the trailing side");
    }

    #[test]
    fn agent_sessions_fold_into_one_slot() {
        use dyn_core::agent::{AgentMsg, Phase, Source};
        let mut s = state();
        let mut d = Display::default();
        let msg = |p: &str| AgentMsg { source: Source::Claude, phase: Phase::Working, project: p.into(), ..Default::default() };
        for (i, p) in ["a", "b"].into_iter().enumerate() {
            let a = agent_activity(Kind::Agent, &msg(p), Language::En, true);
            s.at(i as f64).push_keyed_for(Kind::Agent, 10 + i as u64, a, 600.0);
        }
        s.apply_to(&mut d);
        assert!(d.pair.is_none());
        assert!(d.activity.as_ref().is_some_and(|a| a.text.ends_with("\u{d7}2")), "{:?}", d.activity);
        // Media plays: it pairs, the sessions' slot trails with its count.
        s.set_sources(Media::Playing, false);
        s.at(130.0).apply_to(&mut d);
        let p = d.pair.expect("paired");
        assert_eq!(p.member, dyn_core::pair::Member::Media, "the sessions were first: they lead");
        assert!(d.activity.as_ref().is_some_and(|a| a.text.ends_with("\u{d7}2")));
    }

    #[test]
    fn agents_beside_media_trail_with_their_count_and_minutes() {
        use dyn_core::agent::{AgentMsg, Phase, Source};
        let mut s = state();
        let mut d = Display::default();
        s.set_sources(Media::Playing, false);
        s.at(0.0).apply_to(&mut d);
        for (i, p) in ["a", "b"].into_iter().enumerate() {
            let msg = AgentMsg { source: Source::Claude, phase: Phase::Working, project: p.into(), ..Default::default() };
            s.at(1.0).push_keyed_for(Kind::Agent, 10 + i as u64, agent_activity(Kind::Agent, &msg, Language::En, true), 600.0);
        }
        s.at(1.0).apply_to(&mut d);
        assert!(d.activity.is_none(), "media keeps leading");
        let p = d.pair.clone().expect("paired");
        assert_eq!(p.member, dyn_core::pair::Member::Agents);
        assert_eq!((p.content.badge, p.content.value.as_deref()), (Some(2), Some("<1m")));
        assert_eq!(p.since, Some(1.0), "the minutes follow the clock from here");
        s.at(131.0).apply_to(&mut d);
        assert_eq!(d.pair.unwrap().content.value.as_deref(), Some("2m"));
    }

    #[test]
    fn meeting_words_give_the_minutes() {
        use dyn_core::calendar::Countdown;
        assert_eq!(meeting_countdown("in 5 min"), Countdown::In(5));
        assert_eq!(meeting_countdown("ends in 12 min"), Countdown::In(12));
        assert_eq!(meeting_countdown("now"), Countdown::Now);
    }

    // ---- power

    #[test]
    fn first_power_sample_refreshes_but_never_shows_an_activity() {
        let mut s = state();
        let r = s.handle(&plugged(50));
        assert!(r.refresh);
        assert!(!r.rearm);
        assert!(s.activity().is_none());
    }

    #[test]
    fn plugging_in_shows_the_charging_activity() {
        let mut s = state();
        s.handle(&on_battery(85));
        let r = s.handle(&plugged(85));
        let a = s.activity().unwrap();
        assert_eq!(a.icon, "battery.75.bolt");
        assert_eq!(a.text, "85%");
        assert_eq!(a.level, Some(0.85));
        assert_eq!(a.tint, dyn_style::look::SYSTEM_GREEN);
        assert_eq!(s.next_deadline(), Some(ACTIVITY_SECS));
        assert!(r.refresh && r.rearm);
    }

    #[test]
    fn full_battery_uses_the_full_glyph() {
        let mut s = state();
        s.handle(&on_battery(100));
        s.handle(&Event::Power(power(100, false, true, true)));
        assert_eq!(s.activity().unwrap().icon, "battery.100.bolt");
        assert_eq!(s.activity().unwrap().level, Some(1.0));
    }

    #[test]
    fn charging_activity_needs_the_setting_and_a_plug_in_edge() {
        // Setting off.
        let mut s = with(|c| c.charging_activity = false);
        s.handle(&on_battery(50));
        let r = s.handle(&plugged(50));
        assert!(s.activity().is_none() && !r.rearm);
        // Already on AC: a percent change is not a plug-in.
        let mut s = state();
        s.handle(&plugged(50));
        s.handle(&plugged(51));
        assert!(s.activity().is_none());
        // Unplugging does not show anything.
        s.handle(&on_battery(51));
        assert!(s.activity().is_none());
        // No battery (desktop): AC edge is meaningless.
        let mut s = state();
        s.handle(&Event::Power(power(100, false, false, false)));
        s.handle(&Event::Power(power(100, false, true, false)));
        assert!(s.activity().is_none());
    }

    #[test]
    fn power_refreshes_only_when_the_label_changes() {
        let mut s = state();
        assert!(s.handle(&on_battery(80)).refresh);
        assert!(!s.handle(&on_battery(80)).refresh);
        assert!(s.handle(&on_battery(79)).refresh);
        // Charging flips the bolt in the label.
        assert!(s.handle(&Event::Power(power(79, true, true, true))).refresh);
    }

    // ---- bluetooth

    #[test]
    fn bluetooth_texts() {
        let a = bluetooth_activity(&bt("Sony WH-1000XM5", true, Some(80)));
        assert_eq!(a.text, "Sony WH-1000X… · 80%");
        let a = bluetooth_activity(&bt("Sony WH-1000XM5", true, None));
        assert_eq!(a.text, "Sony WH-1000XM5");
        let a = bluetooth_activity(&bt("Sony WH-1000XM5 Wireless Headset", true, None));
        assert_eq!(a.text, "Sony WH-1000XM5 W…");
        let a = bluetooth_activity(&bt("Beats", false, Some(10)));
        assert_eq!(a.text, "Beats ✕");
        let a = bluetooth_activity(&bt("A very long device name", false, None));
        assert_eq!(a.text, "A very long dev… ✕");
    }

    #[test]
    fn bluetooth_icons_and_tints() {
        let on = bluetooth_activity(&bt("Dat's AirPods Pro", true, None));
        assert_eq!(on.icon, "airpods");
        assert_eq!(on.tint, (0.35, 0.65, 1.0));
        assert_eq!(on.level, None);
        let off = bluetooth_activity(&bt("Bose QC", false, None));
        assert_eq!(off.icon, "headphones");
        assert_eq!(off.tint, (0.7, 0.7, 0.75));
        assert_eq!(bluetooth_activity(&bt("AIRPODS", true, None)).icon, "airpods");
    }

    #[test]
    fn bluetooth_event_respects_the_setting() {
        let mut s = state();
        let r = s.handle(&Event::Bluetooth(bt("AirPods", true, Some(90))));
        assert!(r.rearm);
        assert_eq!(s.next_deadline(), Some(dyn_style::alert::DWELL), "an alert card");
        assert_eq!(s.activity().unwrap().text, "AirPods · 90%");
        let mut s = with(|c| c.bluetooth_activity = false);
        let r = s.handle(&Event::Bluetooth(bt("AirPods", true, None)));
        assert_eq!(r, Reaction::default());
        assert!(s.activity().is_none());
        // Already connected at launch: its battery only, no activity.
        let mut s = state();
        let quiet = BluetoothEvent { announce: false, ..bt("AirPods", true, Some(90)) };
        assert_eq!(s.handle(&Event::Bluetooth(quiet)), Reaction::default());
        assert!(s.activity().is_none());
    }

    #[test]
    fn short_truncates_by_characters() {
        assert_eq!(short("abc", 3), "abc");
        assert_eq!(short("abcd", 3), "ab…");
        assert_eq!(short("Tai nghe Bluetooth của tôi", 8), "Tai ngh…");
        assert_eq!(short("x", 0), "…");
    }

    // ---- audio

    #[test]
    fn audio_events_track_the_bluetooth_route() {
        // First sample: only Bluetooth counts as a change (its lyric offset differs).
        assert!(state().handle(&Event::Audio(audio(Some(1), AudioDeviceKind::Bluetooth, 0.4))).audio_route_changed);
        let mut s = state();
        let r = s.handle(&Event::Audio(audio(Some(1), AudioDeviceKind::BuiltInSpeaker, 0.4)));
        assert!(!r.audio_route_changed && !r.refresh);
        let r = s.handle(&Event::Audio(audio(Some(1), AudioDeviceKind::Bluetooth, 0.4)));
        assert!(r.audio_route_changed);
        assert!(s.audio().unwrap().default_is_bluetooth());
        // Volume change on the same route.
        let r = s.handle(&Event::Audio(audio(Some(1), AudioDeviceKind::Bluetooth, 0.6)));
        assert!(!r.audio_route_changed);
        let r = s.handle(&Event::Audio(audio(Some(1), AudioDeviceKind::Usb, 0.6)));
        assert!(r.audio_route_changed);
    }

    // ---- status

    #[test]
    fn status_battery_then_load() {
        let mut s = with(|c| c.show_cpu_ram = true);
        assert_eq!(s.status_text(), "");
        s.handle(&on_battery(85));
        assert_eq!(s.status_text(), "85%");
        s.handle(&load(0.123));
        assert_eq!(s.status_text(), "85%  CPU 12% · RAM 50%");
        s.handle(&plugged(85));
        assert_eq!(s.status_text(), "⚡85%  CPU 12% · RAM 50%");
    }

    #[test]
    fn status_honours_show_battery_and_show_cpu_ram() {
        let mut s = with(|c| c.show_battery = false);
        s.handle(&on_battery(85));
        assert_eq!(s.status_text(), "");
        // With CPU/RAM off the sample is kept for the System page but never reaches the idle pill.
        s.handle(&load(0.5));
        assert_eq!(s.status_text(), "");
        assert_eq!(s.monitor().load.map(|l| l.cpu), Some(0.5));
        // No battery: nothing to show.
        let mut s = state();
        s.handle(&Event::Power(power(100, false, true, false)));
        assert_eq!(s.status_text(), "");
    }

    #[test]
    fn turning_cpu_ram_off_drops_the_sample() {
        let mut s = with(|c| c.show_cpu_ram = true);
        assert!(s.handle(&load(0.3)).refresh);
        assert!(s.status_text().contains("CPU 30%"));
        let r = s.apply_settings(Settings { show_cpu_ram: false, ..s.settings() });
        assert!(r.refresh);
        assert_eq!(s.status_text(), "");
        // Back on: no stale sample.
        s.apply_settings(Settings { show_cpu_ram: true, ..s.settings() });
        assert_eq!(s.status_text(), "");
    }

    #[test]
    fn settings_change_refreshes_only_for_visible_toggles() {
        let mut s = state();
        let base = s.settings();
        assert!(!s.apply_settings(base).refresh);
        assert!(!s.apply_settings(Settings { charging_activity: false, ..base }).refresh);
        assert!(s.apply_settings(Settings { show_battery: false, ..base }).refresh);
        assert!(s.apply_settings(Settings { privacy_dots: false, ..base }).refresh);
    }

    // ---- privacy

    #[test]
    fn privacy_dots_follow_the_state_and_setting() {
        let mut s = state();
        assert_eq!(s.privacy_dots(), (false, false));
        let r = s.handle(&Event::Privacy(PrivacyState { camera_in_use: true, mic_in_use: false, ..Default::default() }));
        assert!(r.refresh);
        assert_eq!(s.privacy_dots(), (true, false));
        // Same state again: nothing to redraw.
        let r = s.handle(&Event::Privacy(PrivacyState { camera_in_use: true, mic_in_use: false, ..Default::default() }));
        assert!(!r.refresh);
        s.handle(&Event::Privacy(PrivacyState { camera_in_use: true, mic_in_use: true, ..Default::default() }));
        assert_eq!(s.privacy_dots(), (true, true));
        s.apply_settings(Settings { privacy_dots: false, ..s.settings() });
        assert_eq!(s.privacy_dots(), (false, false));
    }

    // ---- fullscreen

    #[test]
    fn fullscreen_hides_only_with_autohide() {
        let mut s = state();
        assert_eq!(s.handle(&Event::Fullscreen(true)).suppress, Some(true));
        assert!(s.suppressed());
        assert_eq!(s.handle(&Event::Fullscreen(false)).suppress, Some(false));
        assert!(!s.suppressed());
        let mut s = with(|c| c.fullscreen_autohide = false);
        assert_eq!(s.handle(&Event::Fullscreen(true)).suppress, Some(false));
        assert!(!s.suppressed());
    }

    #[test]
    fn toggling_autohide_while_fullscreen_flips_the_island() {
        let mut s = state();
        s.handle(&Event::Fullscreen(true));
        let base = s.settings();
        // Setting turned off while a fullscreen app is up: show the island again.
        assert_eq!(s.apply_settings(Settings { fullscreen_autohide: false, ..base }).suppress, Some(false));
        // Same setting again: no change to report.
        assert_eq!(s.apply_settings(Settings { fullscreen_autohide: false, ..base }).suppress, None);
        // Turned back on: hide again.
        assert_eq!(s.apply_settings(base).suppress, Some(true));
        // Not fullscreen: the setting does not matter.
        s.handle(&Event::Fullscreen(false));
        assert_eq!(s.apply_settings(Settings { fullscreen_autohide: false, ..base }).suppress, None);
    }

    // ---- load sampling

    #[test]
    fn load_sampling_only_while_the_idle_pill_or_the_system_page_shows_it() {
        let s = with(|c| c.show_cpu_ram = true);
        assert!(s.wants_load_sampling(true, false));
        assert!(!s.wants_load_sampling(false, false));
        // Setting off: the idle pill does not need it ...
        assert!(!state().wants_load_sampling(true, false));
        // ... but the System page does, whatever the setting.
        assert!(state().wants_load_sampling(false, true));
        assert!(s.wants_load_sampling(false, true));
    }

    #[test]
    fn disabling_the_setting_or_fullscreen_stops_sampling() {
        let mut s = with(|c| c.show_cpu_ram = true);
        assert!(s.wants_load_sampling(true, false));
        s.handle(&Event::Fullscreen(true));
        assert!(!s.wants_load_sampling(true, false), "hidden for a fullscreen app");
        assert!(!s.wants_load_sampling(false, true), "the page is hidden too");
        s.handle(&Event::Fullscreen(false));
        assert!(s.wants_load_sampling(true, false));
        s.apply_settings(Settings { show_cpu_ram: false, ..s.settings() });
        assert!(!s.wants_load_sampling(true, false));
        assert!(s.wants_load_sampling(false, true), "the page still wants it");
    }

    #[test]
    fn the_monitor_reading_follows_load_and_power() {
        let mut s = state();
        assert_eq!(s.monitor(), dyn_style::sysmon::Reading::default());
        // A desktop (no battery) has no battery row.
        s.handle(&Event::Power(power(100, false, true, false)));
        assert_eq!(s.monitor().battery, None);
        assert!(s.handle(&load(0.25)).refresh, "a sample redraws the page");
        let l = s.monitor().load.unwrap();
        assert_eq!((l.cpu, l.mem_used, l.mem_total), (0.25, 8 << 30, 16 << 30));
        let r = s.handle(&plugged(80));
        assert!(r.refresh);
        assert_eq!(s.monitor().battery, Some(dyn_style::sysmon::Battery { percent: 80, charging: true }));
        s.handle(&on_battery(79));
        assert_eq!(s.monitor().battery, Some(dyn_style::sysmon::Battery { percent: 79, charging: false }));
    }

    #[test]
    fn only_sampling_changes_reach_the_monitor() {
        let last = std::cell::Cell::new(None);
        assert!(!load_change(&last, false), "the monitor starts off");
        assert!(load_change(&last, true));
        assert!(!load_change(&last, true));
        assert!(load_change(&last, false));
        assert!(!load_change(&last, false));
    }

    // ---- display

    #[test]
    fn apply_to_fills_the_display() {
        let mut s = with(|c| c.show_cpu_ram = true);
        s.handle(&on_battery(42));
        s.handle(&load(0.1));
        s.handle(&Event::Privacy(PrivacyState { camera_in_use: false, mic_in_use: true, ..Default::default() }));
        s.handle(&Event::Hud(HudState { kind: HudKind::Volume, level: 0.5, muted: false }));
        let mut d = Display { title: "keep".into(), ..Default::default() };
        s.apply_to(&mut d);
        assert_eq!(d.title, "keep");
        assert_eq!(d.status, "42%  CPU 10% · RAM 50%");
        assert_eq!(d.privacy, (false, true));
        assert_eq!(d.monitor, s.monitor(), "the System page's data");
        assert_eq!(d.monitor.battery.map(|b| b.percent), Some(42));
        assert_eq!(d.activity.as_ref().map(|a| a.icon.as_str()), Some("speaker.wave.2.fill"));
        assert!(s.expire(HUD_SECS));
        s.apply_to(&mut d);
        assert!(d.activity.is_none());
    }

    #[test]
    fn media_events_are_not_ours() {
        let mut s = state();
        assert_eq!(s.handle(&Event::NowPlaying(None)), Reaction::default());
    }

    // ---- scroll volume

    #[test]
    fn nudge_steps_a_sixteenth() {
        let (t, m) = nudge_target(0.5, false, true);
        assert!((t - 0.5625).abs() < 1e-6 && !m);
        let (t, _) = nudge_target(0.5, false, false);
        assert!((t - 0.4375).abs() < 1e-6);
    }

    #[test]
    fn nudge_snaps_to_the_grid_first() {
        // Another app left the volume at 53%: snap to 8/16 then step.
        let (t, _) = nudge_target(0.53, false, true);
        assert!((t - 0.5625).abs() < 1e-6, "{t}");
        let (t, _) = nudge_target(0.53, false, false);
        assert!((t - 0.4375).abs() < 1e-6, "{t}");
    }

    #[test]
    fn nudge_clamps() {
        assert_eq!(nudge_target(1.0, false, true).0, 1.0);
        assert_eq!(nudge_target(0.0, false, false).0, 0.0);
        assert_eq!(nudge_target(0.99, false, true).0, 1.0);
    }

    #[test]
    fn nudge_unmutes_only_when_raising() {
        // Raising a muted device unmutes it.
        let (t, still) = nudge_target(0.5, true, true);
        assert!(t > 0.5 && !still);
        let (t, still) = nudge_target(0.0, true, true);
        assert!((t - 0.0625).abs() < 1e-6 && !still);
        // Lowering keeps a muted device muted.
        let (_, still) = nudge_target(0.5, true, false);
        assert!(still);
        // Already at the top: nothing is raised, the mute stays.
        let (t, still) = nudge_target(1.0, true, true);
        assert_eq!(t, 1.0);
        assert!(still);
        // Unmuted stays unmuted.
        assert!(!nudge_target(0.5, false, false).1);
    }

    /// Live harness (touches the real default output volume, then restores it):
    /// `cargo test -p app-win system::tests::live -- --ignored --nocapture`
    #[test]
    #[ignore = "changes the system volume briefly"]
    fn live() {
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};

        let t0 = Instant::now();
        let events: Arc<Mutex<Vec<Event>>> = Arc::default();
        let sink: EventSink = {
            let events = events.clone();
            Arc::new(move |e| {
                println!("[{:5.2}s] event {e:?}", t0.elapsed().as_secs_f32());
                events.lock().unwrap().push(e);
            })
        };
        let hooks = SystemHooks::start(sink, 0);
        hooks.set_load_sampling(true);
        let mut s = with(|c| c.show_cpu_ram = true);
        let feed = |s: &mut SystemState, label: &str| {
            let evs: Vec<Event> = std::mem::take(&mut *events.lock().unwrap());
            for e in &evs {
                let r = s.handle(e);
                println!("   -> {label}: {r:?}");
            }
            let mut d = Display::default();
            s.apply_to(&mut d);
            println!(
                "   display: status={:?} privacy={:?} activity={:?}",
                d.status, d.privacy, d.activity.as_ref().map(|a| (&a.icon, &a.text, a.level, a.id))
            );
        };
        std::thread::sleep(Duration::from_millis(800));
        feed(&mut s, "start");

        let (v0, m0) = dyn_win_system::read_volume().expect("default output");
        println!("volume now {v0:.3} muted {m0}");
        // One step toward the middle so it is never jarring; own change: Audio only, then the
        // HUD through the nudge path.
        let up = v0 < 0.5;
        let h = nudge_volume(up).expect("nudge");
        println!("nudge_volume(up={up}) -> {h:?}");
        let r = s.handle(&Event::Hud(h));
        println!("   -> hud: {r:?}");
        std::thread::sleep(Duration::from_millis(600));
        feed(&mut s, "after nudge");
        assert!(s.activity().is_some());
        if r.rearm {
            assert!(s.expire(f64::MAX));
        }
        // Restore.
        let _ = dyn_win_system::set_volume(v0);
        let _ = dyn_win_system::set_muted(m0);
        std::thread::sleep(Duration::from_millis(600));
        feed(&mut s, "restored");
        let (v1, m1) = dyn_win_system::read_volume().unwrap();
        println!("volume restored {v1:.3} muted {m1}");
        assert!((v1 - v0).abs() < 0.01 && m1 == m0);
        drop(hooks);
    }

    fn dl(name: &str, progress: Option<f32>, state: DownloadState) -> Event {
        Event::Download(DownloadEvent { name: name.into(), progress, bytes: 1000, state })
    }

    #[test]
    fn a_download_runs_on_the_pill_then_becomes_a_done_card() {
        let mut s = SystemState::new(Settings::default());
        let r = s.at(0.0).handle(&dl("report.pdf", Some(0.1), DownloadState::Progress));
        assert!(r.refresh && r.rearm);
        let a = s.activity().unwrap();
        assert_eq!((a.icon.as_str(), a.level), (crate::glance::DOWNLOAD_ICON, Some(0.1)));
        let first = s.arrival();
        s.at(0.5).handle(&dl("report.pdf", Some(0.6), DownloadState::Progress));
        assert_eq!(s.activity().unwrap().level, Some(0.6));
        assert_eq!(s.arrival(), first, "a progress tick is no arrival");
        s.at(1.0).handle(&dl("report.pdf", Some(1.0), DownloadState::Done));
        let a = s.activity().unwrap();
        assert_eq!(a.icon, "checkmark.circle.fill");
        assert_eq!(s.download_done_shown().as_deref(), Some("report.pdf"));
        assert!(s.split().bubble.is_none(), "the pill is gone");
        assert!(s.dismiss_download_done().refresh);
        assert!(s.activity().is_none());
    }

    #[test]
    fn a_cancelled_download_leaves_the_other_one_on_the_pill() {
        let mut s = SystemState::new(Settings::default());
        s.at(0.0).handle(&dl("a.zip", None, DownloadState::Started));
        s.at(0.1).handle(&dl("b.zip", Some(0.3), DownloadState::Progress));
        assert_eq!(crate::glance::download_parts(&s.activity().unwrap()).0, "b.zip");
        s.at(0.2).handle(&dl("b.zip", None, DownloadState::Cancelled));
        assert_eq!(crate::glance::download_parts(&s.activity().unwrap()).0, "a.zip");
        s.at(0.3).handle(&dl("a.zip", None, DownloadState::Cancelled));
        assert!(s.activity().is_none(), "cancelled: dismissed, no card");
        // Chrome's unnamed partial file gets its name.
        s.at(1.0).handle(&dl("", None, DownloadState::Started));
        s.at(1.1).handle(&dl("setup.exe", None, DownloadState::Progress));
        assert_eq!(s.downloads.len(), 1);
    }

    #[test]
    fn downloads_off_shows_nothing_and_clears_the_pill() {
        let mut s = SystemState::new(Settings::default());
        s.at(0.0).handle(&dl("a.zip", Some(0.2), DownloadState::Progress));
        assert!(s.activity().is_some());
        let r = s.apply_settings(Settings { downloads: false, ..Settings::default() });
        assert!(r.refresh && s.activity().is_none());
        assert_eq!(s.at(1.0).handle(&dl("a.zip", Some(0.3), DownloadState::Progress)), Reaction::default());
    }

    #[test]
    fn a_notice_takes_the_island_over_playing_media() {
        let mut s = SystemState::new(Settings::default());
        s.set_sources(Media::Playing, false);
        s.at(0.0).handle(&Event::Notice(dyn_core::notice::SysNotice::MicMuted(true)));
        let a = s.activity().unwrap();
        assert_eq!(a.icon, "mic.slash.fill");
        assert!(crate::polish::alert_for(&a.icon, &a.text).is_some(), "drawn as the alert card");
    }

    #[test]
    fn agent_cards_keep_the_project_in_the_title() {
        use dyn_core::agent::{AgentMsg, Phase, Source};
        let msg = AgentMsg { source: Source::Claude, phase: Phase::Done, project: "proj".into(), ..Default::default() };
        let a = agent_activity(Kind::AgentDone, &msg, Language::En, true);
        let card = crate::polish::alert_for(&a.icon, &a.text).unwrap();
        assert_eq!(card.title, "Claude · proj");
        assert!(!card.subtitle.is_empty() && !card.subtitle.contains(" · "), "{card:?}");
        // The working pill is plain text.
        let msg = AgentMsg { phase: Phase::Working, ..msg };
        assert_eq!(agent_activity(Kind::Agent, &msg, Language::En, true).text, "Claude · proj");
    }

    #[test]
    fn idle_status_shows_the_cup_and_the_weather() {
        use dyn_core::weather::{TempUnit, WeatherCondition, WeatherNow};
        let mut s = SystemState::new(Settings { show_battery: false, show_cpu_ram: false, weather: true, ..Settings::default() });
        assert_eq!(s.status_text(), "");
        assert!(s.handle(&Event::KeepAwake(dyn_core::awake::KeepAwakeState { on: true, until: None })).refresh);
        let w = WeatherNow {
            temp: 30.2,
            code: 0,
            condition: WeatherCondition::Clear,
            high: 33.0,
            low: 26.0,
            city: "Hanoi".into(),
            unit: TempUnit::Celsius,
            is_day: true,
        };
        assert!(s.handle(&Event::Weather(w)).refresh);
        assert_eq!(s.status_text(), "☕  ☀ 30°");
        // Glance off: the reading goes.
        s.apply_settings(Settings { show_battery: false, show_cpu_ram: false, weather: false, ..Settings::default() });
        assert_eq!(s.status_text(), "☕");
    }
}
