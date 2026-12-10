//! Pure pieces of the Wave C live activities on macOS: when the "Up Next"
//! peek shows, how downloads, Keep Awake and the weather read, where the idle
//! pill's glyphs sit, and how a recorded shortcut becomes `island.hotkey`
//! text. No AppKit, so the tests run on every host
//! (`cargo test -p twentysecond-dynamic`).
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

// ---------------------------------------------------------------- up next peek

/// Seconds the compact island shows "Title · Artist" after a track change.
pub const PEEK_SECS: f64 = 2.5;
/// A next / previous pressed on the island this recently (seconds): the
/// user is looking at it already, no peek.
pub const SKIP_QUIET: f64 = 3.0;

/// The peek's line: "Title · Artist", or the title alone; nothing without a title.
pub fn peek_text(title: &str, artist: &str) -> Option<String> {
    let (title, artist) = (title.trim(), artist.trim());
    if title.is_empty() {
        None
    } else if artist.is_empty() {
        Some(title.to_string())
    } else {
        Some(format!("{title} · {artist}"))
    }
}

/// What decides a peek on a now-playing update.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PeekInput {
    /// A track was seen before (the launch's first track does not peek).
    pub had_track: bool,
    /// The track differs from the last one seen (`None` gaps between tracks
    /// do not count as a change).
    pub changed: bool,
    pub playing: bool,
    /// The island is open: the expanded page shows the new track already.
    pub expanded: bool,
    /// The island is hidden (a fullscreen app, the status menu).
    pub hidden: bool,
    /// Seconds since next / previous was pressed on the island, if ever.
    pub since_user_skip: Option<f64>,
}

/// A track change briefly peeks (boring.notch "sneak peek"): a new playing
/// track after another, the island closed and on screen, not skipped from
/// the island itself just now.
pub fn peeks(i: PeekInput) -> bool {
    i.had_track
        && i.changed
        && i.playing
        && !i.expanded
        && !i.hidden
        && !i.since_user_skip.is_some_and(|s| (0.0..SKIP_QUIET).contains(&s))
}

// ---------------------------------------------------------------- downloads

use dyn_core::download::{DownloadEvent, DownloadState};
use dyn_style::download;

/// A progress ring in place of the activity's level bar (downloads): the
/// ring's fraction (`None`: size unknown, the ring spins) and the text at the
/// pill's right end ("46%", "12.3 MB").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ring {
    pub progress: Option<f32>,
    pub label: String,
}

/// One download in flight.
#[derive(Clone, Debug, PartialEq)]
struct Item {
    name: String,
    progress: Option<f32>,
    bytes: u64,
}

/// The downloads in flight, newest last ([`DownloadEvent`]s folded in).
#[derive(Clone, Debug, Default)]
pub struct DownloadBoard {
    items: Vec<Item>,
    /// The download whose pill was swiped away: no pill until it ends or a new one starts.
    dismissed: Option<String>,
}

/// What the island shows for the downloads now.
#[derive(Clone, Debug, PartialEq)]
pub struct DownloadShown {
    /// File name (empty: Chrome's "Unconfirmed" file before it is named).
    pub name: String,
    pub ring: Ring,
    /// Other downloads in flight ("+1").
    pub others: usize,
}

impl DownloadBoard {
    /// The item `name` belongs to: its own, else the unnamed one (a Chrome
    /// download renamed from "Unconfirmed …" reports under its real name).
    fn find(&self, name: &str) -> Option<usize> {
        self.items.iter().position(|i| i.name == name).or_else(|| self.items.iter().position(|i| i.name.is_empty()))
    }

    /// Fold `ev` in. Returns the finished file's name for a `Done`.
    pub fn apply(&mut self, ev: &DownloadEvent) -> Option<String> {
        match ev.state {
            DownloadState::Started => {
                self.dismissed = None;
                self.items.retain(|i| i.name != ev.name || ev.name.is_empty());
                self.items.push(Item { name: ev.name.clone(), progress: ev.progress, bytes: ev.bytes });
                None
            }
            DownloadState::Progress => {
                match self.find(&ev.name) {
                    Some(i) => {
                        let it = &mut self.items[i];
                        // Renamed (Chrome's "Unconfirmed …"): a dismissal follows it.
                        if self.dismissed.as_ref() == Some(&it.name) {
                            self.dismissed = Some(ev.name.clone());
                        }
                        it.name = ev.name.clone();
                        it.progress = ev.progress;
                        it.bytes = ev.bytes;
                    }
                    None => {
                        // A download seen first mid-way is a new one too.
                        self.dismissed = None;
                        self.items.push(Item { name: ev.name.clone(), progress: ev.progress, bytes: ev.bytes });
                    }
                }
                None
            }
            DownloadState::Done | DownloadState::Cancelled => {
                if let Some(i) = self.find(&ev.name) {
                    let it = self.items.remove(i);
                    if self.dismissed.as_ref() == Some(&it.name) {
                        self.dismissed = None;
                    }
                }
                (ev.state == DownloadState::Done).then(|| ev.name.clone())
            }
        }
    }

    /// The pill was swiped away: it stays away until the download it showed ends, or a new
    /// one starts.
    pub fn dismiss(&mut self) {
        if let Some(it) = self.items.last() {
            self.dismissed = Some(it.name.clone());
        }
    }

    /// The newest download in flight, if any (nothing while one is dismissed).
    pub fn shown(&self) -> Option<DownloadShown> {
        if self.dismissed.is_some() {
            return None;
        }
        let it = self.items.last()?;
        let label = match it.progress {
            Some(p) => download::percent_label(p),
            // Finder counts in powers of 1000.
            None => download::bytes_label(it.bytes, download::Units::Decimal),
        };
        Some(DownloadShown { name: it.name.clone(), ring: Ring { progress: it.progress, label }, others: self.items.len() - 1 })
    }
}

/// The pill's name: the file (+ how many more), or `unnamed`
/// (`download::UNNAMED_KEY`'s text) while it has none.
pub fn download_title(shown: &DownloadShown, unnamed: &str) -> String {
    let name = download::name(&shown.name, unnamed);
    if shown.others == 0 {
        name.to_string()
    } else {
        format!("{name} +{}", shown.others)
    }
}

/// The finished download's card (`download::DONE_CARD`, as on Windows):
/// its title ("Downloaded") and subtitle (the file and the click hint),
/// `tr` looking the i18n keys up.
pub fn download_done_text(name: &str, tr: impl Fn(&'static str) -> String) -> (String, String) {
    let unnamed = tr(download::UNNAMED_KEY);
    let file = download::short_name(download::name(name, &unnamed), download::NAME_MAX);
    let sub = download::done_subtitle(&file, &tr(download::REVEAL_KEY));
    (tr(download::DONE_CARD.title_key), sub)
}

/// The finished file to select in Finder: `dir/name` for a plain file name
/// (never a path out of the folder).
pub fn reveal_target(dir: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    let plain = !name.is_empty() && name != "." && name != ".." && !name.contains('/') && !name.contains('\0');
    plain.then(|| dir.join(name))
}

/// Which way a ring's label rolls: up while the percentage grows.
pub fn ring_rolls_up(old: &str, new: &str) -> Option<bool> {
    let n = |s: &str| s.strip_suffix('%')?.trim().parse::<u32>().ok();
    let (o, n) = (n(old)?, n(new)?);
    (o != n).then_some(n > o)
}

// ---------------------------------------------------------------- idle pill glyphs

/// Side of an idle-pill glyph box (cup, weather), points.
pub const IDLE_GLYPH: f32 = 13.0;
/// Gap between the idle pill's parts.
pub const IDLE_GAP: f32 = 6.0;
/// Gap between the weather glyph and its temperature.
pub const TEMP_GAP: f32 = 3.0;

/// What the floating idle pill shows beside its clock / status text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IdleGlance {
    /// Keep Awake is on: a small cup leads the line.
    pub awake: bool,
    /// The weather glance: SF Symbol and temperature ("24°"), at the end.
    pub weather: Option<(String, String)>,
    /// The AI quota ring (`dyn_style::quota::idle_ring`): after the weather on
    /// the floating pill, after the cup in a notch's left wing.
    pub quota: Option<dyn_style::quota::IdleRing>,
}

/// Where the idle pill's parts start (x from the pill's left edge).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IdleXs {
    pub cup: f32,
    pub text: f32,
    pub sky: f32,
    pub temp: f32,
    /// The quota ring; its percent label starts at `ring + IDLE_GLYPH + TEMP_GAP`.
    pub ring: f32,
}

/// Width of the quota part: the ring, and its percent label (`label_w` wide) when shown.
pub fn ring_part_w(g: &IdleGlance, label_w: f32) -> f32 {
    match &g.quota {
        Some(r) if r.label.is_some() => IDLE_GLYPH + TEMP_GAP + label_w.max(0.0),
        Some(_) => IDLE_GLYPH,
        None => 0.0,
    }
}

/// The parts' widths in order (cup, text, weather glyph + temperature, quota ring
/// [+ label]); 0 = absent. `ring_w` is [`ring_part_w`].
fn idle_parts(g: &IdleGlance, text_w: f32, temp_w: f32, ring_w: f32) -> [f32; 4] {
    [
        if g.awake { IDLE_GLYPH } else { 0.0 },
        text_w.max(0.0),
        if g.weather.is_some() { IDLE_GLYPH + TEMP_GAP + temp_w.max(0.0) } else { 0.0 },
        if g.quota.is_some() { ring_w.max(0.0) } else { 0.0 },
    ]
}

/// The whole line's width: the parts present, a gap between each two.
pub fn idle_line_w(g: &IdleGlance, text_w: f32, temp_w: f32, ring_w: f32) -> f32 {
    let parts = idle_parts(g, text_w, temp_w, ring_w);
    let present = parts.iter().filter(|w| **w > 0.0).count();
    parts.iter().sum::<f32>() + IDLE_GAP * present.saturating_sub(1) as f32
}

/// The line centred in a pill `width` wide.
pub fn idle_xs(width: f32, g: &IdleGlance, text_w: f32, temp_w: f32, ring_w: f32) -> IdleXs {
    let parts = idle_parts(g, text_w, temp_w, ring_w);
    let mut x = (width - idle_line_w(g, text_w, temp_w, ring_w)) / 2.0;
    let mut at = [0.0; 4];
    for (i, w) in parts.iter().enumerate() {
        at[i] = x;
        if *w > 0.0 {
            x += w + IDLE_GAP;
        }
    }
    IdleXs { cup: at[0], text: at[1], sky: at[2], temp: at[2] + IDLE_GLYPH + TEMP_GAP, ring: at[3] }
}

/// Notch display: the resting island is the hardware notch (pure black, no
/// pixels in the middle), so the glance sits in two wings beside it, as the
/// compact island's leading / trailing content does: the cup (and the quota
/// ring) lead, the weather trails. The wings are as wide as the compact
/// island's (so idle → compact does not change width), wider only for a long
/// temperature or a ring with its label.
pub const NOTCH_WING: f32 = 46.0;
/// Clearance kept from the island's outer edge and from the notch's edge.
pub const NOTCH_WING_PAD: f32 = 8.0;

/// The left wing's content width: the cup and the quota part, a gap between.
fn notch_lead_w(g: &IdleGlance, ring_w: f32) -> f32 {
    let cup = if g.awake { IDLE_GLYPH } else { 0.0 };
    let ring = if g.quota.is_some() { ring_w.max(0.0) } else { 0.0 };
    cup + ring + if cup > 0.0 && ring > 0.0 { IDLE_GAP } else { 0.0 }
}

/// Width of each wing beside the notch for `g` (0: nothing shows, the
/// island is the bare notch). Both wings match so the island stays centred
/// on the notch.
pub fn notch_wing(g: &IdleGlance, temp_w: f32, ring_w: f32) -> f32 {
    let lead = notch_lead_w(g, ring_w);
    let trail = if g.weather.is_some() { IDLE_GLYPH + TEMP_GAP + temp_w.max(0.0) } else { 0.0 };
    let need = lead.max(trail);
    if need <= 0.0 {
        return 0.0;
    }
    (need + 2.0 * NOTCH_WING_PAD).ceil().max(NOTCH_WING)
}

/// Where the glance's parts start on a notch island `width` wide around a
/// notch `notch_w` wide: the cup and the quota ring centred together in the
/// left wing, the weather (glyph + temperature) centred in the right one.
/// Nothing is placed over the notch itself; `text` is the notch's left edge
/// (the clock stays under the camera housing, unseen, as it does on the bare
/// notch).
pub fn notch_xs(width: f32, notch_w: f32, g: &IdleGlance, temp_w: f32, ring_w: f32) -> IdleXs {
    let wing = ((width - notch_w) / 2.0).max(0.0);
    let trail_w = IDLE_GLYPH + TEMP_GAP + temp_w.max(0.0);
    let lead_w = notch_lead_w(g, ring_w).max(IDLE_GLYPH);
    let cup = (wing - lead_w) / 2.0;
    let ring = if g.awake { cup + IDLE_GLYPH + IDLE_GAP } else { cup };
    let sky = width - wing + (wing - trail_w) / 2.0;
    IdleXs { cup, text: wing, sky, temp: sky + IDLE_GLYPH + TEMP_GAP, ring }
}

/// The idle clock / status label's span (x, width) on a notch island
/// `width` wide: the notch itself, as on the bare notch, so a long line
/// ("10:42  85%  CPU 12% · RAM 48%") never runs into the glance wings.
pub fn notch_label_span(width: f32, notch_w: f32) -> (f32, f32) {
    let wing = ((width - notch_w) / 2.0).max(0.0);
    (wing, notch_w.min(width))
}

// ---------------------------------------------------------------- keep awake

/// The Keep Awake row's description: its i18n key, and whether `{n}` takes
/// the end time.
pub fn awake_key(on: bool, timed: bool) -> &'static str {
    match (on, timed) {
        (false, _) => "system.keep_awake.desc",
        (true, false) => "system.keep_awake.on",
        (true, true) => "system.keep_awake.until",
    }
}

// ---------------------------------------------------------------- weather

use dyn_core::weather::{TempUnit, WeatherNow};

/// The latest weather and the city text it was fetched for.
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherSeen {
    pub city: String,
    pub now: WeatherNow,
}

/// `seen` still answers the settings: the glance on, the same city (as
/// typed, trimmed) and unit. A changed city or unit waits for its fetch.
pub fn weather_current<'a>(seen: Option<&'a WeatherSeen>, enabled: bool, city: &str, unit: TempUnit) -> Option<&'a WeatherNow> {
    seen.filter(|s| enabled && s.city.trim() == city.trim() && !city.trim().is_empty() && s.now.unit == unit).map(|s| &s.now)
}

/// The idle pill's weather: SF Symbol and "24°".
pub fn idle_weather(w: &WeatherNow) -> (String, String) {
    (w.condition.sf_symbol(w.is_day).to_string(), w.temp_label())
}

/// The System page's weather row: "24°C · Partly Cloudy · H:26° L:18° · Hanoi"
/// (`condition`: the condition's name in the UI language).
pub fn weather_line(w: &WeatherNow, condition: &str) -> String {
    let temp = format!("{}{}", w.temp.round() as i32, w.unit.suffix());
    let mut parts = vec![temp, condition.to_string(), w.range_label()];
    if !w.city.trim().is_empty() {
        parts.push(w.city.trim().to_string());
    }
    parts.join(" · ")
}

// ---------------------------------------------------------------- shortcut recorder

use dyn_core::hotkey::{Hotkey, HotkeyError, Key, Mods};

/// `NSEventModifierFlags` bits the recorder reads.
pub const FLAG_SHIFT: usize = 1 << 17;
pub const FLAG_CONTROL: usize = 1 << 18;
pub const FLAG_OPTION: usize = 1 << 19;
pub const FLAG_COMMAND: usize = 1 << 20;

/// macOS key codes: Escape (cancel), Delete / Forward Delete (clear).
pub const KC_ESCAPE: u16 = 0x35;
pub const KC_DELETE: u16 = 0x33;
pub const KC_FORWARD_DELETE: u16 = 0x75;

/// Modifiers held in an `NSEvent`'s flags.
pub fn mods_from_flags(flags: usize) -> Mods {
    Mods {
        ctrl: flags & FLAG_CONTROL != 0,
        alt: flags & FLAG_OPTION != 0,
        shift: flags & FLAG_SHIFT != 0,
        meta: flags & FLAG_COMMAND != 0,
    }
}

/// Every key a shortcut can use.
fn all_keys() -> impl Iterator<Item = Key> {
    use Key::*;
    let named = [
        Space, Enter, Tab, Escape, Backspace, Delete, Home, End, PageUp, PageDown, Up, Down, Left, Right, Comma, Period, Slash,
        Semicolon, Quote, LeftBracket, RightBracket, Backslash, Minus, Equal, Grave,
    ];
    (b'A'..=b'Z').map(Letter).chain((0..=9).map(Digit)).chain((1..=20).map(F)).chain(named)
}

/// The key at macOS key code `code` (ANSI positions), if a shortcut can use it.
pub fn key_from_mac(code: u16) -> Option<Key> {
    all_keys().find(|k| Hotkey { mods: Mods::default(), key: *k }.mac_keycode() == code)
}

/// `island.hotkey` text for a recorded combination ("Option+Command+I"),
/// checked by the shared parser.
pub fn recorded_text(mods: Mods, code: u16) -> Result<String, HotkeyError> {
    let key = key_from_mac(code).ok_or_else(|| HotkeyError::UnknownToken(format!("key code {code}")))?;
    let mut parts: Vec<String> = [(mods.ctrl, "Control"), (mods.alt, "Option"), (mods.shift, "Shift"), (mods.meta, "Command")]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, n)| n.to_string())
        .collect();
    // The key's own name: a modifier-free label is just the key.
    parts.push(Hotkey { mods: Mods::default(), key }.label_windows());
    let text = parts.join("+");
    Hotkey::parse(&text).map(|_| text)
}

/// What a key press does while the recorder listens.
#[derive(Clone, Debug, PartialEq)]
pub enum Recorded {
    /// Esc alone: stop, keep the old shortcut.
    Cancel,
    /// Delete alone: no shortcut.
    Clear,
    /// The new shortcut's text.
    Set(String),
    /// Not usable: the i18n key of why (keep listening).
    Invalid(&'static str),
}

/// A key press (`flags`: `NSEvent.modifierFlags`, `code`: `keyCode`) while recording.
pub fn record(flags: usize, code: u16) -> Recorded {
    let mods = mods_from_flags(flags);
    let bare = !(mods.ctrl || mods.alt || mods.shift || mods.meta);
    if bare && code == KC_ESCAPE {
        return Recorded::Cancel;
    }
    if bare && (code == KC_DELETE || code == KC_FORWARD_DELETE) {
        return Recorded::Clear;
    }
    match recorded_text(mods, code) {
        Ok(t) => Recorded::Set(t),
        Err(e) => Recorded::Invalid(hotkey_error_key(&e)),
    }
}

/// i18n key explaining why a shortcut cannot be used.
pub fn hotkey_error_key(e: &HotkeyError) -> &'static str {
    match e {
        HotkeyError::NoModifier => "island.hotkey.err.modifier",
        _ => "island.hotkey.err.key",
    }
}

/// The shortcut as the Studio shows it ("⌥⌘I"); `None` when unset or invalid.
pub fn hotkey_label(text: &str) -> Option<String> {
    Hotkey::parse(text).ok().map(|h| h.label_mac())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorder_turns_presses_into_shortcut_text() {
        // ⌥⌘I: I is key code 0x22.
        assert_eq!(record(FLAG_OPTION | FLAG_COMMAND, 0x22), Recorded::Set("Option+Command+I".into()));
        assert_eq!(record(FLAG_CONTROL | FLAG_SHIFT, 0x31), Recorded::Set("Control+Shift+Space".into()));
        assert_eq!(record(0, 0x60), Recorded::Set("F5".into()), "function keys work alone");
        assert_eq!(record(FLAG_COMMAND, 0x2B), Recorded::Set("Command+,".into()));
        assert_eq!(record(0, KC_ESCAPE), Recorded::Cancel);
        assert_eq!(record(0, KC_DELETE), Recorded::Clear);
        assert_eq!(record(FLAG_COMMAND, KC_ESCAPE), Recorded::Set("Command+Esc".into()));
        assert_eq!(record(FLAG_SHIFT, 0x22), Recorded::Invalid("island.hotkey.err.modifier"));
        assert_eq!(record(0, 0x22), Recorded::Invalid("island.hotkey.err.modifier"));
        assert_eq!(record(FLAG_COMMAND, 0x52), Recorded::Invalid("island.hotkey.err.key"), "keypad 0");
        // Stray bits (caps lock, fn, device flags) are ignored.
        assert_eq!(record(FLAG_COMMAND | (1 << 16) | (1 << 23) | 0x108, 0x22), Recorded::Set("Command+I".into()));
    }

    #[test]
    fn every_recordable_key_round_trips_through_the_parser() {
        for key in all_keys() {
            let code = Hotkey { mods: Mods::default(), key }.mac_keycode();
            assert_eq!(key_from_mac(code), Some(key), "{key:?}");
            let text = recorded_text(Mods { ctrl: true, alt: true, shift: true, meta: true }, code).unwrap();
            assert_eq!(Hotkey::parse(&text).unwrap().key, key, "{text}");
        }
        assert_eq!(hotkey_label("Option+Command+I").as_deref(), Some("⌥⌘I"));
        assert_eq!(hotkey_label(""), None);
        for k in ["island.hotkey.err.modifier", "island.hotkey.err.key"] {
            assert!(dyn_settings::i18n::has_key(k), "{k}");
        }
    }

    fn hanoi(unit: TempUnit) -> WeatherNow {
        use dyn_core::weather::WeatherCondition;
        WeatherNow { temp: 23.6, code: 2, condition: WeatherCondition::PartlyCloudy, high: 26.2, low: 18.4, city: "Hanoi".into(), unit, is_day: false }
    }

    #[test]
    fn weather_reads_for_the_pill_and_the_row() {
        let w = hanoi(TempUnit::Celsius);
        assert_eq!(idle_weather(&w), ("cloud.moon.fill".to_string(), "24°".to_string()));
        assert_eq!(weather_line(&w, "Partly Cloudy"), "24°C · Partly Cloudy · H:26° L:18° · Hanoi");
    }

    #[test]
    fn weather_waits_for_a_new_city_or_unit() {
        let seen = WeatherSeen { city: "hanoi".into(), now: hanoi(TempUnit::Celsius) };
        assert!(weather_current(Some(&seen), true, " hanoi ", TempUnit::Celsius).is_some());
        assert!(weather_current(Some(&seen), false, "hanoi", TempUnit::Celsius).is_none(), "off");
        assert!(weather_current(Some(&seen), true, "Paris", TempUnit::Celsius).is_none(), "new city");
        assert!(weather_current(Some(&seen), true, "hanoi", TempUnit::Fahrenheit).is_none(), "new unit");
        assert!(weather_current(None, true, "hanoi", TempUnit::Celsius).is_none());
        assert!(weather_current(Some(&seen), true, "", TempUnit::Celsius).is_none());
    }

    #[test]
    fn idle_line_centres_cup_text_and_weather() {
        let none = IdleGlance::default();
        assert_eq!(idle_line_w(&none, 40.0, 0.0, 0.0), 40.0);
        let xs = idle_xs(100.0, &none, 40.0, 0.0, 0.0);
        assert_eq!(xs.text, 30.0);
        let all = IdleGlance { awake: true, weather: Some(("sun.max.fill".into(), "24°".into())), quota: None };
        // 13 + 6 + 40 + 6 + (13 + 3 + 20)
        assert_eq!(idle_line_w(&all, 40.0, 20.0, 0.0), 101.0);
        let xs = idle_xs(121.0, &all, 40.0, 20.0, 0.0);
        assert_eq!((xs.cup, xs.text, xs.sky, xs.temp), (10.0, 29.0, 75.0, 91.0));
        // No text (clock off): the glyphs alone, one gap.
        let cup_only = IdleGlance { awake: true, weather: None, quota: None };
        assert_eq!(idle_line_w(&cup_only, 0.0, 0.0, 0.0), IDLE_GLYPH);
        let w = IdleGlance { awake: false, weather: Some(("x".into(), "1°".into())), quota: None };
        assert_eq!(idle_line_w(&w, 30.0, 10.0, 0.0), 30.0 + IDLE_GAP + IDLE_GLYPH + TEMP_GAP + 10.0);
    }

    #[test]
    fn notch_wings_only_when_the_glance_shows() {
        assert_eq!(notch_wing(&IdleGlance::default(), 20.0, 0.0), 0.0, "bare notch");
        let cup = IdleGlance { awake: true, weather: None, quota: None };
        assert_eq!(notch_wing(&cup, 0.0, 0.0), NOTCH_WING, "the compact island's wing");
        let sky = IdleGlance { awake: false, weather: Some(("sun.max.fill".into(), "24°".into())), quota: None };
        // 13 + 3 + 20 + 2 × 8 = 52: wider than the compact wing.
        assert_eq!(notch_wing(&sky, 20.0, 0.0), 52.0);
        assert_eq!(notch_wing(&sky, 5.0, 0.0), NOTCH_WING);
        assert_eq!(notch_wing(&sky, 20.4, 0.0), 53.0, "whole points");
    }

    #[test]
    fn notch_glance_sits_in_the_wings_never_over_the_notch() {
        let all = IdleGlance { awake: true, weather: Some(("sun.max.fill".into(), "24°".into())), quota: None };
        let (notch_w, temp_w) = (180.0, 20.0);
        let wing = notch_wing(&all, temp_w, 0.0);
        let width = notch_w + 2.0 * wing;
        let xs = notch_xs(width, notch_w, &all, temp_w, 0.0);
        // Cup centred in the left wing, clear of the edge and the notch.
        assert_eq!(xs.cup, (wing - IDLE_GLYPH) / 2.0);
        assert!(xs.cup >= NOTCH_WING_PAD && xs.cup + IDLE_GLYPH <= wing - NOTCH_WING_PAD);
        // Weather centred in the right wing, clear of the notch and the edge.
        let notch_right = wing + notch_w;
        assert!(xs.sky >= notch_right + NOTCH_WING_PAD, "{xs:?}");
        assert!(xs.temp + temp_w <= width - NOTCH_WING_PAD, "{xs:?}");
        assert_eq!(xs.temp, xs.sky + IDLE_GLYPH + TEMP_GAP);
        assert_eq!(xs.sky - notch_right, width - (xs.temp + temp_w), "centred");
        assert_eq!(xs.text, wing, "the clock stays under the notch");
    }

    #[test]
    fn notch_label_keeps_to_the_notch() {
        // Bare notch: the label spans the island, as before the wings.
        assert_eq!(notch_label_span(180.0, 180.0), (0.0, 180.0));
        // With wings: still exactly the notch, clear of cup and weather.
        let all = IdleGlance { awake: true, weather: Some(("sun.max.fill".into(), "24°".into())), quota: None };
        let (notch_w, temp_w) = (180.0, 20.0);
        let width = notch_w + 2.0 * notch_wing(&all, temp_w, 0.0);
        let (x, w) = notch_label_span(width, notch_w);
        assert_eq!((x, w), ((width - notch_w) / 2.0, notch_w));
        let xs = notch_xs(width, notch_w, &all, temp_w, 0.0);
        assert!(xs.cup + IDLE_GLYPH <= x && x + w <= xs.sky, "{xs:?} {x} {w}");
    }

    #[test]
    fn the_quota_ring_trails_the_pill_and_leads_the_notch() {
        let ring = |label: Option<&str>| dyn_style::quota::IdleRing { fraction: 0.9, rgb: (1.0, 0.0, 0.0), label: label.map(Into::into) };
        let g = IdleGlance { awake: false, weather: None, quota: Some(ring(Some("90%"))) };
        let rw = ring_part_w(&g, 24.0);
        assert_eq!(rw, IDLE_GLYPH + TEMP_GAP + 24.0);
        assert_eq!(ring_part_w(&IdleGlance { quota: Some(ring(None)), ..g.clone() }, 24.0), IDLE_GLYPH, "no label below warning");
        assert_eq!(ring_part_w(&IdleGlance::default(), 24.0), 0.0);
        // Floating pill: text, then the ring.
        assert_eq!(idle_line_w(&g, 40.0, 0.0, rw), 40.0 + IDLE_GAP + rw);
        let xs = idle_xs(100.0, &g, 40.0, 0.0, rw);
        assert_eq!(xs.ring, xs.text + 40.0 + IDLE_GAP);
        // Notch: cup and ring share the left wing, centred, clear of the notch.
        let all = IdleGlance { awake: true, ..g };
        let (notch_w, temp_w) = (180.0, 20.0);
        let wing = notch_wing(&all, temp_w, rw);
        assert_eq!(wing, (IDLE_GLYPH + IDLE_GAP + rw + 2.0 * NOTCH_WING_PAD).ceil());
        let xs = notch_xs(notch_w + 2.0 * wing, notch_w, &all, temp_w, rw);
        assert_eq!(xs.ring, xs.cup + IDLE_GLYPH + IDLE_GAP);
        assert!(xs.cup >= NOTCH_WING_PAD && xs.ring + rw <= wing - NOTCH_WING_PAD + 0.5, "{xs:?}");
    }

    #[test]
    fn keep_awake_reads_off_on_and_until() {
        assert_eq!(awake_key(false, true), "system.keep_awake.desc");
        assert_eq!(awake_key(true, false), "system.keep_awake.on");
        assert_eq!(awake_key(true, true), "system.keep_awake.until");
        for k in [awake_key(false, false), awake_key(true, false), awake_key(true, true)] {
            assert!(dyn_settings::i18n::has_key(k), "{k}");
        }
    }

    fn ev(name: &str, state: DownloadState, progress: Option<f32>, bytes: u64) -> DownloadEvent {
        DownloadEvent { name: name.into(), progress, bytes, state }
    }

    #[test]
    fn board_follows_a_chrome_download_to_done() {
        let mut b = DownloadBoard::default();
        assert!(b.shown().is_none());
        assert_eq!(b.apply(&ev("", DownloadState::Started, None, 0)), None);
        assert_eq!(b.shown().unwrap().name, "");
        // Renamed from "Unconfirmed 123.crdownload": the real name arrives.
        b.apply(&ev("a.zip", DownloadState::Progress, Some(0.456), 456));
        let s = b.shown().unwrap();
        assert_eq!((s.name.as_str(), s.ring.label.as_str(), s.others), ("a.zip", "46%", 0));
        assert_eq!(s.ring.progress, Some(0.456));
        assert_eq!(b.apply(&ev("a.zip", DownloadState::Done, Some(1.0), 1000)).as_deref(), Some("a.zip"));
        assert!(b.shown().is_none());
    }

    #[test]
    fn board_shows_the_newest_and_counts_the_rest() {
        let mut b = DownloadBoard::default();
        b.apply(&ev("a.iso", DownloadState::Started, None, 0));
        b.apply(&ev("b.pdf", DownloadState::Started, None, 0));
        b.apply(&ev("a.iso", DownloadState::Progress, None, 12_300_000));
        let s = b.shown().unwrap();
        assert_eq!((s.name.as_str(), s.others), ("b.pdf", 1));
        assert_eq!(download_title(&s, "Download"), "b.pdf +1");
        // Cancelled: dismissed, no "done".
        assert_eq!(b.apply(&ev("b.pdf", DownloadState::Cancelled, None, 0)), None);
        let s = b.shown().unwrap();
        assert_eq!((s.name.as_str(), s.ring.label.as_str(), s.ring.progress), ("a.iso", "12.3 MB", None));
        assert_eq!(download_title(&DownloadShown { name: String::new(), ..s }, "Download"), "Download");
        // An unknown file's end changes nothing.
        b.apply(&ev("zzz", DownloadState::Cancelled, None, 0));
        assert!(b.shown().is_some());
    }

    #[test]
    fn a_swiped_away_pill_stays_away_until_its_download_ends() {
        let mut b = DownloadBoard::default();
        b.apply(&ev("", DownloadState::Started, None, 0));
        b.dismiss();
        assert!(b.shown().is_none());
        // Progress (and Chrome's rename) does not bring it back.
        b.apply(&ev("a.zip", DownloadState::Progress, Some(0.5), 500));
        assert!(b.shown().is_none());
        // It finishes: the next one shows again.
        assert_eq!(b.apply(&ev("a.zip", DownloadState::Done, Some(1.0), 1000)).as_deref(), Some("a.zip"));
        b.apply(&ev("b.pdf", DownloadState::Progress, Some(0.1), 10));
        assert_eq!(b.shown().unwrap().name, "b.pdf");
        // A new download while one is dismissed shows (with the other counted).
        b.dismiss();
        assert!(b.shown().is_none());
        b.apply(&ev("c.iso", DownloadState::Started, None, 0));
        let s = b.shown().unwrap();
        assert_eq!((s.name.as_str(), s.others), ("c.iso", 1));
        // An unrelated end keeps a dismissal; the dismissed one cancelled lifts it.
        b.dismiss();
        b.apply(&ev("b.pdf", DownloadState::Cancelled, None, 0));
        assert!(b.shown().is_none());
        b.apply(&ev("c.iso", DownloadState::Cancelled, None, 0));
        assert!(b.shown().is_none(), "nothing left in flight");
        // Nothing in flight: dismissing is a no-op.
        b.dismiss();
        b.apply(&ev("d.dmg", DownloadState::Progress, Some(0.2), 2));
        assert_eq!(b.shown().unwrap().name, "d.dmg");
    }

    #[test]
    fn a_finished_download_reads_as_on_windows() {
        let tr = |k: &'static str| dyn_settings::i18n::t_in(dyn_settings::Language::En, k).to_string();
        // The hint follows the platform (`.win` rows name the folder), so read it back.
        let hint = tr(download::REVEAL_KEY);
        assert_eq!(download_done_text("report.pdf", tr), ("Downloaded".to_string(), format!("report.pdf · {hint}")));
        assert_eq!(download_done_text("", tr).1, format!("Download · {hint}"));
        let vi = |k: &'static str| dyn_settings::i18n::t_in(dyn_settings::Language::Vi, k).to_string();
        assert_eq!(download_done_text(" ", vi).1, format!("Tệp tải xuống · {}", vi(download::REVEAL_KEY)));
        // A long name is cut (as on Windows), the hint kept whole.
        let long = format!("{}.zip", "a".repeat(80));
        let sub = download_done_text(&long, tr).1;
        assert_eq!(sub, format!("{}… · {hint}", "a".repeat(download::NAME_MAX - 1)));
    }

    #[test]
    fn labels_read_short() {
        let mut b = DownloadBoard::default();
        b.apply(&ev("a.zip", DownloadState::Progress, Some(0.456), 456));
        assert_eq!(b.shown().unwrap().ring.label, "46%");
        b.apply(&ev("a.zip", DownloadState::Progress, None, 1_260_000_000));
        assert_eq!(b.shown().unwrap().ring.label, "1.26 GB", "Finder's powers of 1000");
        assert_eq!(ring_rolls_up("45%", "46%"), Some(true));
        assert_eq!(ring_rolls_up("46%", "46%"), None);
        assert_eq!(ring_rolls_up("12.3 MB", "46%"), None);
    }

    #[test]
    fn reveal_stays_in_the_folder() {
        let dir = std::path::Path::new("/Users/me/Downloads");
        assert_eq!(reveal_target(dir, "a.zip"), Some(dir.join("a.zip")));
        assert_eq!(reveal_target(dir, ""), None);
        assert_eq!(reveal_target(dir, ".."), None);
        assert_eq!(reveal_target(dir, "../x"), None);
    }

    #[test]
    fn peek_line_reads_title_then_artist() {
        assert_eq!(peek_text("Midnight City", "M83").as_deref(), Some("Midnight City · M83"));
        assert_eq!(peek_text(" Intro ", "  ").as_deref(), Some("Intro"));
        assert_eq!(peek_text("", "M83"), None);
    }

    #[test]
    fn peek_only_for_a_new_track_on_a_closed_visible_island() {
        let base = PeekInput { had_track: true, changed: true, playing: true, ..Default::default() };
        assert!(peeks(base));
        assert!(!peeks(PeekInput { had_track: false, ..base }), "first track at launch");
        assert!(!peeks(PeekInput { changed: false, ..base }), "same track (pause / seek)");
        assert!(!peeks(PeekInput { playing: false, ..base }), "paused on a new track");
        assert!(!peeks(PeekInput { expanded: true, ..base }), "already open");
        assert!(!peeks(PeekInput { hidden: true, ..base }), "fullscreen / hidden");
        assert!(!peeks(PeekInput { since_user_skip: Some(1.0), ..base }), "skipped on the island");
        assert!(peeks(PeekInput { since_user_skip: Some(SKIP_QUIET + 0.1), ..base }));
    }
}
