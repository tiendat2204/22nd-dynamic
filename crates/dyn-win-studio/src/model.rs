//! The Studio's pages as plain data: every row, its control, its range and its
//! `enable_when` rule. Mirrors the macOS Studio (`app/src/settings/studio.rs`)
//! section by section, row by row, with the same i18n keys.
//!
//! No Win32 here: the window builds controls from this description, and the
//! tests below exercise every getter / setter against a [`Config`].

use dyn_settings::config::{
    Align, Config, Dock, GlassPreset, Language, Lyrics, MotionStyle, MultiActivity, PillWidth, Position, TempUnit,
    Transition, VisualizerStyle,
};
use dyn_core::calendar::LEAD_CHOICES;
use dyn_core::focus::Cards;
use dyn_settings::config::AiQuota;
use dyn_settings::i18n::t_in;

use crate::spec::{NumSpec, Section, Unit};

mod find;
mod onboard;
mod port;
// Used by the window (Windows only).
#[cfg_attr(not(windows), allow(unused_imports))]
pub use find::{search_index, Target};
pub use onboard::{onboarding_step, set_onboarding_step, set_whats_new_text, whats_new_text};
#[cfg_attr(not(windows), allow(unused_imports))]
pub use port::{set_port_status, PortOp, EXPORT_ACTION, IMPORT_ACTION};

pub const GITHUB_URL: &str = "https://github.com/tiendat2204/22nd-dynamic";
/// Settings › Privacy & security › Notifications (notification access for apps).
pub const NOTIFICATION_PRIVACY_URL: &str = "ms-settings:privacy-notifications";

/// Whether the app may read Windows notifications (the notification monitor's
/// answer), shown on the System page under "Notification banners".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum NotificationAccess {
    /// Not asked yet, or the user hasn't decided.
    #[default]
    Unknown = 0,
    Allowed = 1,
    Denied = 2,
    /// The listener API is missing on this Windows.
    Unavailable = 3,
}

impl NotificationAccess {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Allowed,
            2 => Self::Denied,
            3 => Self::Unavailable,
            _ => Self::Unknown,
        }
    }

    /// i18n key of the access line.
    pub fn key(self) -> &'static str {
        match self {
            Self::Unknown => "system.notifications.access.unknown",
            Self::Allowed => "system.notifications.access.allowed",
            Self::Denied => "system.notifications.access.denied",
            Self::Unavailable => "system.notifications.access.unavailable",
        }
    }
}

static NOTIFICATION_ACCESS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Record the notification access the app last saw (read by the access row).
pub fn set_notification_access(a: NotificationAccess) {
    NOTIFICATION_ACCESS.store(a as u8, std::sync::atomic::Ordering::Relaxed);
}

/// The notification access last recorded with [`set_notification_access`].
pub fn notification_access() -> NotificationAccess {
    NotificationAccess::from_u8(NOTIFICATION_ACCESS.load(std::sync::atomic::Ordering::Relaxed))
}

/// App state the System page shows that is not a setting: Keep Awake and the
/// latest weather reading (the host publishes it, already in the UI language).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveStatus {
    pub keep_awake: bool,
    /// "On until 14:30", "Off".
    pub keep_awake_line: String,
    /// "Hanoi · Cloudy · 24°C · H:26° L:18°"; `None` before the first reading.
    pub weather_line: Option<String>,
    /// The app can read the calendar (it has package identity; Windows keeps
    /// the appointment store to packaged apps).
    pub calendar_available: bool,
    /// "Next: Standup · 10:00", "No access…"; `None` while waiting for access.
    pub calendar_line: Option<String>,
    /// AI usage per provider (Claude, Codex): "5-hour 82% · resets in 1h 12m · Weekly 40%";
    /// `None` while nothing was read.
    pub quota_lines: [Option<String>; 2],
    /// Agents page: the hooks' state or the last install / uninstall result.
    pub agents_line: String,
    /// About › Software Update: "Checking…", "0.3.0 is available.", …
    pub update_line: String,
    /// A newer version is known: Update and Skip This Version are offered.
    pub update_available: bool,
    /// Developer › Remote hosts: the hosts Rex lists ("Rex hosts: studio,
    /// attic"), none yet, or Rex did not answer.
    pub rex_hosts_line: String,
    /// Rex refused a client action (its Remote Control is off): Developer
    /// shows how to turn it on (Later / Mute on Rex cards need it).
    pub rex_remote_refused: bool,
}

thread_local! {
    static LIVE: std::cell::RefCell<LiveStatus> = std::cell::RefCell::new(LiveStatus::default());
    /// What is wrong with the shortcut last typed (an i18n key), until a good one.
    static HOTKEY_ERROR: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// Record the app state the System page shows (call on the UI thread).
pub fn set_live_status(s: LiveStatus) {
    LIVE.with(|l| *l.borrow_mut() = s);
}

/// The app state last recorded with [`set_live_status`].
pub fn live_status() -> LiveStatus {
    LIVE.with(|l| l.borrow().clone())
}

/// What the app itself uses (About › "This app uses"): sampled once a second, and only
/// while the About page shows (the window samples, nothing runs otherwise).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Resources {
    /// Percent of the whole machine (all cores); `None` until a second sample.
    pub cpu: Option<f64>,
    /// Working set, bytes.
    pub ram: u64,
}

thread_local! {
    static RESOURCES: std::cell::Cell<Option<Resources>> = const { std::cell::Cell::new(None) };
}

pub fn set_resources(r: Option<Resources>) {
    RESOURCES.with(|c| c.set(r));
}

pub fn resources() -> Option<Resources> {
    RESOURCES.with(|c| c.get())
}

/// "CPU 0.4% · RAM 38 MB" ("CPU —" before the second sample; "—" before any).
pub fn resources_line(r: Option<Resources>) -> String {
    let Some(r) = r else { return "\u{2014}".to_string() };
    let cpu = match r.cpu {
        None => "\u{2014}".to_string(),
        Some(c) if c < 10.0 => format!("{:.1}%", c.max(0.0)),
        Some(c) => format!("{:.0}%", c.min(100.0)),
    };
    let mb = (r.ram as f64 / (1024.0 * 1024.0)).round();
    format!("CPU {cpu} \u{00B7} RAM {mb:.0} MB")
}

/// The shortcut field's error (an i18n key), shown in its row until fixed.
pub fn set_hotkey_error(key: Option<&'static str>) {
    HOTKEY_ERROR.with(|e| e.set(key));
}

pub fn hotkey_error() -> Option<&'static str> {
    HOTKEY_ERROR.with(|e| e.get())
}

pub type GetB = fn(&Config) -> bool;
pub type SetB = fn(&mut Config, bool);
pub type GetF = fn(&Config) -> f64;
pub type SetF = fn(&mut Config, f64);
pub type GetI = fn(&Config) -> usize;
pub type SetI = fn(&mut Config, usize);
pub type TextFn = fn(&Config, Language) -> String;
pub type GetS = fn(&Config) -> String;
pub type SetS = fn(&mut Config, &str);

/// What sits at the right-hand side of a row.
pub enum Control {
    /// Informational row (credits).
    None,
    /// Toggle switch (a native check box painted as a Windows 11 switch).
    Toggle { get: GetB, set: SetB },
    /// Trackbar with a value + unit label.
    Number { spec: NumSpec, get: GetF, set: SetF },
    /// Drop-down list.
    Choice { items: Vec<&'static str>, get: GetI, set: SetI },
    /// Accent colour swatches.
    Accent,
    /// "Clear" button for the per-track lyric offsets.
    ClearOffsets { label: &'static str },
    /// A button that opens `url` (a Settings page) in the shell.
    Link { label: &'static str, url: &'static str },
    /// "Reset…" button: asks first ([`ResetConfirm`]), then every setting
    /// but the language goes back to its default.
    Reset { label: &'static str, confirm: ResetConfirm },
    /// A switch for app state that is not a setting (Keep Awake): shows
    /// `get()`, sends the host action `on` / `off` when flipped.
    ActionToggle { get: fn() -> bool, on: &'static str, off: &'static str },
    /// A button that sends a host action.
    Action { label: &'static str, action: &'static str },
    /// A single-line text field, saved on Enter or when it loses focus; with
    /// a button that saves it, then sends a host action ("Look up").
    Text { get: GetS, set: SetS, button: Option<(&'static str, &'static str)> },
    /// The shortcut field: press the keys or type them; checked with the
    /// hotkey parser ([`crate::field`]), errors shown in the row.
    Hotkey { get: GetS, set: SetS },
}

/// The confirm step of [`Control::Reset`], in the page's language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResetConfirm {
    pub question: &'static str,
    pub detail: &'static str,
}

/// What "Reset to defaults" does to `c`.
pub fn reset(c: &mut Config) {
    *c = c.reset_keeping_language();
}

/// The grey line under a row's title.
pub enum Desc {
    None,
    Text(&'static str),
    /// Recomputed from the settings every time they change.
    Live(TextFn),
}

pub struct Row {
    pub title: &'static str,
    pub desc: Desc,
    pub control: Control,
    /// `enable_when`: the control is greyed out while this returns false.
    pub enabled: Option<GetB>,
    /// A glyph before the title (a Segoe Fluent Icons code point): the setup's feature list.
    pub icon: Option<char>,
}

pub struct Group {
    pub heading: Option<&'static str>,
    pub rows: Vec<Row>,
}

/// The About page's centred block above the credits.
pub struct Hero {
    pub name: &'static str,
    pub version: String,
    pub tagline: &'static str,
    pub github_label: &'static str,
}

pub struct Page {
    pub section: Section,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub hero: Option<Hero>,
    pub groups: Vec<Group>,
    /// The setup's bottom bar (step dots, Skip, Back, the accent Continue).
    pub footer: Option<Footer>,
}

/// A button's label and the host action it sends.
pub type Act = (&'static str, &'static str);

/// The first-run setup's bottom bar: where the user is (dots) and the way on.
pub struct Footer {
    /// This step (0-based) of `steps`.
    pub step: usize,
    pub steps: usize,
    /// "Step 2 of 4" (what a screen reader says for the dots).
    pub progress: &'static str,
    /// The primary action (Continue / Done), drawn in the accent.
    pub next: Act,
    pub back: Option<Act>,
    /// A text button at the left.
    pub skip: Option<Act>,
}

// ------------------------------------------------------------------ strings

/// Look `key` up (`dyn_settings` picks the Windows wording of the few keys that have one).
fn tr(lang: Language, key: &'static str) -> &'static str {
    t_in(lang, key)
}

// ------------------------------------------------------------------ builders

impl Row {
    fn new(title: &'static str, desc: Desc, control: Control) -> Row {
        Row { title, desc, control, enabled: None, icon: None }
    }

    fn icon(mut self, glyph: char) -> Row {
        self.icon = Some(glyph);
        self
    }

    fn when(mut self, rule: GetB) -> Row {
        self.enabled = Some(rule);
        self
    }
}

/// The warning choices' labels (`AiQuota::WARN_CHOICES`).
const QUOTA_WARN_LABELS: [&str; 5] = ["60%", "70%", "75%", "80%", "90%"];
/// The critical choices' labels (`AiQuota::CRITICAL_CHOICES`).
const QUOTA_CRITICAL_LABELS: [&str; 4] = ["90%", "95%", "98%", "100%"];

/// The offered choice nearest a stored percent (a hand-edited value still shows).
fn nearest(choices: &[u8], v: u8) -> usize {
    (0..choices.len()).min_by_key(|&i| choices[i].abs_diff(v)).unwrap_or(0)
}

/// System › Focus status: what Windows says, and what the island holds meanwhile.
fn focus_line(c: &Config, lang: Language) -> String {
    match dyn_core::focus::system_focus() {
        None => tr(lang, "focus.status.unknown").to_string(),
        Some(false) => tr(lang, "focus.status.off").to_string(),
        Some(true) if !c.focus.follow_system => tr(lang, "focus.status.ignored").to_string(),
        Some(true) => tr(lang, "focus.status.on").replace("{n}", tr(lang, c.focus.cards.key())),
    }
}

/// A provider's AI usage row (0 Claude, 1 Codex): the host's line, or why there is none.
fn quota_line(_c: &Config, lang: Language, provider: usize) -> String {
    match live_status().quota_lines[provider].clone() {
        Some(line) => line,
        None => tr(lang, "quota.none").to_string(),
    }
}

fn toggle(title: &'static str, desc: Desc, get: GetB, set: SetB) -> Row {
    Row::new(title, desc, Control::Toggle { get, set })
}

fn number(title: &'static str, desc: Desc, spec: NumSpec, get: GetF, set: SetF) -> Row {
    Row::new(title, desc, Control::Number { spec, get, set })
}

fn choice(title: &'static str, desc: Desc, items: Vec<&'static str>, get: GetI, set: SetI) -> Row {
    Row::new(title, desc, Control::Choice { items, get, set })
}

fn text(s: &'static str) -> Desc {
    Desc::Text(s)
}

fn group(heading: Option<&'static str>, rows: Vec<Row>) -> Group {
    Group { heading, rows }
}

const PERCENT: NumSpec = NumSpec { min: 0.0, max: 1.0, decimals: 0, scale: 100.0, unit: Unit::Percent };
/// Banner life in whole seconds (stored as milliseconds: `Notifications::DURATION_RANGE_MS`).
/// Developer › Ran longer than (seconds; the whole `dyn_core::dev::THRESHOLD_RANGE`).
const DEV_THRESHOLD: NumSpec = NumSpec { min: 2.0, max: 3600.0, decimals: 0, scale: 1.0, unit: Unit::Key("unit.s") };
/// The app action that copies the PowerShell snippet (`app-win` handles it).
pub const DEV_SNIPPET_ACTION: &str = "dev-copy-snippet";

const NOTIFICATION_SECS: NumSpec = NumSpec { min: 2.0, max: 15.0, decimals: 0, scale: 1.0, unit: Unit::Key("unit.s") };

// ------------------------------------------------------------------ pages

/// Build `section`'s page in `lang`.
pub fn page(section: Section, lang: Language) -> Page {
    let t = |key: &'static str| tr(lang, key);
    let (title, subtitle) = (
        section.title(lang),
        match section {
            Section::Glass => t("glass.subtitle"),
            Section::Island => t("island.subtitle"),
            Section::Lyrics => t("lyrics.subtitle"),
            Section::Media => t("media.subtitle"),
            Section::System => t("system.subtitle"),
            Section::Agents => t("agents.subtitle"),
            Section::About => "",
            Section::WhatsNew => t("whatsnew.subtitle"),
            Section::Welcome => "",
        },
    );
    let (hero, groups) = match section {
        Section::Glass => (None, glass(lang)),
        Section::Island => (None, island(lang)),
        Section::Lyrics => (None, lyrics(lang)),
        Section::Media => (None, media(lang)),
        Section::System => (None, system(lang)),
        Section::Agents => (None, agents(lang)),
        Section::About => about(lang),
        Section::WhatsNew => (None, onboard::whats_new(lang)),
        Section::Welcome => {
            let (title, subtitle, groups, footer) = onboard::welcome(lang);
            return Page { section, title, subtitle, hero: None, groups, footer: Some(footer) };
        }
    };
    Page { section, title, subtitle, hero, groups, footer: None }
}

fn glass(lang: Language) -> Vec<Group> {
    let t = |key: &'static str| tr(lang, key);
    let presets = GlassPreset::ALL
        .iter()
        .map(|g| match g {
            GlassPreset::Liquid => t("glass.liquid"),
            GlassPreset::Crystal => t("glass.crystal"),
            GlassPreset::Frosted => t("glass.frosted"),
            GlassPreset::Smoked => t("glass.smoked"),
        })
        .collect();
    vec![
        group(
            Some(t("glass.group.material")),
            vec![
                choice(
                    t("glass.preset"),
                    text(t("glass.preset.desc")),
                    presets,
                    |c| GlassPreset::ALL.iter().position(|g| *g == c.glass.preset).unwrap_or(0),
                    |c, i| {
                        let preset = GlassPreset::ALL[i.min(GlassPreset::ALL.len() - 1)];
                        if preset != c.glass.preset {
                            c.glass.preset = preset;
                            c.glass.dim = preset.default_dim();
                        }
                    },
                ),
                number(t("glass.dim"), text(t("glass.dim.desc")), PERCENT, |c| c.glass.dim, |c, v| c.glass.dim = v),
                toggle(t("glass.shadow"), Desc::None, |c| c.glass.shadow, |c, v| c.glass.shadow = v),
            ],
        ),
        group(
            Some(t("glass.group.light")),
            vec![
                toggle(t("glass.rim"), text(t("glass.rim.desc")), |c| c.glass.rim_light, |c, v| c.glass.rim_light = v),
                number(
                    t("glass.rim_intensity"),
                    Desc::None,
                    PERCENT,
                    |c| c.glass.rim_intensity,
                    |c, v| c.glass.rim_intensity = v,
                )
                .when(|c| c.glass.rim_light),
                toggle(t("glass.glint"), text(t("glass.glint.desc")), |c| c.glass.glint, |c, v| c.glass.glint = v),
                toggle(
                    t("motion.specular"),
                    text(t("motion.specular.desc")),
                    |c| c.motion.specular,
                    |c, v| c.motion.specular = v,
                ),
            ],
        ),
        group(
            Some(t("glass.group.color")),
            vec![Row::new(t("glass.accent"), Desc::Live(|c, lang| tr(lang, c.accent.key()).to_string()), Control::Accent)],
        ),
    ]
}

fn island(lang: Language) -> Vec<Group> {
    let t = |key: &'static str| tr(lang, key);
    let styles = MotionStyle::ALL.iter().map(|s| t(s.key())).collect();
    vec![
        group(
            Some(t("island.group.behavior")),
            vec![
                toggle(t("island.hover_open"), Desc::None, |c| c.island.hover_open, |c, v| c.island.hover_open = v),
                number(
                    t("island.hover_delay"),
                    Desc::None,
                    NumSpec { min: 0.0, max: f64::from(Config::HOVER_DELAY_MAX_MS), decimals: 0, scale: 1.0, unit: Unit::Key("unit.ms") },
                    |c| f64::from(c.island.hover_delay_ms),
                    |c, v| c.island.hover_delay_ms = v.round() as u32,
                )
                .when(|c| c.island.hover_open),
                toggle(
                    t("island.keep_expanded"),
                    text(t("island.keep_expanded.desc")),
                    |c| c.island.keep_expanded,
                    |c, v| c.island.keep_expanded = v,
                ),
                toggle(
                    t("island.hotkey"),
                    text(t("island.hotkey.desc")),
                    |c| c.island.hotkey().is_some(),
                    |c, v| c.island.set_hotkey_enabled(v),
                ),
                Row::new(
                    t("island.hotkey.field"),
                    Desc::Live(|_, lang| match hotkey_error() {
                        Some(key) => format!("\u{26A0} {}", tr(lang, key)),
                        None => tr(lang, "island.hotkey.field.desc").to_string(),
                    }),
                    Control::Hotkey { get: |c| c.island.hotkey.clone(), set: |c, v| c.island.hotkey = v.to_string() },
                )
                .when(|c| c.island.hotkey().is_some()),
                number(
                    t("island.scale"),
                    Desc::None,
                    NumSpec { min: Config::SCALE_RANGE.0, max: Config::SCALE_RANGE.1, decimals: 2, scale: 1.0, unit: Unit::Times },
                    |c| c.island.scale,
                    |c, v| c.island.scale = v,
                ),
                choice(
                    t("motion.style"),
                    text(t("motion.style.desc")),
                    styles,
                    |c| MotionStyle::ALL.iter().position(|s| *s == c.motion.style).unwrap_or(1),
                    |c, i| c.motion.style = MotionStyle::ALL[i.min(MotionStyle::ALL.len() - 1)],
                ),
            ],
        ),
        group(
            Some(t("island.group.show")),
            vec![
                toggle(t("island.show_clock"), Desc::None, |c| c.island.show_clock, |c, v| c.island.show_clock = v),
                toggle(t("island.clock_24h"), text(t("island.clock_24h.desc")), |c| c.island.clock_24h, |c, v| c.island.clock_24h = v)
                    .when(|c| c.island.show_clock),
                toggle(t("island.show_battery"), Desc::None, |c| c.island.show_battery, |c, v| c.island.show_battery = v),
                toggle(t("island.show_cpu_ram"), Desc::None, |c| c.island.show_cpu_ram, |c, v| c.island.show_cpu_ram = v),
                toggle(t("island.privacy_dots"), Desc::None, |c| c.island.privacy_dots, |c, v| c.island.privacy_dots = v),
                // Two activities at once: side by side in the island, or the bubble.
                choice(
                    t("island.multi_activity"),
                    text(t("island.multi_activity.desc")),
                    MultiActivity::ALL.iter().map(|m| t(m.key())).collect(),
                    |c| MultiActivity::ALL.iter().position(|m| *m == c.island.multi_activity).unwrap_or(0),
                    |c, i| c.island.multi_activity = MultiActivity::ALL[i.min(MultiActivity::ALL.len() - 1)],
                ),
            ],
        ),
        group(
            Some(t("island.group.visibility")),
            vec![
                toggle(
                    t("island.fullscreen_autohide"),
                    Desc::None,
                    |c| c.island.fullscreen_autohide,
                    |c, v| c.island.fullscreen_autohide = v,
                ),
                toggle(
                    t("island.ghost_mode"),
                    text(t("island.ghost_mode.desc")),
                    |c| c.island.ghost_mode,
                    |c, v| c.island.ghost_mode = v,
                ),
                toggle(
                    t("island.auto_hide_top_edge"),
                    text(t("island.auto_hide_top_edge.desc")),
                    |c| c.island.auto_hide_top_edge,
                    |c, v| c.island.auto_hide_top_edge = v,
                ),
            ],
        ),
        position(lang),
        // No "Developer › Fake notch" group: Windows has no notch to simulate.
    ]
}

/// Island › Position: the dock presets, their offsets, lock and magnetic snap.
fn position(lang: Language) -> Group {
    let t = |key: &'static str| tr(lang, key);
    let docks = Dock::ALL.iter().map(|d| t(d.key())).collect();
    let preset = |c: &Config| c.position.dock != Dock::Custom;
    let (top_lo, top_hi) = Position::TOP_OFFSET_RANGE;
    let (h_lo, h_hi) = Position::H_OFFSET_RANGE;
    group(
        Some(t("island.group.position")),
        vec![
            choice(
                t("position.dock"),
                text(t("position.dock.desc")),
                docks,
                |c| Dock::ALL.iter().position(|d| *d == c.position.dock).unwrap_or(0),
                |c, i| c.position.dock = Dock::ALL[i.min(Dock::ALL.len() - 1)],
            ),
            number(
                t("position.top_offset"),
                Desc::None,
                NumSpec { min: top_lo, max: top_hi, decimals: 0, scale: 1.0, unit: Unit::Key("unit.px") },
                |c| c.position.top_offset,
                |c, v| c.position.top_offset = v,
            )
            .when(preset),
            number(
                t("position.horizontal_offset"),
                Desc::None,
                NumSpec { min: h_lo, max: h_hi, decimals: 0, scale: 1.0, unit: Unit::Key("unit.px") },
                |c| c.position.horizontal_offset,
                |c, v| c.position.horizontal_offset = v,
            )
            .when(preset),
            toggle(t("position.lock"), text(t("position.lock.desc")), |c| c.position.lock, |c, v| c.position.lock = v),
            toggle(
                t("position.magnetic_snap"),
                text(t("position.magnetic_snap.desc")),
                |c| c.position.magnetic_snap,
                |c, v| c.position.magnetic_snap = v,
            )
            .when(|c| !c.position.lock),
        ],
    )
}

fn lyrics(lang: Language) -> Vec<Group> {
    let t = |key: &'static str| tr(lang, key);
    const ALIGNS: [Align; 3] = [Align::Left, Align::Center, Align::Right];
    const TRANSITIONS: [Transition; 5] =
        [Transition::Fade, Transition::Slide, Transition::Wipe, Transition::Instant, Transition::Karaoke];
    let (off_lo, off_hi) = Lyrics::OFFSET_RANGE;
    vec![
        group(
            None,
            vec![
                toggle(t("lyrics.enabled"), Desc::None, |c| c.lyrics.enabled, |c, v| c.lyrics.enabled = v),
                toggle(
                    t("lyrics.show_translation"),
                    text(t("lyrics.show_translation.desc")),
                    |c| c.lyrics.show_translation,
                    |c, v| c.lyrics.show_translation = v,
                )
                .when(|c| c.lyrics.enabled),
            ],
        ),
        group(
            Some(t("lyrics.group.pill")),
            vec![
                choice(
                    t("lyrics.pill_lines"),
                    Desc::None,
                    vec!["1", "2", "3"],
                    |c| usize::from(c.lyrics.pill_lines.max(1) - 1),
                    |c, i| c.lyrics.pill_lines = (i.min(2) + 1) as u8,
                ),
                choice(
                    t("lyrics.pill_width"),
                    Desc::None,
                    vec![t("lyrics.width.auto"), t("lyrics.width.fixed")],
                    |c| usize::from(matches!(c.lyrics.pill_width, PillWidth::Fixed(_))),
                    |c, i| {
                        c.lyrics.pill_width = match (i, c.lyrics.pill_width) {
                            (0, _) => PillWidth::Auto,
                            (_, PillWidth::Fixed(px)) => PillWidth::Fixed(px),
                            (_, PillWidth::Auto) => PillWidth::Fixed(PillWidth::DEFAULT_FIXED),
                        }
                    },
                ),
                number(
                    t("lyrics.fixed_width"),
                    Desc::None,
                    NumSpec { min: PillWidth::MIN, max: PillWidth::MAX, decimals: 0, scale: 1.0, unit: Unit::Key("unit.px") },
                    |c| match c.lyrics.pill_width {
                        PillWidth::Fixed(px) => px,
                        PillWidth::Auto => PillWidth::DEFAULT_FIXED,
                    },
                    |c, v| c.lyrics.pill_width = PillWidth::Fixed(v),
                )
                .when(|c| matches!(c.lyrics.pill_width, PillWidth::Fixed(_))),
                choice(
                    t("lyrics.align"),
                    Desc::None,
                    vec![t("lyrics.align.left"), t("lyrics.align.center"), t("lyrics.align.right")],
                    |c| ALIGNS.iter().position(|a| *a == c.lyrics.align).unwrap_or(1),
                    |c, i| c.lyrics.align = ALIGNS[i.min(ALIGNS.len() - 1)],
                ),
                toggle(t("lyrics.show_icon"), Desc::None, |c| c.lyrics.show_icon, |c, v| c.lyrics.show_icon = v),
            ],
        ),
        group(
            Some(t("lyrics.group.motion")),
            vec![
                choice(
                    t("lyrics.transition"),
                    Desc::None,
                    vec![
                        t("lyrics.transition.fade"),
                        t("lyrics.transition.slide"),
                        t("lyrics.transition.wipe"),
                        t("lyrics.transition.instant"),
                        t("lyrics.transition.karaoke"),
                    ],
                    |c| TRANSITIONS.iter().position(|x| *x == c.lyrics.transition).unwrap_or(0),
                    |c, i| c.lyrics.transition = TRANSITIONS[i.min(TRANSITIONS.len() - 1)],
                ),
                number(
                    t("lyrics.transition_speed"),
                    Desc::None,
                    NumSpec { min: Config::SPEED_RANGE.0, max: Config::SPEED_RANGE.1, decimals: 1, scale: 1.0, unit: Unit::Times },
                    |c| c.lyrics.transition_speed,
                    |c, v| c.lyrics.transition_speed = v,
                )
                .when(|c| c.lyrics.transition != Transition::Instant),
            ],
        ),
        group(
            Some(t("lyrics.group.timing")),
            vec![
                number(
                    t("lyrics.global_offset"),
                    text(t("lyrics.global_offset.desc")),
                    NumSpec { min: off_lo, max: off_hi, decimals: 1, scale: 1.0, unit: Unit::Key("unit.s") },
                    |c| c.lyrics.global_offset_s,
                    |c, v| c.lyrics.global_offset_s = v,
                ),
                toggle(
                    t("lyrics.auto_bt_offset"),
                    text(t("lyrics.auto_bt_offset.desc")),
                    |c| c.lyrics.auto_bluetooth_offset,
                    |c, v| c.lyrics.auto_bluetooth_offset = v,
                ),
                number(
                    t("lyrics.bt_offset"),
                    Desc::None,
                    NumSpec { min: off_lo, max: off_hi, decimals: 2, scale: 1.0, unit: Unit::Key("unit.s") },
                    |c| c.lyrics.bluetooth_offset_s,
                    |c, v| c.lyrics.bluetooth_offset_s = v,
                )
                .when(|c| c.lyrics.auto_bluetooth_offset),
                Row::new(
                    t("lyrics.per_track"),
                    Desc::Live(|c, lang| match c.lyrics.per_track_offsets.len() {
                        0 => tr(lang, "lyrics.per_track.none").to_string(),
                        n => tr(lang, "lyrics.per_track.count").replace("{n}", &n.to_string()),
                    }),
                    Control::ClearOffsets { label: t("lyrics.per_track.clear") },
                )
                .when(|c| !c.lyrics.per_track_offsets.is_empty()),
            ],
        ),
    ]
}

fn media(lang: Language) -> Vec<Group> {
    let t = |key: &'static str| tr(lang, key);
    vec![
        group(
            Some(t("media.group.sources")),
            vec![toggle(
                t("media.web_browsing_mode"),
                text(t("media.web_browsing_mode.desc")),
                |c| c.media.web_browsing_mode,
                |c, v| c.media.web_browsing_mode = v,
            )],
        ),
        group(
            Some(t("media.group.visualizer")),
            vec![choice(
                t("media.visualizer"),
                text(t("media.visualizer.desc")),
                VisualizerStyle::ALL.iter().map(|s| t(s.key())).collect(),
                |c| VisualizerStyle::ALL.iter().position(|s| *s == c.media.visualizer_style).unwrap_or(0),
                |c, i| c.media.visualizer_style = VisualizerStyle::ALL[i.min(VisualizerStyle::ALL.len() - 1)],
            )],
        ),
        group(
            Some(t("media.group.mixer")),
            vec![toggle(
                t("media.per_app_volume"),
                text(t("media.per_app_volume.desc")),
                |c| c.media.per_app_volume,
                |c, v| c.media.per_app_volume = v,
            )],
        ),
    ]
}

/// The calendar's lead-time choices in `lang` ("10 min before"), built once
/// per language from `calendar.lead.choice` (the rows want static text).
fn lead_labels(lang: Language) -> Vec<&'static str> {
    static LABELS: [std::sync::OnceLock<Vec<&'static str>>; 3] =
        [std::sync::OnceLock::new(), std::sync::OnceLock::new(), std::sync::OnceLock::new()];
    let i = Language::ALL.iter().position(|l| *l == lang).unwrap_or(0);
    LABELS[i]
        .get_or_init(|| {
            LEAD_CHOICES
                .iter()
                .map(|n| &*Box::leak(t_in(lang, "calendar.lead.choice").replace("{n}", &n.to_string()).into_boxed_str()))
                .collect()
        })
        .clone()
}

/// The calendar's status line: not in this build, off, waiting, or what the app reported.
fn calendar_status(c: &Config, lang: Language) -> String {
    let live = live_status();
    if !live.calendar_available {
        return tr(lang, "calendar.status.unavailable").to_string();
    }
    if !c.calendar.enabled {
        return tr(lang, "calendar.status.off").to_string();
    }
    live.calendar_line.unwrap_or_else(|| tr(lang, "calendar.status.asking").to_string())
}

fn system(lang: Language) -> Vec<Group> {
    let t = |key: &'static str| tr(lang, key);
    vec![
        group(
            Some(t("system.group.activities")),
            vec![
                // The island always mirrors volume changes; this hides Windows' own flyout too
                // (`replace_system_hud` is kept for macOS).
                toggle(
                    t("system.replace_windows_osd"),
                    text(t("system.replace_windows_osd.desc")),
                    |c| c.system.replace_windows_osd,
                    |c, v| c.system.replace_windows_osd = v,
                ),
                toggle(
                    t("system.charging"),
                    text(t("system.charging.desc")),
                    |c| c.system.charging_activity,
                    |c, v| c.system.charging_activity = v,
                ),
                toggle(
                    t("system.bluetooth"),
                    text(t("system.bluetooth.desc")),
                    |c| c.system.bluetooth_activity,
                    |c, v| c.system.bluetooth_activity = v,
                ),
                toggle(
                    t("system.system_huds"),
                    text(t("system.system_huds.desc")),
                    |c| c.system.system_huds,
                    |c, v| c.system.system_huds = v,
                ),
                toggle(
                    t("system.downloads"),
                    text(t("system.downloads.desc")),
                    |c| c.system.downloads,
                    |c, v| c.system.downloads = v,
                ),
            ],
        ),
        group(
            Some(t("system.group.notifications")),
            vec![
                toggle(
                    t("system.notifications"),
                    text(t("system.notifications.desc")),
                    |c| c.notifications.enabled,
                    |c, v| c.notifications.enabled = v,
                ),
                number(
                    t("system.notifications.duration"),
                    text(t("system.notifications.duration.desc")),
                    NOTIFICATION_SECS,
                    |c| f64::from(c.notifications.duration_ms) / 1000.0,
                    |c, v| c.notifications.duration_ms = (v * 1000.0).round() as u32,
                )
                .when(|c| c.notifications.enabled),
                toggle(
                    t("system.notifications.hide_system"),
                    text(t("system.notifications.hide_system.desc")),
                    |c| c.notifications.hide_system_banner,
                    |c, v| c.notifications.hide_system_banner = v,
                )
                .when(|c| c.notifications.enabled),
                Row::new(
                    t("system.notifications.access"),
                    Desc::Live(|_, lang| tr(lang, notification_access().key()).to_string()),
                    Control::Link { label: t("system.notifications.open_settings"), url: NOTIFICATION_PRIVACY_URL },
                )
                .when(|c| c.notifications.enabled),
            ],
        ),
        group(
            Some(t("system.group.alerts")),
            vec![
                toggle(
                    t("system.notify_output"),
                    text(t("system.notify_output.desc")),
                    |c| c.system.notify_output,
                    |c, v| c.system.notify_output = v,
                ),
                toggle(
                    t("system.notify_mic"),
                    text(t("system.notify_mic.desc")),
                    |c| c.system.notify_mic,
                    |c, v| c.system.notify_mic = v,
                ),
                toggle(
                    t("system.notify_battery"),
                    text(t("system.notify_battery.desc")),
                    |c| c.system.notify_battery,
                    |c, v| c.system.notify_battery = v,
                ),
                toggle(
                    t("system.notify_network"),
                    text(t("system.notify_network.desc")),
                    |c| c.system.notify_network,
                    |c, v| c.system.notify_network = v,
                ),
            ],
        ),
        group(
            Some(t("focus.group")),
            vec![
                toggle(t("focus.follow"), text(t("focus.follow.desc")), |c| c.focus.follow_system, |c, v| c.focus.follow_system = v),
                choice(
                    t("focus.cards"),
                    text(t("focus.cards.desc")),
                    Cards::ALL.iter().map(|k| t(k.key())).collect(),
                    |c| Cards::ALL.iter().position(|k| *k == c.focus.cards).unwrap_or(1),
                    |c, i| c.focus.cards = Cards::ALL[i.min(Cards::ALL.len() - 1)],
                )
                .when(|c| c.focus.follow_system),
                toggle(t("focus.peeks"), Desc::None, |c| c.focus.peeks, |c, v| c.focus.peeks = v).when(|c| c.focus.follow_system),
                toggle(t("focus.lyrics"), Desc::None, |c| c.focus.lyrics, |c, v| c.focus.lyrics = v).when(|c| c.focus.follow_system),
                Row::new(t("focus.status"), Desc::Live(focus_line), Control::None),
            ],
        ),
        group(
            Some(t("system.group.weather")),
            vec![
                toggle(t("weather.enabled"), text(t("weather.enabled.desc")), |c| c.weather.enabled, |c, v| c.weather.enabled = v),
                Row::new(
                    t("weather.city"),
                    text(t("weather.city.desc")),
                    Control::Text {
                        get: |c| c.weather.city.clone(),
                        set: |c, v| c.weather.city = crate::field::clean_city(v, dyn_settings::config::Weather::CITY_MAX),
                        button: Some((t("weather.lookup"), "weather-refresh")),
                    },
                )
                .when(|c| c.weather.enabled),
                Row::new(
                    t("weather.now"),
                    Desc::Live(|c, lang| match live_status().weather_line {
                        Some(line) => line,
                        None if c.weather.city.trim().is_empty() => tr(lang, "weather.city.none").to_string(),
                        None => tr(lang, "weather.waiting").to_string(),
                    }),
                    Control::None,
                )
                .when(|c| c.weather.enabled),
                choice(
                    t("weather.units"),
                    Desc::None,
                    TempUnit::ALL.iter().map(|u| u.suffix()).collect(),
                    |c| TempUnit::ALL.iter().position(|u| *u == c.weather.units).unwrap_or(0),
                    |c, i| c.weather.units = TempUnit::ALL[i.min(TempUnit::ALL.len() - 1)],
                )
                .when(|c| c.weather.enabled),
            ],
        ),
        group(
            Some(t("system.group.calendar")),
            vec![
                toggle(t("calendar.enabled"), text(t("calendar.enabled.desc")), |c| c.calendar.enabled, |c, v| c.calendar.enabled = v)
                    .when(|_| live_status().calendar_available),
                choice(
                    t("calendar.lead"),
                    Desc::None,
                    lead_labels(lang),
                    |c| LEAD_CHOICES.iter().position(|n| *n >= c.calendar.lead_min).unwrap_or(LEAD_CHOICES.len() - 1),
                    |c, i| c.calendar.lead_min = LEAD_CHOICES[i.min(LEAD_CHOICES.len() - 1)],
                )
                .when(|c| c.calendar.enabled && live_status().calendar_available),
                Row::new(t("calendar.status"), Desc::Live(calendar_status), Control::None),
            ],
        ),
        // AI usage (`ai_quota.*`): off by default, it reads Claude Code's login file.
        group(
            Some(t("system.group.ai_quota")),
            vec![
                toggle(t("quota.enabled"), text(t("quota.enabled.desc")), |c| c.ai_quota.enabled, |c, v| c.ai_quota.enabled = v),
                toggle(t("quota.claude"), Desc::None, |c| c.ai_quota.claude, |c, v| c.ai_quota.claude = v).when(|c| c.ai_quota.enabled),
                toggle(t("quota.claude_account"), text(t("quota.claude_account.desc")), |c| c.ai_quota.claude_account, |c, v| {
                    c.ai_quota.claude_account = v
                })
                .when(|c| c.ai_quota.enabled && c.ai_quota.claude),
                toggle(t("quota.codex"), text(t("quota.codex.desc")), |c| c.ai_quota.codex, |c, v| c.ai_quota.codex = v)
                    .when(|c| c.ai_quota.enabled),
                toggle(t("quota.alerts"), text(t("quota.alerts.desc")), |c| c.ai_quota.alerts, |c, v| c.ai_quota.alerts = v)
                    .when(|c| c.ai_quota.enabled),
                choice(
                    t("quota.warn"),
                    Desc::None,
                    QUOTA_WARN_LABELS.to_vec(),
                    |c| nearest(&AiQuota::WARN_CHOICES, c.ai_quota.warn_percent),
                    |c, i| c.ai_quota.warn_percent = AiQuota::WARN_CHOICES[i.min(AiQuota::WARN_CHOICES.len() - 1)],
                )
                .when(|c| c.ai_quota.enabled),
                choice(
                    t("quota.critical"),
                    Desc::None,
                    QUOTA_CRITICAL_LABELS.to_vec(),
                    |c| nearest(&AiQuota::CRITICAL_CHOICES, c.ai_quota.critical_percent),
                    |c, i| {
                        let v = AiQuota::CRITICAL_CHOICES[i.min(AiQuota::CRITICAL_CHOICES.len() - 1)];
                        c.ai_quota.critical_percent = v.max(c.ai_quota.warn_percent);
                    },
                )
                .when(|c| c.ai_quota.enabled),
                Row::new(t("quota.claude"), Desc::Live(|c, lang| quota_line(c, lang, 0)), Control::Action { label: t("quota.refresh"), action: "quota-refresh" }).when(|c| c.ai_quota.enabled && c.ai_quota.claude),
                Row::new(t("quota.codex"), Desc::Live(|c, lang| quota_line(c, lang, 1)), Control::None).when(|c| c.ai_quota.enabled && c.ai_quota.codex),
            ],
        ),
        group(
            Some(t("system.group.developer")),
            vec![
                toggle(t("dev.rex"), text(t("dev.rex.desc")), |c| c.developer.rex, |c, v| c.developer.rex = v),
                toggle(t("dev.ports"), text(t("dev.ports.desc")), |c| c.developer.ports, |c, v| c.developer.ports = v).when(|c| c.developer.rex),
                Row::new(
                    t("dev.hosts"),
                    Desc::Live(|_, lang| format!("{} {}", tr(lang, "dev.hosts.desc"), live_status().rex_hosts_line)),
                    Control::Text {
                        get: |c| dyn_core::rex_hosts::join_list(&c.developer.hosts),
                        set: |c, v| c.developer.hosts = dyn_core::rex_hosts::parse_list(v),
                        button: None,
                    },
                )
                .when(|c| c.developer.rex),
                // Only once a Rex card's probe found Remote Control off (never polled).
                Row::new(t("dev.rex.remote"), Desc::Live(|_, lang| tr(lang, "dev.rex.remote_hint").to_string()), Control::None)
                    .when(|c| c.developer.rex && live_status().rex_remote_refused),
                toggle(t("dev.output"), text(t("dev.output.desc")), |c| c.developer.rex_output, |c, v| c.developer.rex_output = v)
                    .when(|c| c.developer.rex),
                toggle(t("dev.vscode"), text(t("dev.vscode.desc")), |c| c.developer.open_in_vscode, |c, v| c.developer.open_in_vscode = v)
                    .when(|c| c.developer.rex && c.developer.rex_output),
                toggle(t("dev.long"), text(t("dev.long.desc")), |c| c.developer.long_commands, |c, v| c.developer.long_commands = v),
                number(
                    t("dev.threshold"),
                    Desc::None,
                    DEV_THRESHOLD,
                    |c| f64::from(c.developer.threshold_secs),
                    |c, v| c.developer.threshold_secs = v.round() as u32,
                )
                .when(|c| c.developer.long_commands),
                toggle(t("dev.always"), text(t("dev.always.desc")), |c| c.developer.always_show, |c, v| c.developer.always_show = v)
                    .when(|c| c.developer.long_commands),
                Row::new(
                    t("dev.ignore"),
                    text(t("dev.ignore.desc")),
                    Control::Text {
                        get: |c| dyn_core::dev::join_ignore(&c.developer.ignore),
                        set: |c, v| c.developer.ignore = dyn_core::dev::parse_ignore(v),
                        button: None,
                    },
                )
                .when(|c| c.developer.long_commands),
                Row::new(t("dev.snippet"), text(t("dev.snippet.desc")), Control::Action { label: "PowerShell", action: DEV_SNIPPET_ACTION }),
                toggle(t("dev.page.setting"), text(t("dev.page.setting.desc")), |c| c.developer.dev_tab, |c, v| c.developer.dev_tab = v)
                    .when(|c| c.developer.rex || c.developer.long_commands || c.agents.enabled),
            ],
        ),
        group(
            Some(t("keep_awake")),
            vec![
                Row::new(
                    t("keep_awake"),
                    Desc::Live(|_, _| live_status().keep_awake_line),
                    Control::ActionToggle { get: || live_status().keep_awake, on: "keep-awake:on", off: "keep-awake:off" },
                ),
                Row::new(t("keep_awake.hour"), text(t("keep_awake.desc")), Control::Action { label: t("keep_awake.start"), action: "keep-awake:60" }),
            ],
        ),
        group(
            Some(t("system.group.general")),
            vec![
                toggle(
                    t("system.launch_at_login"),
                    // The app applies the change (Run key); the line shows the stored state.
                    Desc::Live(|c, lang| tr(lang, if c.system.launch_at_login { "login.enabled" } else { "login.off" }).to_string()),
                    |c| c.system.launch_at_login,
                    |c, v| c.system.launch_at_login = v,
                ),
                choice(
                    t("system.language"),
                    Desc::None,
                    Language::ALL.iter().map(|l| l.native_name()).collect(),
                    |c| Language::ALL.iter().position(|l| *l == c.system.language).unwrap_or(0),
                    |c, i| c.system.language = Language::ALL[i.min(Language::ALL.len() - 1)],
                ),
                Row::new(
                    t("system.reset"),
                    text(t("system.reset.desc")),
                    Control::Reset {
                        label: t("system.reset.button"),
                        confirm: ResetConfirm { question: t("system.reset.confirm"), detail: t("system.reset.confirm.desc") },
                    },
                ),
            ],
        ),
    ]
}

/// Request wait in whole seconds (`Agents::TIMEOUT_RANGE_S`).
const AGENT_TIMEOUT: NumSpec = NumSpec { min: 15.0, max: 300.0, decimals: 0, scale: 1.0, unit: Unit::Key("unit.s") };

fn agents(lang: Language) -> Vec<Group> {
    let t = |key: &'static str| tr(lang, key);
    vec![
        group(
            None,
            vec![
                toggle(t("agents.enabled"), text(t("agents.enabled.desc")), |c| c.agents.enabled, |c, v| c.agents.enabled = v),
                toggle(t("agents.approvals"), text(t("agents.approvals.desc")), |c| c.agents.approvals, |c, v| c.agents.approvals = v)
                    .when(|c| c.agents.enabled),
                number(t("agents.timeout"), Desc::None, AGENT_TIMEOUT, |c| f64::from(c.agents.timeout_s), |c, v| {
                    c.agents.timeout_s = v.round() as u32
                })
                .when(|c| c.agents.enabled && c.agents.approvals),
                toggle(t("agents.logos"), text(t("agents.logos.desc")), |c| c.agents.brand_logos, |c, v| c.agents.brand_logos = v)
                    .when(|c| c.agents.enabled),
            ],
        ),
        group(
            Some(t("agents.hooks")),
            vec![
                // The host previews the change (diff) and asks before writing; a backup is kept.
                Row::new(t("agents.hooks"), text(t("agents.hooks.desc")), Control::Action { label: t("agents.install"), action: "agents-install" }),
                Row::new(t("agents.uninstall"), Desc::Live(|_, _| live_status().agents_line), Control::Action {
                    label: t("agents.uninstall"),
                    action: "agents-uninstall",
                }),
                Row::new(t("agents.codex_trust"), Desc::None, Control::None),
                Row::new(t("agents.cli"), Desc::None, Control::None),
            ],
        ),
    ]
}

fn about(lang: Language) -> (Option<Hero>, Vec<Group>) {
    let t = |key: &'static str| tr(lang, key);
    let hero = Hero {
        name: t("app.name"),
        version: t("about.version").replace("{n}", env!("CARGO_PKG_VERSION")),
        tagline: t("about.tagline"),
        github_label: t("about.github"),
    };
    // The macOS "mediaremote-adapter" credit does not apply to the Windows build.
    let credits = group(
        Some(t("about.group.credits")),
        vec![
            Row::new(t("about.lyrics_credit"), Desc::Text("lrclib.net · music.163.com"), Control::None),
            Row::new(t("about.license"), text(t("about.license.desc")), Control::None),
            Row::new(t("about.copyright"), Desc::Text("tiendat.work"), Control::None),
            Row::new(t("about.notices"), text(t("about.notices.desc")), Control::None),
        ],
    );
    // Software Update: the status with Check Now, the newer version's page
    // and Skip, and the automatic check.
    let updates = group(
        Some(t("update.group")),
        vec![
            Row::new(t("update.status_row"), Desc::Live(|_, _| live_status().update_line), Control::Action { label: t("update.check_now"), action: "update-check" }),
            Row::new(t("update.release_row"), text(t("update.release_row.desc")), Control::Action { label: t("update.update"), action: "update-install" })
                .when(|_| live_status().update_available),
            Row::new(t("update.skip.row"), Desc::None, Control::Action { label: t("update.skip"), action: "update-skip" }).when(|_| live_status().update_available),
            Row::new(t("update.auto"), text(t("update.auto.desc")), Control::Toggle { get: |c| c.updates.auto_check, set: |c, v| c.updates.auto_check = v }),
        ],
    );
    // What the app itself costs, sampled only while this page shows.
    let usage = group(None, vec![Row::new(t("about.resources"), Desc::Live(|_, _| resources_line(resources())), Control::None)]);
    (Some(hero), vec![usage, updates, onboard::about_group(lang), port::port_group(lang), credits])
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_settings::config::Accent;

    fn all_pages(lang: Language) -> Vec<Page> {
        Section::ALL.iter().map(|s| page(*s, lang)).collect()
    }

    fn rows(p: &Page) -> impl Iterator<Item = &Row> {
        p.groups.iter().flat_map(|g| g.rows.iter())
    }

    fn find<'a>(p: &'a Page, title: &str) -> &'a Row {
        rows(p).find(|r| r.title == title).unwrap_or_else(|| panic!("no row {title:?}"))
    }

    fn en(section: Section) -> Page {
        page(section, Language::En)
    }

    #[test]
    fn the_resources_line_reads_cpu_and_ram() {
        assert_eq!(resources_line(None), "\u{2014}");
        assert_eq!(resources_line(Some(Resources { cpu: None, ram: 38 * 1024 * 1024 })), "CPU \u{2014} \u{00B7} RAM 38 MB");
        assert_eq!(resources_line(Some(Resources { cpu: Some(0.04), ram: 40_000_000 })), "CPU 0.0% \u{00B7} RAM 38 MB");
        assert_eq!(resources_line(Some(Resources { cpu: Some(12.6), ram: 0 })), "CPU 13% \u{00B7} RAM 0 MB");
        let about = en(Section::About);
        let row = find(&about, "This app uses");
        assert!(matches!(row.desc, Desc::Live(_)));
    }

    #[test]
    fn every_page_builds_in_every_language_with_real_strings() {
        for lang in Language::ALL {
            for p in all_pages(lang) {
                assert!(!p.title.trim().is_empty());
                assert!(!p.subtitle.trim().is_empty() || p.section == Section::About);
                assert_eq!(p.title, p.section.title(lang));
                for g in &p.groups {
                    assert!(g.heading.is_none_or(|h| !h.trim().is_empty()));
                    for r in &g.rows {
                        assert!(!r.title.trim().is_empty(), "{:?}", p.section);
                        if let Desc::Text(d) = r.desc {
                            assert!(!d.trim().is_empty());
                        }
                        if let Control::Choice { items, .. } = &r.control {
                            assert!(items.iter().all(|i| !i.trim().is_empty()));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn rows_are_translated() {
        let vi = page(Section::Glass, Language::Vi);
        assert_eq!(vi.title, "Kính");
        assert_eq!(vi.groups[0].heading, Some("Chất liệu"));
        let zh = page(Section::Island, Language::Zh);
        assert_eq!(zh.groups[0].rows[0].title, "悬停时展开");
    }

    #[test]
    fn sections_have_the_same_rows_as_the_macos_studio() {
        // Minus the two macOS-only rows: Island › Developer › Fake notch, System › Replace system HUD;
        // plus the Windows-only System › Replace Windows volume flyout and Notifications group.
        let shape = |s: Section| -> Vec<usize> { en(s).groups.iter().map(|g| g.rows.len()).collect() };
        assert_eq!(shape(Section::Glass), [3, 4, 1]);
        // + Island › Behavior › Shortcut (the text field); Show ends with Second activity.
        assert_eq!(shape(Section::Island), [7, 6, 3, 5]);
        assert_eq!(shape(Section::Lyrics), [2, 5, 2, 4]);
        assert_eq!(shape(Section::Media), [1, 1, 1]);
        // Weather: switch, city, the reading, units; Calendar: switch, lead time, status
        // (macOS adds its calendars pull-down); AI usage: five switches, two thresholds, two
        // provider rows; Developer (Rex, ports, remote hosts as a text field, live output, VS Code,
        // long commands, threshold, always, ignore, snippet, Dev tab, and the Rex Remote Control hint
        // that shows only once Rex refused a client action); then Keep Awake (switch, for an hour).
        // Focus: switch, cards, peeks, lyrics, status (macOS adds Sounds: Windows has none).
        assert_eq!(shape(Section::System), [5, 4, 4, 5, 4, 3, 9, 12, 2, 3]);
        // Software Update: status + Check Now, the new version, Skip, the automatic check
        // (macOS folds the first three into one row); then the credits: lyrics source,
        // licence, copyright, third-party notices. Windows adds "This app uses" (its own CPU
        // and RAM) above them; Getting started (the tour, What's New) sits before the credits.
        assert_eq!(shape(Section::About), [1, 4, 2, 2, 4], "+ Settings file: export, import");
        assert_eq!(shape(Section::Agents), [4, 4]);
        let headings = |s: Section| -> Vec<Option<&'static str>> { en(s).groups.iter().map(|g| g.heading).collect() };
        assert_eq!(headings(Section::Glass), [Some("Material"), Some("Light"), Some("Color")]);
        assert_eq!(headings(Section::Lyrics)[0], None);
    }

    #[test]
    fn text_fields_write_and_check() {
        let p = en(Section::System);
        let Control::Text { get, set, button } = &find(&p, "City").control else { panic!("city is a text field") };
        let mut c = Config::default();
        set(&mut c, "  Hanoi ");
        assert_eq!(get(&c), "Hanoi");
        set(&mut c, &"x".repeat(500));
        assert_eq!(get(&c).chars().count(), dyn_settings::config::Weather::CITY_MAX);
        assert_eq!(button.map(|b| b.1), Some("weather-refresh"));
        let p = en(Section::Island);
        let row = find(&p, "Shortcut");
        let Control::Hotkey { get, set } = &row.control else { panic!("shortcut field") };
        set(&mut c, "Ctrl+Shift+Space");
        assert_eq!(get(&c), "Ctrl+Shift+Space");
        assert!(row.enabled.is_some_and(|f| f(&c)), "on while a shortcut is set");
        c.island.hotkey.clear();
        assert!(!row.enabled.unwrap()(&c));
        // Its line shows what is wrong with the last one typed.
        let Desc::Live(line) = row.desc else { panic!("live line") };
        set_hotkey_error(Some("island.hotkey.error.modifier"));
        assert_eq!(line(&c, Language::En), "\u{26A0} Needs Ctrl, Alt or Win.");
        set_hotkey_error(None);
        assert!(line(&c, Language::En).starts_with("Click the box"));
    }

    #[test]
    fn keep_awake_and_weather_read_the_live_status() {
        let p = en(Section::System);
        let row = find(&p, "Keep Awake");
        let Control::ActionToggle { get, on, off } = row.control else { panic!("action switch") };
        assert_eq!((on, off), ("keep-awake:on", "keep-awake:off"));
        set_live_status(LiveStatus { keep_awake: true, keep_awake_line: "On until 14:30".into(), weather_line: None, ..LiveStatus::default() });
        assert!(get());
        let Desc::Live(line) = row.desc else { panic!() };
        assert_eq!(line(&Config::default(), Language::En), "On until 14:30");
        let Control::Action { action, .. } = find(&p, "Keep Awake for 1 hour").control else { panic!() };
        assert_eq!(action, "keep-awake:60");
        let now = find(&p, "Now");
        let Desc::Live(weather) = now.desc else { panic!() };
        let mut c = Config::default();
        assert_eq!(weather(&c, Language::En), "No city set.");
        c.weather.city = "Hanoi".into();
        assert_eq!(weather(&c, Language::En), "Looking up the weather…");
        set_live_status(LiveStatus { weather_line: Some("Hanoi · Cloudy · 24°C · H:26° L:18°".into()), ..LiveStatus::default() });
        assert_eq!(weather(&c, Language::En), "Hanoi · Cloudy · 24°C · H:26° L:18°");
        set_live_status(LiveStatus::default());
    }

    #[test]
    fn per_app_volume_uses_the_windows_wording() {
        let p = en(Section::Media);
        let row = find(&p, "Per-app volume");
        // `media.per_app_volume.desc.win` (picked at compile time, `i18n::PLATFORM_SUFFIX`):
        // no macOS permission talk on Windows.
        if cfg!(windows) {
            assert!(matches!(row.desc, Desc::Text(d) if d.contains("Windows volume mixer")), "the Windows wording");
        } else {
            assert!(matches!(row.desc, Desc::Text(d) if d.contains("macOS")));
        }
    }

    #[test]
    fn calendar_needs_a_packaged_build_and_reads_the_live_status() {
        let p = en(Section::System);
        let switch = find(&p, "Next meeting");
        let lead = find(&p, "Show countdown");
        let Desc::Live(status) = find(&p, "Status").desc else { panic!("live line") };
        let Control::Choice { items, set, .. } = &lead.control else { panic!("lead choice") };
        assert_eq!(items, &["5 min before", "10 min before", "15 min before", "30 min before"]);
        let mut c = Config::default();
        set(&mut c, 3);
        assert_eq!(c.calendar.lead_min, 30);
        // Unpackaged (the default): greyed out with the reason.
        set_live_status(LiveStatus::default());
        assert!(!switch.enabled.unwrap()(&c));
        assert!(status(&c, Language::En).starts_with("Not available in this build"));
        // Packaged: off, waiting, then the app's line.
        set_live_status(LiveStatus { calendar_available: true, ..LiveStatus::default() });
        assert!(switch.enabled.unwrap()(&c));
        assert_eq!(status(&c, Language::En), "Off.");
        c.calendar.enabled = true;
        assert!(lead.enabled.unwrap()(&c));
        assert_eq!(status(&c, Language::En), "Waiting for calendar access…");
        set_live_status(LiveStatus { calendar_available: true, calendar_line: Some("Next: Standup · 10:00".into()), ..LiveStatus::default() });
        assert_eq!(status(&c, Language::En), "Next: Standup · 10:00");
        set_live_status(LiveStatus::default());
    }

    #[test]
    fn quota_choice_labels_match_the_choices() {
        let label = |v: &u8| format!("{v}%");
        assert_eq!(AiQuota::WARN_CHOICES.iter().map(label).collect::<Vec<_>>(), QUOTA_WARN_LABELS);
        assert_eq!(AiQuota::CRITICAL_CHOICES.iter().map(label).collect::<Vec<_>>(), QUOTA_CRITICAL_LABELS);
        assert_eq!(nearest(&AiQuota::WARN_CHOICES, 82), 3);
    }

    #[test]
    fn toggles_write_both_ways() {
        let mut n = 0;
        for p in all_pages(Language::En) {
            for r in rows(&p) {
                if let Control::Toggle { get, set } = &r.control {
                    n += 1;
                    let mut c = Config::default();
                    set(&mut c, true);
                    assert!(get(&c), "{}", r.title);
                    set(&mut c, false);
                    assert!(!get(&c), "{}", r.title);
                }
            }
        }
        // + AI usage: on, Claude, Claude sign-in, Codex, alerts; + Developer: Rex, ports, live
        // output, VS Code, long commands, always show, Dev tab; + Agents: enabled, approvals, brand
        // logos; + About: check for updates automatically; + Focus: follow, peeks, lyrics.
        assert_eq!(n, 56);
    }

    #[test]
    fn numbers_write_through_their_whole_range() {
        let mut n = 0;
        for p in all_pages(Language::En) {
            for r in rows(&p) {
                if let Control::Number { spec, get, set } = &r.control {
                    n += 1;
                    let d = Config::default();
                    let v = get(&d);
                    assert!(v >= spec.min && v <= spec.max, "{}: default {v} outside range", r.title);
                    for pos in [0, spec.steps() / 3, spec.steps()] {
                        let mut c = Config::default();
                        let stored = spec.value_at(pos);
                        set(&mut c, stored);
                        let before = c.clone();
                        c.clamp();
                        assert_eq!(c, before, "{}: pos {pos} -> {stored} is not a valid setting", r.title);
                        assert_eq!(spec.pos_of(get(&c)), pos, "{}: pos {pos}", r.title);
                    }
                }
            }
        }
        assert_eq!(n, 13, "+1: Agents timeout");
    }

    #[test]
    fn choices_select_every_item() {
        let mut n = 0;
        for p in all_pages(Language::En) {
            for r in rows(&p) {
                if let Control::Choice { items, get, set } = &r.control {
                    n += 1;
                    for i in 0..items.len() {
                        let mut c = Config::default();
                        set(&mut c, i);
                        assert_eq!(get(&c), i, "{} item {i}", r.title);
                    }
                }
            }
        }
        // + AI usage: warning and critical thresholds; + Focus: island cards; + Island › Second activity.
        assert_eq!(n, 15);
    }

    #[test]
    fn second_activity_row_picks_pair_or_bubble() {
        use dyn_settings::config::MultiActivity;
        let island = en(Section::Island);
        let row = find(&island, "Second activity");
        let Control::Choice { items, get, set } = &row.control else { panic!() };
        assert_eq!(items, &["Side by side", "Bubble (iPhone 14\u{2013}17 style)"]);
        assert_eq!(get(&Config::default()), 0, "side by side by default");
        let mut c = Config::default();
        set(&mut c, 1);
        assert_eq!(c.island.multi_activity, MultiActivity::Bubble);
        set(&mut c, 9);
        assert_eq!(c.island.multi_activity, MultiActivity::Bubble, "out of range picks the last");
        assert!(matches!(row.desc, Desc::Text(d) if d.contains("Bubble")));
    }

    #[test]
    fn visualizer_style_row_lists_every_style() {
        let p = en(Section::Media);
        let row = find(&p, "Style");
        let Control::Choice { items, get, set } = &row.control else { panic!() };
        assert_eq!(items, &["Bars", "Pulse", "Classic", "Off"]);
        assert_eq!(get(&Config::default()), 0, "Bars by default");
        let mut c = Config::default();
        set(&mut c, 1);
        assert_eq!(c.media.visualizer_style, VisualizerStyle::Pulse);
        // The ".win" wording is picked at compile time (`i18n::PLATFORM_SUFFIX`), so it
        // only shows when the tests run on Windows.
        if cfg!(windows) {
            assert!(matches!(row.desc, Desc::Text(d) if d.contains("this PC")), "the Windows wording");
            let system = en(Section::System);
            let huds = find(&system, "Keyboard & device HUDs");
            assert!(matches!(huds.desc, Desc::Text(d) if d.contains("USB")), "the Windows wording");
        }
    }

    #[test]
    fn animation_and_specular_rows_write_the_motion_section() {
        let island = en(Section::Island);
        let row = find(&island, "Animation");
        let Control::Choice { items, get, set } = &row.control else { panic!() };
        assert_eq!(items, &["Snappy", "Natural", "Off"]);
        assert_eq!(get(&Config::default()), 1, "Natural by default");
        let mut c = Config::default();
        set(&mut c, 2);
        assert_eq!(c.motion.style, MotionStyle::Off);
        set(&mut c, 0);
        assert_eq!(c.motion.style, MotionStyle::Snappy);
        if cfg!(windows) {
            assert!(matches!(row.desc, Desc::Text(d) if d.contains("animation effects")), "the Windows wording");
        }
        let glass = en(Section::Glass);
        let Control::Toggle { get, set } = &find(&glass, "Specular highlights").control else { panic!() };
        assert!(get(&Config::default()));
        let mut c = Config::default();
        set(&mut c, false);
        assert!(!c.motion.specular);
    }

    #[test]
    fn glass_preset_choice_resets_dim_like_macos() {
        let p = en(Section::Glass);
        let Control::Choice { items, get, set } = &find(&p, "Style").control else { panic!() };
        assert_eq!(items, &["Liquid", "Crystal", "Frosted", "Smoked"]);
        let mut c = Config::default();
        c.glass.dim = 0.9;
        set(&mut c, 3);
        assert_eq!(c.glass.preset, GlassPreset::Smoked);
        assert_eq!(c.glass.dim, GlassPreset::Smoked.default_dim());
        // Re-picking the same style keeps a hand-tuned dim.
        c.glass.dim = 0.5;
        set(&mut c, 3);
        assert_eq!(c.glass.dim, 0.5);
        assert_eq!(get(&c), 3);
    }

    #[test]
    fn pill_width_choice_keeps_the_fixed_width() {
        let p = en(Section::Lyrics);
        let Control::Choice { items, get, set } = &find(&p, "Width").control else { panic!() };
        assert_eq!(items, &["Auto", "Fixed"]);
        let mut c = Config::default();
        assert_eq!(get(&c), 0);
        set(&mut c, 1);
        assert_eq!(c.lyrics.pill_width, PillWidth::Fixed(PillWidth::DEFAULT_FIXED));
        c.lyrics.pill_width = PillWidth::Fixed(400.0);
        set(&mut c, 1);
        assert_eq!(c.lyrics.pill_width, PillWidth::Fixed(400.0));
        set(&mut c, 0);
        assert_eq!(c.lyrics.pill_width, PillWidth::Auto);

        let Control::Number { get, set, .. } = &find(&p, "Fixed width").control else { panic!() };
        assert_eq!(get(&c), PillWidth::DEFAULT_FIXED);
        set(&mut c, 250.0);
        assert_eq!(c.lyrics.pill_width, PillWidth::Fixed(250.0));
        assert_eq!(get(&c), 250.0);
    }

    #[test]
    fn lines_alignment_and_transition_map_to_the_config_enums() {
        let p = en(Section::Lyrics);
        let Control::Choice { items, get, set } = &find(&p, "Lines").control else { panic!() };
        assert_eq!(items, &["1", "2", "3"]);
        let mut c = Config::default();
        set(&mut c, 2);
        assert_eq!(c.lyrics.pill_lines, 3);
        assert_eq!(get(&c), 2);
        c.lyrics.pill_lines = 0; // never panics on an out-of-range value
        assert_eq!(get(&c), 0);

        let Control::Choice { set, .. } = &find(&p, "Alignment").control else { panic!() };
        set(&mut c, 0);
        assert_eq!(c.lyrics.align, Align::Left);
        set(&mut c, 2);
        assert_eq!(c.lyrics.align, Align::Right);

        let Control::Choice { items, set, .. } = &find(&p, "Transition").control else { panic!() };
        assert_eq!(items, &["Fade", "Slide", "Wipe", "Instant", "Karaoke"]);
        set(&mut c, 3);
        assert_eq!(c.lyrics.transition, Transition::Instant);
        set(&mut c, 4);
        assert_eq!(c.lyrics.transition, Transition::Karaoke);
    }

    #[test]
    fn language_choice_lists_native_names() {
        let p = en(Section::System);
        let Control::Choice { items, get, set } = &find(&p, "Language").control else { panic!() };
        assert_eq!(items, &["English", "Tiếng Việt", "中文"]);
        let mut c = Config::default();
        set(&mut c, 2);
        assert_eq!(c.system.language, Language::Zh);
        assert_eq!(get(&c), 2);
    }

    #[test]
    fn enable_when_rules_mirror_macos() {
        let enabled = |p: &Page, title: &str, c: &Config| find(p, title).enabled.is_none_or(|f| f(c));

        let glass = en(Section::Glass);
        let mut c = Config::default();
        assert!(enabled(&glass, "Rim intensity", &c));
        c.glass.rim_light = false;
        assert!(!enabled(&glass, "Rim intensity", &c));
        assert!(enabled(&glass, "Dim", &c));

        let island = en(Section::Island);
        let mut c = Config::default();
        assert!(enabled(&island, "Hover delay", &c));
        c.island.hover_open = false;
        assert!(!enabled(&island, "Hover delay", &c));
        assert!(enabled(&island, "Size", &c));
        assert!(enabled(&island, "24-hour clock", &c));
        c.island.show_clock = false;
        assert!(!enabled(&island, "24-hour clock", &c));

        let lyrics = en(Section::Lyrics);
        let mut c = Config::default();
        assert!(!enabled(&lyrics, "Fixed width", &c));
        c.lyrics.pill_width = PillWidth::Fixed(300.0);
        assert!(enabled(&lyrics, "Fixed width", &c));
        assert!(enabled(&lyrics, "Transition speed", &c));
        c.lyrics.transition = Transition::Instant;
        assert!(!enabled(&lyrics, "Transition speed", &c));
        assert!(enabled(&lyrics, "Bluetooth offset", &c));
        c.lyrics.auto_bluetooth_offset = false;
        assert!(!enabled(&lyrics, "Bluetooth offset", &c));
        assert!(!enabled(&lyrics, "Per-track offsets", &c));
        assert!(enabled(&lyrics, "Show translation", &c));
        c.lyrics.enabled = false;
        assert!(!enabled(&lyrics, "Show translation", &c));
        c.lyrics.enabled = true;
        c.lyrics.per_track_offsets.insert("a — b".into(), 0.5);
        assert!(enabled(&lyrics, "Per-track offsets", &c));
    }

    #[test]
    fn per_track_row_describes_and_clears_the_offsets() {
        let p = en(Section::Lyrics);
        let row = find(&p, "Per-track offsets");
        let Desc::Live(text) = row.desc else { panic!("live description") };
        let Control::ClearOffsets { label } = row.control else { panic!() };
        assert_eq!(label, "Clear");
        let mut c = Config::default();
        assert_eq!(text(&c, Language::En), "None yet — adjust from the island.");
        c.lyrics.per_track_offsets.insert("a — b".into(), 0.5);
        c.lyrics.per_track_offsets.insert("c — d".into(), -0.5);
        assert_eq!(text(&c, Language::En), "2 tracks adjusted");
        assert_eq!(text(&c, Language::Vi), "Đã chỉnh 2 bài");
    }

    #[test]
    fn notification_rows_follow_the_switch_and_the_access() {
        let enabled = |p: &Page, title: &str, c: &Config| find(p, title).enabled.is_none_or(|f| f(c));
        let p = en(Section::System);
        assert_eq!(p.groups[1].heading, Some("Notifications"));
        let mut c = Config::default();
        assert!(enabled(&p, "Dismiss after", &c));
        assert!(enabled(&p, "Notification access", &c));
        c.notifications.enabled = false;
        assert!(!enabled(&p, "Dismiss after", &c));
        assert!(!enabled(&p, "Notification access", &c));

        let Control::Number { spec, get, set } = &find(&p, "Dismiss after").control else { panic!() };
        assert_eq!(spec.format_with_unit(get(&Config::default()), Language::En), "5 s");
        let mut c = Config::default();
        set(&mut c, spec.value_at(spec.steps()));
        assert_eq!(c.notifications.duration_ms, 15000);
        set(&mut c, spec.value_at(0));
        assert_eq!(c.notifications.duration_ms, 2000);

        let row = find(&p, "Notification access");
        let Control::Link { label, url } = row.control else { panic!("link") };
        assert_eq!((label, url), ("Open Settings", "ms-settings:privacy-notifications"));
        let Desc::Live(text) = row.desc else { panic!("live access line") };
        let c = Config::default();
        set_notification_access(NotificationAccess::Denied);
        assert!(text(&c, Language::En).starts_with("Denied"));
        set_notification_access(NotificationAccess::Allowed);
        assert_eq!(text(&c, Language::En), "Allowed.");
        assert_eq!(text(&c, Language::Vi), "Đã cho phép.");
        set_notification_access(NotificationAccess::Unknown);
        for a in [NotificationAccess::Unknown, NotificationAccess::Allowed, NotificationAccess::Denied, NotificationAccess::Unavailable] {
            assert_eq!(NotificationAccess::from_u8(a as u8), a);
            assert!(dyn_settings::i18n::has_key(a.key()));
        }
    }

    #[test]
    fn reset_row_asks_then_keeps_only_the_language() {
        let p = page(Section::System, Language::Vi);
        let row = find(&p, "Khôi phục mặc định");
        let Control::Reset { label, confirm } = row.control else { panic!("reset button") };
        assert_eq!(label, "Khôi phục…");
        assert_eq!(confirm.question, "Khôi phục mọi cài đặt về mặc định?");
        let mut c = Config::default();
        c.system.language = Language::Vi;
        c.glass.dim = 0.9;
        c.island.clock_24h = false;
        c.system.launch_at_login = true;
        reset(&mut c);
        assert_eq!(c.system.language, Language::Vi);
        assert_eq!(Config { system: dyn_settings::System { language: Language::En, ..c.system.clone() }, ..c }, Config::default());
    }

    #[test]
    fn accent_row_names_the_current_colour() {
        let p = en(Section::Glass);
        let row = find(&p, "Accent color");
        assert!(matches!(row.control, Control::Accent));
        let Desc::Live(text) = row.desc else { panic!("live description") };
        let mut c = Config::default();
        assert_eq!(text(&c, Language::En), "Blue");
        c.accent = Accent::AlbumArt;
        assert_eq!(text(&c, Language::En), "Album art");
        assert_eq!(text(&c, Language::Vi), "Theo ảnh bìa");
    }

    #[test]
    fn launch_at_login_row_shows_its_state() {
        let p = en(Section::System);
        let row = find(&p, "Launch at login");
        let Desc::Live(text) = row.desc else { panic!("live description") };
        let mut c = Config::default();
        assert_eq!(text(&c, Language::En), "On — opens when you log in.");
        c.system.launch_at_login = false;
        assert_eq!(text(&c, Language::En), "Off.");
    }

    #[test]
    fn about_shows_the_crate_version_and_github() {
        let p = en(Section::About);
        let hero = p.hero.expect("hero");
        assert_eq!(hero.version, format!("Version {}", env!("CARGO_PKG_VERSION")));
        assert_eq!(hero.name, "22nd Dynamic");
        assert_eq!(hero.github_label, "View on GitHub");
        // The tagline has a `.win` platform variant, so it only says "Windows" on Windows.
        assert_eq!(hero.tagline, t_in(Language::En, "about.tagline"));
        if cfg!(windows) {
            assert!(hero.tagline.contains("Windows"), "{}", hero.tagline);
        }
        assert!(GITHUB_URL.starts_with("https://github.com/"));
        assert_eq!(page(Section::About, Language::Vi).hero.unwrap().version, format!("Phiên bản {}", env!("CARGO_PKG_VERSION")));
        assert!(en(Section::Glass).hero.is_none());
    }

    #[test]
    fn media_toggle_is_web_browsing_mode() {
        let p = en(Section::Media);
        let row = find(&p, "Web Browsing Mode");
        assert!(matches!(row.desc, Desc::Text(_)));
        let Control::Toggle { get, set } = row.control else { panic!() };
        let mut c = Config::default();
        assert!(get(&c));
        set(&mut c, false);
        assert!(!c.media.web_browsing_mode);
    }

    #[test]
    fn offset_ranges_match_the_config() {
        let p = en(Section::Lyrics);
        let Control::Number { spec, .. } = &find(&p, "Global offset").control else { panic!() };
        assert_eq!((spec.min, spec.max), Lyrics::OFFSET_RANGE);
        assert_eq!(spec.decimals, 1);
        let Control::Number { spec, .. } = &find(&p, "Bluetooth offset").control else { panic!() };
        assert_eq!(spec.decimals, 2);
        let island = en(Section::Island);
        let Control::Number { spec, .. } = &find(&island, "Hover delay").control else { panic!() };
        assert_eq!(spec.max, f64::from(Config::HOVER_DELAY_MAX_MS));
        assert_eq!(spec.unit, Unit::Key("unit.ms"));
        let Control::Number { spec, .. } = &find(&island, "Size").control else { panic!() };
        assert_eq!((spec.min, spec.max), Config::SCALE_RANGE);
    }

    /// Every i18n key literal in this file exists in the shared string table.
    #[test]
    fn every_key_used_exists() {
        for lit in dyn_settings::i18n::key_literals(include_str!("model.rs")) {
            assert!(dyn_settings::i18n::has_key(lit), "unknown i18n key {lit:?}");
        }
        assert_eq!(t_in(Language::En, "studio.title"), "Studio");
    }
}
