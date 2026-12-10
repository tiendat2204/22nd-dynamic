//! The island: modes, content and layout — the floating (no notch) case of
//! `app/src/island.rs`, on Composition.
//!
//! ```text
//! Glass.content (inside the clipped island shape)
//! ├── idle      clock (+ status) label
//! ├── compact   equalizer bars, timer wing
//! ├── pages     tab row (Media / Shelf / Timer, gear) + pages:
//! │             media: artist, source, progress, times,
//! │                    prev / play-pause / next, lyric row
//! │             shelf, timer: [`crate::pages`]
//! ├── morph     shared artwork + title of compact and the Media page
//! │             (compact art / title-or-lyric text, art 64 / title); they
//! │             move between both rects on Compact <-> Expanded, see
//! │             [`crate::morph`]
//! ├── activity  icon + level bar or text
//! └── pair      side by side (`island.multi_activity = pair`, the
//!               default): a hairline and the trailing segment for the
//!               second activity (`Display::pair`: glyph / ring / art +
//!               value / equalizer), two faces that cross-fade
//! Glass.root, just under the island (both in the island's material,
//! `Glass::add_material`; the island covers them where they overlap it)
//! ├── neck      capsule bridging island and bubble while they merge /
//! │             split (compositor expressions, see [`crate::split`])
//! └── bubble    minimal bubble beside the island for the second activity
//!               (`Display::bubble`: artwork, timer or activity glyph)
//! Glass.overlay
//! └── dots      camera / microphone in use
//! ```
//!
//! Content is drawn by [`crate::render`] only when it changes. Everything that
//! moves runs on the compositor: mode content transitions (`timing::CONTENT`:
//! the outgoing content fades and shrinks to 0.96, the incoming grows back in
//! after a short delay; a plain cross-fade under reduce motion), press
//! feedback on the media buttons and the tab row, the equalizer (looping
//! keyframes, only while playing and visible), the title / lyric text
//! transitions (Fade / Slide / Wipe, see [`crate::transition`]), the progress fill (one linear
//! `Scale.X` keyframe animation over the remaining time, only while expanded)
//! and the glint sweep on expand and when an activity pops in.
//!
//! Two activities ([`PairSlot`], `dyn_core::pair`): the floating pill keeps
//! its 250 width, the leading side its title / lyric (134 pt beside a
//! value), the trailing segment comes in about its trailing edge with the
//! divider while the leading media's equalizer leaves, a member replaced in
//! place cross-fades, values roll; the survivor never slides. A running
//! timer's ring empties on the compositor (one linear `TrimEnd` keyframe);
//! its digits are the only once-a-second text ([`Island::set_timer`]). A
//! whole-island kind takes the island alone and the pair comes back on its
//! sides. With `bubble` the split bubble below is used instead.
//!
//! Cost: content is diffed in place ([`Island::update_display`], no copy of
//! the whole display), the timer second and the media page's position tick
//! redraw their labels only ([`Island::set_timer`], [`Island::set_position`]),
//! and nothing is drawn while the island is hidden (it is drawn on show).
//!
//! Liveliness ([`crate::live`], [`crate::split::Cues`]): an arriving
//! activity's icon bounces once (`timing::ATTENTION`, not under reduce
//! motion), its level value rolls up
//! or down with the change (per digit, [`crate::digits`]), and its bar springs
//! (`Spring::SMOOTH`, no overshoot). The gear, the unselected tabs and the
//! shelf's Clear pill rest dim and fade up while the pointer is near
//! ([`crate::reveal`]). Windows High Contrast ([`crate::contrast`]) and
//! screen readers ([`crate::uia`]) are followed live.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use dyn_settings::{Config, Transition};
use dyn_style::text::{self as tokens, TextRole};
use dyn_style::look::{self, accent_on_dark, rim_color, Label, LYRIC_ACCENT_MIX};
use dyn_style::look::SPECULAR;
use dyn_style::symbol::SymbolEffect;
use dyn_style::{speech, springs_for, timing, GlassLook, Motion, Springs};
use windows::core::{Interface, Result, HSTRING};
use windows::UI::Color;
use windows::UI::Composition::{
    AnimationIterationBehavior, CompositionColorBrush, CompositionObject,
    CompositionRoundedRectangleGeometry, Compositor, ContainerVisual, ExpressionAnimation, ShapeVisual, SpriteVisual,
    Visual,
};
use windows_numerics::{Vector2, Vector3};

use crate::compose::{self, Glass};
use crate::icons::glyph_str;
use crate::live;
use crate::reveal::{self, Bands};
use crate::layout::{self, media, snap, LyricPill, PageState, ProgressPlan, Rect, SizeInput, BUBBLE, TAB_ROW};
pub use crate::layout::{Mode, Page};
use crate::morph::{self, Change, CompactShows, Element, Places, Slot, Step};
use crate::motion::{self, secs, Natural, Spring};
use crate::placement;
use crate::digits::{self, DigitRow};
use crate::polish;
use crate::split::{self, NeckExpr};
use crate::render::{label, HAlign, ImageSurface, Overflow, Renderer, Rgba, TextStyle, TextSurface};
use crate::transition::{self, Leg, OpacityCurve};
use crate::visualizer::Equalizer;
use crate::window::Panel;

#[path = "media_extras.rs"]
mod extras;
#[path = "banner_view.rs"]
mod banner_view;
#[path = "alert.rs"]
mod alert;
use alert::AlertView;
#[path = "ask_view.rs"]
mod ask_view;
#[path = "command_view.rs"]
mod command_view;
#[path = "dev_page_view.rs"]
mod dev_page_view;

/// A transient live activity.
#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    /// SF Symbol name for the leading icon (mapped by [`crate::icons`]).
    pub icon: String,
    /// Trailing text ("Charging 85%", "AirPods", …).
    pub text: String,
    /// Optional level bar 0..=1 (volume, brightness, battery).
    pub level: Option<f32>,
    /// Tint for icon + level bar (sRGB).
    pub tint: (f64, f64, f64),
    /// The compact command card (`dyn_style::dev::command_rects`): a long
    /// command finished, or one runs in Rex (`text`: the command, in the
    /// monospaced face; `icon`: the status glyph). `None`: any other activity.
    pub command: Option<CommandLook>,
    /// Unique per event (assigned by the controller) so repeats are re-shown.
    pub id: u64,
}

/// The compact command card's parts besides the glyph and the command (the
/// macOS `CommandLook`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommandLook {
    /// Second row: the state and where it ran ("Failed · exit 101 · api").
    pub line: String,
    /// Trailing value on the first row: the duration ("2m 10s"); may be empty.
    pub trailing: String,
    /// A click jumps to the command's Rex block: show the hint glyph.
    pub hint: bool,
    /// The hint opens the file an error names (`dyn_style::dev::OPEN_HINT_ICON`).
    pub open_hint: bool,
    /// `line` is program output (the last line, the first error): monospaced.
    pub mono_line: bool,
    /// The running card's progress bar (0..=1); `None`: no bar.
    pub progress: Option<f32>,
    /// A live card (`dyn_style::dev::live_rects`, fixed width; its texts
    /// change in place).
    pub live: bool,
    /// A dev tool's logo token (`dyn_style::logo`, `logo:vite`) in the
    /// glyph's place; the status glyph (`icon`) becomes its badge.
    pub logo: Option<String>,
}

/// What the split bubble shows.
pub type Bubble = crate::split::Bubble<Activity>;

/// The trailing side of a paired island (`island.multi_activity = pair`,
/// `dyn_core::pair`): one activity as glyph + value in a segment at the
/// pill's right end, after a hairline.
#[derive(Clone, Debug, PartialEq)]
pub struct PairSlot {
    pub member: dyn_core::pair::Member,
    /// Glyph / ring / value / equalizer / `×n` (`SlotContent::wide` sets
    /// the segment's width).
    pub content: dyn_core::pair::SlotContent,
    /// The glyph: an SF Symbol name or brand token (media: the artwork).
    pub icon: String,
    pub tint: (f64, f64, f64),
    /// A running ring empties over this many seconds from now (the timer).
    pub ring_secs: Option<f64>,
    /// At work since (controller clock seconds): the elapsed minutes follow
    /// the minute clock.
    pub since: Option<f64>,
    /// The activity in the slot (arrival cue, click, words), if any.
    pub activity: Option<Activity>,
}

impl PairSlot {
    /// The slot's own click / hover page.
    pub fn page(&self) -> Option<Page> {
        use dyn_core::activity::Kind;
        use dyn_core::pair::Member;
        match self.member {
            Member::Media => Some(Page::Media),
            Member::Timer => Some(Page::Timer),
            Member::Agents | Member::Activity(Kind::DevRunning | Kind::DevStatus, _) => Some(Page::Dev),
            Member::Activity(..) => None,
        }
    }
}

/// What the island currently shows (macOS `Display`).
#[derive(Clone, Debug, Default)]
pub struct Display {
    pub title: String,
    pub artist: String,
    pub source: String,
    pub playing: bool,
    pub has_media: bool,
    pub position: f64,
    pub duration: f64,
    /// Playback rate (1 = normal; 0 / unset counts as 1). Windows only: the
    /// progress animation runs over `remaining / rate`.
    pub rate: f64,
    pub lyric: Option<String>,
    /// Lines after `lyric` for a multi-line lyric pill (`pill_lines` − 1 of them).
    pub lyric_next: Vec<String>,
    /// The expanded lyric area's previous and next lines, and the active
    /// line's index (a step of one scrolls the area up).
    pub lyric_prev: Option<String>,
    pub lyric_after: Option<String>,
    pub lyric_idx: Option<usize>,
    /// The active line's karaoke fill (`Transition::Karaoke` only).
    pub karaoke: Option<dyn_core::karaoke::LineFill>,
    /// Lyrics exist for this track (expanded view gets a lyric row).
    pub has_lyrics: bool,
    /// The current line's translation (`lyrics.show_translation`), under the
    /// expanded lyric.
    pub translation: Option<String>,
    /// The lyric row has a translation line (setting on, bilingual lyrics):
    /// the media page is one row taller for the whole track.
    pub has_translation: bool,
    /// This track's own lyric offset (s), on the expanded nudge [− value +].
    pub track_offset: f64,
    pub clock: String,
    /// The attached activity (the island's activity presentation).
    pub activity: Option<Activity>,
    /// What the detached bubble shows (the arbiter's second slot), if anything.
    pub bubble: Option<Bubble>,
    /// Side by side: the trailing side (the leading one is what the island
    /// shows for one activity). Never together with `bubble`.
    pub pair: Option<PairSlot>,
    /// Id of the latest activity push that was an arrival (the attention
    /// bounce / announcement cue); ticks keep the first push's id.
    pub arrival: Option<u64>,
    /// The focus timer is attached over paused media: the compact pill shows
    /// the countdown (the media is in the bubble).
    pub timer_attached: bool,
    /// Accent for the progress bar and lyric highlight (album-art tint).
    pub accent: Option<(f64, f64, f64)>,
    /// Focus timer countdown ("24:59") while a timer is active.
    pub timer: Option<String>,
    /// Battery / CPU & RAM text for the idle pill (empty = none).
    pub status: String,
    /// Camera, microphone in use (privacy dots).
    pub privacy: (bool, bool),
    /// What the System Monitor page shows: the latest CPU / RAM sample (only
    /// while sampling runs) and the battery, if any.
    pub monitor: dyn_style::sysmon::Reading,
    /// The System page's AI usage rows (`dyn_style::quota::rows`; empty while `ai_quota` is off).
    pub quota_rows: Vec<dyn_style::sysmon::Row>,
    /// Shuffle / repeat of the player (`None`: unsupported, button hidden).
    pub shuffle: Option<bool>,
    pub repeat: Option<dyn_core::RepeatMode>,
    /// Audio outputs for the picker (`AudioState::picker_rows`).
    pub outputs: Vec<dyn_core::OutputRow>,
    /// The default output's volume (0..=1) and mute: the picker's slider.
    pub volume: Option<(f32, bool)>,
    /// The per-app mixer's apps (`Some` while `media.per_app_volume` is on:
    /// the picker gets its Apps view).
    pub mixer: Option<dyn_core::mixer::MixerState>,
    /// The notification banner, drawn while the attached activity is its
    /// ([`crate::banner::ICON`]); under a HUD it waits in the bubble.
    pub banner: Option<dyn_core::Banner>,
    /// "Up Next": a new track's "title · artist", shown for a moment in the
    /// compact pill, widened to fit it (`glance::peek_wanted`).
    pub peek: Option<String>,
    /// The shown banner's one-time code was just copied ("Copied").
    pub banner_copied: bool,
    /// An AI agent's permission request, while its activity is attached:
    /// drawn as the ask card (`dyn_style::agent`) with Allow / Deny.
    pub agent_ask: Option<AgentAskView>,
}

/// One lyric step's part of the [`Display`] ([`Island::set_lyric`]).
#[derive(Clone, Debug, Default)]
pub struct LyricStep {
    pub lyric: Option<String>,
    pub next: Vec<String>,
    pub prev: Option<String>,
    pub after: Option<String>,
    pub idx: Option<usize>,
    pub karaoke: Option<dyn_core::karaoke::LineFill>,
    pub translation: Option<String>,
    /// As on the [`Display`]: a change of either needs the full refresh.
    pub has_lyrics: bool,
    pub has_translation: bool,
}

/// What the ask card shows and answers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentAskView {
    /// The arbiter entry it belongs to (the attached activity's id).
    pub id: u64,
    /// The session's key (`dyn_core::agent::session_key`).
    pub key: u64,
    /// Icon name (a brand token or an SF Symbol name).
    pub icon: String,
    /// "Claude · Bash".
    pub title: String,
    /// The request on the card: every answer names it.
    pub ask_id: u64,
    /// The command as rows (`dyn_style::agent::rows`).
    pub rows: Vec<String>,
    /// Every character is on the card: Allow is offered.
    pub full: bool,
    /// The rule "Always Allow" saves (offered only with one).
    pub always_rule: Option<String>,
}

impl AgentAskView {
    /// The card's parts (`dyn_style::agent::rects`; the footnote's lines in `lang`).
    pub fn rects(&self, lang: dyn_settings::Language) -> dyn_style::agent::AskRects {
        use dyn_style::agent as tok;
        let foot = self.always_rule.as_deref().map_or(0, |r| tok::footnote_lines(&tok::footnote(lang, r)));
        tok::rects(self.rows.len(), self.full, foot)
    }
}

impl Display {
    /// The compact pill shows the focus timer (icon + countdown wing), not
    /// the media: no media, or the timer is attached over paused media.
    pub fn timer_compact(&self) -> bool {
        self.timer.is_some() && (!self.has_media || self.timer_attached)
    }

    /// The countdown on the compact right wing: only while the pill shows
    /// the timer ([`Display::timer_compact`], macOS `wing.setHidden`). With
    /// the timer in the bubble (media attached) the wing stays empty, so it
    /// never lands on the title / lyric line.
    fn wing_text(&self) -> &str {
        if self.timer_compact() {
            self.timer.as_deref().unwrap_or("")
        } else {
            ""
        }
    }

    /// The compact pill has something to show: a timer, or media with a
    /// title or a lyric line. A session that is left with no title (a
    /// stopped player) goes back to idle, not an empty pill with resting bars.
    fn compact_has_content(&self) -> bool {
        let text = |s: &str| !s.trim().is_empty();
        self.timer.is_some() || (self.has_media && (text(&self.title) || self.lyric.as_deref().is_some_and(text)))
    }

    /// The "Up Next" peek, while the compact pill shows the media.
    fn peek_on(&self) -> Option<&str> {
        self.peek.as_deref().filter(|_| self.has_media && !self.timer_compact())
    }

    /// Lines of the compact text: the peek, the lyric (plus the next lines) or the
    /// title; none while the pill shows the timer (the countdown is on the
    /// wing, paused media waits in the bubble).
    fn compact_text(&self) -> String {
        if self.timer_compact() {
            return String::new();
        }
        if let Some(p) = self.peek_on() {
            return p.to_string();
        }
        match self.lyric.as_deref().filter(|l| !l.is_empty()) {
            Some(l) if !self.lyric_next.is_empty() => {
                std::iter::once(l.to_string()).chain(self.lyric_next.iter().cloned()).collect::<Vec<_>>().join("\n")
            }
            Some(l) => l.to_string(),
            None => self.title.clone(),
        }
    }
}

// ---------------------------------------------------------------- styles (macOS fonts / alphas)

/// A shared text role (`dyn_style::text`) as a DirectWrite style.
const fn token(role: TextRole) -> TextStyle {
    TextStyle::from_token(tokens::style(role))
}

const fn rgb_const((r, g, b): (f64, f64, f64)) -> Rgba {
    (r as f32, g as f32, b as f32, 1.0)
}

/// Dark-mode system colours (timer wing and glyph, privacy dots).
const SYSTEM_ORANGE: Rgba = rgb_const(look::SYSTEM_ORANGE);
const SYSTEM_GREEN: Rgba = rgb_const(look::SYSTEM_GREEN);

const IDLE_CLOCK: TextStyle = token(TextRole::Clock).align(HAlign::Center);
const COMPACT_TEXT: TextStyle = token(TextRole::Compact);
/// Timer countdown on the compact right wing: the mono times style, orange.
const COMPACT_WING: TextStyle = {
    let mut s = token(TextRole::Times).align(HAlign::Right);
    s.color = SYSTEM_ORANGE;
    s
};
const TITLE: TextStyle = token(TextRole::Title);
const ARTIST: TextStyle = token(TextRole::Artist);
/// Caps eyebrow above the title, left-aligned with it.
const SOURCE: TextStyle = token(TextRole::Source);
/// Elapsed ends `TIME_GAP` before the track, remaining starts after it.
const ELAPSED: TextStyle = token(TextRole::Times).align(HAlign::Right);
const REMAINING: TextStyle = token(TextRole::Times).align(HAlign::Left);
const LYRIC: TextStyle = token(TextRole::Lyric).align(HAlign::Center);
/// The translation line under the expanded lyric.
const TRANSLATION: TextStyle = token(TextRole::Artist).align(HAlign::Center);
/// The nudge's − / + and its readout: a compact stepper in the times style.
const NUDGE_SIGN: TextStyle = token(TextRole::Times).align(HAlign::Center);
const NUDGE_VALUE: TextStyle = token(TextRole::Times).align(HAlign::Center);
/// A text-only pill's label leads after the icon (`layout::activity_rects`).
const ACTIVITY_TEXT: TextStyle = token(TextRole::Activity).align(HAlign::Left);
/// Mono level value ("62") after the activity level bar.
const ACTIVITY_VALUE: TextStyle = token(TextRole::Times).align(HAlign::Right);
/// Media buttons: SF Symbol sizes 18 / 24 / 18 pt, Primary.
const BUTTON_SMALL: f32 = 18.0;
const BUTTON_BIG: f32 = 24.0;
// Tab row glyphs and the gear are drawn at Primary; their opacity is the
// selection / hover reveal (`reveal::tab_opacity`, `reveal::opacity`).
/// The minimal bubble's 1 DIP border (its fill is the island's material):
/// none at normal contrast, as on macOS; under High Contrast it is the
/// island's system-colour outline.
const BUBBLE_BORDER: Rgba = (1.0, 1.0, 1.0, 0.0);
/// Activity icon: SF Symbol 14 pt; Segoe glyphs draw smaller per em, so 16.
const ACTIVITY_GLYPH: f32 = 16.0;
/// Extra width given to a text box sized from a measurement, so rounding
/// (pixel snapping of the clip) never wraps or trims what was measured.
const MEASURE_SLACK: f32 = 1.0;

/// Width of a text box for text measured `measured` DIPs wide.
fn fit_width(measured: f32) -> f32 {
    if measured > 0.0 {
        measured + MEASURE_SLACK
    } else {
        0.0
    }
}

/// An sRGB + alpha token (`look::progress_fill`, `look::eq_tint`) as Rgba.
fn rgba((r, g, b, a): (f64, f64, f64, f64)) -> Rgba {
    (r as f32, g as f32, b as f32, a as f32)
}

/// A white label-ramp tint (EQ, progress fill, placeholder tile) on the
/// High Contrast ramp when `high_contrast` (`contrast::alpha`); accents and
/// other colours pass through (macOS `contrast_rgba`).
fn contrast_tint(c: Rgba, high_contrast: bool) -> Rgba {
    let (r, g, b, a) = c;
    if r >= 0.999 && g >= 0.999 && b >= 0.999 {
        (r, g, b, crate::contrast::alpha(a, high_contrast))
    } else {
        c
    }
}

/// Progress fill (`look::progress_fill`, as on macOS), for the contrast.
fn fill_tint(accent: Option<(f64, f64, f64)>, playing: bool, high_contrast: bool) -> Rgba {
    contrast_tint(rgba(look::progress_fill(accent, playing)), high_contrast)
}

/// Equalizer bars (`look::eq_tint`, as on macOS), for the contrast.
fn eq_tint(accent: Option<(f64, f64, f64)>, playing: bool, high_contrast: bool) -> Rgba {
    contrast_tint(rgba(look::eq_tint(accent, playing)), high_contrast)
}

/// Lyric line: white with a share of the legible accent, Primary.
fn lyric_tint(accent: Option<(f64, f64, f64)>) -> Rgba {
    let (r, g, b) = accent.map_or((1.0, 1.0, 1.0), accent_on_dark);
    let mix = |x: f64| (x * LYRIC_ACCENT_MIX + (1.0 - LYRIC_ACCENT_MIX)) as f32;
    (mix(r), mix(g), mix(b), Label::Primary.alpha() as f32)
}

/// Karaoke: the line before the fill reaches it (dimmed white).
const KARAOKE_BASE: Rgba = (1.0, 1.0, 1.0, 0.45);

/// Karaoke fill: white, as Apple Music's lyrics (the artwork accent stays
/// in the artwork and the compact equalizer; `look::progress_fill`).
fn karaoke_fill(_accent: Option<(f64, f64, f64)>) -> Rgba {
    (1.0, 1.0, 1.0, Label::Primary.alpha() as f32)
}

/// Compact text alignment: a lyric pill follows the lyric setting, a title is left-aligned.
/// The compact text's colour: dimmed to [`KARAOKE_BASE`] only while a
/// karaoke fill runs over it, else the compact text's own.
fn compact_base(fill_shown: bool) -> Rgba {
    if fill_shown {
        KARAOKE_BASE
    } else {
        COMPACT_TEXT.color
    }
}

fn compact_align(lyric_pill: bool, align: dyn_settings::Align) -> HAlign {
    match (lyric_pill, align) {
        (false, _) | (true, dyn_settings::Align::Left) => HAlign::Left,
        (true, dyn_settings::Align::Center) => HAlign::Center,
        (true, dyn_settings::Align::Right) => HAlign::Right,
    }
}

/// The selected-tab capsule springs (`Springs::expand`) between tabs only
/// while the tab row is already on screen (`row_shown`: the island was
/// expanded before this apply). Coming in (first expand, page changed while
/// collapsed) it is simply there, not sliding over from the old tab (macOS
/// `tab_row_on_screen`). Jumps when not animating or on the fade path.
fn capsule_spring(animate: bool, springs: &Springs, row_shown: bool) -> Option<Spring> {
    (animate && !springs.fade && row_shown).then_some(springs.expand)
}

/// Placeholder glyph size for a `tile`: the shared ratio, floored at
/// `layout::MIN_GLYPH_PT` (the 20 DIP bubble would get 9).
fn placeholder_pt(tile: f32) -> f32 {
    layout::placeholder_glyph(tile)
}

fn color((r, g, b, a): Rgba) -> Color {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color { A: c(a), R: c(r), G: c(g), B: c(b) }
}

fn rgb_a((r, g, b): (f64, f64, f64), a: f32) -> Rgba {
    (r as f32, g as f32, b as f32, a)
}

fn container(c: &Compositor, parent: &ContainerVisual) -> Result<ContainerVisual> {
    let v = c.CreateContainerVisual()?;
    parent.Children()?.InsertAtTop(&v)?;
    Ok(v)
}

fn add(parent: &ContainerVisual, child: &impl Interface) -> Result<()> {
    parent.Children()?.InsertAtTop(&child.cast::<Visual>()?)
}

fn solid(c: &Compositor, parent: &ContainerVisual, fill: Rgba) -> Result<(SpriteVisual, CompositionColorBrush)> {
    let brush = c.CreateColorBrushWithColor(color(fill))?;
    let s = c.CreateSpriteVisual()?;
    s.SetBrush(&brush)?;
    add(parent, &s)?;
    Ok((s, brush))
}

/// Offset and size of a visual, snapped to whole pixels: sprung with `anim`
/// (from where it is, keeping its velocity), or set at once.
fn frame(v: &impl Interface, r: Rect, scale: f32, anim: Option<&Natural>) -> Result<()> {
    let (x, y) = (snap(r.x, scale), snap(r.y, scale));
    let (w, h) = (snap(r.w, scale), snap(r.h, scale));
    match anim {
        Some(a) => {
            motion::spring_to(v, "Offset.X", x, a)?;
            motion::spring_to(v, "Offset.Y", y, a)?;
            motion::spring_to(v, "Size.X", w, a)?;
            motion::spring_to(v, "Size.Y", h, a)
        }
        None => {
            motion::rest(v, "Offset.X", x)?;
            motion::rest(v, "Offset.Y", y)?;
            motion::rest(v, "Size.X", w)?;
            motion::rest(v, "Size.Y", h)?;
            let v: Visual = v.cast()?;
            v.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
            v.SetSize(Vector2 { X: w, Y: h })
        }
    }
}

/// Rounded-rect clip on a visual; returns the geometry to resize later.
fn round_clip(c: &Compositor, v: &impl Interface, size: (f32, f32), radius: f32) -> Result<CompositionRoundedRectangleGeometry> {
    let g = c.CreateRoundedRectangleGeometry()?;
    set_round(&g, size, radius)?;
    v.cast::<Visual>()?.SetClip(&c.CreateGeometricClipWithGeometry(&g)?)?;
    Ok(g)
}

fn set_round(g: &CompositionRoundedRectangleGeometry, size: (f32, f32), radius: f32) -> Result<()> {
    let r = radius.min(size.0 / 2.0).min(size.1 / 2.0).max(0.0);
    g.SetSize(Vector2 { X: size.0, Y: size.1 })?;
    g.SetCornerRadius(Vector2 { X: r, Y: r })
}

/// Fade `v`'s opacity to `to` over `duration` after `delay` (seconds), from
/// whatever it shows now; immediate when `animate` is false.
fn fade(c: &Compositor, v: &impl Interface, to: f32, duration: f64, delay: f64, animate: bool) -> Result<()> {
    let v: Visual = v.cast()?;
    if !animate {
        motion::stop(&v, "Opacity")?;
        return v.SetOpacity(to);
    }
    motion::ease(c, &v, "Opacity", to, duration, delay, None)
}

/// The expanded island's tab row + page container: as tall as the island
/// (whose height follows the page's content, `layout::page_height`).
fn pages_rect(size: (f32, f32)) -> Rect {
    let r = layout::pages_rect(size, false);
    Rect::new(r.x, r.y, r.w, size.1)
}

/// A control of the expanded island that works now: "Not playing" has no
/// transport or progress bar (they are hidden and the page is shorter).
fn live_control(c: layout::Control, has_media: bool, has_lyrics: bool) -> bool {
    use layout::Control;
    match c {
        Control::Tab(_) | Control::Gear | Control::Pin => true,
        // The nudge shows only with the lyric row.
        Control::NudgeEarlier | Control::NudgeReset | Control::NudgeLater => has_media && has_lyrics,
        _ => has_media,
    }
}

/// How the lyric row fades when it comes (`on`) or goes with the expanded
/// height: (opacity, duration, delay). Out fast, before the shape shrinks
/// over it; in after the shape has started to grow under it.
fn lyric_row_fade(on: bool) -> (f32, f64, f64) {
    if on {
        (1.0, timing::PAGE_IN, timing::PAGE_IN_DELAY)
    } else {
        (0.0, timing::PAGE_OUT, 0.0)
    }
}

// ---------------------------------------------------------------- content transitions

/// How a mode's content root goes on (`on`) or off screen.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ContentMove {
    opacity: Step,
    /// Uniform scale about the island's centre.
    scale: Step,
}

/// The content transition for `how` the island moves (`None` = no animation):
/// with a spring, the iOS one (`timing::CONTENT`: out fades and shrinks to
/// `scale`, in waits `in_delay` then grows back); under reduce motion a
/// plain cross-fade (no scaling on screen: incoming content is set to full
/// size while invisible, outgoing content is shrunk once it has faded out).
/// Hidden content always rests at `CONTENT.scale`, so it grows in next time.
fn content_move(on: bool, how: Option<Motion>) -> ContentMove {
    let small = timing::CONTENT.scale as f32;
    let t = timing::CONTENT;
    match (how, on) {
        (None, true) => ContentMove { opacity: Step::now(1.0), scale: Step::now(1.0) },
        (None, false) => ContentMove { opacity: Step::now(0.0), scale: Step::now(small) },
        (Some(Motion::Fade { duration }), true) => {
            ContentMove { opacity: Step { to: 1.0, duration, delay: 0.0 }, scale: Step::now(1.0) }
        }
        (Some(Motion::Fade { duration }), false) => ContentMove {
            opacity: Step { to: 0.0, duration, delay: 0.0 },
            scale: Step { to: small, duration: 0.0, delay: duration },
        },
        (Some(Motion::Spring(_)), true) => ContentMove {
            opacity: Step { to: 1.0, duration: t.in_duration, delay: t.in_delay },
            scale: Step { to: 1.0, duration: t.in_duration, delay: t.in_delay },
        },
        (Some(Motion::Spring(_)), false) => ContentMove {
            opacity: Step { to: 0.0, duration: t.out_duration, delay: 0.0 },
            scale: Step { to: small, duration: t.out_duration, delay: 0.0 },
        },
    }
}

/// An activity entering this much taller than the pill it came from is a
/// card: its content waits for the shape ([`Island::materialize`]).
const CARD_GROW_MIN: f32 = 8.0;

/// Shortest keyframe animation used for a delayed "set at once" (seconds).
const INSTANT: f64 = 0.001;

/// Run one channel group (`props`) of a content transition on `v`.
fn run_step(c: &Compositor, v: &Visual, props: &[&str], step: Step, set: impl Fn(&Visual, f32) -> Result<()>) -> Result<()> {
    if step.duration <= 0.0 && step.delay <= 0.0 {
        for p in props {
            motion::stop(v, p)?;
        }
        return set(v, step.to);
    }
    for p in props {
        motion::ease(c, v, p, step.to, step.duration.max(INSTANT), step.delay, Some(motion::CONTENT_EASE))?;
    }
    Ok(())
}

/// An incoming (`on`) content move held until `hold` seconds
/// ([`morph::content_hold`]); an outgoing one leaves at once.
fn held_move(m: ContentMove, on: bool, hold: f64) -> ContentMove {
    if !on {
        return m;
    }
    ContentMove { opacity: morph::held(m.opacity, hold), scale: morph::held(m.scale, hold) }
}

/// Move a mode's content root in or out ([`content_move`]).
fn move_content(c: &Compositor, v: &impl Interface, m: ContentMove) -> Result<()> {
    let v: Visual = v.cast()?;
    run_step(c, &v, &["Opacity"], m.opacity, |v, o| v.SetOpacity(o))?;
    run_step(c, &v, &["Scale.X", "Scale.Y"], m.scale, |v, s| v.SetScale(Vector3 { X: s, Y: s, Z: 1.0 }))
}

/// The island's centre in a content root's coordinates (the root sits at
/// `origin` inside the island).
fn content_center(size: (f32, f32), origin: (f32, f32)) -> Vector3 {
    Vector3 { X: size.0 / 2.0 - origin.0, Y: size.1 / 2.0 - origin.1, Z: 0.0 }
}

/// The expanded content's scale point: the island's top centre, so content
/// growing in (0.96 → 1) hangs from the top edge the shape opens from and
/// is never cut at the bottom of a shape still growing.
fn content_top(size: (f32, f32), origin: (f32, f32)) -> Vector3 {
    Vector3 { X: size.0 / 2.0 - origin.0, Y: -origin.1, Z: 0.0 }
}

/// The glint sweeps when the island opens or an activity pops in, only
/// while the shape springs (not under reduce motion, not for a jump).
fn glint_fires(prev: Mode, mode: Mode, springing: bool) -> bool {
    springing && prev != mode && matches!(mode, Mode::Expanded | Mode::Activity)
}

// ---------------------------------------------------------------- press feedback

/// Scale of a glyph while held (`down`) or released (Apple / Liquid Glass,
/// `timing::GLYPH_PRESS`: it shrinks, no dim); no scaling on the fade path
/// (the platter alone shows the press).
fn press_look(down: bool, fade: bool) -> f32 {
    if down && !fade {
        timing::GLYPH_PRESS.scale as f32
    } else {
        1.0
    }
}

/// Controls with press feedback: the media buttons, the tabs and the gear
/// (not the progress bar, which seeks under the pointer).
fn pressable(c: layout::Control) -> bool {
    !matches!(c, layout::Control::Seek(_))
}

/// What a press needs to know besides up / down.
#[derive(Clone, Copy)]
struct PressCtx {
    springs: Springs,
    high_contrast: bool,
    /// The pointer, in the button's parent coordinates (the glow starts there).
    at: Option<(f32, f32)>,
}

/// The press platter and pointer glow behind a glyph (`timing::GLYPH_PRESS`):
/// a white disc that grows in behind the glyph, and a radial glow that
/// spreads from the pointer inside the control's circle, then fades.
struct PressFx {
    platter: SpriteVisual,
    platter_clip: CompositionRoundedRectangleGeometry,
    /// Clips the glow (its box) to the control's circle.
    glow_clip: CompositionRoundedRectangleGeometry,
    glow: SpriteVisual,
    /// The glyph's point size (the platter is 1.6 × it).
    pt: f32,
}

impl PressFx {
    fn new(c: &Compositor, root: &ContainerVisual, pt: f32) -> Result<PressFx> {
        let p = timing::GLYPH_PRESS;
        let glow_box = c.CreateContainerVisual()?;
        let glow_clip = c.CreateRoundedRectangleGeometry()?;
        glow_box.SetClip(&c.CreateGeometricClipWithGeometry(&glow_clip)?)?;
        let brush = c.CreateRadialGradientBrush()?;
        for (o, a) in [(0.0, p.glow_alpha as f32), (1.0, 0.0)] {
            brush.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(o, color((1.0, 1.0, 1.0, a)))?)?;
        }
        brush.SetEllipseCenter(Vector2 { X: 0.5, Y: 0.5 })?;
        brush.SetEllipseRadius(Vector2 { X: 0.5, Y: 0.5 })?;
        let glow = c.CreateSpriteVisual()?;
        glow.SetBrush(&brush)?;
        glow.SetOpacity(0.0)?;
        glow_box.Children()?.InsertAtTop(&glow)?;
        let platter = c.CreateSpriteVisual()?;
        platter.SetBrush(&c.CreateColorBrushWithColor(color((1.0, 1.0, 1.0, p.platter_alpha as f32)))?)?;
        let platter_clip = round_clip(c, &platter, (1.0, 1.0), 0.5)?;
        platter.SetOpacity(0.0)?;
        // Under the glyph: platter at the bottom, the glow above it.
        let kids = root.Children()?;
        kids.InsertAtBottom(&glow_box)?;
        kids.InsertAtBottom(&platter)?;
        Ok(PressFx { platter, platter_clip, glow_clip, glow, pt })
    }

    /// Fit the platter and the glow's circle to the glyph's box `r`.
    fn set_frame(&self, r: Rect) -> Result<()> {
        let d = timing::press_platter(r, self.pt);
        self.platter.SetOffset(Vector3 { X: d.x, Y: d.y, Z: 0.0 })?;
        self.platter.SetSize(Vector2 { X: d.w, Y: d.h })?;
        self.platter.SetCenterPoint(Vector3 { X: d.w / 2.0, Y: d.h / 2.0, Z: 0.0 })?;
        set_round(&self.platter_clip, (d.w, d.h), d.w / 2.0)?;
        // The glow stays inside a circle a little wider than the platter.
        let side = d.w * 1.25;
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        self.glow_clip.SetOffset(Vector2 { X: cx - side / 2.0, Y: cy - side / 2.0 })?;
        set_round(&self.glow_clip, (side, side), side / 2.0)
    }

    fn press(&self, c: &Compositor, r: Rect, down: bool, x: &PressCtx, root_scale: f32) -> Result<()> {
        let p = timing::GLYPH_PRESS;
        let platter: Visual = self.platter.cast()?;
        if !down {
            motion::ease(c, &platter, "Opacity", 0.0, p.glow_fade, 0.0, Some(motion::CONTENT_EASE))?;
            return motion::ease(c, &self.glow, "Opacity", 0.0, p.glow_fade, 0.0, Some(motion::CONTENT_EASE));
        }
        // The platter sits inside the scaled glyph root: undo its scale so
        // the disc itself goes 0.8 → 1.
        let k = 1.0 / root_scale.max(0.01);
        if x.springs.fade {
            for s in ["Scale.X", "Scale.Y"] {
                motion::rest(&platter, s, k)?;
            }
            platter.SetScale(Vector3 { X: k, Y: k, Z: 1.0 })?;
        } else {
            let from = p.platter_scale_from as f32 * k;
            platter.SetScale(Vector3 { X: from, Y: from, Z: 1.0 })?;
            for s in ["Scale.X", "Scale.Y"] {
                motion::stop(&platter, s)?;
                motion::ease(c, &platter, s, k, p.down, 0.0, Some(motion::CONTENT_EASE))?;
            }
        }
        motion::ease(c, &platter, "Opacity", 1.0, p.down, 0.0, Some(motion::CONTENT_EASE))?;
        // The glow: not on the fade path, not under High Contrast (platter only).
        if x.springs.fade || x.high_contrast || !x.springs.elastic {
            return Ok(());
        }
        let (gx, gy) = polish::glow_center(x.at, r);
        let radius = timing::press_glow_radius(r);
        let g: Visual = self.glow.cast()?;
        g.SetSize(Vector2 { X: 2.0 * radius, Y: 2.0 * radius })?;
        g.SetOffset(Vector3 { X: gx - radius, Y: gy - radius, Z: 0.0 })?;
        g.SetCenterPoint(Vector3 { X: radius, Y: radius, Z: 0.0 })?;
        g.SetScale(Vector3 { X: 0.0, Y: 0.0, Z: 1.0 })?;
        g.SetOpacity(1.0)?;
        for s in ["Scale.X", "Scale.Y"] {
            motion::stop(&g, s)?;
            motion::ease(c, &g, s, 1.0, p.glow_grow, 0.0, Some(motion::CONTENT_EASE))?;
        }
        motion::ease(c, &g, "Opacity", 0.0, p.glow_fade, p.glow_grow, None)
    }
}

/// A glyph button (media control, tab, gear). The label sits in a container
/// of its own that carries the press feedback (Scale about the label's
/// centre), so the label's Opacity stays free for the tab highlight and the
/// two never fight. Glyph buttons ([`Button::glyph`]) get the Apple press
/// ([`PressFx`]); a replaceable one (play / pause) a second label for the
/// symbol "replace" effect.
struct Button {
    root: ContainerVisual,
    label: TextSurface,
    fx: Option<PressFx>,
    /// The outgoing glyph of a replace ([`Button::replace`]).
    alt: Option<TextSurface>,
    frame: Cell<Rect>,
    /// The "on" dot under a toggle's glyph ([`Button::set_on`]), made on
    /// first use.
    dot: RefCell<Option<SpriteVisual>>,
}

/// Diameter of a toggle's "on" dot, and its gap under the glyph box's
/// bottom edge (inside the target).
const STATE_DOT: f32 = 4.0;
const STATE_DOT_INSET: f32 = 2.0;

/// Where a toggle's "on" dot sits for a glyph button framed at `r`: centred
/// under the glyph, inside the button's box.
fn state_dot_rect(r: Rect) -> Rect {
    Rect::new(r.x + (r.w - STATE_DOT) / 2.0, r.bottom() - STATE_DOT_INSET - STATE_DOT, STATE_DOT, STATE_DOT)
}

impl Button {
    fn new(c: &Compositor, parent: &ContainerVisual, label: TextSurface) -> Result<Button> {
        let root = container(c, parent)?;
        add(&root, label.visual())?;
        Ok(Button { root, label, fx: None, alt: None, frame: Cell::new(Rect::default()), dot: RefCell::new(None) })
    }

    /// A glyph button of `pt` points with the platter and glow press; with
    /// `alt` (a second label of the same style) it can [`Button::replace`].
    fn glyph(c: &Compositor, parent: &ContainerVisual, label: TextSurface, pt: f32, alt: Option<TextSurface>) -> Result<Button> {
        let mut b = Button::new(c, parent, label)?;
        b.fx = Some(PressFx::new(c, &b.root, pt)?);
        if let Some(a) = &alt {
            add(&b.root, a.visual())?;
        }
        b.alt = alt;
        Ok(b)
    }

    /// The label's frame (in the parent); the press scales about its centre.
    fn set_frame(&self, r: Rect) -> Result<()> {
        self.frame.set(r);
        self.root.SetCenterPoint(Vector3 { X: r.x + r.w / 2.0, Y: r.y + r.h / 2.0, Z: 0.0 })?;
        if let Some(fx) = &self.fx {
            fx.set_frame(r)?;
        }
        for l in [Some(&self.label), self.alt.as_ref()].into_iter().flatten() {
            l.visual().SetCenterPoint(Vector3 { X: r.w / 2.0, Y: r.h / 2.0, Z: 0.0 })?;
        }
        if let Some(a) = &self.alt {
            a.set_frame(r)?;
        }
        // A toggle's dot follows (it may have been made before the first layout).
        if let Some(v) = self.dot.borrow().as_ref() {
            let d = state_dot_rect(r);
            v.SetOffset(Vector3 { X: d.x, Y: d.y, Z: 0.0 })?;
            v.SetSize(Vector2 { X: d.w, Y: d.h })?;
        }
        self.label.set_frame(r)
    }

    /// A toggle's state (shuffle, repeat): a small dot under the glyph
    /// while `on` (Apple marks the active mode; the glyph's own tint alone
    /// read as "always on"), faded over `RIM_FADE`.
    pub(super) fn set_on(&self, c: &Compositor, on: bool) -> Result<()> {
        let mut dot = self.dot.borrow_mut();
        if dot.is_none() {
            if !on {
                return Ok(());
            }
            let (v, _) = solid(c, &self.root, label(Label::Primary))?;
            round_clip(c, &v, (STATE_DOT, STATE_DOT), STATE_DOT / 2.0)?;
            v.SetOpacity(0.0)?;
            *dot = Some(v);
        }
        let Some(v) = dot.as_ref() else { return Ok(()) };
        let r = state_dot_rect(self.frame.get());
        v.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0.0 })?;
        v.SetSize(Vector2 { X: r.w, Y: r.h })?;
        fade(c, v, if on { 1.0 } else { 0.0 }, timing::RIM_FADE, 0.0, true)
    }

    /// Press down (the glyph shrinks to `GLYPH_PRESS.scale` over its `down`
    /// ease, the platter grows in, the glow spreads from the pointer) or
    /// spring back (`Springs::expand`; a short ease on the fade path).
    fn press(&self, c: &Compositor, down: bool, x: &PressCtx) -> Result<()> {
        let scale = press_look(down, x.springs.fade);
        // An older dim (the previous press look) never sticks.
        motion::stop(&self.root, "Opacity")?;
        self.root.SetOpacity(1.0)?;
        if down || x.springs.fade {
            for p in ["Scale.X", "Scale.Y"] {
                motion::stop(&self.root, p)?;
                motion::ease(c, &self.root, p, scale, timing::GLYPH_PRESS.down, 0.0, Some(motion::CONTENT_EASE))?;
            }
        } else {
            let anim = motion::natural_motion(c, x.springs.expand)?;
            for p in ["Scale.X", "Scale.Y"] {
                motion::spring_to(&self.root, p, scale, &anim)?;
            }
        }
        match &self.fx {
            Some(fx) => fx.press(c, self.frame.get(), down, x, timing::GLYPH_PRESS.scale as f32),
            None => Ok(()),
        }
    }

    /// Symbol "replace" (`SymbolEffect::Replace`, play ⇄ pause): the old
    /// glyph shrinks to 0.6 and fades over 0.12 s while the new one springs
    /// in from 0.6 (`Springs::expand`). A plain swap off screen; a
    /// cross-fade on the fade path.
    fn replace(&self, c: &Compositor, text: &str, springs: &Springs, on_screen: bool) -> Result<()> {
        let old = self.label.text();
        if old == text {
            return Ok(());
        }
        let Some(alt) = self.alt.as_ref().filter(|_| on_screen && !old.is_empty()) else {
            return self.label.set_text(text);
        };
        let t = dyn_style::symbol::SymbolEffect::Replace.timing();
        alt.set_text(&old)?;
        let (a, l): (Visual, Visual) = (alt.visual().cast()?, self.label.visual().cast()?);
        self.label.set_text(text)?;
        if springs.fade {
            a.SetOpacity(1.0)?;
            l.SetOpacity(0.0)?;
            motion::ease(c, &a, "Opacity", 0.0, springs.fade_duration(), 0.0, None)?;
            return motion::ease(c, &l, "Opacity", 1.0, springs.fade_duration(), 0.0, None);
        }
        let small = t.scale as f32;
        a.SetOpacity(1.0)?;
        a.SetScale(Vector3 { X: 1.0, Y: 1.0, Z: 1.0 })?;
        l.SetOpacity(0.0)?;
        for p in ["Scale.X", "Scale.Y"] {
            motion::stop(&a, p)?;
            motion::ease(c, &a, p, small, t.duration, 0.0, Some(motion::CONTENT_EASE))?;
            motion::spring_from(c, &l, p, small, 0.0, 1.0, springs.expand, 0.0)?;
        }
        motion::ease(c, &a, "Opacity", t.opacity as f32, t.duration, 0.0, Some(motion::CONTENT_EASE))?;
        motion::ease(c, &l, "Opacity", 1.0, t.duration, 0.0, Some(motion::CONTENT_EASE))
    }
}
// ---------------------------------------------------------------- tab track

/// The tab under `local` (the tab row's coordinates) among the first `n`,
/// on the track's pitch.
fn tab_at(local: (f32, f32), n: usize) -> Option<usize> {
    let hit = |r: Rect| local.0 >= r.x && local.0 < r.x + r.w && local.1 >= r.y && local.1 < r.y + r.h;
    (0..n).find(|&i| hit(layout::tab_track::tab(i)))
}

/// The accent dot on the Dev tab while an agent waits (macOS `dev_badge_rect`).
const DEV_BADGE: f32 = 6.0;
fn dev_badge_rect() -> Rect {
    let c = layout::tab_track::capsule(4);
    Rect::new(c.x + c.w - DEV_BADGE - 5.0, c.y + 3.0, DEV_BADGE, DEV_BADGE)
}

/// Tab `n`'s glyph box: a 28 × 28 target centred on its capsule in the track.
fn tab_glyph_rect(n: usize) -> Rect {
    let t = layout::tab_track::tab(n);
    Rect::new(t.x, (layout::TAB_ROW - layout::TAB_TARGET) / 2.0, layout::TAB_TARGET, layout::TAB_TARGET)
}

/// The recessed track behind the tabs (white `FILL_WHITE`, fully round),
/// sized for four ([`set_tab_track`] fits it to the tabs shown).
fn tab_track(c: &Compositor, parent: &ContainerVisual) -> Result<(SpriteVisual, CompositionRoundedRectangleGeometry)> {
    use layout::tab_track as tt;
    let (track, _) = solid(c, parent, (1.0, 1.0, 1.0, tt::FILL_WHITE as f32))?;
    let clip = round_clip(c, &track, (1.0, 1.0), tt::RADIUS)?;
    set_tab_track(&track, &clip, 4)?;
    Ok((track, clip))
}

/// The track around `n` tabs.
fn set_tab_track(track: &SpriteVisual, clip: &CompositionRoundedRectangleGeometry, n: usize) -> Result<()> {
    let r = layout::tab_track::rect(n);
    track.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0.0 })?;
    track.SetSize(Vector2 { X: r.w, Y: r.h })?;
    set_round(clip, (r.w, r.h), layout::tab_track::RADIUS)
}

/// The trailing track around the pin, the output button (`output`) and
/// the gear.
fn set_chrome_track(track: &SpriteVisual, clip: &CompositionRoundedRectangleGeometry, output: bool) -> Result<()> {
    let r = layout::tab_track::trailing(if output { 3 } else { 2 });
    track.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0.0 })?;
    track.SetSize(Vector2 { X: r.w, Y: r.h })?;
    set_round(clip, (r.w, r.h), layout::tab_track::RADIUS)
}

/// The raised capsule: a faint shadow onto the track (`CAPSULE_SHADOW`, as
/// nested rings), the fill, and a 1 px light along its top edge.
fn tab_capsule(c: &Compositor, parent: &ContainerVisual) -> Result<ContainerVisual> {
    use layout::tab_track as tt;
    let root = container(c, parent)?;
    let (w, h) = layout::TAB_CAPSULE;
    let radius = tt::capsule_radius();
    let spec = tt::CAPSULE_SHADOW;
    let sp = compose::spread(&spec);
    let shadow = c.CreateShapeVisual()?;
    shadow.SetOffset(Vector3 { X: -sp, Y: -sp, Z: 0.0 })?;
    shadow.SetSize(Vector2 { X: w + 2.0 * sp, Y: h + 2.0 * sp + spec.offset_y as f32 })?;
    for (o, alpha) in compose::shadow_rings(&spec, 4) {
        let g = c.CreateRoundedRectangleGeometry()?;
        g.SetOffset(Vector2 { X: sp - o, Y: sp - o + spec.offset_y as f32 })?;
        set_round(&g, (w + 2.0 * o, h + 2.0 * o), radius + o)?;
        let ring = c.CreateSpriteShapeWithGeometry(&g)?;
        ring.SetFillBrush(&c.CreateColorBrushWithColor(color((0.0, 0.0, 0.0, alpha)))?)?;
        shadow.Shapes()?.Append(&ring)?;
    }
    root.Children()?.InsertAtTop(&shadow)?;
    let (fill, _) = solid(c, &root, (1.0, 1.0, 1.0, tt::CAPSULE_WHITE as f32))?;
    fill.SetSize(Vector2 { X: w, Y: h })?;
    round_clip(c, &fill, (w, h), radius)?;
    // Top-edge light: the outline stroked with a gradient that is gone by
    // the middle.
    let rim = c.CreateShapeVisual()?;
    rim.SetSize(Vector2 { X: w, Y: h })?;
    let g = c.CreateRoundedRectangleGeometry()?;
    set_round(&g, (w, h), radius)?;
    rim.SetClip(&c.CreateGeometricClipWithGeometry(&g)?)?;
    let brush = c.CreateLinearGradientBrush()?;
    brush.SetStartPoint(Vector2 { X: 0.5, Y: 0.0 })?;
    brush.SetEndPoint(Vector2 { X: 0.5, Y: 1.0 })?;
    for (o, a) in [(0.0, tt::CAPSULE_RIM_TOP as f32), (0.45, 0.0)] {
        brush.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(o, color((1.0, 1.0, 1.0, a)))?)?;
    }
    let stroke = c.CreateSpriteShapeWithGeometry(&g)?;
    stroke.SetStrokeBrush(&brush)?;
    stroke.SetStrokeThickness(2.0)?;
    rim.Shapes()?.Append(&stroke)?;
    root.Children()?.InsertAtTop(&rim)?;
    Ok(root)
}

/// Spring a visual's offset (whole pixels at rest) — or jump.
fn move_to(v: &impl Interface, x: f32, y: f32, scale: f32, spring: Option<&Natural>) -> Result<()> {
    let (x, y) = (snap(x, scale), snap(y, scale));
    match spring {
        Some(anim) => {
            motion::spring_to(v, "Offset.X", x, anim)?;
            motion::spring_to(v, "Offset.Y", y, anim)
        }
        None => {
            motion::rest(v, "Offset.X", x)?;
            motion::rest(v, "Offset.Y", y)?;
            v.cast::<Visual>()?.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })
        }
    }
}

// ---------------------------------------------------------------- artwork

/// Corner radius channels of an artwork clip.
const CORNER: [&str; 2] = ["CornerRadius.X", "CornerRadius.Y"];

/// Album art with a placeholder glyph: rounded container, a placeholder
/// (Quaternary tile + a Tertiary music note / timer glyph at
/// `layout::PLACEHOLDER_GLYPH_RATIO` of the tile) and the image on top when
/// there is one. The placeholder's own container carries its visibility, so
/// a label redraw (DPI change) can't bring it back over the image.
struct Artwork {
    root: ContainerVisual,
    clip: CompositionRoundedRectangleGeometry,
    placeholder: ContainerVisual,
    /// The placeholder tile's fill and its colour at normal contrast.
    tile: (CompositionColorBrush, Rgba),
    glyph: TextSurface,
    /// Glyph colour (Tertiary, or the timer orange).
    tint: Cell<Rgba>,
    /// Fixed glyph size (the timer glyph, `layout::TIMER_GLYPH_PT`), or
    /// `None`: sized for the tile (`placeholder_pt`).
    glyph_pt: Cell<Option<f32>>,
    /// Tile side last framed (for the glyph size).
    side: Cell<f32>,
    image: ImageSurface,
}

impl Artwork {
    fn new(r: &Renderer, parent: &ContainerVisual, tile: Rgba) -> Result<Artwork> {
        let c = r.compositor();
        let root = container(c, parent)?;
        let clip = round_clip(c, &root, (1.0, 1.0), 0.0)?;
        for p in CORNER {
            motion::rest(&clip, p, 0.0)?;
        }
        let placeholder = container(c, &root)?;
        placeholder.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let (bg, tile_brush) = solid(c, &placeholder, tile)?;
        bg.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let tint = label(Label::Tertiary);
        // Sized for the tile by `set_frame`.
        let glyph = TextSurface::new(r, TextStyle::icon(1.0, tint))?;
        glyph.set_text(&glyph_str("music.note"))?;
        add(&placeholder, glyph.visual())?;
        let image = ImageSurface::new(r)?;
        add(&root, image.visual())?;
        // The paused scale works about the centre of the size the root
        // *shows*: bound to its (possibly springing) Size, not to the target.
        let centre = c.CreateExpressionAnimationWithExpression(&HSTRING::from(
            "Vector3(this.Target.Size.X / 2, this.Target.Size.Y / 2, 0)",
        ))?;
        root.StartAnimation(&HSTRING::from("CenterPoint"), &centre)?;
        Ok(Artwork {
            root,
            clip,
            placeholder,
            tile: (tile_brush, tile),
            glyph,
            tint: Cell::new(tint),
            glyph_pt: Cell::new(None),
            side: Cell::new(0.0),
            image,
        })
    }

    /// The placeholder tile on the High Contrast ramp (the glyph follows
    /// through the renderer).
    fn set_high_contrast(&self, on: bool) -> Result<()> {
        let (brush, tile) = &self.tile;
        brush.SetColor(color(contrast_tint(*tile, on)))
    }

    /// Frame and corner radius; the glyph is sized for the tile. The paused
    /// scale works about the centre (bound to the root's Size in `new`).
    fn set_frame(&self, r: Rect, radius: f32, scale: f32, anim: Option<&Natural>) -> Result<()> {
        self.set_box(r, scale, anim)?;
        self.set_corner(radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0))
    }

    /// Frame without touching the corner radius. Only the root's clip
    /// rounds the tile (the image is square inside it), so the radius can
    /// spring on its own ([`Artwork::spring_corner`]).
    fn set_box(&self, r: Rect, scale: f32, anim: Option<&Natural>) -> Result<()> {
        frame(&self.root, r, scale, anim)?;
        self.clip.SetSize(Vector2 { X: r.w, Y: r.h })?;
        let local = Rect::new(0.0, 0.0, r.w, r.h);
        self.side.set(r.w.min(r.h));
        self.style_glyph()?;
        self.glyph.set_frame(local)?;
        self.image.set_frame(local, 0.0)
    }

    /// Corner radius at once.
    fn set_corner(&self, radius: f32) -> Result<()> {
        for p in CORNER {
            motion::rest(&self.clip, p, radius)?;
        }
        self.clip.SetCornerRadius(Vector2 { X: radius, Y: radius })
    }

    /// Corner radius set `delay` seconds from now (its slot rests then).
    fn corner_later(&self, c: &Compositor, radius: f32, delay: f64) -> Result<()> {
        for p in CORNER {
            // Recorded as resting there, for the next spring.
            motion::rest(&self.clip, p, radius)?;
            motion::ease(c, &self.clip, p, radius, INSTANT, delay, None)?;
        }
        Ok(())
    }

    /// Corner radius springing (after `delay`) with the morph.
    fn spring_corner(&self, c: &Compositor, radius: f32, spring: Spring, delay: f64) -> Result<()> {
        for p in CORNER {
            motion::spring_after(c, &self.clip, p, radius, spring, delay)?;
        }
        Ok(())
    }

    /// Spring to `to` (paused / playing); at once under reduce motion.
    fn set_scale(&self, c: &Compositor, to: f32, reduce_motion: bool) -> Result<()> {
        if reduce_motion {
            for p in ["Scale.X", "Scale.Y"] {
                motion::rest(&self.root, p, to)?;
            }
            return self.root.SetScale(Vector3 { X: to, Y: to, Z: 1.0 });
        }
        let anim = motion::natural_motion(c, look::ART_SCALE_SPRING)?;
        motion::spring_to(&self.root, "Scale.X", to, &anim)?;
        motion::spring_to(&self.root, "Scale.Y", to, &anim)
    }

    /// Image bytes (or none → glyph). `show_image` false keeps the glyph
    /// (timer-only compact).
    fn set_image(&self, bytes: Option<Rc<[u8]>>, show_image: bool) -> Result<()> {
        self.image.set_hidden(!show_image)?;
        self.image.set(bytes)?;
        self.placeholder.SetIsVisible(!self.image.shown())
    }

    /// Placeholder glyph `symbol` in `tint`, `pt` points (`None`: sized
    /// for the tile).
    fn set_glyph(&self, symbol: &str, tint: Rgba, pt: Option<f32>) -> Result<()> {
        self.tint.set(tint);
        self.glyph_pt.set(pt);
        self.glyph.set_text(&glyph_str(symbol))?;
        self.style_glyph()
    }

    fn style_glyph(&self) -> Result<()> {
        let pt = self.glyph_pt.get().unwrap_or_else(|| placeholder_pt(self.side.get()));
        self.glyph.set_style(TextStyle::icon(pt, self.tint.get()))
    }
}

// ---------------------------------------------------------------- text transitions

/// A label whose text changes with a transition (the compact title / lyric,
/// the expanded lyric row; macOS `push_transition`): two text surfaces in a
/// box clipped to the text rect. On a change the incoming label gets the new
/// text and both run their [`transition::legs`] on the compositor — no CPU
/// per frame.
struct CrossText {
    /// Positioned at the text rect, clipped to it (Slide / Wipe move inside).
    root: ContainerVisual,
    slots: [ContainerVisual; 2],
    labels: [TextSurface; 2],
    /// The label showing the current text.
    front: Cell<usize>,
    style: Cell<TextStyle>,
    size: Cell<(f32, f32)>,
    /// Runs the incoming text's leg too (the compact karaoke fill's host).
    follower: RefCell<Option<ContainerVisual>>,
}

impl CrossText {
    /// `v` moves and fades in with each incoming text.
    fn follow(&self, v: ContainerVisual) {
        *self.follower.borrow_mut() = Some(v);
    }

    fn new(r: &Renderer, parent: &ContainerVisual, style: TextStyle) -> Result<CrossText> {
        let c = r.compositor();
        let root = container(c, parent)?;
        root.SetClip(&c.CreateInsetClip()?)?;
        let slot = || -> Result<(ContainerVisual, TextSurface)> {
            let s = container(c, &root)?;
            let label = TextSurface::new(r, style)?;
            add(&s, label.visual())?;
            Ok((s, label))
        };
        let (s0, l0) = slot()?;
        let (s1, l1) = slot()?;
        s1.SetOpacity(0.0)?;
        Ok(CrossText {
            root,
            slots: [s0, s1],
            labels: [l0, l1],
            front: Cell::new(0),
            style: Cell::new(style),
            size: Cell::new((0.0, 0.0)),
            follower: RefCell::new(None),
        })
    }

    fn local(&self) -> Rect {
        let (w, h) = self.size.get();
        Rect::new(0.0, 0.0, w, h)
    }

    /// Text rect (DIPs in the parent). Only the current label is re-laid
    /// out; an outgoing one finishes inside the new clip.
    fn set_frame(&self, r: Rect, scale: f32, anim: Option<&Natural>) -> Result<()> {
        frame(&self.root, r, scale, anim)?;
        self.size.set((r.w, r.h));
        self.labels[self.front.get()].set_frame(self.local())
    }

    fn set_style(&self, style: TextStyle) -> Result<()> {
        self.style.set(style);
        self.labels[self.front.get()].set_style(style)
    }

    fn set_overflow(&self, overflow: Overflow) -> Result<()> {
        for l in &self.labels {
            l.set_overflow(overflow)?;
        }
        Ok(())
    }

    /// New text; `transition` = (kind, seconds), or `None` to swap at once
    /// (also used while the label isn't on screen).
    fn set_text(&self, c: &Compositor, text: &str, transition: Option<(Transition, f64)>) -> Result<()> {
        self.set_text_after(c, text, transition, 0.0)
    }

    /// [`CrossText::set_text`] whose incoming leg waits `wait` seconds (the
    /// pill widens for the new line first, [`transition::in_wait`]); the
    /// outgoing one leaves now.
    fn set_text_after(&self, c: &Compositor, text: &str, transition: Option<(Transition, f64)>, wait: f64) -> Result<()> {
        let front = self.front.get();
        if self.labels[front].text() == text {
            return Ok(());
        }
        let (w, h) = self.size.get();
        let plan = transition.and_then(|(kind, secs)| transition::legs(kind, w, h).map(|l| (l, secs)));
        let Some(((out, inn), secs)) = plan else {
            for s in &self.slots {
                for p in ["Opacity", "Offset.X", "Offset.Y"] {
                    motion::stop(s, p)?;
                }
                s.SetOffset(Vector3 { X: 0.0, Y: 0.0, Z: 0.0 })?;
            }
            self.slots[front].SetOpacity(1.0)?;
            self.slots[1 - front].SetOpacity(0.0)?;
            if let Some(f) = self.follower.borrow().as_ref() {
                for p in ["Opacity", "Offset.X", "Offset.Y"] {
                    motion::stop(f, p)?;
                }
                f.SetOffset(Vector3 { X: 0.0, Y: 0.0, Z: 0.0 })?;
                f.SetOpacity(1.0)?;
            }
            return self.labels[front].set_content(text, self.style.get(), self.local());
        };
        self.push(c, text, (out, inn), secs, wait)
    }

    /// The incoming label gets `text`; both run their legs (the incoming one
    /// after `wait`).
    fn push(&self, c: &Compositor, text: &str, (out, inn): (Leg, Leg), secs: f64, wait: f64) -> Result<()> {
        let front = self.front.get();
        let back = 1 - front;
        self.labels[back].set_content(text, self.style.get(), self.local())?;
        self.front.set(back);
        // The incoming text is drawn above the outgoing one (Wipe moves over it).
        let kids = self.root.Children()?;
        kids.Remove(&self.slots[back])?;
        kids.InsertAtTop(&self.slots[back])?;
        run_leg(c, &self.slots[front], out, secs, true, 0.0, &self.root)?;
        if let Some(f) = self.follower.borrow().as_ref() {
            run_leg(c, f, inn, secs, false, wait, &self.root)?;
        }
        run_leg(c, &self.slots[back], inn, secs, false, wait, &self.root)
    }
}

/// Animate a slot's opacity and offset along `leg` (ease-in-out). The
/// outgoing slot starts from wherever it is (it may be mid-transition),
/// except an opacity held until the end ([`OpacityCurve::AtEnd`], Wipe),
/// and an opacity windowed to part of the time ([`OpacityCurve::Within`],
/// Fade: out, then in),
/// which shows the old text fully until the new one has moved in.
/// `delay`: the leg starts that much later, at its first key frame meanwhile;
/// an incoming one stays hidden meanwhile (the box widens for it) and a Wipe
/// then moves in from the edge of `text_box` as it is by then.
fn run_leg(c: &Compositor, v: &ContainerVisual, leg: Leg, duration: f64, from_current: bool, delay: f64, text_box: &ContainerVisual) -> Result<()> {
    let waits = delay > 0.0 && !from_current;
    if waits {
        motion::stop(v, "Opacity")?;
        v.SetOpacity(0.0)?;
    }
    let ease = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.42, Y: 0.0 }, Vector2 { X: 0.58, Y: 1.0 })?;
    for (prop, from, to) in [
        ("Opacity", leg.opacity.0, leg.opacity.1),
        ("Offset.X", leg.from.0, leg.to.0),
        ("Offset.Y", leg.from.1, leg.to.1),
    ] {
        let a = c.CreateScalarKeyFrameAnimation()?;
        let curve = if prop == "Opacity" { leg.curve } else { OpacityCurve::Eased };
        let window = match curve {
            OpacityCurve::Within(s, e) if s > 0.0 || e < 1.0 => Some((s.clamp(0.0, 1.0), e.clamp(0.0, 1.0))),
            _ => None,
        };
        if curve == OpacityCurve::AtEnd {
            a.InsertKeyFrame(0.0, from)?;
            a.InsertKeyFrame(0.99, from)?;
            a.InsertKeyFrameWithEasingFunction(1.0, to, &c.CreateLinearEasingFunction()?)?;
        } else if let Some((start, end)) = window {
            // Held, eased inside the window, then held at the end value.
            let start_value = HSTRING::from("this.StartingValue");
            let hold_until = if start > 0.0 { vec![0.0, start] } else { vec![0.0] };
            for at in hold_until {
                if from_current {
                    a.InsertExpressionKeyFrame(at, &start_value)?;
                } else {
                    a.InsertKeyFrame(at, from)?;
                }
            }
            a.InsertKeyFrameWithEasingFunction(end.max(start), to, &ease)?;
            if end < 1.0 {
                a.InsertKeyFrame(1.0, to)?;
            }
        } else {
            if from_current {
                a.InsertExpressionKeyFrame(0.0, &HSTRING::from("this.StartingValue"))?;
            } else if waits && prop == "Offset.X" && from > 0.0 {
                a.SetReferenceParameter(&HSTRING::from("box"), text_box)?;
                a.InsertExpressionKeyFrame(0.0, &HSTRING::from("box.Size.X"))?;
            } else {
                a.InsertKeyFrame(0.0, from)?;
            }
            a.InsertKeyFrameWithEasingFunction(1.0, to, &ease)?;
        }
        a.SetDuration(secs(duration))?;
        if delay > 0.0 {
            use windows::UI::Composition::AnimationDelayBehavior as Delay;
            a.SetDelayTime(secs(delay))?;
            // Waiting (hidden), the first key frame is read when the leg starts.
            a.SetDelayBehavior(if waits { Delay::SetInitialValueAfterDelay } else { Delay::SetInitialValueBeforeDelay })?;
        }
        v.StartAnimation(&HSTRING::from(prop), &a)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- shared-element morph

/// A shared element's wrapper channels: anchor (Offset) and FLIP scale.
const WRAPPER_CHANNELS: [&str; 4] = ["Offset.X", "Offset.Y", "Scale.X", "Scale.Y"];

/// Where a shared element goes ([`crate::morph`]).
struct ShareTarget {
    el: Element,
    places: Places,
    /// The view the layout is for (the wrapper's reference).
    cfg: Slot,
    /// Views visible at rest.
    on: [bool; 2],
    /// Same content in both views: it morphs (else out, then in).
    shared: bool,
}

/// The motion of one shared element (artwork or title): a wrapper at the
/// element's anchor (island DIPs) whose uniform Scale is the FLIP factor, and
/// one slot per view (compact, expanded) holding that view at its native
/// size. See [`crate::morph`].
struct SharedMotion {
    wrapper: ContainerVisual,
    slots: [ContainerVisual; 2],
    /// Reference size (native size of the `cfg` view) as last applied.
    shown_ref: Cell<f32>,
    /// Anchor as last applied (snapped).
    shown_anchor: Cell<(f32, f32)>,
    /// Slot visibility as last applied.
    shown_on: Cell<[bool; 2]>,
}

impl SharedMotion {
    fn new(c: &Compositor, parent: &ContainerVisual) -> Result<SharedMotion> {
        let wrapper = container(c, parent)?;
        // Tracked from the start, so the first morph carries real velocities.
        for p in WRAPPER_CHANNELS {
            motion::rest(&wrapper, p, if p.starts_with("Scale") { 1.0 } else { 0.0 })?;
        }
        let slot = || -> Result<ContainerVisual> {
            let s = container(c, &wrapper)?;
            s.SetOpacity(0.0)?;
            Ok(s)
        };
        let slots = [slot()?, slot()?];
        Ok(SharedMotion {
            wrapper,
            slots,
            shown_ref: Cell::new(0.0),
            shown_anchor: Cell::new((0.0, 0.0)),
            shown_on: Cell::new([false, false]),
        })
    }

    /// Run `change` (never [`Change::Hold`]) towards `t`: the wrapper springs
    /// (`spring`) to the anchor and re-bases its scale, or is set at once;
    /// each slot gets its resting scale and its fade. `expanded`: the island
    /// stays expanded (page switch).
    /// Unshared content doesn't travel: the wrapper is set at once and the
    /// outgoing view fades out where it was ([`morph::stays`]).
    #[allow(clippy::too_many_arguments)]
    fn place(&self, c: &Compositor, k: f32, t: &ShareTarget, change: Change, spring: Option<Spring>, expanded: bool, hold: f64) -> Result<Placed> {
        let cfg = t.cfg as usize;
        let a = t.places.anchor[cfg];
        let anchor = (snap(a.0, k), snap(a.1, k));
        let ref_new = t.places.refs[cfg];
        let ref_old = self.shown_ref.replace(ref_new);
        let old_anchor = self.shown_anchor.replace(anchor);
        let was_on = self.shown_on.replace(t.on);
        let w = &self.wrapper;
        // Where the wrapper shows now (it may be mid-flight), before it changes.
        let at = |p: &str, rest: f32| -> Result<f32> { Ok(motion::state(w, p)?.map_or(rest, |(v, _)| v as f32)) };
        let shown_at = (at("Offset.X", old_anchor.0)?, at("Offset.Y", old_anchor.1)?);
        let shown_scale = at("Scale.X", 1.0)?;
        let travels = morph::travels(change, t.shared);
        let lag = if change == Change::Morph && travels { morph::lag(motion::moving(w, &WRAPPER_CHANNELS)?) } else { 0.0 };
        match (travels, spring) {
            (true, Some(s)) => {
                // Container leads (the shape started now), content follows.
                motion::spring_after(c, w, "Offset.X", anchor.0, s, lag)?;
                motion::spring_after(c, w, "Offset.Y", anchor.1, s, lag)?;
                let (pos, vel) = motion::state(w, "Scale.X")?.unwrap_or((1.0, 0.0));
                let (from, v0) = morph::flip(pos, vel, f64::from(ref_old), f64::from(ref_new));
                let (from, v0) = (from as f32, v0 as f32);
                for p in ["Scale.X", "Scale.Y"] {
                    motion::spring_from(c, w, p, from, v0, 1.0, s, lag)?;
                }
            }
            _ => {
                for p in WRAPPER_CHANNELS {
                    motion::rest(w, p, if p.starts_with("Scale") { 1.0 } else if p == "Offset.X" { anchor.0 } else { anchor.1 })?;
                }
                w.SetOffset(Vector3 { X: anchor.0, Y: anchor.1, Z: 0.0 })?;
                w.SetScale(Vector3 { X: 1.0, Y: 1.0, Z: 1.0 })?;
            }
        }
        let scales = morph::slot_scales(t.places.refs.map(f64::from), t.cfg).map(|s| s as f32);
        let kids = w.Children()?;
        let mut stays = [None; 2];
        for (i, slot) in self.slots.iter().enumerate() {
            let leaving = was_on[i] && !t.on[i];
            stays[i] = morph::stays(change, t.shared, leaving);
            if leaving && morph::outgoing_on_top(change) {
                kids.Remove(slot)?;
                kids.InsertAtTop(slot)?;
            }
            let v: Visual = slot.cast()?;
            match (change, stays[i]) {
                (_, Some(d)) => {
                    // No move: it fades out where it was (the wrapper jumped),
                    // then rests like the others.
                    let (offset, stay) = morph::stay_transform(shown_at, shown_scale, ref_old, t.places.refs[i], anchor);
                    set_slot(&v, offset, stay)?;
                    let later = |to: f32| Step { to, duration: 0.0, delay: d };
                    run_step(c, &v, &["Offset.X", "Offset.Y"], later(0.0), |v, o| v.SetOffset(Vector3 { X: o, Y: o, Z: 0.0 }))?;
                    run_step(c, &v, &["Scale.X", "Scale.Y"], later(scales[i]), |v, s| v.SetScale(Vector3 { X: s, Y: s, Z: 1.0 }))?;
                }
                // A relayout keeps the reference: a hidden view is left alone
                // (it may still be fading out where it was).
                (Change::Relayout, _) if !t.on[i] => {}
                _ => set_slot(&v, (0.0, 0.0), scales[i])?,
            }
            if let Some(step) = morph::fade(change, t.el, t.shared, was_on[i], t.on[i], lag, expanded) {
                // Content that doesn't travel waits for the shape.
                let step = if change == Change::Morph && !t.shared { morph::held(step, hold) } else { step };
                run_step(c, &v, &["Opacity"], step, |v, o| v.SetOpacity(o))?;
            }
        }
        Ok(Placed { lag, stays })
    }
}

/// What [`SharedMotion::place`] did.
struct Placed {
    /// Delay the content follows the container with.
    lag: f64,
    /// Per slot: it fades out in place and rests after these seconds.
    stays: [Option<f64>; 2],
}

/// A slot's offset and uniform scale, at once (cancelling a pending reset).
fn set_slot(v: &Visual, (x, y): (f32, f32), scale: f32) -> Result<()> {
    for p in ["Offset.X", "Offset.Y", "Scale.X", "Scale.Y"] {
        motion::stop(v, p)?;
    }
    v.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
    v.SetScale(Vector3 { X: scale, Y: scale, Z: 1.0 })
}

// ---------------------------------------------------------------- progress

/// Where the progress animation was last armed from.
#[derive(Clone, Debug)]
struct Anchor {
    pos: f64,
    rate: f64,
    playing: bool,
    duration: f64,
    track: String,
    at: Instant,
}

/// Knob diameter while the bar is dragged (round 2 #6: knob only then).
const KNOB: f32 = dyn_style::layout::KNOB;

/// Track rect (media-page DIPs) and cap radius, at rest or hovered.
fn track_look(hover: bool) -> (Rect, f32) {
    (layout::track_rect(hover), layout::track_radius(hover))
}

/// The knob, centred on the track at fraction `f` (clamped).
fn knob_rect(f: f32) -> Rect {
    let t = media::TRACK;
    let (cx, cy) = (t.x + f.clamp(0.0, 1.0) * t.w, t.y + t.h / 2.0);
    Rect::new(cx - KNOB / 2.0, cy - KNOB / 2.0, KNOB, KNOB)
}

struct Progress {
    track: ContainerVisual,
    /// Track background (Quaternary; brighter under High Contrast).
    track_brush: CompositionColorBrush,
    /// Rounded caps; follows the track height.
    clip: CompositionRoundedRectangleGeometry,
    fill: SpriteVisual,
    fill_brush: CompositionColorBrush,
    anchor: RefCell<Option<Anchor>>,
    /// The fill animates (expanded and visible).
    armed: Cell<bool>,
    /// Pointer over the bar or dragging it: the track is `TRACK_HOVER` tall.
    hover: Cell<bool>,
    /// Shown only while the bar is dragged.
    knob: SpriteVisual,
    /// Fraction under the pointer while dragging (the fill holds there).
    scrub: Cell<Option<f32>>,
}

impl Progress {
    fn new(c: &Compositor, parent: &ContainerVisual) -> Result<Progress> {
        let track = container(c, parent)?;
        let (r, radius) = track_look(false);
        let clip = round_clip(c, &track, (r.w, r.h), radius)?;
        let (bg, track_brush) = solid(c, &track, label(Label::Quaternary))?;
        bg.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let (fill, fill_brush) = solid(c, &track, fill_tint(None, true, false))?;
        fill.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        fill.SetScale(Vector3 { X: 0.0, Y: 1.0, Z: 1.0 })?;
        // White, faded in and out over `PRESS.down` (as on macOS).
        let (knob, _) = solid(c, parent, (1.0, 1.0, 1.0, 1.0))?;
        knob.SetSize(Vector2 { X: KNOB, Y: KNOB })?;
        round_clip(c, &knob, (KNOB, KNOB), KNOB / 2.0)?;
        knob.SetOpacity(0.0)?;
        Ok(Progress {
            track,
            track_brush,
            clip,
            fill,
            fill_brush,
            anchor: RefCell::new(None),
            armed: Cell::new(false),
            hover: Cell::new(false),
            knob,
            scrub: Cell::new(None),
        })
    }

    /// Frame the track (and its caps) for the hover state: sprung with
    /// `anim`, or at once.
    fn place_track(&self, scale: f32, anim: Option<&Natural>) -> Result<()> {
        let (r, radius) = track_look(self.hover.get());
        frame(&self.track, r, scale, anim)?;
        let h = snap(r.h, scale);
        let radius = radius.min(h / 2.0);
        match anim {
            Some(a) => {
                motion::spring_to(&self.clip, "Size.Y", h, a)?;
                motion::spring_to(&self.clip, "CornerRadius.X", radius, a)?;
                motion::spring_to(&self.clip, "CornerRadius.Y", radius, a)
            }
            None => {
                motion::rest(&self.clip, "Size.Y", h)?;
                motion::rest(&self.clip, "CornerRadius.X", radius)?;
                motion::rest(&self.clip, "CornerRadius.Y", radius)?;
                set_round(&self.clip, (snap(r.w, scale), h), radius)
            }
        }
    }

    /// Playback is now at fraction `f` (a seek just sent): the fill runs on
    /// from there.
    fn reanchor(&self, f: f32) {
        if let Some(a) = self.anchor.borrow_mut().as_mut().filter(|a| a.duration > 0.0) {
            a.pos = f64::from(f.clamp(0.0, 1.0)) * a.duration;
            a.at = Instant::now();
        }
    }

    /// Dragging at fraction `f` (knob shown, fill held there), or not. The
    /// knob fades in / out over `PRESS.down` when the drag starts / ends.
    fn set_scrub(&self, c: &Compositor, f: Option<f32>) -> Result<()> {
        if self.scrub.replace(f).is_some() != f.is_some() {
            fade(c, &self.knob, if f.is_some() { 1.0 } else { 0.0 }, timing::PRESS.down, 0.0, true)?;
        }
        if let Some(f) = f {
            let k = knob_rect(f);
            self.knob.SetOffset(Vector3 { X: k.x, Y: k.y, Z: 0.0 })?;
            motion::stop(&self.fill, "Scale.X")?;
            self.fill.SetScale(Vector3 { X: f.clamp(0.0, 1.0), Y: 1.0, Z: 1.0 })?;
        }
        Ok(())
    }

    /// New playback state from the display. Returns true if the animation
    /// has to be re-armed (seek, pause / play, rate or track change).
    fn observe(&self, d: &Display) -> bool {
        let now = Instant::now();
        let rate = if d.rate.is_finite() && d.rate > 0.0 { d.rate } else { 1.0 };
        let track = track_identity(d);
        let rearm = match &*self.anchor.borrow() {
            None => true,
            Some(a) => {
                let expected = layout::extrapolate(a.pos, a.rate, a.playing, (now - a.at).as_secs_f64(), a.duration);
                layout::needs_rearm(
                    expected,
                    d.position,
                    a.track == track && a.duration == d.duration,
                    a.playing == d.playing,
                    a.rate == rate,
                    d.playing,
                )
            }
        };
        if rearm {
            *self.anchor.borrow_mut() =
                Some(Anchor { pos: d.position, rate, playing: d.playing, duration: d.duration, track, at: now });
        }
        rearm
    }

    /// Start the fill from where playback is now: a linear `Scale.X`
    /// keyframe animation to 1.0 over the remaining time / rate, or a still
    /// fraction when paused.
    fn arm(&self, c: &Compositor) -> Result<()> {
        if self.scrub.get().is_some() {
            // The drag owns the fill; it re-arms on release.
            return Ok(());
        }
        let Some(a) = self.anchor.borrow().clone() else { return Ok(()) };
        let pos = layout::extrapolate(a.pos, a.rate, a.playing, a.at.elapsed().as_secs_f64(), a.duration);
        self.armed.set(true);
        match layout::progress_plan(pos, a.duration, a.rate, a.playing) {
            ProgressPlan::Still(f) => {
                motion::stop(&self.fill, "Scale.X")?;
                self.fill.SetScale(Vector3 { X: f, Y: 1.0, Z: 1.0 })
            }
            ProgressPlan::Run { from, secs: s } => {
                let linear = c.CreateLinearEasingFunction()?;
                let anim = c.CreateScalarKeyFrameAnimation()?;
                anim.InsertKeyFrameWithEasingFunction(0.0, from, &linear)?;
                anim.InsertKeyFrameWithEasingFunction(1.0, 1.0, &linear)?;
                anim.SetDuration(secs(s))?;
                self.fill.StartAnimation(&HSTRING::from("Scale.X"), &anim)
            }
        }
    }

    /// Freeze the fill where it is (not visible: nothing animates).
    fn disarm(&self) -> Result<()> {
        if self.armed.replace(false) {
            motion::stop(&self.fill, "Scale.X")?;
        }
        Ok(())
    }
}

/// The island shows media (artwork, title, controls): compact or the
/// expanded Media page with something playing. Idle (clock), activities (HUD)
/// and the Shelf / Timer pages don't; a timer-only compact has no media.
fn shows_media(mode: Mode, page: Page, has_media: bool) -> bool {
    has_media
        && match mode {
            Mode::Compact => true,
            Mode::Expanded => page == Page::Media,
            Mode::Idle | Mode::Activity => false,
        }
}

/// Identity of the playing track (macOS `track_identity`).
fn track_identity(d: &Display) -> String {
    format!("{}\u{1f}{}\u{1f}{}", d.source, d.artist, d.title)
}

// ---------------------------------------------------------------- views

struct IdleView {
    root: ContainerVisual,
    /// The clock (and its battery / CPU text): changed digits roll.
    clock: DigitRow,
}

/// The compact pill's own content; its artwork and text are shared with the
/// expanded island ([`MorphView`]).
struct CompactView {
    root: ContainerVisual,
    eq: Equalizer,
    /// The timer countdown: changed digits roll.
    wing: DigitRow,
}

struct ExpandedView {
    /// Tab row + pages.
    root: ContainerVisual,
    _tabbar: ContainerVisual,
    /// The raised capsule on the selected tab, inside the recessed track
    /// (Rex tab track, `layout::tab_track`).
    capsule: ContainerVisual,
    /// The recessed track and its clip (four or five tabs wide).
    track: (SpriteVisual, CompositionRoundedRectangleGeometry),
    /// The same recessed track behind the trailing chrome (pin, output,
    /// gear; `layout::tab_track::trailing`).
    chrome_track: (SpriteVisual, CompositionRoundedRectangleGeometry),
    /// The compact equalizer carried into the expanded view, trailing the
    /// title (`media::EQ`).
    eq: Equalizer,
    /// Media, Shelf, Timer, System, Dev (the last only while it shows).
    tabs: [Button; 5],
    /// The accent dot on the Dev tab while an agent waits.
    dev_badge: SpriteVisual,
    dev_badge_brush: CompositionColorBrush,
    gear: Button,
    /// Keep expanded (pin) and the neutral capsule behind it while pinned.
    pin: Button,
    pin_capsule: SpriteVisual,
    /// Media page (its artwork and title live in [`MorphView`]).
    media: ContainerVisual,
    artist: TextSurface,
    source: TextSurface,
    elapsed: TextSurface,
    remaining: TextSurface,
    progress: Progress,
    prev: Button,
    toggle: Button,
    next: Button,
    /// Previous / current / next lyric lines (and the karaoke fill).
    lyrics: crate::lyric_area::LyricArea,
    /// The current line's translation, under the lyric.
    translation: CrossText,
    /// Per-track lyric offset nudge [− value +] (with the lyric row).
    nudge: ContainerVisual,
    nudge_earlier: Button,
    nudge_value: Button,
    nudge_later: Button,
    /// Page containers of the Shelf, Timer and System Monitor ([`crate::pages`] fills them).
    shelf: ContainerVisual,
    timer: ContainerVisual,
    system: ContainerVisual,
    /// The Dev page's container (`dev_page_view`).
    dev: ContainerVisual,
}

/// Shared elements of the compact pill and the expanded Media page (W4,
/// [`crate::morph`]): above both mode roots, in island DIPs. The root fades
/// and scales like a mode root when the island leaves Compact / Expanded.
struct MorphView {
    root: ContainerVisual,
    art: SharedMotion,
    /// Compact artwork (or the timer glyph), in `art.slots[0]`.
    art_compact: Artwork,
    /// Expanded artwork, in `art.slots[1]`.
    art_expanded: Artwork,
    title: SharedMotion,
    /// Compact title or lyric line(s), with the lyric transition; `title.slots[0]`.
    text: CrossText,
    /// The karaoke fill over a one-line compact lyric, in `title.slots[0]`.
    text_fill: crate::lyric_area::KaraokeFill,
    /// Expanded title (marquee); `title.slots[1]`.
    title_expanded: TextSurface,
}

/// What the activity presentation draws: the pill's parts or one card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Face {
    Pill,
    Banner,
    Alert,
    Command,
    Ask,
}

impl Face {
    const ALL: [Face; 5] = [Face::Pill, Face::Banner, Face::Alert, Face::Command, Face::Ask];
}

/// How a redraw changes the activity's face ([`face_swap`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FaceSwap {
    /// Same face: drawn in place.
    Same,
    /// A first face, or off screen: set at once.
    AtOnce,
    /// On screen: this old face fades out now, the new one comes in once
    /// the shape allows (`Island::apply`, `morph::content_hold`) — a card
    /// ending into the resting pill, a banner over a pill (audit 2 #2, #3).
    Fade(Face),
    /// Same face redrawn on screen for a taller card (a banner replacing a
    /// banner): hidden, it comes in once the shape allows, as `Fade`.
    Hold,
}

/// `grows`: the face is redrawn for a taller card (a new banner's body
/// wraps to more lines).
fn face_swap(prev: Option<Face>, now: Face, on_screen: bool, grows: bool) -> FaceSwap {
    match prev {
        Some(Face::Banner) if now == Face::Banner && on_screen && grows => FaceSwap::Hold,
        Some(p) if p == now => FaceSwap::Same,
        Some(p) if on_screen => FaceSwap::Fade(p),
        _ => FaceSwap::AtOnce,
    }
}

struct ActivityView {
    root: ContainerVisual,
    /// One host per [`Face`] (the pill's parts, then each card's view): the
    /// face swap fades and scales these, never the views inside.
    hosts: [ContainerVisual; 5],
    /// The face drawn now, the one still fading out, and whether the
    /// current one waits for `Island::apply` to bring it in.
    face: Cell<Option<Face>>,
    fading: Cell<Option<Face>>,
    face_pending: Cell<bool>,
    /// Holds the icon; carries the attention bounce (Scale about the icon's centre).
    icon_root: ContainerVisual,
    icon: TextSurface,
    text: TextSurface,
    /// Mono level value after the bar; changed digits roll.
    value: DigitRow,
    track: ContainerVisual,
    track_clip: CompositionRoundedRectangleGeometry,
    /// Track background (Quaternary; brighter under High Contrast).
    track_brush: CompositionColorBrush,
    fill: SpriteVisual,
    fill_brush: CompositionColorBrush,
    /// Level the fill springs to (a repeat of the same level doesn't restart it).
    /// `None` while no activity shows.
    level: Cell<Option<f32>>,
    /// Kind of the activity on screen ([`live::kind`]); `None` while none
    /// shows. A kind change restarts the value (no roll across kinds).
    kind: RefCell<Option<String>>,
    /// What was last announced to screen readers ([`split::Spoken`]).
    spoken: RefCell<split::Spoken>,
    /// The alert card's parts (drawn instead of the pill's for an
    /// alert-worthy activity, [`polish::alert_for`]).
    alert: AlertView,
    /// The notification banner (drawn instead of the parts above while the
    /// attached activity is a banner).
    banner: banner_view::BannerView,
    /// An AI agent's permission request (drawn instead of the parts above).
    ask: ask_view::AskView,
    /// The compact command card (drawn instead of the parts above while the
    /// attached activity carries a [`CommandLook`]).
    command: command_view::CommandView,
    /// The parts are laid out for a download (`Some(has a level)`), not the
    /// plain pill (`glance::download_rects`).
    labeled: Cell<Option<bool>>,
}

struct BubbleView {
    /// Moves and fades (the neck's expressions read its `Offset` and
    /// `Opacity` and squash-stretch its `Scale`).
    root: ContainerVisual,
    /// The round glass and its content inside `root`: materializes
    /// (`Island::materialize_bubble`) on its own `Scale`, so the grow never
    /// fights the neck's.
    body: ContainerVisual,
    _rim: ShapeVisual,
    /// 1 DIP border (none; the system-colour outline under High
    /// Contrast). The fill is the island's material either way.
    rim_brush: CompositionColorBrush,
    /// Media artwork ([`Bubble::Media`]).
    art: Artwork,
    /// Timer / activity glyph (the other bubbles).
    glyph: TextSurface,
    /// Split out (as of the last layout).
    out: Cell<bool>,
}

/// Glyph size in the 30 DIP bubble (shared with macOS).
const BUBBLE_GLYPH_PT: f32 = dyn_style::layout::BUBBLE_GLYPH_PT;

/// The trailing side's symbol in its 20 DIP glyph box (Segoe glyphs draw
/// smaller per em than SF Symbols).
const PAIR_GLYPH_PT: f32 = 15.0;
/// The ring's inner symbol (the download arrow).
const PAIR_RING_GLYPH_PT: f32 = 8.0;
/// The trailing value ("12:04", "42%"): the mono times style.
const PAIR_VALUE: TextStyle = token(TextRole::Times).align(HAlign::Left);
/// The timer's digits: orange, like its ring and the compact wing.
const PAIR_TIMER_VALUE: TextStyle = {
    let mut s = PAIR_VALUE;
    s.color = SYSTEM_ORANGE;
    s
};
/// The `×n` badge over the glyph's corner (folded agent sessions).
const PAIR_BADGE: TextStyle = TextStyle::mono(9.0, 1.0).align(HAlign::Left);
/// The ring's track behind the arc.
const PAIR_RING_TRACK: Rgba = (1.0, 1.0, 1.0, 0.18);

/// One face of the trailing side: glyph box (artwork, symbol or ring) and
/// value (digits or the equalizer). Two alternate, so a member replaced in
/// place cross-fades.
struct PairFace {
    root: ContainerVisual,
    art: Artwork,
    glyph: TextSurface,
    ring: ShapeVisual,
    ring_geo: windows::UI::Composition::CompositionEllipseGeometry,
    ring_brush: CompositionColorBrush,
    inner: TextSurface,
    /// White digits, and the timer's orange ones (one shows).
    value: DigitRow,
    timer_value: DigitRow,
    eq: Equalizer,
    badge: TextSurface,
    /// The member drawn here.
    member: Cell<Option<dyn_core::pair::Member>>,
    /// The ring as last started.
    ring_state: Cell<Option<RingRun>>,
}

/// A trailing ring as last started: running (draining to 0 over `secs`)
/// or still at `fraction`, from clock second `at`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RingRun {
    running: bool,
    fraction: f32,
    secs: f64,
    at: f64,
}

/// Whether the ring must restart to show `fraction` with `left` seconds
/// to go (`running`) at clock second `now`: a first draw, a pause or
/// resume, a paused ring that moved, or a run that isn't where the last
/// animation is now — a run replaced, or one that started part-way
/// (audit 2 #7: it stayed a full circle).
fn ring_restarts(last: Option<RingRun>, running: bool, fraction: f32, left: f64, now: f64) -> bool {
    let Some(r) = last else { return true };
    if r.running != running {
        return true;
    }
    if !running {
        return (r.fraction - fraction).abs() > 0.001;
    }
    let left_now = (r.secs - (now - r.at).max(0.0)).max(0.0);
    let fraction_now = if r.secs > 0.0 { r.fraction * (left_now / r.secs) as f32 } else { 0.0 };
    (left_now - left).abs() > 1.5 || (fraction_now - fraction).abs() > 0.02
}

impl PairFace {
    fn new(r: &Renderer, parent: &ContainerVisual) -> Result<PairFace> {
        use windows::UI::Composition::CompositionStrokeCap;
        let c = r.compositor();
        let root = container(c, parent)?;
        root.SetOpacity(0.0)?;
        let art = Artwork::new(r, &root, label(Label::Quaternary))?;
        let glyph = TextSurface::new(r, TextStyle::icon(PAIR_GLYPH_PT, label(Label::Primary)))?;
        add(&root, glyph.visual())?;
        let g = dyn_style::pair::GLYPH;
        let stroke = dyn_style::pair::RING_STROKE;
        let ring = c.CreateShapeVisual()?;
        ring.SetSize(Vector2 { X: g, Y: g })?;
        let ellipse = || -> Result<windows::UI::Composition::CompositionEllipseGeometry> {
            let e = c.CreateEllipseGeometry()?;
            e.SetCenter(Vector2 { X: g / 2.0, Y: g / 2.0 })?;
            e.SetRadius(Vector2 { X: (g - stroke) / 2.0, Y: (g - stroke) / 2.0 })?;
            Ok(e)
        };
        let track = c.CreateSpriteShapeWithGeometry(&ellipse()?)?;
        track.SetStrokeBrush(&c.CreateColorBrushWithColor(color(PAIR_RING_TRACK))?)?;
        track.SetStrokeThickness(stroke)?;
        // The path starts at 12 and runs clockwise: `TrimEnd` retracts the
        // arc towards 12 (the Timer page's ring).
        let ring_geo = ellipse()?;
        let arc = c.CreateSpriteShapeWithGeometry(&ring_geo)?;
        let ring_brush = c.CreateColorBrushWithColor(color(SYSTEM_ORANGE))?;
        arc.SetStrokeBrush(&ring_brush)?;
        arc.SetStrokeThickness(stroke)?;
        arc.SetStrokeStartCap(CompositionStrokeCap::Round)?;
        arc.SetStrokeEndCap(CompositionStrokeCap::Round)?;
        ring.Shapes()?.Append(&track)?;
        ring.Shapes()?.Append(&arc)?;
        add(&root, &ring)?;
        ring.SetIsVisible(false)?;
        let inner = TextSurface::new(r, TextStyle::icon(PAIR_RING_GLYPH_PT, label(Label::Primary)))?;
        add(&root, inner.visual())?;
        let value = DigitRow::new(r, &root, PAIR_VALUE)?;
        let timer_value = DigitRow::new(r, &root, PAIR_TIMER_VALUE)?;
        let eq = Equalizer::new(c, &root)?;
        eq.root.SetIsVisible(false)?;
        let badge = TextSurface::new(r, PAIR_BADGE)?;
        add(&root, badge.visual())?;
        for p in ["Scale.X", "Scale.Y"] {
            motion::rest(&root, p, 1.0)?;
        }
        Ok(PairFace {
            root,
            art,
            glyph,
            ring,
            ring_geo,
            ring_brush,
            inner,
            value,
            timer_value,
            eq,
            badge,
            member: Cell::new(None),
            ring_state: Cell::new(None),
        })
    }

    /// Start the ring again when it isn't where `p` says ([`ring_restarts`];
    /// always when `fresh`): one linear key frame from the fraction now to 0
    /// over the time left, run by the compositor. Called per draw and per
    /// timer second — never per frame.
    fn sync_ring(&self, c: &Compositor, p: &PairSlot, fresh: bool) -> Result<()> {
        let dyn_core::pair::Glyph::Ring { fraction, .. } = p.content.glyph else { return Ok(()) };
        let running = p.ring_secs.is_some();
        let left = p.ring_secs.unwrap_or(0.0);
        let now = crate::controller::clock_now();
        if !fresh && !ring_restarts(self.ring_state.get(), running, fraction, left, now) {
            return Ok(());
        }
        self.ring_state.set(Some(RingRun { running, fraction, secs: left, at: now }));
        motion::stop(&self.ring_geo, "TrimEnd")?;
        match p.ring_secs.filter(|s| *s > 0.0) {
            Some(secs) => {
                let a = c.CreateScalarKeyFrameAnimation()?;
                a.InsertKeyFrame(0.0, fraction)?;
                a.InsertKeyFrameWithEasingFunction(1.0, 0.0, &c.CreateLinearEasingFunction()?)?;
                a.SetDuration(secs_span(secs))?;
                self.ring_geo.StartAnimation(&HSTRING::from("TrimEnd"), &a)
            }
            None => self.ring_geo.SetTrimEnd(fraction),
        }
    }

    /// Place the parts: `glyph` and `value` boxes in the segment's coordinates.
    fn layout(&self, glyph: Rect, value: Rect, k: f32) -> Result<()> {
        self.art.set_frame(glyph, dyn_style::pair::ART_RADIUS, k, None)?;
        self.glyph.set_frame(glyph)?;
        self.ring.SetOffset(Vector3 { X: snap(glyph.x, k), Y: snap(glyph.y, k), Z: 0.0 })?;
        self.inner.set_frame(glyph)?;
        self.value.set_frame(value)?;
        self.timer_value.set_frame(value)?;
        self.eq.root.SetOffset(Vector3 { X: snap(value.x, k), Y: snap(value.y, k), Z: 0.0 })?;
        self.badge.set_frame(Rect::new(glyph.right() - 6.0, glyph.y - 5.0, 18.0, 11.0))?;
        // The arrival bounce works about the glyph's centre.
        self.root.SetCenterPoint(Vector3 { X: glyph.x + glyph.w / 2.0, Y: glyph.y + glyph.h / 2.0, Z: 0.0 })
    }

    /// Draw `p`. `roll`: a changed value rolls (on screen, same member);
    /// otherwise it is set at once.
    fn fill(&self, c: &Compositor, p: &PairSlot, art: Option<Rc<[u8]>>, eq_tint: Rgba, roll: bool, springs: &Springs) -> Result<()> {
        use dyn_core::pair::{Glyph, Member};
        let fresh = self.member.replace(Some(p.member)) != Some(p.member);
        let tint = rgb_a(p.tint, 1.0);
        let glyph = p.content.glyph;
        self.art.root.SetIsVisible(matches!(glyph, Glyph::Art { .. }))?;
        if let Glyph::Art { dim } = glyph {
            self.art.set_image(art, true)?;
            self.art.root.SetOpacity(if dim { dyn_style::pair::PAUSED_ART_ALPHA } else { 1.0 })?;
        }
        // An empty label hides itself.
        if matches!(glyph, Glyph::Symbol(_)) {
            self.glyph.set_style(TextStyle::icon(PAIR_GLYPH_PT, tint))?;
            self.glyph.set_text(&glyph_str(&p.icon))?;
        } else {
            self.glyph.set_text("")?;
        }
        match glyph {
            Glyph::Ring { symbol, .. } => {
                self.ring.SetIsVisible(true)?;
                self.ring_brush.SetColor(color(tint))?;
                self.inner.set_text(&symbol.map(glyph_str).unwrap_or_default())?;
                self.sync_ring(c, p, fresh)?;
            }
            _ => {
                if self.ring_state.take().is_some_and(|r| r.running) {
                    motion::stop(&self.ring_geo, "TrimEnd")?;
                }
                self.ring.SetIsVisible(false)?;
                self.inner.set_text("")?;
            }
        }
        let text = p.content.value.clone().unwrap_or_default();
        let timer = p.member == Member::Timer;
        let (show, hide) = if timer { (&self.timer_value, &self.value) } else { (&self.value, &self.timer_value) };
        hide.set_text(c, "", digits::Change::Jump)?;
        let dir = if timer { dyn_style::roll::RollDir::Down } else { dyn_style::roll::RollDir::Up };
        let how = if fresh { digits::Change::Jump } else { digits::change_for(&show.text(), &text, roll, springs, Some(dir)) };
        show.set_text(c, &text, how)?;
        self.eq.root.SetIsVisible(p.content.eq)?;
        self.eq.set_tint(eq_tint)?;
        self.badge.set_text(&p.content.badge.map(|n| format!("\u{d7}{n}")).unwrap_or_default())
    }
}

/// Seconds as a Composition `TimeSpan`.
fn secs_span(s: f64) -> windows::Foundation::TimeSpan {
    secs(s)
}

/// Side by side ([`PairSlot`]): the hairline and the trailing segment.
struct PairView {
    /// On while the island shows Compact or Activity (moves with them).
    root: ContainerVisual,
    /// The divider and the segment: in and out with the trailing side.
    slot: ContainerVisual,
    divider: SpriteVisual,
    divider_brush: CompositionColorBrush,
    /// The segment (scales about its trailing edge as it comes and goes).
    seg: ContainerVisual,
    faces: [PairFace; 2],
    front: Cell<usize>,
}

/// The pair's trailing side as a `dyn_core::pair::View` (the leading side
/// is a stand-in: only the trailing one is compared).
fn trailing_view(p: Option<&PairSlot>) -> dyn_core::pair::View {
    use dyn_core::activity::Slot as ArbSlot;
    use dyn_core::pair::{Member, Occupant, View};
    let lead = Occupant { member: Member::Media, slot: ArbSlot::Media, count: 1 };
    match p {
        Some(p) => View::Pair { leading: lead, trailing: Occupant { member: p.member, slot: ArbSlot::Media, count: 1 } },
        None => View::Single(lead),
    }
}

/// How the trailing side changed (`dyn_core::pair::changes`).
fn trailing_change(old: Option<&PairSlot>, new: Option<&PairSlot>) -> dyn_core::pair::Change {
    dyn_core::pair::changes(trailing_view(old), trailing_view(new)).1
}

/// One-shot timer id ([`Panel::start_timer`]): a bubble merge has settled
/// ([`Island::neck_settled`]).
pub const NECK_TIMER: usize = 7;

/// The bridge neck between the island and the split bubble
/// ([`crate::split`]): a capsule of the island's material (a container
/// clipped to the capsule geometry) under the island and the bubble, which
/// hide its ends, whose offset, size and corner radius - and the bubble's
/// squash-stretch and the neck's opacity - are compositor expressions over
/// the springing island (`Offset`, `Size`) and bubble (`Offset`, `Opacity`).
/// Bound once per on-switch from one expression template; nothing runs on
/// the CPU per frame. Off (reduce motion, no spring): stopped and hidden.
struct Neck {
    visual: ContainerVisual,
    geometry: CompositionRoundedRectangleGeometry,
    /// The template (reference parameters `island`, `bubble`); each start
    /// copies it with the expression of the moment.
    expr: ExpressionAnimation,
    on: Cell<bool>,
    /// Binding failed once: stay off (cross-fade).
    failed: Cell<bool>,
}

impl Neck {
    fn new(c: &Compositor, glass: &Glass, bubble: &ContainerVisual) -> Result<Neck> {
        let visual = c.CreateContainerVisual()?;
        visual.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let geometry = c.CreateRoundedRectangleGeometry()?;
        geometry.SetSize(Vector2 { X: 0.0, Y: 0.0 })?;
        visual.SetClip(&c.CreateGeometricClipWithGeometry(&geometry)?)?;
        glass.add_material(&visual)?;
        visual.SetIsVisible(false)?;
        // Under the bubble, which is under the island (all above the
        // shadow): the island covers the neck's left end, the bubble its
        // right end; the same material, so no band where they overlap.
        let island = glass.shape.island();
        glass.root().Children()?.InsertBelow(&visual, bubble)?;
        let expr = c.CreateExpressionAnimation()?;
        expr.SetReferenceParameter(&HSTRING::from(NeckExpr::ISLAND), &island.cast::<CompositionObject>()?)?;
        expr.SetReferenceParameter(&HSTRING::from(NeckExpr::BUBBLE), &bubble.cast::<CompositionObject>()?)?;
        Ok(Neck { visual, geometry, expr, on: Cell::new(false), failed: Cell::new(false) })
    }

    /// Bind (`want`) or release the expressions; `bubble` is the bubble's
    /// root (its `Scale` squash-stretches while on, rests at 1 when off).
    /// Returns whether the neck is on. If binding fails (an expression the
    /// compositor rejects) it is logged once and the neck stays off for
    /// good: the bubble cross-fades instead, the island keeps working.
    fn set_on(&self, want: bool, bubble: &ContainerVisual) -> bool {
        let want = want && !self.failed.get();
        if self.on.get() == want {
            return want;
        }
        let r = if want { self.bind(bubble) } else { Ok(()) };
        if let Err(e) = r {
            eprintln!("22nd Dynamic: split neck off (expression failed): {e}");
            self.failed.set(true);
        }
        let on = want && !self.failed.get();
        if !on {
            // Best effort: whatever did start is stopped, the bubble round.
            let _ = self.release(bubble);
        }
        self.on.set(on);
        on
    }

    fn targets(&self, bubble: &ContainerVisual) -> Result<[(CompositionObject, &'static str, String); 5]> {
        let g: CompositionObject = self.geometry.cast()?;
        let v: CompositionObject = self.visual.cast()?;
        let b: CompositionObject = bubble.cast()?;
        Ok([
            (g.clone(), "Offset", NeckExpr::offset()),
            (g.clone(), "Size", NeckExpr::size()),
            (g, "CornerRadius", NeckExpr::corner()),
            (v, "Opacity", NeckExpr::opacity()),
            (b, "Scale", NeckExpr::scale()),
        ])
    }

    fn bind(&self, bubble: &ContainerVisual) -> Result<()> {
        for (target, property, expression) in self.targets(bubble)? {
            self.expr.SetExpression(&HSTRING::from(expression.as_str()))?;
            target.StartAnimation(&HSTRING::from(property), &self.expr)?;
        }
        self.visual.SetIsVisible(true)
    }

    fn release(&self, bubble: &ContainerVisual) -> Result<()> {
        for (target, property, _) in self.targets(bubble)? {
            target.StopAnimation(&HSTRING::from(property))?;
        }
        bubble.SetScale(Vector3 { X: 1.0, Y: 1.0, Z: 1.0 })?;
        self.geometry.SetSize(Vector2 { X: 0.0, Y: 0.0 })?;
        self.visual.SetIsVisible(false)
    }
}

struct DotsView {
    root: ContainerVisual,
    cam: SpriteVisual,
    mic: SpriteVisual,
}

struct Views {
    idle: IdleView,
    compact: CompactView,
    expanded: ExpandedView,
    morph: MorphView,
    activity: ActivityView,
    /// Side by side: the trailing segment (above the compact / activity content).
    pair: PairView,
    bubble: BubbleView,
    neck: Neck,
    dots: DotsView,
    /// Shelf and Timer visuals, inside `expanded.shelf` / `.timer`.
    pages: crate::pages::Pages,
    /// Shuffle / repeat, the output button and picker ([`extras`]).
    extras: extras::MediaExtras,
    /// The Dev page's rows, inside `expanded.dev`.
    dev_page: dev_page_view::DevPageView,
}

impl Views {
    fn build(r: &Renderer, glass: &Glass) -> Result<Views> {
        let c = r.compositor();
        let content = &glass.content;
        let text = |style: TextStyle, parent: &ContainerVisual| -> Result<TextSurface> {
            let t = TextSurface::new(r, style)?;
            add(parent, t.visual())?;
            Ok(t)
        };
        let icon = |symbol: &str, size: f32, tint: Rgba, parent: &ContainerVisual| -> Result<TextSurface> {
            let t = text(TextStyle::icon(size, tint), parent)?;
            t.set_text(&glyph_str(symbol))?;
            Ok(t)
        };

        let idle = {
            let root = container(c, content)?;
            let clock = DigitRow::new(r, &root, IDLE_CLOCK)?;
            IdleView { root, clock }
        };

        let compact = {
            let root = container(c, content)?;
            let eq = Equalizer::new(c, &root)?;
            let wing = DigitRow::new(r, &root, COMPACT_WING)?;
            CompactView { root, eq, wing }
        };

        let expanded = {
            let root = container(c, content)?;
            let tabbar = container(c, &root)?;
            // Below the glyphs: the recessed track, and the raised capsule
            // placed on the selected tab by `layout_content`.
            let track = tab_track(c, &tabbar)?;
            let chrome_track = tab_track(c, &tabbar)?;
            set_chrome_track(&chrome_track.0, &chrome_track.1, false)?;
            let capsule = tab_capsule(c, &tabbar)?;
            let cap0 = layout::tab_track::capsule(0);
            capsule.SetOffset(Vector3 { X: cap0.x, Y: cap0.y, Z: 0.0 })?;
            let (cw, ch) = layout::TAB_CAPSULE;
            let button = |symbol: &str, size: f32, tint: Rgba, parent: &ContainerVisual| -> Result<Button> {
                let t = TextSurface::new(r, TextStyle::icon(size, tint))?;
                t.set_text(&glyph_str(symbol))?;
                Button::glyph(c, parent, t, size, None)
            };
            let on = label(Label::Primary);
            let pt = layout::TAB_GLYPH_PT;
            let tabs = [
                button("music.note", pt[0], on, &tabbar)?,
                button("tray.full.fill", pt[1], on, &tabbar)?,
                button("timer", pt[2], on, &tabbar)?,
                button("cpu", pt[3], on, &tabbar)?,
                button(dyn_style::dev_page::TAB_ICON, pt[4], on, &tabbar)?,
            ];
            // The Dev tab shows once the settings say so (`Island::set_dev_tab`).
            tabs[4].root.SetIsVisible(false)?;
            let (dev_badge, dev_badge_brush) = solid(c, &tabbar, (1.0, 1.0, 1.0, 1.0))?;
            let br = dev_badge_rect();
            dev_badge.SetOffset(Vector3 { X: br.x, Y: br.y, Z: 0.0 })?;
            dev_badge.SetSize(Vector2 { X: br.w, Y: br.h })?;
            round_clip(c, &dev_badge, (br.w, br.h), br.w / 2.0)?;
            dev_badge.SetIsVisible(false)?;
            for (n, t) in tabs.iter().enumerate() {
                t.set_frame(tab_glyph_rect(n))?;
                t.label.visual().SetOpacity(reveal::tab_opacity(n == 0, false, false))?;
            }
            let gear = button("gearshape.fill", layout::GEAR_GLYPH_PT, on, &tabbar)?;
            gear.set_frame(layout::gear_rect())?;
            gear.label.visual().SetOpacity(reveal::opacity(false, false))?;
            // The pin: a neutral capsule (like the selected tab's) lights up behind it while pinned.
            let (pin_capsule, _) = solid(c, &tabbar, (1.0, 1.0, 1.0, look::TAB_CAPSULE_WHITE as f32))?;
            pin_capsule.SetSize(Vector2 { X: cw, Y: ch })?;
            round_clip(c, &pin_capsule, (cw, ch), layout::TAB_CAPSULE_RADIUS)?;
            let pc = layout::pin_capsule_rect(false);
            pin_capsule.SetOffset(Vector3 { X: pc.x, Y: pc.y, Z: 0.0 })?;
            pin_capsule.SetOpacity(0.0)?;
            let pin = button("pin", layout::PIN_GLYPH_PT, on, &tabbar)?;
            pin.set_frame(layout::pin_rect(false))?;
            pin.label.visual().SetOpacity(reveal::pin_opacity(false, false, false))?;

            let media_root = container(c, &root)?;
            media_root.SetOffset(Vector3 { X: 0.0, Y: TAB_ROW, Z: 0.0 })?;
            let eq = Equalizer::new(c, &media_root)?;
            eq.root.SetOffset(Vector3 { X: media::EQ.x, Y: media::EQ.y, Z: 0.0 })?;
            let artist = text(ARTIST, &media_root)?;
            let source = text(SOURCE, &media_root)?;
            let elapsed = text(ELAPSED, &media_root)?;
            let remaining = text(REMAINING, &media_root)?;
            let progress = Progress::new(c, &media_root)?;
            let prev = button("backward.fill", BUTTON_SMALL, label(Label::Primary), &media_root)?;
            let toggle = {
                let style = TextStyle::icon(BUTTON_BIG, label(Label::Primary));
                let t = TextSurface::new(r, style)?;
                t.set_text(&glyph_str("play.fill"))?;
                // Play ⇄ pause swap with the symbol "replace" effect.
                Button::glyph(c, &media_root, t, BUTTON_BIG, Some(TextSurface::new(r, style)?))?
            };
            let next = button("forward.fill", BUTTON_SMALL, label(Label::Primary), &media_root)?;
            let lyrics = crate::lyric_area::LyricArea::new(r, &media_root, LYRIC)?;
            let translation = CrossText::new(r, &media_root, TRANSLATION)?;
            translation.root.SetOpacity(0.0)?;
            let nudge = container(c, &media_root)?;
            nudge.SetOpacity(0.0)?;
            let text_button = |style: TextStyle, s: &str| -> Result<Button> {
                let t = TextSurface::new(r, style)?;
                t.set_text(s)?;
                Button::new(c, &nudge, t)
            };
            let nudge_earlier = text_button(NUDGE_SIGN, "\u{2212}")?;
            let nudge_value = text_button(NUDGE_VALUE, "0.0s")?;
            let nudge_later = text_button(NUDGE_SIGN, "+")?;

            let page = || -> Result<ContainerVisual> {
                let p = container(c, &root)?;
                p.SetOffset(Vector3 { X: 0.0, Y: TAB_ROW, Z: 0.0 })?;
                p.SetOpacity(0.0)?;
                Ok(p)
            };
            let shelf = page()?;
            let timer = page()?;
            let system = page()?;
            let dev = page()?;
            ExpandedView {
                root,
                _tabbar: tabbar,
                capsule,
                track,
                chrome_track,
                eq,
                tabs,
                dev_badge,
                dev_badge_brush,
                gear,
                pin,
                pin_capsule,
                media: media_root,
                artist,
                source,
                elapsed,
                remaining,
                progress,
                prev,
                toggle,
                next,
                lyrics,
                translation,
                nudge,
                nudge_earlier,
                nudge_value,
                nudge_later,
                shelf,
                timer,
                system,
                dev,
            }
        };

        let pages = crate::pages::Pages::new(r, &expanded.shelf, &expanded.timer, &expanded.system)?;
        let dev_page = dev_page_view::DevPageView::build(r, &expanded.dev)?;

        // Above the compact and expanded roots, below the activity.
        let morph = {
            let root = container(c, content)?;
            let art = SharedMotion::new(c, &root)?;
            let art_compact = Artwork::new(r, &art.slots[0], label(Label::Quaternary))?;
            let art_expanded = Artwork::new(r, &art.slots[1], label(Label::Quaternary))?;
            let title = SharedMotion::new(c, &root)?;
            let text_s = CrossText::new(r, &title.slots[0], COMPACT_TEXT)?;
            text_s.set_overflow(Overflow::Fade)?;
            // The fill rides the incoming line's leg (`CrossText::follow`):
            // a lit part of the new line never shows over the old one.
            let fill_host = container(c, &title.slots[0])?;
            text_s.follow(fill_host.clone());
            let text_fill = crate::lyric_area::KaraokeFill::new(r, &fill_host, COMPACT_TEXT)?;
            let title_expanded = text(TITLE, &title.slots[1])?;
            title_expanded.set_overflow(Overflow::Marquee)?;
            MorphView { root, art, art_compact, art_expanded, title, text: text_s, text_fill, title_expanded }
        };
        // The picker sheet: above the shared artwork / title, below the activity.
        let extras = extras::MediaExtras::build(r, &expanded._tabbar, &expanded.media, content)?;

        let activity = {
            let root = container(c, content)?;
            let hosts = [container(c, &root)?, container(c, &root)?, container(c, &root)?, container(c, &root)?, container(c, &root)?];
            for h in &hosts {
                for p in ["Opacity", "Scale.X", "Scale.Y"] {
                    motion::rest(h, p, 1.0)?;
                }
            }
            let parts = &hosts[Face::Pill as usize];
            let icon_root = container(c, parts)?;
            let icon_s = icon("speaker.wave.2.fill", ACTIVITY_GLYPH, label(Label::Primary), &icon_root)?;
            for p in ["Scale.X", "Scale.Y"] {
                motion::rest(&icon_root, p, 1.0)?;
            }
            let text_s = text(ACTIVITY_TEXT, parts)?;
            let value = DigitRow::new(r, parts, ACTIVITY_VALUE)?;
            let track = container(c, parts)?;
            // Resized (with fully round caps) by `layout_content`.
            let track_clip = round_clip(c, &track, (1.0, 1.0), 0.5)?;
            let (bg, track_brush) = solid(c, &track, label(Label::Quaternary))?;
            bg.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
            let (fill, fill_brush) = solid(c, &track, label(Label::Primary))?;
            fill.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
            fill.SetScale(Vector3 { X: 0.0, Y: 1.0, Z: 1.0 })?;
            let banner = banner_view::BannerView::build(r, &hosts[Face::Banner as usize])?;
            let alert = AlertView::build(r, &hosts[Face::Alert as usize])?;
            let ask = ask_view::AskView::build(r, &hosts[Face::Ask as usize])?;
            let command = command_view::CommandView::build(r, &hosts[Face::Command as usize])?;
            ActivityView {
                root,
                hosts,
                face: Cell::new(None),
                fading: Cell::new(None),
                face_pending: Cell::new(false),
                icon_root,
                icon: icon_s,
                text: text_s,
                value,
                track,
                track_clip,
                track_brush,
                fill,
                fill_brush,
                level: Cell::new(None),
                kind: RefCell::new(None),
                spoken: RefCell::new(split::Spoken::default()),
                banner,
                alert,
                ask,
                command,
                labeled: Cell::new(None),
            }
        };

        let pair = {
            let root = container(c, content)?;
            root.SetOpacity(0.0)?;
            let slot = container(c, &root)?;
            slot.SetOpacity(0.0)?;
            let line = dyn_style::pair::DIVIDER;
            let (divider, divider_brush) = solid(c, &slot, (1.0, 1.0, 1.0, line.alpha))?;
            let seg = container(c, &slot)?;
            for p in ["Scale.X", "Scale.Y"] {
                motion::rest(&seg, p, 1.0)?;
            }
            let faces = [PairFace::new(r, &seg)?, PairFace::new(r, &seg)?];
            PairView { root, slot, divider, divider_brush, seg, faces, front: Cell::new(0) }
        };

        let bubble = {
            // Under the island: while it still overlaps the island's right
            // cap (splitting, merging) the island and its content stay on
            // top, so the bubble never covers the EQ / HUD value.
            let root = c.CreateContainerVisual()?;
            glass.root().Children()?.InsertBelow(&root, glass.shape.island())?;
            root.SetSize(Vector2 { X: BUBBLE, Y: BUBBLE })?;
            root.SetOpacity(0.0)?;
            // Squash-stretch (`crate::split::stretch`) pulls toward the island:
            // about the right edge's middle.
            root.SetCenterPoint(Vector3 { X: BUBBLE, Y: BUBBLE / 2.0, Z: 0.0 })?;
            // Clipped round itself, so the circle stays round while it scales.
            let body = c.CreateContainerVisual()?;
            body.SetSize(Vector2 { X: BUBBLE, Y: BUBBLE })?;
            add(&root, &body)?;
            round_clip(c, &body, (BUBBLE, BUBBLE), BUBBLE / 2.0)?;
            for p in ["Scale.X", "Scale.Y"] {
                motion::rest(&body, p, 1.0)?;
            }
            // The island's material: one piece of glass with it and the neck.
            glass.add_material(&body)?;
            // Framed for the current scale by `Island::layout_bubble_art`.
            let art = Artwork::new(r, &body, label(Label::Quaternary))?;
            // 1 DIP border (white 0.16), like the macOS layer border.
            let rim = c.CreateShapeVisual()?;
            rim.SetSize(Vector2 { X: BUBBLE, Y: BUBBLE })?;
            let circle = c.CreateEllipseGeometry()?;
            circle.SetCenter(Vector2 { X: BUBBLE / 2.0, Y: BUBBLE / 2.0 })?;
            circle.SetRadius(Vector2 { X: BUBBLE / 2.0 - 0.5, Y: BUBBLE / 2.0 - 0.5 })?;
            let stroke = c.CreateSpriteShapeWithGeometry(&circle)?;
            let rim_brush = c.CreateColorBrushWithColor(color(BUBBLE_BORDER))?;
            stroke.SetStrokeBrush(&rim_brush)?;
            stroke.SetStrokeThickness(1.0)?;
            rim.Shapes()?.Append(&stroke)?;
            let glyph = text(TextStyle::icon(BUBBLE_GLYPH_PT, label(Label::Primary)), &body)?;
            glyph.set_frame(Rect::new(0.0, 0.0, BUBBLE, BUBBLE))?;
            add(&body, &rim)?;
            BubbleView { root, body, _rim: rim, rim_brush, art, glyph, out: Cell::new(false) }
        };
        let neck = Neck::new(c, glass, &bubble.root)?;

        let dots = {
            let root = container(c, &glass.overlay)?;
            root.SetOpacity(0.0)?;
            let dot = |fill: Rgba| -> Result<SpriteVisual> {
                let (d, _) = solid(c, &root, fill)?;
                d.SetSize(Vector2 { X: 6.0, Y: 6.0 })?;
                round_clip(c, &d, (6.0, 6.0), 3.0)?;
                Ok(d)
            };
            let cam = dot(SYSTEM_GREEN)?;
            let mic = dot(SYSTEM_ORANGE)?;
            DotsView { root, cam, mic }
        };

        Ok(Views { idle, compact, expanded, morph, activity, pair, bubble, neck, dots, pages, extras, dev_page })
    }

    fn roots(&self) -> [(&ContainerVisual, Mode); 4] {
        [
            (&self.idle.root, Mode::Idle),
            (&self.compact.root, Mode::Compact),
            (&self.expanded.root, Mode::Expanded),
            (&self.activity.root, Mode::Activity),
        ]
    }
}

// ---------------------------------------------------------------- island

/// Field order is drop order: content surfaces, then the renderer, then the
/// visual tree (and its window target), then the windows it renders into.
pub struct Island {
    views: Views,
    renderer: Renderer,
    glass: Glass,
    panel: Panel,
    mode: Cell<Mode>,
    page: Cell<Page>,
    display: RefCell<Display>,
    /// Settings as last applied ([`Island::apply_settings`]; defaults until then).
    cfg: RefCell<Config>,
    /// Current artwork bytes (shared by the compact, expanded and bubble art).
    artwork: RefCell<Option<Rc<[u8]>>>,
    /// Pointer over the island's hit zone (set by the input handling).
    hover_inside: Cell<bool>,
    /// The ask card's request and when it came on the card (clock seconds).
    ask_seen: Cell<(u64, f64)>,
    /// The command was drawn wider than its rows: Allow / Always hidden.
    ask_overflow: Cell<bool>,
    /// Window behaviour as last applied (Size, auto-hide, ghost, login); `None` before
    /// the first [`Island::apply_settings`].
    behaviour: Cell<Option<crate::input::Behaviour>>,
    /// Hidden for a fullscreen app ([`Island::set_suppressed`]); the generation
    /// lets a later show cancel a pending hide.
    suppressed: Cell<bool>,
    suppress_gen: Cell<u64>,
    /// Why it is hidden: a fullscreen app, the tray's "Hide island" (this
    /// session only). Hidden while either holds.
    hidden_for: Cell<(bool, bool)>,
    shown_playing: Cell<Option<bool>>,
    /// Artwork scale last applied (paused media rests smaller).
    shown_art_scale: Cell<Option<f32>>,
    /// The lyric nudge's offset was set when last painted.
    shown_offset_set: Cell<Option<bool>>,
    /// Told when the mode or the expanded page changed ([`Island::on_mode_change`]).
    mode_listener: RefCell<Option<Box<dyn Fn()>>>,
    /// Windows animation effects are off ([`crate::accessibility`]): springs
    /// become cross-fades, no glint, no press scale. Re-read by
    /// [`Island::refresh_material`].
    reduce_motion: Cell<bool>,
    /// Windows High Contrast is on ([`crate::contrast`]); re-read by
    /// [`Island::refresh_material`].
    high_contrast: Cell<bool>,
    /// Arbiter arrivals already cued ([`split::Cues`]).
    cues: Cell<split::Cues>,
    /// A merge is in flight: the neck stays bound until [`NECK_TIMER`]
    /// fires ([`Island::neck_settled`]).
    neck_merging: Cell<bool>,
    /// Hover-reveal bands holding the pointer ([`Island::set_pointer`]).
    reveal: Cell<Bands>,
    /// The motion budget: `motion.style`, Reduce Motion (animation effects
    /// off) and Energy Saver ([`Island::resolve_springs`]). `reduce_motion`
    /// mirrors its fade path.
    springs: Cell<Springs>,
    /// Windows animation effects are off (the system switch alone).
    sys_reduce: Cell<bool>,
    /// Energy Saver is on: no glint, specular, bounces or loops.
    low_power: Cell<bool>,
    /// The island's target size as of the last apply (axis stagger, specular).
    shown_size: Cell<(f32, f32)>,
    /// When the specular spot last moved (seconds since `t0`, ≤ 30 Hz).
    spec_last: Cell<Option<f64>>,
    t0: Instant,
    /// Last pointer position over the island (island DIPs), `None` when
    /// it left: the reveal is recomputed from it on a mode or page change.
    pointer: Cell<Option<(f32, f32)>>,
    /// Press swell, hover peek and swipe stretch on the shape ([`Island::reshape`]).
    deform: Cell<polish::Deform>,
    /// The Dev tab shows (`Config::dev_tab_shown`).
    dev_tab: Cell<bool>,
    /// The Dev page's scroll (DIPs from the top).
    dev_scroll: Cell<f32>,
    /// While hidden ([`Island::set_suppressed`]) new content is only kept:
    /// the content as last drawn waits here and is diffed against on show.
    held: RefCell<Option<Display>>,
    /// The trailing side as last drawn (side by side): what moved
    /// (`dyn_core::pair::changes`).
    pair_shown: RefCell<Option<PairSlot>>,
    /// A press went down on the trailing side (its content is pressed, not the island).
    pair_pressed: Cell<bool>,
    /// Where the left button last went down (island DIPs): the side a
    /// click acts on.
    press_at: Cell<Option<(f32, f32)>>,
}

impl Island {
    pub fn new(panel: Panel, glass: Glass) -> Result<Island> {
        let cfg = Config::default();
        let k = placement::pixel_scale(panel.scale(), placement::clamp_scale(cfg.island.scale));
        let renderer = Renderer::new(glass.compositor(), panel.hwnd())?;
        renderer.set_scale(k)?;
        glass.set_scale(k)?;
        let views = Views::build(&renderer, &glass)?;
        for (v, m) in views.roots() {
            let on = m == Mode::Idle;
            v.SetOpacity(if on { 1.0 } else { 0.0 })?;
            // Hidden content rests shrunk, ready to grow in (`content_move`).
            let s = if on { 1.0 } else { timing::CONTENT.scale as f32 };
            v.SetScale(Vector3 { X: s, Y: s, Z: 1.0 })?;
        }
        let small = timing::CONTENT.scale as f32;
        views.morph.root.SetOpacity(0.0)?;
        views.morph.root.SetScale(Vector3 { X: small, Y: small, Z: 1.0 })?;
        let island = Island {
            views,
            renderer,
            glass,
            panel,
            mode: Cell::new(Mode::Idle),
            page: Cell::new(Page::Media),
            display: RefCell::new(Display::default()),
            cfg: RefCell::new(cfg),
            artwork: RefCell::new(None),
            hover_inside: Cell::new(false),
            ask_seen: Cell::new((0, f64::INFINITY)),
            ask_overflow: Cell::new(false),
            behaviour: Cell::new(None),
            suppressed: Cell::new(false),
            suppress_gen: Cell::new(0),
            hidden_for: Cell::new((false, false)),
            shown_playing: Cell::new(None),
            shown_art_scale: Cell::new(None),
            shown_offset_set: Cell::new(None),
            mode_listener: RefCell::new(None),
            reduce_motion: Cell::new(false),
            high_contrast: Cell::new(false),
            cues: Cell::new(split::Cues::default()),
            neck_merging: Cell::new(false),
            reveal: Cell::new(Bands::default()),
            pointer: Cell::new(None),
            deform: Cell::new(polish::Deform::default()),
            springs: Cell::new(Springs::NATURAL),
            sys_reduce: Cell::new(!crate::accessibility::animations_enabled()),
            low_power: Cell::new(compose::energy_saver()),
            shown_size: Cell::new((0.0, 0.0)),
            spec_last: Cell::new(None),
            t0: Instant::now(),
            dev_tab: Cell::new(false),
            dev_scroll: Cell::new(0.0),
            held: RefCell::new(None),
            pair_shown: RefCell::new(None),
            pair_pressed: Cell::new(false),
            press_at: Cell::new(None),
        };
        island.resolve_springs();
        island.apply_contrast(crate::accessibility::high_contrast())?;
        island.layout_bubble_art()?;
        island.render_content()?;
        island.apply(Mode::Idle, false)?;
        Ok(island)
    }

    /// Call `f` whenever the mode or the expanded page changes. `f` runs
    /// inside island calls: it must not call back into the island (post).
    pub fn on_mode_change(&self, f: impl Fn() + 'static) {
        *self.mode_listener.borrow_mut() = Some(Box::new(f));
    }

    fn mode_changed(&self) {
        if let Some(f) = self.mode_listener.borrow().as_ref() {
            f();
        }
    }

    /// Drop the mode listener (and what it captured). Call at shutdown.
    pub fn clear_mode_listener(&self) {
        let old = self.mode_listener.borrow_mut().take();
        drop(old);
    }

    pub fn page(&self) -> Page {
        self.page.get()
    }

    /// New settings (glass look, lyric pill, clock, transitions, Size, auto-hide,
    /// ghost mode, launch at login, language…): restyle and re-lay out what they
    /// touch. The first call is the launch: window behaviour is applied in full.
    pub fn apply_settings(&self, cfg: &Config) -> Result<()> {
        let mode = self.mode();
        let old_size = self.size_for(mode)?;
        let old = self.cfg.replace(cfg.clone());
        if old.motion != cfg.motion {
            self.resolve_springs();
            self.update_marquee()?;
            self.update_specular(self.pointer.get())?;
        }
        // The glass was built for the launch settings: later changes fade.
        let launch = self.behaviour.get().is_none();
        if old.glass != cfg.glass {
            self.glass.set_look(&GlassLook::from_settings(&cfg.glass), !launch)?;
        }
        if launch || old.glass.shadow != cfg.glass.shadow {
            self.glass.set_shadow(cfg.glass.shadow, !launch)?;
        }
        let behaviour = crate::input::Behaviour::from_config(cfg);
        let prev = self.behaviour.replace(Some(behaviour));
        let applied = crate::input::apply_settings(&self.panel, prev.as_ref(), &behaviour);
        // Position (or Size, which moves a left / right docked panel): re-dock.
        self.panel.set_dock(cfg.position, placement::clamp_scale(cfg.island.scale));
        let docked = !crate::dock::dragging() && self.panel.anchor();
        if applied.relayout || prev.is_none() || docked {
            // Size changed: the whole island is drawn at the new pixel scale.
            self.rescale()?;
        }
        if let Some(actual) = applied.login_failed {
            // The Run key could not be changed: show the real state in the Studio.
            crate::ui::post(move || crate::settings::update(|c| c.system.launch_at_login = actual));
        }
        if prev.is_none() || old.system.language != cfg.system.language {
            self.views.pages.set_language(cfg.system.language)?;
        }
        self.set_dev_tab(cfg.dev_tab_shown())?;
        self.render_content()?;
        // `media.visualizer_style`.
        self.update_eq()?;
        if docked {
            self.apply(mode, false)?;
        } else if self.size_for(mode)? != old_size || old.lyrics != cfg.lyrics || old.island != cfg.island {
            self.apply(mode, true)?;
        }
        if launch || old.island.keep_expanded != cfg.island.keep_expanded {
            self.pin_changed(!launch)?;
        }
        Ok(())
    }

    /// Keep expanded (the pin) was switched, or the app started: repaint the
    /// pin, then open the island (pinned) or let a pointer-less one rest
    /// (unpinned). An activity on screen is left alone: it gives the island
    /// back when it ends ([`dyn_style::pin::reopens_after_activity`]).
    fn pin_changed(&self, animate: bool) -> Result<()> {
        let pinned = self.cfg.borrow().island.keep_expanded;
        let e = &self.views.expanded;
        e.pin.label.set_text(&glyph_str(if pinned { "pin.fill" } else { "pin" }))?;
        fade(self.compositor(), &e.pin_capsule, if pinned { 1.0 } else { 0.0 }, timing::RIM_FADE, 0.0, animate)?;
        self.paint_reveal(animate)?;
        let mode = self.mode();
        if dyn_style::pin::expands_on_pin(pinned, matches!(mode, Mode::Expanded | Mode::Activity)) {
            self.apply(Mode::Expanded, animate)?;
        } else if !pinned && dyn_style::pin::collapses_on_unpin(mode == Mode::Expanded, self.hover_inside.get()) {
            self.apply(self.resting_mode(), animate)?;
        }
        Ok(())
    }

    /// Re-apply the pixel scale (DPI x Size) to the visual tree and every surface.
    fn rescale(&self) -> Result<()> {
        self.glass.set_scale(self.scale())?;
        self.renderer.set_scale(self.scale())?;
        self.layout_bubble_art()
    }

    /// Hide the island while a fullscreen app is frontmost (or show it again):
    /// fade, then take both windows off screen so nothing is hit-tested or drawn
    /// (macOS `set_suppressed`).
    pub fn set_suppressed(self: &Rc<Self>, hide: bool) -> Result<()> {
        let (_, user) = self.hidden_for.get();
        self.hidden_for.set((hide, user));
        self.sync_hidden()
    }

    /// The tray's "Hide island" / "Show island": hidden like for a fullscreen
    /// app (off screen, no hit-testing), until shown again or relaunch.
    pub fn set_user_hidden(self: &Rc<Self>, hide: bool) -> Result<()> {
        let (fullscreen, _) = self.hidden_for.get();
        self.hidden_for.set((fullscreen, hide));
        self.sync_hidden()
    }

    /// Hidden from the tray ([`Island::set_user_hidden`]).
    pub fn user_hidden(&self) -> bool {
        self.hidden_for.get().1
    }

    fn sync_hidden(self: &Rc<Self>) -> Result<()> {
        let (fullscreen, user) = self.hidden_for.get();
        let hide = fullscreen || user;
        if self.suppressed.replace(hide) == hide {
            return Ok(());
        }
        let gen = self.suppress_gen.get() + 1;
        self.suppress_gen.set(gen);
        self.update_marquee()?;
        // Nothing to reveal while hidden: no Raw Input wake-up per mouse move.
        crate::input::set_suppressed(&self.panel, hide);
        // The AI quota feeder pauses while the island is off screen.
        crate::backends::set_visible(!hide);
        let root = self.glass.root();
        if hide {
            fade(self.compositor(), root, 0.0, timing::SUSPEND, 0.0, true)?;
            let weak = Rc::downgrade(self);
            crate::ui::dispatch_after(timing::SUSPEND_HIDE_DELAY, move || {
                if let Some(island) = weak.upgrade() {
                    if island.suppress_gen.get() == gen {
                        island.panel.hide();
                    }
                }
            });
        } else {
            // What came while hidden is drawn now, diffed against what was on screen.
            let held = self.held.borrow_mut().take();
            if let Some(old) = held {
                let new = std::mem::replace(&mut *self.display.borrow_mut(), old);
                self.set_display(new)?;
            }
            self.panel.show();
            fade(self.compositor(), root, 1.0, timing::SUSPEND, 0.0, true)?;
        }
        Ok(())
    }

    /// The idle pill (clock, battery, CPU/RAM) is what the island rests on and it
    /// is on screen: not hidden, not tucked away (macOS `shows_idle_status`).
    pub fn shows_idle_status(&self) -> bool {
        let resting = self.resting_mode();
        resting == Mode::Idle
            && !self.suppressed.get()
            && !placement::is_tucked(resting, self.hover_inside.get(), self.auto_hide())
    }

    /// The configured text transition for a label, or `None` (swap) while
    /// it isn't on screen.
    fn text_transition(&self, on_screen: bool) -> Option<(Transition, f64)> {
        if !on_screen {
            return None;
        }
        let cfg = self.cfg.borrow();
        Some((cfg.lyrics.transition, dyn_style::timing::text_transition(cfg.lyrics.transition_speed)))
    }

    /// The bubble's artwork, framed for the current DPI scale.
    fn layout_bubble_art(&self) -> Result<()> {
        let inner = BUBBLE - 10.0;
        self.views.bubble.art.set_frame(Rect::new(5.0, 5.0, inner, inner), inner / 2.0, self.scale(), None)
    }

    pub fn panel(&self) -> &Panel {
        &self.panel
    }

    pub fn renderer(&self) -> &Renderer {
        &self.renderer
    }

    /// The Shelf and Timer pages.
    pub fn pages(&self) -> &crate::pages::Pages {
        &self.views.pages
    }

    pub fn mode(&self) -> Mode {
        self.mode.get()
    }

    pub fn display_snapshot(&self) -> Display {
        self.display.borrow().clone()
    }

    fn compositor(&self) -> &Compositor {
        self.renderer.compositor()
    }

    /// Device pixels per design DIP: the monitor's DPI factor times Size.
    fn scale(&self) -> f32 {
        placement::pixel_scale(self.panel.scale(), placement::clamp_scale(self.cfg.borrow().island.scale))
    }

    /// Where the island and its hit zone sit for `mode` at `size`, pinned in
    /// the panel where the position setting docks it.
    fn placement(&self, mode: Mode, size: (f32, f32)) -> placement::Placement {
        let c = self.cfg.borrow();
        placement::place_at(
            size,
            mode,
            self.hover_inside.get(),
            c.island.auto_hide_top_edge,
            placement::clamp_scale(c.island.scale),
            &self.panel.island_anchor(),
        )
    }

    /// The System Monitor page is on screen (expanded on it, not hidden for a
    /// fullscreen app): the controller samples CPU / RAM only then (and for the idle pill).
    pub fn system_page_visible(&self) -> bool {
        !self.suppressed.get() && dyn_style::sysmon::system_page_visible(self.mode(), self.page.get())
    }

    /// Auto-hide at the top edge is on and applies: the panel hangs from the top edge.
    fn auto_hide(&self) -> bool {
        let a = self.panel.island_anchor();
        self.cfg.borrow().island.auto_hide_top_edge && a.top_edge && !a.up
    }

    /// The mode and hover settings, for the input layer.
    pub fn input_state(&self) -> crate::input::InputState {
        let c = self.cfg.borrow();
        crate::input::InputState {
            mode: self.mode(),
            hover_open: c.island.hover_open,
            hover_delay_ms: c.island.hover_delay_ms,
            keep_expanded: c.island.keep_expanded,
        }
    }

    /// The pointer entered / left the hit zone: auto-hide reveals or tucks.
    pub fn set_hover_inside(&self, inside: bool) -> Result<()> {
        let size = self.size_for(self.mode())?;
        let before = self.placement(self.mode(), size).tucked;
        self.hover_inside.set(inside);
        // The banner's × shows on hover only.
        self.views.activity.banner.set_hover(inside)?;
        if before != self.placement(self.mode(), size).tucked {
            self.apply(self.mode(), true)?;
        }
        Ok(())
    }

    /// The control under `p` (island DIPs, origin at its top-left), if the
    /// island is expanded: tabs, gear and - on the media page - the buttons
    /// and the progress bar.
    pub fn control_at(&self, p: (f32, f32)) -> Option<layout::Control> {
        if self.mode() != Mode::Expanded {
            return None;
        }
        let size = self.size_for(Mode::Expanded).ok()?;
        let pages = pages_rect(size);
        // The tabs sit in the track (`layout::tab_track`), not on the
        // shared layout's tab pitch.
        if let Some(n) = tab_at((p.0 - pages.x, p.1 - pages.y), Page::tabs(self.dev_tab.get()).len()) {
            return Some(layout::Control::Tab(Page::ALL[n]));
        }
        let chrome = self.views.extras.chrome(&self.display.borrow(), self.media_page_h());
        let control = layout::control_at_with(p, pages, self.page.get(), &chrome).filter(|c| !matches!(c, layout::Control::Tab(_)));
        let d = self.display.borrow();
        control.filter(|&c| live_control(c, d.has_media, d.has_lyrics))
    }

    // ------------------------------------------------------------ sizes

    /// Lines of the compact text: the lyric (plus the next lines) or the title.
    fn compact_text(&self) -> String {
        self.display.borrow().compact_text()
    }

    fn idle_text(&self) -> String {
        let d = self.display.borrow();
        layout::idle_text(&d.clock, &d.status, self.cfg.borrow().island.show_clock)
    }

    /// A lyric line is showing in the floating compact pill.
    fn lyric_pill(&self) -> bool {
        if self.display.borrow().peek_on().is_some() {
            return true;
        }
        if !self.cfg.borrow().lyrics.enabled {
            return false;
        }
        let d = self.display.borrow();
        d.has_media && !d.timer_compact() && d.lyric.as_deref().is_some_and(|l| !l.trim().is_empty())
    }

    fn pill(&self) -> Result<Option<LyricPill>> {
        if !self.lyric_pill() {
            return Ok(None);
        }
        let l = self.cfg.borrow().lyrics.clone();
        // Measured with the exact style the label is drawn with (alignment and
        // line count don't change the width), plus slack for pixel snapping.
        let text_w = fit_width(self.renderer.measure(&self.compact_text(), &COMPACT_TEXT)?);
        if self.display.borrow().peek_on().is_some() {
            // The peek: one line beside the artwork, the pill widened for it.
            let auto = LyricPill { text_w, lines: 1, width: dyn_settings::PillWidth::Auto, icon: true };
            let w = crate::glance::peek_width(layout::compact_size(Some(auto)).0);
            return Ok(Some(LyricPill { width: dyn_settings::PillWidth::Fixed(f64::from(w)), ..auto }));
        }
        Ok(Some(LyricPill { text_w, lines: l.pill_lines.clamp(1, 3), width: l.pill_width, icon: l.show_icon }))
    }

    /// The island's size in `mode`. Side by side the compact pill is 250
    /// wide whatever its text (`dyn_style::pair::pill_size`); a command card
    /// grows by the trailing segment, the other pills keep their width and
    /// lay their parts out beside it ([`Island::activity_content_size`]).
    fn size_for(&self, mode: Mode) -> Result<(f32, f32)> {
        let wide = self.display.borrow().pair.as_ref().map(|p| p.content.wide());
        match (mode, wide) {
            (Mode::Compact, Some(_)) => Ok(dyn_style::pair::pill_size(self.pill()?)),
            (Mode::Activity, Some(w)) if self.command_rects()?.is_some() => {
                let (cw, ch) = self.own_size(mode)?;
                Ok((cw + dyn_style::pair::segment_w(w), ch))
            }
            _ => self.own_size(mode),
        }
    }

    /// The activity's parts' box: the island less the trailing segment
    /// when paired (a command card measures its own).
    fn activity_content_size(&self, size: (f32, f32)) -> (f32, f32) {
        match self.display.borrow().pair.as_ref() {
            Some(p) => (size.0 - dyn_style::pair::segment_w(p.content.wide()), size.1),
            None => size,
        }
    }

    /// [`Island::size_for`] for one activity.
    fn own_size(&self, mode: Mode) -> Result<(f32, f32)> {
        if mode == Mode::Activity {
            if let Some(q) = self.ask_on() {
                return Ok(q.rects(self.cfg.borrow().system.language).size);
            }
            if let Some(l) = self.banner_layout()? {
                return Ok(l.size);
            }
            if let Some(r) = self.command_rects()? {
                return Ok(r.size);
            }
            if self.alert_on().is_some() {
                return Ok(dyn_style::alert::SIZE);
            }
            if self.download_on().is_some() {
                return Ok(crate::glance::DOWNLOAD_SIZE);
            }
            if let Some(text) = self.text_activity() {
                let w = fit_width(self.renderer.measure(&text, &ACTIVITY_TEXT)?);
                return Ok((layout::activity_text_width(w), layout::ACTIVITY.1));
            }
        }
        let input = SizeInput {
            idle_text_w: if mode == Mode::Idle { self.renderer.measure(&self.idle_text(), &IDLE_CLOCK)? } else { 0.0 },
            lyric_pill: if mode == Mode::Compact { self.pill()? } else { None },
            has_lyrics: self.display.borrow().has_lyrics,
            page: self.page.get(),
            page_state: Some(self.page_state()),
        };
        Ok(layout::size_for(mode, &input))
    }

    /// The label of a text-only activity pill (no level, no card, nothing
    /// paired: a pair keeps its constant width), sized to its content
    /// (audit 2 #9: "Caps Lock on" sat in a 290 pt HUD).
    fn text_activity(&self) -> Option<String> {
        let d = self.display.borrow();
        let a = d.activity.as_ref()?;
        let card = a.command.is_some()
            || a.icon == crate::banner::ICON
            || a.icon == crate::glance::DOWNLOAD_ICON
            || polish::alert_for(&a.icon, &a.text).is_some()
            || d.agent_ask.as_ref().is_some_and(|q| q.id == a.id);
        (a.level.is_none() && !card && d.pair.is_none() && !a.text.is_empty()).then(|| a.text.clone())
    }

    /// The notification banner, while the attached activity is one.
    fn banner_on(&self) -> Option<dyn_core::Banner> {
        let d = self.display.borrow();
        d.activity.as_ref().filter(|a| a.icon == crate::banner::ICON).and(d.banner.clone())
    }

    /// The download pill (name, bar, value), while the attached activity is
    /// a running download: whether its total is known.
    fn download_on(&self) -> Option<bool> {
        let d = self.display.borrow();
        d.activity.as_ref().filter(|a| a.icon == crate::glance::DOWNLOAD_ICON).map(|a| a.level.is_some())
    }

    /// The compact command card's layout, while the attached activity is one.
    fn command_rects(&self) -> Result<Option<dyn_style::dev::CommandRects>> {
        let d = self.display.borrow();
        let Some((a, look)) = d.activity.as_ref().and_then(|a| a.command.as_ref().map(|l| (a, l))) else { return Ok(None) };
        command_view::CommandView::measure(&self.renderer, &a.text, look).map(Some)
    }

    /// The alert card's content, while the attached activity is one.
    fn alert_on(&self) -> Option<polish::AlertContent> {
        let d = self.display.borrow();
        d.activity.as_ref().and_then(|a| polish::alert_for(&a.icon, &a.text))
    }

    /// An agent's permission request, while it is the attached activity.
    fn ask_on(&self) -> Option<AgentAskView> {
        let d = self.display.borrow();
        let id = d.activity.as_ref()?.id;
        d.agent_ask.clone().filter(|q| q.id == id)
    }

    /// The ask card on screen: (session key, request).
    pub fn ask_key(&self) -> Option<(u64, u64)> {
        (self.mode() == Mode::Activity).then(|| self.ask_on().map(|q| (q.key, q.ask_id))).flatten()
    }

    /// The ask card's button under `p` (island DIPs), with the session key
    /// and request.
    pub fn ask_hit(&self, p: (f32, f32)) -> Option<(dyn_style::agent::AskButton, u64, u64)> {
        if self.mode() != Mode::Activity {
            return None;
        }
        let q = self.ask_on()?;
        // A command drawn wider than its row hides Allow / Always (no hit either).
        let overflow = self.ask_overflow.get();
        dyn_style::agent::hit(&q.rects(self.cfg.borrow().system.language), p)
            .filter(|b| !overflow || *b == dyn_style::agent::AskButton::Deny)
            .map(|b| (b, q.key, q.ask_id))
    }

    /// When the ask card's request last changed (clock seconds, the
    /// controller's `now_s`): its buttons arm `ARM_SECS` later.
    pub fn ask_since(&self) -> f64 {
        self.ask_seen.get().1
    }

    /// The island shows a notification banner (attached).
    pub fn banner_shown(&self) -> bool {
        self.banner_on().is_some()
    }

    /// The banner's layout (its body measured for 1 or 2 lines), while one shows.
    fn banner_layout(&self) -> Result<Option<crate::banner::Layout>> {
        let Some(b) = self.banner_on() else { return Ok(None) };
        let lang = self.cfg.borrow().system.language;
        banner_view::BannerView::layout_for(&self.renderer, &b, lang).map(Some)
    }

    /// What a press at `p` (island DIPs) hits on the banner, while it is on screen.
    pub fn banner_hit(&self, p: (f32, f32)) -> Option<crate::banner::Hit> {
        if self.mode() != Mode::Activity {
            return None;
        }
        self.banner_layout().ok().flatten()?.hit(p)
    }

    /// Height of the media page under the tab row (the output picker's room).
    fn media_page_h(&self) -> f32 {
        layout::page_height(Page::Media, self.page_state())
    }

    /// Open / close the output picker (the output button). Returns whether it is open.
    pub fn toggle_picker(&self) -> Result<bool> {
        let open = !self.views.extras.is_open() && self.mode() == Mode::Expanded;
        if open && self.page.get() != Page::Media {
            self.set_page(Page::Media)?;
        }
        let before = self.size_for(Mode::Expanded)?;
        self.views.extras.set_open(self.compositor(), open, !self.reduce_motion.get())?;
        self.render_content()?;
        // The Apps list may be taller than the media page: follow it.
        if self.mode() == Mode::Expanded && self.size_for(Mode::Expanded)? != before {
            self.apply(Mode::Expanded, true)?;
        }
        Ok(open)
    }

    /// The output picker is open.
    pub fn picker_open(&self) -> bool {
        self.views.extras.is_open()
    }

    /// Show the picker's Outputs or Apps list (a caption was clicked): the
    /// island follows the Apps list's height.
    pub fn set_picker_view(&self, view: layout::PickerView) -> Result<()> {
        if self.views.extras.set_view(view) {
            // The raised segment springs to the shown half (as the tab
            // capsule; instant under Reduce Motion).
            let anim = if self.reduce_motion.get() {
                None
            } else {
                Some(motion::natural_motion(self.compositor(), self.springs.get().expand)?)
            };
            self.views.extras.place_segment(view, anim.as_ref())?;
            self.render_content()?;
            if self.mode() == Mode::Expanded {
                self.apply(Mode::Expanded, true)?;
            }
        }
        Ok(())
    }

    /// The level under `p` (island DIPs) for a mixer slider drag (any row:
    /// they share their x).
    pub fn mixer_fraction(&self, p: (f32, f32)) -> f32 {
        let pages = self.size_for(Mode::Expanded).map(pages_rect).unwrap_or_default();
        let parts = layout::mixer::row_parts(layout::mixer::row(0));
        layout::mixer::fraction_at(&parts, p.0 - pages.x)
    }

    /// The level under `p` (island DIPs) for an output volume slider drag.
    pub fn volume_fraction(&self, p: (f32, f32)) -> f32 {
        let pages = self.size_for(Mode::Expanded).map(pages_rect).unwrap_or_default();
        let t = layout::picker::volume_parts().track;
        layout::picker::slider_fraction(t, p.0 - pages.x)
    }

    /// The output volume slider held at `level` (`None`: let go; the row
    /// keeps `level` until the system reports it).
    pub fn set_volume_drag(&self, level: Option<f32>, done: Option<f32>) -> Result<()> {
        self.views.extras.set_volume_drag(level);
        if let Some(v) = done {
            let mut d = self.display.borrow_mut();
            let muted = d.volume.is_some_and(|(was, m)| m && v <= was);
            d.volume = Some((v, muted));
        }
        self.render_content()
    }

    /// The held output volume level.
    pub fn volume_drag(&self) -> Option<f32> {
        self.views.extras.volume_drag()
    }

    /// A mixer slider held at `level` for app `key` (`None`: let go).
    pub fn set_mixer_drag(&self, drag: Option<(String, f32)>) -> Result<()> {
        self.views.extras.set_drag(drag);
        self.render_content()
    }

    /// The held mixer slider: (app key, level).
    pub fn mixer_drag(&self) -> Option<(String, f32)> {
        self.views.extras.drag()
    }

    /// Wheel over the open picker: scroll its rows (`steps` + = down).
    pub fn scroll_picker(&self, steps: i32) -> Result<()> {
        let moved = self.views.extras.scroll(steps, &self.display.borrow(), self.media_page_h());
        if moved {
            self.render_content()?;
        }
        Ok(())
    }

    /// What the expanded page's height follows (`layout::page_height`).
    fn page_state(&self) -> PageState {
        let d = self.display.borrow();
        PageState {
            has_media: d.has_media,
            lyrics: d.has_lyrics,
            shelf_count: self.views.pages.shelf_count(),
            translation: d.has_translation,
            battery: d.monitor.battery.is_some(),
            picker: self.views.extras.picker_rows(&d),
            quota_rows: d.quota_rows.len(),
            dev_rows: if self.dev_tab.get() { crate::dev_page::counts() } else { [0; 4] },
        }
    }

    /// The shelf went empty or got items ([`crate::pages::PagesEvent::ShelfEmptied`]):
    /// the expanded Shelf page changes height, so the island follows.
    pub fn refit_page(&self) -> Result<()> {
        if self.mode() == Mode::Expanded && self.page.get() == Page::Shelf {
            self.apply(Mode::Expanded, true)?;
        }
        Ok(())
    }

    /// The mode the island rests in when not hovered (macOS `resting_mode`).
    pub fn resting_mode(&self) -> Mode {
        let d = self.display.borrow();
        if d.activity.is_some() {
            Mode::Activity
        } else if d.compact_has_content() {
            Mode::Compact
        } else {
            Mode::Idle
        }
    }

    // ------------------------------------------------------------ state

    /// New content (macOS `set_display`): redraw what changed and move to
    /// the mode it calls for.
    pub fn set_display(&self, d: Display) -> Result<()> {
        self.update_display(|x| *x = d)
    }

    /// [`Island::set_display`] by editing the content in place (no copy of
    /// the whole display). `f` must not call back into the island. While the
    /// island is hidden the content is only kept: it is drawn on show.
    pub fn update_display(&self, f: impl FnOnce(&mut Display)) -> Result<()> {
        if self.suppressed.get() {
            let mut held = self.held.borrow_mut();
            if held.is_none() {
                *held = Some(self.display.borrow().clone());
            }
            drop(held);
            f(&mut self.display.borrow_mut());
            return Ok(());
        }
        let mode = self.mode();
        let (old_activity, old_privacy, old_idle, old_bubble, old_pair, old_clock) = {
            let o = self.display.borrow();
            let pair = o.pair.as_ref().map(|p| (p.member, p.content.wide()));
            (o.activity.clone(), o.privacy, self.idle_text(), o.bubble.clone(), pair, o.clock.clone())
        };
        // Only the current mode's size can call for a re-layout.
        let old_size = self.size_for(mode)?;
        f(&mut self.display.borrow_mut());
        let (privacy_changed, activity_changed, live_update, bubble_changed, pair_changed) = {
            let d = self.display.borrow();
            // The running card's texts changed in place (same entry): no re-arrival.
            let live = match (&old_activity, &d.activity) {
                (Some(o), Some(n)) => o.id == n.id && n.command.as_ref().is_some_and(|c| c.live),
                _ => false,
            };
            let pair = d.pair.as_ref().map(|p| (p.member, p.content.wide()));
            (old_privacy != d.privacy, old_activity != d.activity, live, old_bubble != d.bubble, old_pair != pair)
        };
        let idle_changed = old_idle != self.idle_text();
        self.render_content()?;
        if old_clock != self.display.borrow().clock {
            self.tick_pair_minutes()?;
        }
        let rearm = self.views.expanded.progress.observe(&self.display.borrow());
        if rearm && mode == Mode::Expanded && self.page.get() == Page::Media {
            self.views.expanded.progress.arm(self.compositor())?;
        }
        self.update_eq()?;
        if bubble_changed {
            // Split / merge now; a mode change below re-targets it with the island.
            self.relayout_bubble()?;
        } else if privacy_changed {
            let place = self.placement(mode, self.size_for(mode)?);
            self.layout_dots(mode, place, Some(self.springs.get().collapse))?;
        }
        let resting = self.resting_mode();
        // Text changed but the pill keeps its width: the label update is enough.
        if idle_changed && mode == Mode::Idle && resting == Mode::Idle && self.size_for(Mode::Idle)?.0 != old_size.0 {
            // The idle pill resizes to its text (clock, battery, CPU/RAM).
            return self.apply(Mode::Idle, true);
        }
        if mode == Mode::Compact && resting == Mode::Compact && (pair_changed || self.size_for(Mode::Compact)? != old_size) {
            // The lyric pill stretches to each line; a trailing side came,
            // went or resized (the title / lyric box makes room for it).
            return self.apply(Mode::Compact, true);
        }
        let new_activity = activity_changed && self.display.borrow().activity.is_some();
        if mode == Mode::Expanded && new_activity {
            // An activity must be visible even while expanded; it settles back after.
            self.apply(Mode::Activity, true)
        } else if mode == Mode::Expanded {
            // Lyrics came or went, media stopped or started: the page's
            // content height changed.
            if self.size_for(Mode::Expanded)? != old_size {
                self.apply(Mode::Expanded, true)?;
            }
            Ok(())
        } else if mode == Mode::Activity
            && resting != Mode::Activity
            && {
                let c = self.cfg.borrow();
                dyn_style::pin::reopens_after_activity(self.hover_inside.get(), c.island.hover_open, c.island.keep_expanded)
            }
        {
            // Activity ended with the pointer still over the island (or the island pinned): reopen.
            self.apply(Mode::Expanded, true)
        } else if resting != mode {
            self.apply(resting, true)
        } else if mode == Mode::Activity && pair_changed && !activity_changed {
            // A trailing side came, went or resized: the parts make room.
            self.apply(Mode::Activity, true)
        } else if mode == Mode::Activity && live_update {
            // The running card grows once its bar appears; otherwise the texts are enough.
            if self.size_for(Mode::Activity)? != old_size {
                self.apply(Mode::Activity, true)?;
            }
            Ok(())
        } else if mode == Mode::Activity && (activity_changed || self.size_for(Mode::Activity)? != old_size) {
            // Same mode, new activity: a small bounce re-asserts it. A new
            // banner from the same sender keeps the activity: its card refits.
            self.apply(Mode::Activity, true)
        } else {
            Ok(())
        }
    }

    /// The countdown changed (the focus timer's second, a pause): only its
    /// labels — the compact wing and a paired timer's digits — are redrawn.
    /// `false`: something more changed (the timer started or ended, a paired
    /// ring paused or resumed, the island is hidden): refresh fully.
    pub fn set_timer(&self, text: Option<String>, ring: Option<(f64, f64, bool)>) -> Result<bool> {
        use dyn_core::pair::{Member, SlotContent};
        if self.suppressed.get() {
            return Ok(false);
        }
        {
            let mut d = self.display.borrow_mut();
            if d.timer.is_some() != text.is_some() {
                return Ok(false);
            }
            let running = ring.is_some_and(|r| r.2);
            if let Some(p) = d.pair.as_mut().filter(|p| p.member == Member::Timer) {
                if p.ring_secs.is_some() != running {
                    return Ok(false);
                }
                if let Some((left, total, run)) = ring {
                    p.content = SlotContent::timer(left, total, run);
                    p.ring_secs = run.then_some(left);
                }
                // A run replaced or re-based: the ring follows.
                let shown = self.pair_shown.borrow().as_ref().is_some_and(|s| s.member == Member::Timer);
                if shown {
                    let pv = &self.views.pair;
                    pv.faces[pv.front.get()].sync_ring(self.compositor(), p, false)?;
                }
            }
            if d.timer == text {
                return Ok(true);
            }
            d.timer = text;
        }
        let wing = self.display.borrow().wing_text().to_string();
        let c = &self.views.compact;
        let how = digits::change_for(&c.wing.text(), &wing, self.mode() == Mode::Compact, &self.springs.get(), Some(dyn_style::roll::RollDir::Down));
        c.wing.set_text(self.compositor(), &wing, how)?;
        self.render_pair_value()?;
        self.update_accessible_name();
        Ok(true)
    }

    /// The playback position moved on (the media page's once-a-second
    /// tick): only the elapsed / remaining labels.
    pub fn set_position(&self, position: f64) -> Result<()> {
        if self.suppressed.get() {
            return self.update_display(|d| d.position = position);
        }
        let duration = {
            let mut d = self.display.borrow_mut();
            d.position = position;
            d.duration
        };
        self.render_times(position, duration)?;
        let rearm = self.views.expanded.progress.observe(&self.display.borrow());
        if rearm && self.mode() == Mode::Expanded && self.page.get() == Page::Media {
            self.views.expanded.progress.arm(self.compositor())?;
        }
        Ok(())
    }

    /// The minute clock ticked: only the idle pill's clock (and a paired
    /// agent's minutes) is redrawn. The idle pill re-fits when its width
    /// changed. While hidden the text is only kept (drawn on show).
    pub fn set_clock(&self, clock: String) -> Result<()> {
        if self.suppressed.get() {
            return self.update_display(|d| d.clock = clock);
        }
        if self.display.borrow().clock == clock {
            return Ok(());
        }
        let mode = self.mode();
        let idle = mode == Mode::Idle && self.resting_mode() == Mode::Idle;
        let old_w = if idle { Some(self.size_for(Mode::Idle)?.0) } else { None };
        self.display.borrow_mut().clock = clock;
        let text = self.idle_text();
        let v = &self.views;
        let how = digits::change_for(&v.idle.clock.text(), &text, mode == Mode::Idle, &self.springs.get(), None);
        v.idle.clock.set_text(self.compositor(), &text, how)?;
        self.tick_pair_minutes()?;
        self.update_accessible_name();
        if old_w.is_some_and(|w| w != self.size_for(Mode::Idle).map_or(w, |s| s.0)) {
            return self.apply(Mode::Idle, true);
        }
        Ok(())
    }

    /// A lyric line stepped on (the controller's one-shot at each line):
    /// only the lyric parts — the compact line, the expanded lyric area, the
    /// translation and the karaoke fills — are redrawn, and the pill re-fits
    /// when its width changed. `false`: a line came or went (the pill's
    /// content, the island's resting mode may change) — refresh fully.
    /// While hidden the lines are only kept (drawn on show).
    pub fn set_lyric(&self, step: LyricStep) -> Result<bool> {
        let shown = |l: &Option<String>| l.as_deref().is_some_and(|l| !l.trim().is_empty());
        {
            let d = self.display.borrow();
            if shown(&d.lyric) != shown(&step.lyric) || d.has_lyrics != step.has_lyrics || d.has_translation != step.has_translation {
                return Ok(false);
            }
        }
        let write = |d: &mut Display| {
            d.lyric = step.lyric;
            d.lyric_next = step.next;
            d.lyric_prev = step.prev;
            d.lyric_after = step.after;
            d.lyric_idx = step.idx;
            d.karaoke = step.karaoke;
            d.translation = step.translation;
        };
        if self.suppressed.get() {
            self.update_display(write)?;
            return Ok(true);
        }
        let mode = self.mode();
        let resting = self.resting_mode();
        // Mid-way between modes (an activity just ended): the full path settles it.
        if mode != resting && mode != Mode::Expanded {
            return Ok(false);
        }
        let old_size = self.size_for(mode)?;
        write(&mut self.display.borrow_mut());
        let comp = self.compositor();
        let v = &self.views;
        self.set_compact_text(old_size)?;
        let lyric_on = mode == Mode::Expanded && self.page.get() == Page::Media;
        {
            let d = self.display.borrow();
            self.render_lyrics(&d, lyric_on)?;
            v.expanded.translation.set_text(comp, d.translation.as_deref().unwrap_or(""), self.text_transition(lyric_on))?;
        }
        if matches!(mode, Mode::Compact | Mode::Expanded) && self.size_for(mode)? != old_size {
            // The lyric pill stretches to each line; the page's height follows its rows.
            self.apply(mode, true)?;
        }
        Ok(true)
    }

    /// The compact title / lyric line. A longer line waits until the pill,
    /// `old` (its size before the display changed), has widened for it (else
    /// it fades in cut by the pill's end, audit 2 #4).
    fn set_compact_text(&self, old: (f32, f32)) -> Result<()> {
        let mode = self.mode();
        let how = self.text_transition(mode == Mode::Compact);
        let wait = match how {
            Some((kind, secs)) if mode == Mode::Compact => {
                let new = self.size_for(mode)?;
                let springs = self.springs.get();
                match springs.mode_motion(mode) {
                    Motion::Spring(s) if new.0 > old.0 => {
                        let p = polish::axis_plan(s, old, new, springs.elastic);
                        transition::in_wait(kind, secs, morph::reach(p.w, p.w_delay, old.0, new.0, morph::WIDEN_SHARE))
                    }
                    _ => 0.0,
                }
            }
            _ => 0.0,
        };
        self.views.morph.text.set_text_after(self.compositor(), &self.compact_text(), how, wait)
    }

    /// The elapsed / remaining labels (re-fitted only when their text changed).
    fn render_times(&self, position: f64, duration: f64) -> Result<()> {
        let e = &self.views.expanded;
        let elapsed = layout::fmt_time(position);
        let remaining = format!("-{}", layout::fmt_time((duration - position).max(0.0)));
        if e.elapsed.text() != elapsed || e.remaining.text() != remaining {
            e.elapsed.set_text(&elapsed)?;
            e.remaining.set_text(&remaining)?;
            self.layout_times()?;
        }
        Ok(())
    }

    /// New artwork (encoded image bytes, e.g. from GSMTC), or none. The same
    /// `Rc` again is a no-op.
    pub fn set_artwork(&self, bytes: Option<Rc<[u8]>>) -> Result<()> {
        let same = match (&*self.artwork.borrow(), &bytes) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return Ok(());
        }
        *self.artwork.borrow_mut() = bytes;
        self.render_artwork()
    }

    /// Show or hide the Dev tab (the track fits the tabs); hiding it while
    /// on the Dev page goes back to Media.
    fn set_dev_tab(&self, on: bool) -> Result<()> {
        if self.dev_tab.replace(on) == on {
            return Ok(());
        }
        let e = &self.views.expanded;
        e.tabs[4].root.SetIsVisible(on)?;
        set_tab_track(&e.track.0, &e.track.1, Page::tabs(on).len())?;
        self.restyle_dev_badge()?;
        if !on && self.page.get() == Page::Dev {
            self.set_page(Page::Media)?;
        }
        Ok(())
    }

    /// The Dev tab shows.
    pub fn dev_tab(&self) -> bool {
        self.dev_tab.get()
    }

    /// The Dev tab's dot: the accent while an agent waits.
    fn restyle_dev_badge(&self) -> Result<()> {
        let e = &self.views.expanded;
        let waiting = self.dev_tab.get() && crate::dev_page::waiting();
        e.dev_badge.SetIsVisible(waiting)?;
        if waiting {
            e.dev_badge_brush.SetColor(color(ask_view::accent_fill()))?;
        }
        Ok(())
    }

    /// The Dev page's height now (its rows, clamped).
    fn dev_page_h(&self) -> f32 {
        dyn_style::dev_page::layout::content_height(&self.page_state().dev_rows)
    }

    /// Draw the Dev page's rows (when it is the page; cheap when unchanged).
    fn render_dev_page(&self) -> Result<()> {
        let (lang, logos) = {
            let c = self.cfg.borrow();
            (c.system.language, c.agents.brand_logos)
        };
        let counts = self.page_state().dev_rows;
        let offset = self.dev_scroll.get().clamp(0.0, dyn_style::dev_page::layout::max_scroll(&counts));
        self.dev_scroll.set(offset);
        let sections = crate::dev_page::sections(lang, logos);
        self.views.dev_page.render(&self.renderer, sections, self.dev_page_h(), offset, lang, self.high_contrast.get(), ask_view::accent_fill())
    }

    /// The Dev page's model changed: redraw it (and refit the island while
    /// it shows), and the tab's dot.
    pub fn dev_page_changed(&self) -> Result<()> {
        self.restyle_dev_badge()?;
        if self.page.get() != Page::Dev {
            return Ok(());
        }
        let before = self.shown_size.get();
        self.render_dev_page()?;
        if self.mode() == Mode::Expanded {
            if self.size_for(Mode::Expanded)? != before {
                self.apply(Mode::Expanded, true)?;
            }
            crate::dev_page::kick();
        }
        Ok(())
    }

    /// The Dev page is on screen (its clocks tick).
    pub fn dev_page_visible(&self) -> bool {
        self.mode() == Mode::Expanded && self.page.get() == Page::Dev
    }

    /// Re-read the Dev page's clocks.
    pub fn dev_page_tick(&self) -> Result<()> {
        self.render_dev_page()
    }

    /// The wheel over the Dev page: a row per step (+ = down). Whether it took the wheel.
    pub fn scroll_dev_page(&self, steps: i32) -> Result<bool> {
        if !self.dev_page_visible() {
            return Ok(false);
        }
        let counts = self.page_state().dev_rows;
        self.dev_scroll.set(dyn_style::dev_page::layout::scrolled(self.dev_scroll.get(), steps, &counts));
        self.render_dev_page()?;
        Ok(true)
    }

    /// The Dev page's row under `p` (island DIPs): its click, or Open on a
    /// port of this PC.
    pub fn dev_page_hit(&self, p: (f32, f32)) -> Option<dyn_rex::action::DevAction> {
        // A Rex card's Later / Mute act like a row's click (`alert.rs`).
        if let Some(a) = self.alert_action_at(p) {
            return Some(a);
        }
        if !self.dev_page_visible() {
            return None;
        }
        let size = self.size_for(Mode::Expanded).ok()?;
        let pages = pages_rect(size);
        let local = (p.0 - pages.x, p.1 - pages.y - TAB_ROW);
        let (lang, logos) = {
            let c = self.cfg.borrow();
            (c.system.language, c.agents.brand_logos)
        };
        let sections = crate::dev_page::sections(lang, logos);
        let (row, on_open) = dev_page_view::hit(&sections, self.dev_scroll.get(), self.dev_page_h(), local)?;
        match (on_open, row.open) {
            (true, Some(port)) => Some(dyn_rex::action::DevAction::PortVisit(port)),
            _ => row.click.as_ref().and_then(crate::dev_page::action_of),
        }
    }

    /// Switch the expanded page (tab row).
    pub fn set_page(&self, page: Page) -> Result<()> {
        // No Dev tab (the setting, or nothing feeds it): no Dev page.
        let page = if page == Page::Dev && !self.dev_tab.get() { Page::Media } else { page };
        if page != Page::Media {
            self.views.extras.set_open(self.compositor(), false, true)?;
        }
        let prev = self.page.replace(page);
        let e = &self.views.expanded;
        let c = self.compositor();
        if page == Page::Dev && prev != Page::Dev {
            self.dev_scroll.set(0.0);
            self.render_dev_page()?;
            crate::dev_page::kick();
        }
        for (v, p) in [(&e.media, Page::Media), (&e.shelf, Page::Shelf), (&e.timer, Page::Timer), (&e.system, Page::System), (&e.dev, Page::Dev)] {
            let on = p == page;
            fade(c, v, if on { 1.0 } else { 0.0 }, if on { timing::PAGE_IN } else { timing::PAGE_OUT }, if on && prev != page { timing::PAGE_IN_DELAY } else { 0.0 }, true)?;
        }
        if self.mode() == Mode::Expanded {
            self.apply(Mode::Expanded, true)?;
        }
        // The shelf header band exists only on the Shelf page.
        self.refresh_reveal()?;
        if prev != page {
            self.mode_changed();
        }
        Ok(())
    }

    /// Move to `mode`, springing the shape and moving content out and in
    /// (macOS `apply`). Under reduce motion the shape jumps and the content
    /// cross-fades.
    pub fn apply(&self, mode: Mode, animate: bool) -> Result<()> {
        if mode != Mode::Expanded {
            self.views.extras.set_open(self.compositor(), false, false)?;
        }
        let prev = self.mode.replace(mode);
        let size = self.size_for(mode)?;
        let place = self.placement(mode, size);
        let rect = place.island;
        let k = self.scale();
        let offset = Vector2 { X: snap(rect.x, k), Y: snap(rect.y, k) };
        let radius = layout::radius_for(mode, size);
        let sz = Vector2 { X: size.0, Y: size.1 };
        let springs = self.springs.get();
        let how = animate.then(|| springs.mode_motion(mode));
        let spring = match how {
            Some(Motion::Spring(s)) => Some(s),
            _ => None,
        };
        let from = self.shown_size.replace(size);
        // Width leads, height drips (shrinking: the height retracts first).
        let plan = spring.map(|s| polish::axis_plan(s, from, size, springs.elastic));
        // Shape first, content last: incoming content that doesn't travel
        // waits for the height (`morph::content_hold`).
        // Expanding to Media: until the transport row (scaled in from the
        // top, `content_top`) clears the growing edge.
        let clear = if mode == Mode::Expanded && self.page.get() == Page::Media {
            (pages_rect(size).y + TAB_ROW + media::TOGGLE.bottom()) * timing::CONTENT.scale as f32
        } else {
            0.0
        };
        // An activity's next face (a card into the resting pill, a banner
        // over a pill) waits the same way (`swap_face`).
        let face_swap = prev == mode && mode == Mode::Activity && self.views.activity.face_pending.get();
        let hold = match plan {
            Some(p) if prev != mode || face_swap => morph::content_hold(p.h, p.h_delay, from.1, size.1, clear),
            _ => 0.0,
        };
        match plan {
            Some(p) => self.glass.shape.set(sz, radius, offset, p)?,
            None => self.glass.shape.jump(sz, radius, offset)?,
        }
        if glint_fires(prev, mode, spring.is_some()) && springs.glint && self.glass.rim_on() && self.cfg.borrow().glass.glint {
            self.glass.sweep(size.0, radius.min(size.1 / 2.0))?;
        }
        self.update_rim()?;
        // Opening ends the peek; a new mode drops a swipe's stretch. A bent
        // shape that changed size re-centres its bend.
        let d = self.deform.get();
        let nd = polish::Deform { peeking: d.peeking && polish::swells(mode), stretch: if prev == mode { d.stretch } else { 0.0 }, ..d };
        if nd != d || (nd != polish::Deform::default() && from != size) {
            self.deform.set(nd);
            self.reshape(spring.unwrap_or(springs.interactive))?;
        }

        let c = self.compositor();
        let anim = match spring {
            Some(s) => Some(motion::natural_motion(c, s)?),
            None => None,
        };
        // Content already on screen (same mode, new size) springs to its new
        // rects with the shape; incoming content is placed at once (it is
        // hidden until it moves in). The shared artwork and title morph
        // between Compact and Expanded (`crate::morph`).
        self.update_marquee()?;
        self.layout_content(mode, size, if prev == mode { anim.as_ref() } else { None }, animate, prev == Mode::Expanded)?;
        self.layout_morph(morph::change(prev, mode, how), mode, spring, hold)?;
        self.sync_karaoke()?;
        // Outgoing content fades and shrinks, incoming grows in once the
        // shape has started to open, both about the island's centre. Within
        // the same mode a running transition is left alone (a re-start would
        // delay the incoming content again); a jump always settles it.
        let transition = prev != mode || how.is_none();
        let pages_origin = {
            let r = pages_rect(size);
            (r.x, r.y)
        };
        for (v, m) in self.views.roots() {
            let on = m == mode;
            if on {
                v.SetCenterPoint(if m == Mode::Expanded { content_top(size, pages_origin) } else { content_center(size, (0.0, 0.0)) })?;
            }
            if transition {
                move_content(c, v, held_move(content_move(on, how), on, hold))?;
            }
        }
        // The shared layer stays on screen across Compact <-> Expanded (its
        // elements morph); it moves in and out like a mode root otherwise.
        let layer = &self.views.morph.root;
        let layer_on = morph::slot_for(mode).is_some();
        if layer_on {
            layer.SetCenterPoint(content_center(size, (0.0, 0.0)))?;
        }
        if layer_on != morph::slot_for(prev).is_some() || how.is_none() {
            move_content(c, layer, held_move(content_move(layer_on, how), layer_on, hold))?;
        }
        // The trailing side moves with the compact / activity content.
        let pair_root = &self.views.pair.root;
        let pair_on = matches!(mode, Mode::Compact | Mode::Activity);
        if pair_on {
            pair_root.SetCenterPoint(content_center(size, (0.0, 0.0)))?;
        }
        if pair_on != matches!(prev, Mode::Compact | Mode::Activity) || how.is_none() {
            move_content(c, pair_root, held_move(content_move(pair_on, how), pair_on, hold))?;
        }
        self.layout_pair(mode, size, if prev == mode { anim.as_ref() } else { None })?;
        // A HUD / alert materializes out of the island (scale 0.6 → 1 on the
        // pop spring, opacity over its first 40 %).
        if transition && mode == Mode::Activity && matches!(how, Some(Motion::Spring(_))) {
            // A card waits for its shape; a pill-high HUD pops at once.
            let grows = size.1 - from.1 > CARD_GROW_MIN;
            self.materialize(&self.views.activity.root, if grows { hold } else { 0.0 })?;
        }
        self.face_in(mode, prev, how, hold, size)?;
        self.update_eq()?;
        self.views.pages.show(self.page.get(), mode == Mode::Expanded)?;
        // Expanding, leaving or a new page: the reveal follows where the
        // pointer is now (leaving: back to rest with the content).
        self.refresh_reveal()?;
        let progress = &self.views.expanded.progress;
        if mode == Mode::Expanded && self.page.get() == Page::Media {
            progress.arm(c)?;
        } else {
            progress.disarm()?;
            // Hidden: no drag, no hover; the track rests.
            progress.set_scrub(c, None)?;
            if progress.hover.replace(false) {
                progress.place_track(k, None)?;
            }
        }

        self.layout_bubble(mode, place, anim.as_ref(), animate)?;
        self.layout_dots(mode, place, spring)?;
        // The hit window covers the old and the new island while the shape springs.
        crate::input::apply_zone(&self.panel, place.zone(k), plan.map(|p| p.settle_spring()));
        if prev != mode {
            self.mode_changed();
        }
        Ok(())
    }

    /// Press feedback on `control` (held `down`, or released) with the
    /// pointer at `at` (island DIPs; the glow starts there). Controls
    /// without feedback (the progress bar) are ignored.
    pub fn press(&self, control: layout::Control, down: bool, at: Option<(f32, f32)>) -> Result<()> {
        use layout::Control;
        if !pressable(control) {
            return Ok(());
        }
        let e = &self.views.expanded;
        let button = match control {
            Control::Tab(p) => &e.tabs[p as usize],
            Control::Gear => &e.gear,
            Control::Pin => &e.pin,
            Control::Prev => &e.prev,
            Control::Toggle => &e.toggle,
            Control::Next => &e.next,
            Control::NudgeEarlier => &e.nudge_earlier,
            Control::NudgeReset => &e.nudge_value,
            Control::NudgeLater => &e.nudge_later,
            Control::Seek(_) => return Ok(()),
            other => match self.views.extras.button(other) {
                Some(b) => b,
                None => return Ok(()),
            },
        };
        // The button's parent: the tab row sits at the pages' origin, the
        // media page's controls one tab row lower.
        let pages = pages_rect(self.shown_size.get());
        let origin = match control {
            Control::Tab(_) | Control::Gear | Control::Pin | Control::Output | Control::Device(_) | Control::MixerMute(_) => (pages.x, pages.y),
            _ => (pages.x, pages.y + TAB_ROW),
        };
        let at = at.map(|(x, y)| (x - origin.0, y - origin.1));
        let ctx = PressCtx { springs: self.springs.get(), high_contrast: self.high_contrast.get(), at };
        button.press(self.compositor(), down, &ctx)
    }

    /// After a DPI / display / work-area change: re-anchor the panel and, if
    /// that moved or resized it, lay everything out again at the new scale.
    pub fn relayout(&self) -> Result<()> {
        // Mid-drag the panel follows the pointer; the drop re-docks.
        if crate::dock::dragging() {
            return Ok(());
        }
        if self.panel.anchor() {
            self.rescale()?;
            self.apply(self.mode(), false)?;
        }
        Ok(())
    }

    /// Re-check the system switches: whether blur is available
    /// (transparency effects, Energy Saver) and whether animation effects
    /// are on (reduce motion, used from the next transition on).
    pub fn refresh_material(&self) -> Result<()> {
        self.sys_reduce.set(!crate::accessibility::animations_enabled());
        self.low_power.set(compose::energy_saver());
        self.resolve_springs();
        self.update_marquee()?;
        self.update_eq()?;
        self.glass.set_translucent(compose::translucency_allowed())?;
        self.apply_contrast(crate::accessibility::high_contrast())
    }

    /// Windows High Contrast on or off ([`crate::contrast`]): opaque fill and
    /// system-colour outline, no rim / glint / shadow; text on the
    /// high-contrast ramp; brighter tracks; no hover dimming. The outline
    /// colour is re-read every time (the contrast theme may have changed).
    fn apply_contrast(&self, on: bool) -> Result<()> {
        let outline = crate::accessibility::contrast_outline();
        self.glass.set_high_contrast(on, outline)?;
        // The split bubble (the island's material, which `set_high_contrast`
        // just switched): under High Contrast its border is the island's
        // system-colour outline.
        let bubble_rim = if on { rgb_a((outline.0.into(), outline.1.into(), outline.2.into()), 1.0) } else { BUBBLE_BORDER };
        self.views.bubble.rim_brush.SetColor(color(bubble_rim))?;
        if self.high_contrast.replace(on) == on {
            return Ok(());
        }
        self.renderer.set_high_contrast(on)?;
        // Non-text tints on the same ramp (macOS `contrast_rgba`): the
        // artwork placeholder tiles, the EQ bars and the progress fill.
        let m = &self.views.morph;
        for art in [&m.art_compact, &m.art_expanded, &self.views.bubble.art] {
            art.set_high_contrast(on)?;
        }
        {
            let d = self.display.borrow();
            self.views.compact.eq.set_tint(eq_tint(d.accent, d.playing, on))?;
            self.views.expanded.eq.set_tint(eq_tint(d.accent, d.playing, on))?;
            self.views.expanded.progress.fill_brush.SetColor(color(fill_tint(d.accent, d.playing, on)))?;
        }
        let track = color(rgb_a((1.0, 1.0, 1.0), Label::Quaternary.alpha_for(on) as f32));
        self.views.activity.track_brush.SetColor(track)?;
        self.views.expanded.progress.track_brush.SetColor(track)?;
        self.paint_reveal(false)
    }

    // ------------------------------------------------------------ hover reveal

    /// The pointer moved over the island (`Some`, island DIPs) or left it
    /// (`None`): the secondary controls in its band fade up, the others back
    /// down (`timing::REVEAL`). Only while expanded.
    pub fn set_pointer(&self, p: Option<(f32, f32)>) -> Result<()> {
        self.pointer.set(p);
        self.update_specular(p)?;
        self.hover_picker(p)?;
        self.refresh_reveal()
    }

    /// The open output picker's hover look follows the pointer `p` (island
    /// DIPs): the row's highlight, the slider's grown track.
    fn hover_picker(&self, p: Option<(f32, f32)>) -> Result<()> {
        if !self.views.extras.is_open() && p.is_some() {
            return Ok(());
        }
        let local = p.filter(|_| self.mode() == Mode::Expanded && self.page.get() == Page::Media).and_then(|p| {
            let pages = pages_rect(self.size_for(Mode::Expanded).ok()?);
            Some((p.0 - pages.x, p.1 - pages.y))
        });
        let changed = self.views.extras.hover_at(local, &self.display.borrow(), self.media_page_h());
        if changed {
            let lang = self.cfg.borrow().system.language;
            self.views.extras.render(self.compositor(), &self.display.borrow(), lang, self.media_page_h(), self.high_contrast.get())?;
        }
        Ok(())
    }

    /// The press swell (`on`: the island is held, `ISLAND_PRESS`): the
    /// resting island grows 3 % about its centre on the interactive spring
    /// and springs back on release ([`polish::swell_scale`]).
    pub fn swell(&self, on: bool) -> Result<()> {
        // Side by side: a press on the trailing side presses its content.
        let at = self.press_at.get().or(self.pointer.get());
        let trailing = on && at.and_then(|p| self.pair_side_at(p)) == Some(dyn_core::pair::Side::Trailing);
        if trailing || (!on && self.pair_pressed.get()) {
            self.pair_pressed.set(trailing);
            return self.press_pair(trailing);
        }
        let springs = self.springs.get();
        let d = self.deform.get();
        self.deform.set(polish::Deform { pressed: on, ..d });
        self.reshape(if on { springs.interactive } else { springs.expand })
    }

    /// The two-stage hover's bulge (`on`: the pointer is over the resting
    /// island, not open yet): `HOVER_BULGE` about its centre on the
    /// interactive spring; off springs back. Opening ends it ([`Island::apply`]).
    pub fn peek(&self, on: bool) -> Result<()> {
        let d = self.deform.get();
        if d.peeking == on {
            return Ok(());
        }
        self.deform.set(polish::Deform { peeking: on, ..d });
        self.reshape(self.springs.get().interactive)
    }

    /// A swipe's stretch (points, + = towards the right) following the
    /// finger on the interactive spring.
    pub fn stretch(&self, pts: f32) -> Result<()> {
        let d = self.deform.get();
        self.deform.set(polish::Deform { stretch: pts, ..d });
        self.reshape(self.springs.get().interactive)
    }

    /// The swipe ended: the stretch springs back, with a small bounce (the
    /// pop spring) when it `committed`.
    pub fn release_stretch(&self, committed: bool) -> Result<()> {
        let d = self.deform.get();
        if d.stretch == 0.0 {
            return Ok(());
        }
        self.deform.set(polish::Deform { stretch: 0.0, ..d });
        let springs = self.springs.get();
        self.reshape(if committed { springs.pop } else { springs.expand })
    }

    /// Spring the shape to what [`Island::deform`] says now.
    fn reshape(&self, spring: Spring) -> Result<()> {
        let springs = self.springs.get();
        let (w, h) = self.shown_size.get();
        let s = polish::deform(self.deform.get(), self.mode(), springs.fade, w);
        let spring = (!springs.fade).then_some(spring);
        self.glass.shape.deform(s.sx, s.sy, s.tx, Vector2 { X: w, Y: h }, spring)
    }

    /// The motion budget for the current style, Reduce Motion and Energy
    /// Saver (`dyn_style::springs_for`); the fade path is `reduce_motion`.
    fn resolve_springs(&self) {
        let s = springs_for(self.cfg.borrow().motion.style, self.sys_reduce.get(), self.low_power.get());
        self.springs.set(s);
        if s.fade && !self.reduce_motion.replace(true) {
            // No neck on the fade path: release it now (bubble round,
            // nothing bound), not at the next split or merge.
            self.neck_merging.set(false);
            self.views.neck.set_on(false, &self.views.bubble.root);
        }
        self.reduce_motion.set(s.fade);
    }

    /// The rim's specular spot follows the pointer `p` (island DIPs) while
    /// it is over the island and the feature runs ([`polish::specular_on`]),
    /// at most `SPECULAR.max_hz` moves a second; it fades out otherwise.
    fn update_specular(&self, p: Option<(f32, f32)>) -> Result<()> {
        let springs = self.springs.get();
        let on = polish::specular_on(self.cfg.borrow().motion.specular, &springs, self.high_contrast.get(), self.glass.rim_on());
        let w = self.shown_size.get().0;
        let Some((x, _)) = p.filter(|_| on) else {
            self.spec_last.set(None);
            return self.glass.set_specular(None, w, None);
        };
        let now = self.t0.elapsed().as_secs_f64();
        if !SPECULAR.due(self.spec_last.get(), now) {
            return Ok(());
        }
        self.spec_last.set(Some(now));
        self.glass.set_specular(Some(SPECULAR.spot_x(x, w)), w, Some(springs.interactive))
    }

    /// Reveal bands for the last pointer position and the current mode /
    /// page; repaint (fading) if they changed.
    fn refresh_reveal(&self) -> Result<()> {
        let p = self.pointer.get();
        let bands = if self.mode() == Mode::Expanded {
            let size = self.size_for(Mode::Expanded)?;
            reveal::bands(p, pages_rect(size), self.page.get(), crate::pages::Pages::clear_rect())
        } else {
            Bands::default()
        };
        if self.reveal.replace(bands) == bands {
            return Ok(());
        }
        self.paint_reveal(true)
    }

    /// Opacity of the tabs, the gear and the Clear pill for the reveal
    /// bands, the selected page and High Contrast; faded over
    /// `REVEAL.fade` when `animate`.
    fn paint_reveal(&self, animate: bool) -> Result<()> {
        let (b, hc) = (self.reveal.get(), self.high_contrast.get());
        let e = &self.views.expanded;
        let c = self.compositor();
        let page = self.page.get() as usize;
        let d = timing::REVEAL.fade;
        for (n, t) in e.tabs.iter().enumerate() {
            fade(c, t.label.visual(), reveal::tab_opacity(n == page, b.tab_row, hc), d, 0.0, animate)?;
        }
        fade(c, e.gear.label.visual(), reveal::opacity(b.tab_row, hc), d, 0.0, animate)?;
        let pinned = self.cfg.borrow().island.keep_expanded;
        fade(c, e.pin.label.visual(), reveal::pin_opacity(pinned, b.tab_row, hc), d, 0.0, animate)?;
        self.views.extras.reveal(c, reveal::opacity(b.tab_row, hc), d, animate)?;
        let set = self.display.borrow().track_offset.abs() >= 0.05;
        let near = b.tab_row || b.media_header;
        for (readout, n) in [(false, &e.nudge_earlier), (true, &e.nudge_value), (false, &e.nudge_later)] {
            fade(c, n.label.visual(), reveal::nudge_opacity(readout, set, near, hc), d, 0.0, animate)?;
        }
        self.views.pages.set_reveal(b.shelf_header, hc, animate)
    }

    /// The rendering device was replaced: redraw every surface.
    pub fn redraw(&self) -> Result<()> {
        self.renderer.redraw_all()
    }

    /// The expanded title scrolls (if it overflows) only while it is on
    /// screen and animation effects are on; otherwise it rests with a fade.
    fn update_marquee(&self) -> Result<()> {
        let on = self.mode() == Mode::Expanded
            && self.page.get() == Page::Media
            && !self.suppressed.get()
            && !self.reduce_motion.get()
            && self.springs.get().loops;
        self.views.morph.title_expanded.set_scroll(on)
    }

    /// Track fraction under `p` (island DIPs), clamped, while the expanded
    /// Media page shows.
    pub fn track_fraction(&self, p: (f32, f32)) -> Option<f32> {
        if self.mode() != Mode::Expanded || self.page.get() != Page::Media {
            return None;
        }
        let size = self.size_for(Mode::Expanded).ok()?;
        Some(layout::seek_fraction(p.0 - pages_rect(size).x))
    }

    /// The pointer is over the progress bar (or not): the track springs to
    /// `TRACK_HOVER` (`TRACK_REST`); instant under reduce motion. A drag
    /// keeps it grown.
    pub fn set_track_hover(&self, over: bool) -> Result<()> {
        let p = &self.views.expanded.progress;
        let shown = self.mode() == Mode::Expanded && self.page.get() == Page::Media;
        let on = (over && shown) || p.scrub.get().is_some();
        if p.hover.replace(on) == on {
            return Ok(());
        }
        let anim = if self.reduce_motion.get() {
            None
        } else {
            Some(motion::natural_motion(self.compositor(), self.springs.get().expand)?)
        };
        p.place_track(self.scale(), anim.as_ref())
    }

    /// Dragging the progress bar with the pointer at `p` (island DIPs): the
    /// knob shows (only while dragging) and the fill follows it.
    pub fn set_scrub(&self, p: (f32, f32)) -> Result<()> {
        let Some(f) = self.track_fraction(p) else { return Ok(()) };
        self.views.expanded.progress.set_scrub(self.compositor(), Some(f))?;
        self.set_track_hover(true)
    }

    /// A bar drag ends with the pointer at `p` (`None`: cancelled): the
    /// knob goes, the fill runs on from where it was let go (re-anchored
    /// there at once, so it doesn't run back until playback reports the
    /// seek). Returns where to seek: once, on release (as on macOS; the
    /// press only shows the knob), nowhere when cancelled or off the page.
    pub fn end_scrub(&self, p: Option<(f32, f32)>) -> Result<Option<f32>> {
        let release = p.and_then(|p| self.track_fraction(p));
        let progress = &self.views.expanded.progress;
        progress.set_scrub(self.compositor(), None)?;
        if let Some(f) = release {
            progress.reanchor(f);
        }
        if self.mode() == Mode::Expanded && self.page.get() == Page::Media {
            progress.arm(self.compositor())?;
        }
        Ok(release)
    }

    // ------------------------------------------------------------ layout

    fn update_eq(&self) -> Result<()> {
        let d = self.display.borrow();
        let timer_only = d.timer_compact();
        // Energy Saver and Reduce Motion (animation effects off) keep both
        // equalizers still (a decorative loop).
        let playing = d.playing && d.has_media && self.springs.get().loops && !self.reduce_motion.get();
        let style = self.cfg.borrow().media.visualizer_style;
        let c = self.compositor();
        let compact = &self.views.compact.eq;
        compact.set_style(c, style)?;
        // Side by side the leading media's equalizer has left (the trailing
        // side's own runs while it shows playing media).
        compact.set_running(c, self.mode() == Mode::Compact && playing && !timer_only && d.pair.is_none())?;
        let pv = &self.views.pair;
        let trailing_eq = d.pair.as_ref().is_some_and(|p| p.content.eq)
            && matches!(self.mode(), Mode::Compact | Mode::Activity)
            && self.springs.get().loops
            && !self.reduce_motion.get()
            && !self.suppressed.get();
        for (i, f) in pv.faces.iter().enumerate() {
            f.eq.set_style(c, style)?;
            f.eq.set_running(c, trailing_eq && i == pv.front.get())?;
        }
        // The expanded one trails the title while the media page shows.
        let expanded = &self.views.expanded.eq;
        expanded.set_style(c, style)?;
        expanded.set_running(c, self.mode() == Mode::Expanded && self.page.get() == Page::Media && playing)
    }

    /// The compact equalizer moves and the island is on screen: a live
    /// visualizer style may listen to the output.
    pub fn eq_running(&self) -> bool {
        let pair = self.views.pair.faces.iter().any(|f| f.eq.running());
        (self.views.compact.eq.running() || self.views.expanded.eq.running() || pair) && !self.suppressed.get()
    }

    /// A spectrum frame for the equalizer (`None`: silence, back to its loop).
    pub fn set_spectrum(&self, frame: Option<dyn_core::visualizer::Frame>) -> Result<()> {
        self.views.compact.eq.set_live(self.compositor(), frame)?;
        for f in &self.views.pair.faces {
            f.eq.set_live(self.compositor(), frame)?;
        }
        self.views.expanded.eq.set_live(self.compositor(), frame)
    }

    /// Lay out `mode`'s content for an island of `size`: content rects
    /// spring with `anim` (or are set at once); the tab highlight fades when
    /// `animate`, its capsule springs only if `was_expanded` (the tab row is
    /// already on screen).
    fn layout_content(&self, mode: Mode, size: (f32, f32), anim: Option<&Natural>, animate: bool, was_expanded: bool) -> Result<()> {
        let k = self.scale();
        let v = &self.views;
        match mode {
            Mode::Idle => v.idle.clock.set_frame(layout::idle_clock(size))?,
            Mode::Compact => {
                let r = self.compact_layout(size, self.pill()?);
                let c = &v.compact;
                frame(&c.eq.root, r.eq, k, anim)?;
                c.wing.set_frame(r.wing)?;
            }
            Mode::Expanded => {
                let page = self.page.get();
                let (lyric_row, translation_row) = {
                    let d = self.display.borrow();
                    let row = d.has_lyrics && d.has_media && page == Page::Media;
                    (row, row && d.has_translation)
                };
                let e = &v.expanded;
                frame(&e.root, pages_rect(size), k, anim)?;
                e.artist.set_frame(media::ARTIST)?;
                e.source.set_frame(media::SOURCE)?;
                self.layout_times()?;
                e.progress.place_track(k, anim)?;
                e.prev.set_frame(media::PREV)?;
                e.toggle.set_frame(media::TOGGLE)?;
                e.next.set_frame(media::NEXT)?;
                v.extras.layout(pages_rect(size), self.media_page_h(), k, anim)?;
                e.lyrics.set_frame(translation_row, k)?;
                // The area fades with the height change instead of popping:
                // out before the shape has shrunk over it, in once it has
                // grown under it (`lyric_row_fade`).
                let (to, duration, delay) = lyric_row_fade(lyric_row);
                fade(self.compositor(), &e.lyrics.root, to, duration, delay, animate && !self.reduce_motion.get())?;
                // The nudge comes and goes with the lyric row; the translation
                // line with its own row under it.
                e.nudge_earlier.set_frame(media::NUDGE_EARLIER)?;
                e.nudge_value.set_frame(media::NUDGE_VALUE)?;
                e.nudge_later.set_frame(media::NUDGE_LATER)?;
                fade(self.compositor(), &e.nudge, to, duration, delay, animate && !self.reduce_motion.get())?;
                e.translation.set_frame(media::TRANSLATION, k, anim)?;
                let (to, duration, delay) = lyric_row_fade(translation_row);
                fade(self.compositor(), &e.translation.root, to, duration, delay, animate && !self.reduce_motion.get())?;
                // Page visibility is faded by `set_page`.
                // Tab highlight: the capsule moves to the selected tab; the
                // glyphs are drawn at Primary and the unselected ones fade to
                // their reveal opacity (dim unless the pointer is near).
                let cap = layout::tab_track::capsule(page as usize);
                let cap_anim = match capsule_spring(animate, &self.springs.get(), was_expanded) {
                    Some(s) => Some(motion::natural_motion(self.compositor(), s)?),
                    None => None,
                };
                move_to(&e.capsule, cap.x, cap.y, k, cap_anim.as_ref())?;
                for (n, t) in e.tabs.iter().enumerate() {
                    let to = reveal::tab_opacity(n == page as usize, self.reveal.get().tab_row, self.high_contrast.get());
                    fade(self.compositor(), t.label.visual(), to, timing::RIM_FADE, 0.0, animate)?;
                }
            }
            Mode::Activity => {
                let size = self.activity_content_size(size);
                let r = match self.download_on() {
                    Some(level) => crate::glance::download_rects(size, level),
                    None => layout::activity_rects(size),
                };
                v.activity.labeled.set(self.download_on());
                let a = &v.activity;
                a.icon.set_frame(r.icon)?;
                a.icon_root.SetCenterPoint(Vector3 { X: r.icon.x + r.icon.w / 2.0, Y: r.icon.y + r.icon.h / 2.0, Z: 0.0 })?;
                a.text.set_frame(r.text)?;
                a.value.set_frame(r.value)?;
                frame(&a.track, r.track, k, anim)?;
                // Fully round caps.
                set_round(&a.track_clip, (r.track.w, r.track.h), r.track.h / 2.0)?;
                if let Some(l) = self.banner_layout()? {
                    a.banner.layout(&l)?;
                }
                a.alert.layout()?;
                self.render_activity(false)?;
            }
        }
        Ok(())
    }

    /// The compact pill's rects for an island of `size`; side by side the
    /// title / lyric ends before the trailing segment
    /// (`dyn_style::pair::pair_rects`) and a leading timer's countdown with it.
    fn compact_layout(&self, size: (f32, f32), pill: Option<LyricPill>) -> layout::CompactRects {
        let mut r = layout::compact_rects(size, pill);
        if let Some(wide) = self.display.borrow().pair.as_ref().map(|p| p.content.wide()) {
            let p = dyn_style::pair::pair_rects(size, pill, wide, self.scale());
            r.text = p.lead_text;
            r.wing = Rect::new(p.lead_text.right() - r.wing.w, r.wing.y, r.wing.w, r.wing.h);
        }
        r
    }

    /// What the compact pill shows in the shared places (`art_tile`: its
    /// artwork tile is shown).
    fn compact_shows(&self, art_tile: bool) -> CompactShows {
        let text = self.compact_text();
        let d = self.display.borrow();
        CompactShows { art_tile, media_art: d.has_media && !d.timer_compact(), title: text == d.title }
    }

    /// Lay out the shared artwork and title ([`MorphView`]) for `mode` and
    /// run `change`: morph between the compact and expanded rects on
    /// `spring`, cross-fade in place under reduce motion, or place at once.
    /// Both views are laid out at their native size every time.
    /// Incoming views that don't travel wait `hold` seconds (`morph::held`).
    fn layout_morph(&self, change: Change, mode: Mode, spring: Option<Spring>, hold: f64) -> Result<()> {
        let Some(cfg) = morph::slot_for(mode) else { return Ok(()) };
        if change == Change::Hold {
            return Ok(());
        }
        let k = self.scale();
        let c = self.compositor();
        let m = &self.views.morph;
        let pill = self.pill()?;
        let compact = self.compact_layout(self.size_for(Mode::Compact)?, pill);
        let page = self.page.get();
        let pages = pages_rect(self.size_for(Mode::Expanded)?);

        // Compact views (the text box springs with a resizing pill).
        let resize = match (change, spring, cfg) {
            (Change::Relayout, Some(s), Slot::Compact) => Some(motion::natural_motion(c, s)?),
            _ => None,
        };
        m.art_compact.set_box(Rect::new(0.0, 0.0, compact.art.w, compact.art.h), k, None)?;
        let align = compact_align(pill.is_some(), self.cfg.borrow().lyrics.align);
        let mut style = COMPACT_TEXT.align(align);
        style.lines = compact.lines;
        // A karaoke line waits dimmed for its fill (`sync_compact_fill`
        // dims it only while a fill shows over it).
        style.color = m.text.style.get().color;
        m.text.set_style(style)?;
        m.text.set_frame(morph::text_local(compact.text), k, resize.as_ref())?;
        self.sync_compact_fill()?;
        // Expanded views.
        m.art_expanded.set_box(Rect::new(0.0, 0.0, media::ART.w, media::ART.h), k, None)?;
        m.title_expanded.set_frame(morph::text_local(media::title_with_eq()))?;

        let shows = self.compact_shows(compact.show_art);
        let target = |el: Element, places: Places| ShareTarget {
            el,
            places,
            cfg,
            on: morph::visible(el, mode, page, shows),
            shared: morph::shared(el, page, shows),
        };
        let expanded = mode == Mode::Expanded;
        let art = morph::art_places(&compact, pages);
        let placed = m.art.place(c, k, &target(Element::Art, art), change, spring, expanded, hold)?;
        // Both tiles keep the reference's corner-to-side ratio (they cover
        // the same rect), so the corner eases 7 -> 14 as the tile grows.
        let radii = [layout::COMPACT_ART_RADIUS, media::ART_RADIUS];
        let scales = morph::slot_scales(art.refs.map(f64::from), cfg);
        let corners = morph::slot_corners(f64::from(radii[cfg as usize]), scales);
        for (i, a) in [&m.art_compact, &m.art_expanded].into_iter().enumerate() {
            let r = corners[i] as f32;
            let travels = morph::travels(change, morph::shared(Element::Art, page, shows));
            match (placed.stays[i], travels, spring) {
                // Fading out in place at its old scale: keep its corner too.
                (Some(d), _, _) => a.corner_later(c, r, d)?,
                (None, true, Some(s)) => a.spring_corner(c, r, s, placed.lag)?,
                _ => a.set_corner(r)?,
            }
        }
        let title = morph::title_places(&compact, pages, COMPACT_TEXT.size, TITLE.size);
        m.title.place(c, k, &target(Element::Title, title), change, spring, expanded, hold)?;
        Ok(())
    }

    /// Elapsed / remaining time labels: their rects, widened away from the
    /// track if the current text doesn't fit.
    fn layout_times(&self) -> Result<()> {
        let e = &self.views.expanded;
        let elapsed_w = self.renderer.measure(&e.elapsed.text(), &ELAPSED)?;
        let remaining_w = self.renderer.measure(&e.remaining.text(), &REMAINING)?;
        e.elapsed.set_frame(media::fit_time(media::ELAPSED, fit_width(elapsed_w), true))?;
        e.remaining.set_frame(media::fit_time(media::REMAINING, fit_width(remaining_w), false))
    }

    /// The split bubble is out beside the island (`split::bubble_out`).
    fn bubble_shown(&self, mode: Mode, tucked: bool) -> bool {
        split::bubble_out(mode == Mode::Expanded, self.display.borrow().bubble.is_some(), tucked)
    }

    /// Split the second activity into the bubble beside the island, or merge
    /// it back: the bubble springs out of / into the island's right end with
    /// the island spring while the neck (bound to both) thins / widens; on a
    /// merge it fades once it is mostly in. Without a spring (reduce motion,
    /// animations off) there is no neck: the bubble cross-fades in place.
    fn layout_bubble(&self, mode: Mode, place: placement::Placement, spring: Option<&Natural>, animate: bool) -> Result<()> {
        let show = self.bubble_shown(mode, place.tucked);
        let b = &self.views.bubble;
        let was_out = b.out.replace(show);
        // The neck's expressions are bound only while a bubble is involved
        // (out, splitting or merging): at rest with none the island idles
        // with nothing bound. A merge keeps them until it has settled.
        let animated = spring.is_some() && !self.reduce_motion.get();
        let merging = animated && was_out && !show;
        if !animated || show {
            self.neck_merging.set(false);
        }
        let goo = self.views.neck.set_on(animated && (show || was_out || self.neck_merging.get()), &b.root);
        if merging && goo {
            self.neck_merging.set(true);
            let ms = spring.map_or(0.0, |s| split::settle_secs(s.spring()) * 1000.0);
            self.panel().start_timer(NECK_TIMER, ms.ceil() as u32);
        }
        let plan = split::bubble_plan(show, was_out, mode == Mode::Expanded, spring.is_some(), goo, animate);
        let k = self.scale();
        if plan.from_docked {
            let r = dyn_style::split::bubble_rect(place.island, 0.0);
            move_to(&b.root, r.x, r.y, k, None)?;
        }
        if plan.moves {
            let r = dyn_style::split::bubble_rect(place.island, if show { 1.0 } else { 0.0 });
            move_to(&b.root, r.x, r.y, k, spring)?;
        }
        let to = if show { 1.0 } else { 0.0 };
        match plan.fade {
            Some((dur, delay)) => fade(self.compositor(), &b.root, to, dur, delay, true)?,
            None => fade(self.compositor(), &b.root, to, 0.0, 0.0, false)?,
        }
        let delay = plan.fade.map_or(0.0, |(_, delay)| delay);
        self.materialize_bubble(show, was_out, plan.fade.is_some(), delay, place.island)
    }

    /// The bubble's glass grows out of the island as it splits and shrinks
    /// back into it as it merges (`timing::Materialize::step`: scale 0.6 ↔ 1
    /// about the edge facing the island, on the pop spring, after the fade's
    /// `delay`), like macOS. Its body scales, not its root, which the neck
    /// reads and squash-stretches. Round at rest when the change doesn't
    /// animate or on the fade path (reduce motion).
    fn materialize_bubble(&self, show: bool, was_out: bool, animate: bool, delay: f64, island: Rect) -> Result<()> {
        let body = &self.views.bubble.body;
        let springs = self.springs.get();
        let m = timing::Materialize::under(&springs);
        // A grow / shrink still in flight (or in its delay): where it is.
        let running = if motion::moving(body, &["Scale.X"])? { motion::state(body, "Scale.X")?.map(|(s, _)| s) } else { None };
        let step = m.step(show, was_out, animate, running);
        let c = self.compositor();
        match step {
            timing::MaterializeStep::Keep => Ok(()),
            timing::MaterializeStep::Rest => {
                for p in ["Scale.X", "Scale.Y"] {
                    motion::rest(body, p, 1.0)?;
                }
                body.SetScale(Vector3 { X: 1.0, Y: 1.0, Z: 1.0 })
            }
            timing::MaterializeStep::Grow { from, carry } => {
                self.anchor_bubble_body(island)?;
                for p in ["Scale.X", "Scale.Y"] {
                    let v = if carry { motion::state(body, p)?.map_or(0.0, |(_, v)| v) } else { 0.0 };
                    motion::spring_from(c, body, p, from as f32, v as f32, 1.0, springs.pop, delay)?;
                }
                Ok(())
            }
            timing::MaterializeStep::Shrink { to } => {
                self.anchor_bubble_body(island)?;
                for p in ["Scale.X", "Scale.Y"] {
                    let (s, v) = motion::state(body, p)?.unwrap_or((1.0, 0.0));
                    motion::spring_from(c, body, p, s as f32, v as f32, to as f32, springs.pop, delay)?;
                }
                Ok(())
            }
        }
    }

    /// The bubble body's centre point: the edge facing the island
    /// (`timing::Materialize::anchor` of the split-out bubble).
    fn anchor_bubble_body(&self, island: Rect) -> Result<()> {
        let (ax, ay) = timing::Materialize::anchor(dyn_style::split::bubble_rect(island, 1.0), island);
        self.views.bubble.body.SetCenterPoint(Vector3 { X: ax * BUBBLE, Y: ay * BUBBLE, Z: 0.0 })
    }

    /// [`NECK_TIMER`] fired: a merge has settled; release the neck's
    /// expressions unless a bubble is out again.
    pub fn neck_settled(&self) {
        if !self.neck_merging.replace(false) {
            return;
        }
        let b = &self.views.bubble;
        if !b.out.get() {
            self.views.neck.set_on(false, &b.root);
        }
    }

    /// The bubble's content changed (or came / went) without a mode change:
    /// split / merge it (and move the dots) for the current mode.
    fn relayout_bubble(&self) -> Result<()> {
        let mode = self.mode();
        let place = self.placement(mode, self.size_for(mode)?);
        let spring = match self.springs.get().mode_motion(mode) {
            Motion::Spring(s) => Some(s),
            _ => None,
        };
        let anim = match spring {
            Some(s) => Some(motion::natural_motion(self.compositor(), s)?),
            None => None,
        };
        self.layout_bubble(mode, place, anim.as_ref(), true)?;
        self.layout_dots(mode, place, spring)
    }

    /// The bubble's content: the artwork, or the timer / activity glyph. A
    /// bubble that goes away keeps its last content while it merges. `cue`:
    /// its activity just arrived ([`split::Cues`]): announce it.
    fn render_bubble(&self, cue: bool) -> Result<()> {
        let d = self.display.borrow();
        let Some(bubble) = d.bubble.as_ref() else { return Ok(()) };
        let (symbol, tint) = match bubble {
            Bubble::Media => (None, label(Label::Primary)),
            Bubble::Timer => (Some("timer"), SYSTEM_ORANGE),
            Bubble::Activity(a) => (Some(a.icon.as_str()), rgb_a(a.tint, 1.0)),
        };
        let b = &self.views.bubble;
        b.art.root.SetIsVisible(symbol.is_none())?;
        if symbol.is_none() {
            b.art.set_image(self.artwork.borrow().clone(), true)?;
        }
        let text = symbol.map(glyph_str).unwrap_or_default();
        b.glyph.set_content(&text, TextStyle::icon(BUBBLE_GLYPH_PT, tint), Rect::new(0.0, 0.0, BUBBLE, BUBBLE))?;
        // An activity arriving straight into the bubble is announced too.
        let words = match bubble {
            Bubble::Activity(a) if cue => Some(speech::speech(&a.icon, &a.text, a.level)),
            _ => None,
        };
        // Not while holding the display: UIA may pump messages.
        drop(d);
        if let Some(w) = words.filter(|w| !w.is_empty()) {
            crate::uia::announce(&w);
        }
        Ok(())
    }

    // ------------------------------------------------------------ side by side

    /// Place the divider and the trailing segment for an island of `size`
    /// (`dyn_style::pair::pair_rects`), springing with `anim`. With no
    /// trailing side the last layout stays (it fades out in place).
    fn layout_pair(&self, mode: Mode, size: (f32, f32), anim: Option<&Natural>) -> Result<()> {
        use dyn_style::pair as tok;
        let Some(wide) = self.display.borrow().pair.as_ref().map(|p| p.content.wide()) else { return Ok(()) };
        if !matches!(mode, Mode::Compact | Mode::Activity) {
            return Ok(());
        }
        let pill = if mode == Mode::Compact { self.pill()? } else { None };
        let k = self.scale();
        let r = tok::pair_rects(size, pill, wide, k);
        let pv = &self.views.pair;
        frame(&pv.seg, r.segment, k, anim)?;
        pv.seg.SetCenterPoint(Vector3 { X: r.segment.w, Y: r.segment.h / 2.0, Z: 0.0 })?;
        frame(&pv.divider, r.divider, k, anim)?;
        let local = |x: Rect| Rect::new(x.x - r.segment.x, x.y, x.w, x.h);
        let value = r
            .b_value
            .unwrap_or(Rect::new(r.b_glyph.right() + tok::GLYPH_GAP, (size.1 - tok::VALUE_H) / 2.0, tok::VALUE_W, tok::VALUE_H));
        for f in &self.views.pair.faces {
            f.layout(local(r.b_glyph), local(value), k)?;
        }
        Ok(())
    }

    /// The trailing side's content and its transition
    /// (`dyn_core::pair::changes`): in about the trailing edge with the
    /// divider (the leading media's equalizer leaves), out the same way
    /// back, a member replaced in place cross-fades, the same member rolls
    /// its value. Reduce Motion: 0.2 s cross-fades. `cue`: its activity just
    /// arrived (the attention bounce; announced by the name).
    fn render_pair(&self, cue: bool) -> Result<()> {
        use dyn_core::pair::Change as PC;
        let new = self.display.borrow().pair.clone();
        let old = self.pair_shown.replace(new.clone());
        let change = trailing_change(old.as_ref(), new.as_ref());
        let pv = &self.views.pair;
        let c = self.compositor();
        let springs = self.springs.get();
        let mode = self.mode();
        let on_screen = matches!(mode, Mode::Compact | Mode::Activity) && !self.suppressed.get();
        let reduce = self.reduce_motion.get();
        let t = dyn_style::pair::MOTION;
        let (art, eq_tint) = {
            let d = self.display.borrow();
            (self.artwork.borrow().clone(), eq_tint(d.accent, true, self.high_contrast.get()))
        };
        let line = dyn_style::pair::DIVIDER;
        let alpha = if self.high_contrast.get() { line.alpha_solid } else { line.alpha };
        pv.divider_brush.SetColor(color((1.0, 1.0, 1.0, alpha)))?;
        let front = pv.front.get();
        let small = t.content.scale as f32;
        // How a fade runs: (duration, delay) in, out.
        let (in_fade, out_fade) = if reduce {
            ((t.reduced_fade, 0.0), (t.reduced_fade, 0.0))
        } else {
            ((t.content.in_duration, t.content.in_delay), (t.content.out_duration, 0.0))
        };
        let compact_eq = &self.views.compact.eq.root;
        match (change, new.as_ref()) {
            (PC::Same, Some(p)) => pv.faces[front].fill(c, p, art, eq_tint, on_screen, &springs)?,
            (PC::In, Some(p)) => {
                let f = &pv.faces[front];
                f.fill(c, p, art, eq_tint, false, &springs)?;
                fade(c, &f.root, 1.0, 0.0, 0.0, false)?;
                fade(c, &pv.faces[1 - front].root, 0.0, 0.0, 0.0, false)?;
                self.layout_pair(mode, self.size_for(mode)?, None)?;
                // From 0.96 about the trailing edge (at full size on the fade path).
                let from = if on_screen && !reduce { small } else { 1.0 };
                for p in ["Scale.X", "Scale.Y"] {
                    motion::rest(&pv.seg, p, from)?;
                }
                pv.seg.SetScale(Vector3 { X: from, Y: from, Z: 1.0 })?;
                if on_screen {
                    fade(c, &pv.slot, 0.0, 0.0, 0.0, false)?;
                    motion::ease(c, &pv.slot, "Opacity", 1.0, in_fade.0, in_fade.1, Some(motion::CONTENT_EASE))?;
                    if !reduce {
                        for p in ["Scale.X", "Scale.Y"] {
                            motion::ease(c, &pv.seg, p, 1.0, in_fade.0, in_fade.1, Some(motion::CONTENT_EASE))?;
                        }
                    }
                    fade(c, compact_eq, 0.0, out_fade.0, 0.0, true)?;
                } else {
                    fade(c, &pv.slot, 1.0, 0.0, 0.0, false)?;
                    fade(c, compact_eq, 0.0, 0.0, 0.0, false)?;
                }
                if cue && on_screen {
                    self.pair_bounce(f, in_fade.1)?;
                }
            }
            (PC::Out, _) => {
                if on_screen {
                    motion::ease(c, &pv.slot, "Opacity", 0.0, out_fade.0, 0.0, Some(motion::CONTENT_EASE))?;
                    if !reduce {
                        for p in ["Scale.X", "Scale.Y"] {
                            motion::ease(c, &pv.seg, p, small, out_fade.0, 0.0, Some(motion::CONTENT_EASE))?;
                        }
                    }
                    fade(c, compact_eq, 1.0, in_fade.0, in_fade.1, true)?;
                } else {
                    fade(c, &pv.slot, 0.0, 0.0, 0.0, false)?;
                    fade(c, compact_eq, 1.0, 0.0, 0.0, false)?;
                }
                // Nothing keeps moving out of sight.
                for f in &pv.faces {
                    f.eq.set_running(c, false)?;
                }
            }
            (PC::Replaced, Some(p)) => {
                let back = 1 - front;
                let f = &pv.faces[back];
                f.fill(c, p, art, eq_tint, false, &springs)?;
                self.layout_pair(mode, self.size_for(mode)?, None)?;
                pv.front.set(back);
                if on_screen {
                    fade(c, &pv.faces[front].root, 0.0, out_fade.0, 0.0, true)?;
                    fade(c, &f.root, 0.0, 0.0, 0.0, false)?;
                    fade(c, &f.root, 1.0, in_fade.0, in_fade.1, true)?;
                    if cue {
                        self.pair_bounce(f, in_fade.1)?;
                    }
                } else {
                    fade(c, &pv.faces[front].root, 0.0, 0.0, 0.0, false)?;
                    fade(c, &f.root, 1.0, 0.0, 0.0, false)?;
                }
                pv.faces[front].eq.set_running(c, false)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// The arriving trailing glyph's attention bounce (not under Reduce
    /// Motion / Energy Saver), once the segment has started to come in.
    fn pair_bounce(&self, f: &PairFace, delay: f64) -> Result<()> {
        let springs = self.springs.get();
        if !SymbolEffect::Bounce.allowed(&springs) {
            return Ok(());
        }
        let t = dyn_style::pair::MOTION.attention;
        for p in ["Scale.X", "Scale.Y"] {
            motion::spring_from(self.compositor(), &f.root, p, t.scale as f32, 0.0, 1.0, springs.pop, delay)?;
        }
        Ok(())
    }

    /// Only the trailing value (a timer second): rolls on screen.
    fn render_pair_value(&self) -> Result<()> {
        let Some(p) = self.display.borrow().pair.clone() else { return Ok(()) };
        if self.pair_shown.borrow().as_ref().is_none_or(|s| s.member != p.member) {
            return Ok(());
        }
        let pv = &self.views.pair;
        let f = &pv.faces[pv.front.get()];
        let text = p.content.value.clone().unwrap_or_default();
        let row = if p.member == dyn_core::pair::Member::Timer { &f.timer_value } else { &f.value };
        let on_screen = matches!(self.mode(), Mode::Compact | Mode::Activity);
        let how = digits::change_for(&row.text(), &text, on_screen, &self.springs.get(), Some(dyn_style::roll::RollDir::Down));
        row.set_text(self.compositor(), &text, how)?;
        *self.pair_shown.borrow_mut() = Some(p);
        Ok(())
    }

    /// The minute clock ticked: a working slot's elapsed minutes follow it.
    fn tick_pair_minutes(&self) -> Result<()> {
        let changed = {
            let mut d = self.display.borrow_mut();
            let Some(p) = d.pair.as_mut() else { return Ok(()) };
            let Some(since) = p.since else { return Ok(()) };
            let value = Some(dyn_core::pair::elapsed_value(crate::controller::clock_now() - since));
            let changed = p.content.value != value;
            p.content.value = value;
            changed
        };
        if changed {
            self.render_pair_value()?;
        }
        Ok(())
    }

    /// Press feedback on the trailing side (`timing::PRESS`): its content
    /// scales, not the island; none on the fade path.
    fn press_pair(&self, down: bool) -> Result<()> {
        let seg = &self.views.pair.seg;
        let springs = self.springs.get();
        if springs.fade || self.reduce_motion.get() {
            return Ok(());
        }
        let c = self.compositor();
        for p in ["Scale.X", "Scale.Y"] {
            if down {
                motion::rest(seg, p, 1.0)?;
                motion::ease(c, seg, p, timing::PRESS.scale as f32, timing::PRESS.down, 0.0, Some(motion::CONTENT_EASE))?;
            } else {
                let from = motion::state(seg, p)?.map_or(timing::PRESS.scale as f32, |(v, _)| v as f32);
                motion::spring_from(c, seg, p, from, 0.0, 1.0, springs.expand, 0.0)?;
            }
        }
        Ok(())
    }

    /// The side of the paired island under `p` (island DIPs), while one
    /// shows (`dyn_style::pair::hit_floating`: the divider splits).
    pub fn pair_side_at(&self, p: (f32, f32)) -> Option<dyn_core::pair::Side> {
        if !matches!(self.mode(), Mode::Compact | Mode::Activity) {
            return None;
        }
        let wide = self.display.borrow().pair.as_ref()?.content.wide();
        dyn_style::pair::hit_floating(self.shown_size.get(), wide, p)
    }

    /// The left button went down at `p` (island DIPs).
    pub fn note_press(&self, p: (f32, f32)) {
        self.press_at.set(Some(p));
    }

    /// The trailing side, when the last press went down on it (a click).
    pub fn pair_under_press(&self) -> Option<PairSlot> {
        let side = self.pair_side_at(self.press_at.get()?)?;
        (side == dyn_core::pair::Side::Trailing).then(|| self.display.borrow().pair.clone()).flatten()
    }

    /// The page of the side under the pointer while paired (hover / click
    /// opens it): the trailing slot's, or the leading media's / timer's.
    pub fn pair_page_under_pointer(&self) -> Option<Page> {
        let side = self.pair_side_at(self.pointer.get().or(self.press_at.get())?)?;
        self.pair_side(side)?.1
    }

    /// The attached activity's id (its click), if any.
    pub fn activity_id(&self) -> Option<u64> {
        self.display.borrow().activity.as_ref().map(|a| a.id)
    }

    /// Privacy dots just right of the island (after the bubble if shown);
    /// hidden while expanded or tucked away.
    fn layout_dots(&self, mode: Mode, place: placement::Placement, spring: Option<Spring>) -> Result<()> {
        let island = place.island;
        let (cam, mic) = self.display.borrow().privacy;
        let enabled = self.cfg.borrow().island.privacy_dots;
        let show = enabled && (cam || mic) && mode != Mode::Expanded && !place.tucked;
        let bubble = self.bubble_shown(mode, place.tucked);
        let r = layout::dots_rect(island, bubble, cam && mic);
        let d = &self.views.dots;
        let c = self.compositor();
        let anim = match spring {
            Some(s) => Some(motion::natural_motion(c, s)?),
            None => None,
        };
        move_to(&d.root, r.x, r.y, self.scale(), anim.as_ref())?;
        d.cam.SetIsVisible(cam)?;
        d.mic.SetOffset(Vector3 { X: if cam { 10.0 } else { 0.0 }, Y: 0.0, Z: 0.0 })?;
        d.mic.SetIsVisible(mic)?;
        fade(c, &d.root, if show { 1.0 } else { 0.0 }, timing::DOTS, 0.0, spring.is_some())
    }

    // ------------------------------------------------------------ content

    fn render_artwork(&self) -> Result<()> {
        let bytes = self.artwork.borrow().clone();
        let (timer_only, has_media, bubble) = {
            let d = self.display.borrow();
            (d.timer_compact(), d.has_media, matches!(d.bubble, Some(Bubble::Media)))
        };
        let v = &self.views;
        // The bubble's and the trailing side's art only while they show the
        // media. Every tile scales from the one decode the renderer keeps
        // per cover (`render::DecodeCache`).
        for f in &v.pair.faces {
            if f.member.get() == Some(dyn_core::pair::Member::Media) {
                f.art.set_image(bytes.clone(), true)?;
            }
        }
        if bubble {
            v.bubble.art.set_image(bytes.clone(), true)?;
        }
        v.morph.art_compact.set_image(bytes.clone(), !timer_only)?;
        // "Not Playing" shows the empty tile, never the last track's art.
        v.morph.art_expanded.set_image(bytes, has_media)
    }

    /// The compact pill runs the karaoke fill: Karaoke chosen, one-line pill.
    fn compact_karaoke(&self) -> bool {
        let cfg = self.cfg.borrow();
        cfg.lyrics.transition == Transition::Karaoke && cfg.lyrics.pill_lines <= 1
    }

    /// The expanded lyric area: its lines (scrolling up on a step forward
    /// while on screen) and colours; then the karaoke fills.
    fn render_lyrics(&self, d: &Display, on_screen: bool) -> Result<()> {
        let e = &self.views.expanded;
        let (karaoke, instant) = {
            let cfg = self.cfg.borrow();
            (cfg.lyrics.transition == Transition::Karaoke, cfg.lyrics.transition == Transition::Instant)
        };
        let lines = crate::lyric_area::Lines {
            idx: d.lyric_idx,
            prev: d.lyric_prev.clone().unwrap_or_default(),
            cur: d.lyric.clone().unwrap_or_default(),
            next: d.lyric_after.clone().unwrap_or_default(),
        };
        let animate = on_screen && !instant && !self.reduce_motion.get();
        e.lyrics.set_lines(self.compositor(), lines, animate)?;
        let current = if karaoke { KARAOKE_BASE } else { lyric_tint(d.accent) };
        e.lyrics.set_colors(current, label(Label::Primary))?;
        self.sync_karaoke()
    }

    /// Run the karaoke fills that are on screen (the expanded current line,
    /// the one-line compact lyric) and stop the others: a sweep never runs
    /// on a hidden line.
    fn sync_karaoke(&self) -> Result<()> {
        let (fill, accent) = {
            let d = self.display.borrow();
            (d.karaoke.clone(), d.accent)
        };
        let karaoke = self.cfg.borrow().lyrics.transition == Transition::Karaoke;
        let expanded_on = karaoke && self.mode() == Mode::Expanded && self.page.get() == Page::Media;
        let e = &self.views.expanded;
        e.lyrics.set_karaoke(fill.as_ref().filter(|_| expanded_on), karaoke_fill(accent))?;
        self.sync_compact_fill()
    }

    /// The compact pill's karaoke fill, over the laid-out text box, while it
    /// shows one lyric line that fits (no fade / scroll).
    fn sync_compact_fill(&self) -> Result<()> {
        let pill = self.pill()?;
        let on = pill.is_some() && self.compact_karaoke() && self.mode() == Mode::Compact;
        let (fill, accent) = {
            let d = self.display.borrow();
            let fill = d.karaoke.clone().filter(|f| on && Some(f.text.as_str()) == d.lyric.as_deref());
            (fill, d.accent)
        };
        let r = self.compact_layout(self.size_for(Mode::Compact)?, pill);
        let frame = morph::text_local(r.text);
        let mut style = COMPACT_TEXT.align(compact_align(true, self.cfg.borrow().lyrics.align));
        style.color = karaoke_fill(accent);
        let fits = match &fill {
            Some(f) => self.renderer.measure(&f.text, &style)? <= frame.w + MEASURE_SLACK,
            None => false,
        };
        let shown = fill.as_ref().filter(|_| fits);
        // The base line is dimmed only under a fill that shows: a long
        // (scrolling) line or one with no word timing reads at full white.
        let text = &self.views.morph.text;
        let mut base = text.style.get();
        let want = compact_base(shown.is_some());
        if base.color != want {
            base.color = want;
            text.set_style(base)?;
        }
        self.views.morph.text_fill.show(shown, style, frame)
    }

    /// Push the display into the labels (each redraws only if it changed).
    fn render_content(&self) -> Result<()> {
        let v = &self.views;
        let comp = self.compositor();
        let springs = self.springs.get();
        let idle_on = self.mode() == Mode::Idle && !self.suppressed.get();
        let clock = self.idle_text();
        let how = digits::change_for(&v.idle.clock.text(), &clock, idle_on, &springs, None);
        v.idle.clock.set_text(comp, &clock, how)?;
        let compact_on = self.mode() == Mode::Compact;
        // The pill's size as last applied: a longer line (a seek) waits for it to widen.
        self.set_compact_text(self.shown_size.get())?;

        let d = self.display.borrow();
        // Timer-only compact: timer icon on the left, countdown on the right wing.
        let timer_only = d.timer_compact();
        let c = &v.compact;
        c.eq.root.SetIsVisible(!timer_only)?;
        v.expanded.eq.root.SetIsVisible(d.has_media)?;
        // The text decides the wing's visibility (a `TextSurface` shows
        // whenever it has text): empty unless the pill shows the timer.
        let wing = d.wing_text();
        // The countdown rolls down.
        let how = digits::change_for(&c.wing.text(), wing, compact_on, &springs, Some(dyn_style::roll::RollDir::Down));
        c.wing.set_text(comp, wing, how)?;
        let m = &v.morph;
        if timer_only {
            // 12 pt, as on macOS (not the tile's placeholder size).
            m.art_compact.set_glyph("timer", SYSTEM_ORANGE, Some(layout::TIMER_GLYPH_PT))?;
        } else {
            m.art_compact.set_glyph("music.note", label(Label::Tertiary), None)?;
        }
        c.eq.set_tint(eq_tint(d.accent, d.playing, self.high_contrast.get()))?;
        v.expanded.eq.set_tint(eq_tint(d.accent, d.playing, self.high_contrast.get()))?;
        self.render_artwork()?;

        let e = &v.expanded;
        let lang = self.cfg.borrow().system.language;
        m.title_expanded.set_text(if d.has_media { &d.title } else { dyn_settings::i18n::t_in(lang, "island.not_playing") })?;
        e.artist.set_text(&d.artist)?;
        e.source.set_text(&d.source)?;
        self.render_times(d.position, d.duration)?;
        // "Not playing": no times, bar or transport (the page is shorter).
        for v in [e.elapsed.visual().cast::<Visual>()?, e.remaining.visual().cast()?, e.progress.track.cast()?] {
            v.SetIsVisible(d.has_media)?;
        }
        for b in [&e.prev, &e.toggle, &e.next] {
            b.root.SetIsVisible(d.has_media)?;
        }
        v.extras.render(comp, &d, lang, self.media_page_h(), self.high_contrast.get())?;
        // The trailing buttons pack from the gear: the pin takes the output
        // button's place when that is hidden (`layout::pin_rect`).
        let output = extras::has_outputs(&d);
        e.pin.set_frame(layout::pin_rect(output))?;
        set_chrome_track(&e.chrome_track.0, &e.chrome_track.1, output)?;
        let pc = layout::pin_capsule_rect(output);
        e.pin_capsule.SetOffset(Vector3 { X: pc.x, Y: pc.y, Z: 0.0 })?;
        if self.shown_playing.replace(Some(d.playing)) != Some(d.playing) {
            let on_screen = self.mode() == Mode::Expanded && self.page.get() == Page::Media;
            let glyph = glyph_str(if d.playing { "pause.fill" } else { "play.fill" });
            e.toggle.replace(comp, &glyph, &self.springs.get(), on_screen)?;
        }
        let lyric_on = self.mode() == Mode::Expanded && self.page.get() == Page::Media;
        self.render_lyrics(&d, lyric_on)?;
        e.progress.fill_brush.SetColor(color(fill_tint(d.accent, d.playing, self.high_contrast.get())))?;
        v.pages.set_system(&d.monitor, &d.quota_rows, d.accent)?;
        e.translation.set_text(comp, d.translation.as_deref().unwrap_or(""), self.text_transition(lyric_on))?;
        e.nudge_value.label.set_text(&dyn_settings::Lyrics::offset_label(d.track_offset))?;
        // Drawn at `REVEAL.shown`; the reveal sets each label's opacity
        // (`reveal::nudge_opacity`), and a set offset keeps the readout up.
        e.nudge_value.label.set_color(label(timing::REVEAL.shown))?;
        let set = d.track_offset.abs() >= 0.05;
        if self.shown_offset_set.replace(Some(set)) != Some(set) {
            self.paint_reveal(true)?;
        }
        // Paused media's expanded artwork rests a little smaller (macOS
        // too); the compact tile stays full size.
        let scale = look::expanded_art_scale(d.has_media, d.playing) as f32;
        if self.shown_art_scale.replace(Some(scale)) != Some(scale) {
            m.art_expanded.set_scale(comp, scale, self.reduce_motion.get())?;
        }
        // Not while holding the display: UIA may pump messages.
        drop(d);
        self.update_rim()?;
        // The name first: an announcement may make a client read it.
        self.update_accessible_name();
        let cue = {
            let d = self.display.borrow();
            // The second activity: in the bubble, or on the trailing side.
            let bubble = match (&d.bubble, &d.pair) {
                (Some(Bubble::Activity(a)), _) => Some(a.id),
                (_, Some(p)) => p.activity.as_ref().map(|a| a.id),
                _ => None,
            };
            let mut cues = self.cues.get();
            let cue = cues.take(d.arrival, d.activity.as_ref().map(|a| a.id), bubble);
            self.cues.set(cues);
            cue
        };
        self.render_bubble(cue.bubble)?;
        self.render_pair(cue.bubble)?;
        self.render_activity(cue.attached)
    }

    /// The island's accessible name (`dyn_style::speech`, [`crate::uia`]).
    fn update_accessible_name(&self) {
        let idle = self.idle_text();
        let (name, sides) = {
            let d = self.display.borrow();
            let activity = d.activity.as_ref().map(|a| speech::speech(&a.icon, &a.text, a.level));
            let media = d.has_media.then_some((d.title.as_str(), d.artist.as_str(), d.playing));
            // The timer attached over paused media names the island; the media
            // is then the bubble.
            let attached = speech::island_name(media.filter(|_| !d.timer_compact()), activity, d.timer.as_deref(), &idle);
            let bubble = d.bubble.as_ref().map(|b| match b {
                Bubble::Media => speech::media_name(&d.title, &d.artist, d.playing),
                Bubble::Timer => speech::timer_name(d.timer.as_deref()),
                Bubble::Activity(a) => speech::speech(&a.icon, &a.text, a.level),
            });
            // Side by side: the trailing side is named after the leading one,
            // and each side is its own element (with its own press).
            let trailing = d.pair.as_ref().map(|p| match (&p.member, &p.activity) {
                (dyn_core::pair::Member::Media, _) => speech::media_name(&d.title, &d.artist, d.playing),
                (dyn_core::pair::Member::Timer, _) => speech::timer_name(d.timer.as_deref()),
                (_, Some(a)) => speech::speech(&a.icon, &a.text, a.level),
                (_, None) => String::new(),
            });
            let sides = trailing.clone().filter(|_| bubble.is_none()).map(|t| [attached.clone(), t]);
            (speech::with_bubble(attached, bubble.or(trailing)), sides)
        };
        // Not while holding the display: UIA may pump messages.
        crate::uia::set_name(&name);
        crate::uia::set_sides(sides);
    }

    /// A paired side's own click: the activity it shows (a Rex pill or an
    /// agent focuses its block) and the page it opens. `None` while not paired.
    pub fn pair_side(&self, side: dyn_core::pair::Side) -> Option<(Option<u64>, Option<Page>)> {
        let d = self.display.borrow();
        let p = d.pair.as_ref()?;
        Some(match side {
            dyn_core::pair::Side::Trailing => (p.activity.as_ref().map(|a| a.id), p.page()),
            dyn_core::pair::Side::Leading => (
                d.activity.as_ref().map(|a| a.id),
                d.activity.is_none().then(|| if d.timer_compact() { Page::Timer } else { Page::Media }),
            ),
        })
    }

    /// The paired sides on screen (physical pixels: the panel's origin plus
    /// the island's rect, split at the divider), for screen readers.
    /// `None` while not paired, not on screen or between modes.
    pub fn pair_side_rects(&self) -> Option<[windows::Win32::UI::Accessibility::UiaRect; 2]> {
        use windows::Win32::UI::Accessibility::UiaRect;
        let mode = self.mode();
        if self.suppressed.get() || !matches!(mode, Mode::Compact | Mode::Activity) {
            return None;
        }
        let wide = self.display.borrow().pair.as_ref()?.content.wide();
        let size = self.shown_size.get();
        let island = self.placement(mode, size).island;
        let k = f64::from(self.scale());
        let o = self.panel.origin();
        let (x, y) = (f64::from(o.x) + f64::from(island.x) * k, f64::from(o.y) + f64::from(island.y) * k);
        let (w, h) = (f64::from(size.0) * k, f64::from(size.1) * k);
        let seg = (f64::from(dyn_style::pair::segment_w(wide)) * k).min(w);
        Some([
            UiaRect { left: x, top: y, width: w - seg, height: h },
            UiaRect { left: x + w - seg, top: y, width: seg, height: h },
        ])
    }

    /// Rim colour for what the island shows now: the accent (30 %) while it
    /// shows media, white otherwise (`look::rim_color`); fades on a change.
    fn update_rim(&self) -> Result<()> {
        let rgb = {
            let d = self.display.borrow();
            let mode = self.mode();
            // The timer holding the compact pill over paused media: white,
            // as macOS.
            let media = d.has_media && !(mode == Mode::Compact && d.timer_compact());
            rim_color(d.accent, shows_media(mode, self.page.get(), media))
        };
        self.glass.set_rim_color(rgb, true)
    }

    /// The activity's icon, text or level bar and value. An arrival shown
    /// here first (`cue`, [`split::Cues`]) bounces its icon and is announced;
    /// a level change rolls the value ([`live::roll`], reset by
    /// [`live::arrives`] on a kind change) and springs the bar.
    fn render_activity(&self, cue: bool) -> Result<()> {
        let d = self.display.borrow();
        let a = &self.views.activity;
        // No ask card on screen: the next one (or this one back from under
        // a HUD) arms afresh.
        if d.activity.as_ref().is_none_or(|act| d.agent_ask.as_ref().is_none_or(|q| q.id != act.id)) {
            self.ask_seen.set((0, f64::INFINITY));
        }
        let Some(act) = d.activity.as_ref() else {
            // None on screen: the next one arrives afresh.
            a.face.set(None);
            a.kind.borrow_mut().take();
            a.level.set(None);
            a.spoken.borrow_mut().clear();
            return Ok(());
        };
        let ask = d.agent_ask.clone().filter(|q| q.id == act.id);
        let banner = d.banner.as_ref().filter(|_| act.icon == crate::banner::ICON && ask.is_none());
        let cmd = act.command.clone().filter(|_| banner.is_none() && ask.is_none());
        let alert = polish::alert_for(&act.icon, &act.text).filter(|_| banner.is_none() && ask.is_none() && cmd.is_none());
        let face = match () {
            _ if ask.is_some() => Face::Ask,
            _ if banner.is_some() => Face::Banner,
            _ if cmd.is_some() => Face::Command,
            _ if alert.is_some() => Face::Alert,
            _ => Face::Pill,
        };
        // A face fading out stays drawn under its host until it is gone.
        let swapping = self.swap_face(face)?;
        let keep = |f: Face| face == f || a.fading.get() == Some(f);
        a.ask.set_visible(keep(Face::Ask))?;
        a.banner.set_visible(keep(Face::Banner))?;
        a.alert.root.SetIsVisible(keep(Face::Alert))?;
        a.command.root.SetIsVisible(keep(Face::Command))?;
        for v in [a.icon_root.cast::<Visual>()?, a.value.root().cast()?] {
            v.SetIsVisible(keep(Face::Pill))?;
        }
        // The label shows itself only with text (`TextSurface` hides an
        // empty one); forcing it visible here would bring back the last
        // drawn text under a level ("Caps Lock 40") when the empty text
        // didn't redraw. Hidden under a card; set with its text below.
        if !keep(Face::Pill) {
            a.text.visual().SetIsVisible(false)?;
        }
        if let Some(q) = ask {
            // A new request on the card: its buttons re-arm.
            if self.ask_seen.get().0 != q.ask_id {
                self.ask_seen.set((q.ask_id, crate::controller::clock_now()));
            }
            // The ask card replaces the pill's parts; it stays until answered.
            a.track.SetIsVisible(false)?;
            a.level.set(None);
            let lang = self.cfg.borrow().system.language;
            let fits = a.ask.render(&self.renderer, &q, lang)?;
            self.ask_overflow.set(!fits);
            *a.kind.borrow_mut() = Some(live::kind(&act.icon).to_string());
            let words = ask_view::AskView::spoken(&q, lang);
            let fresh = a.spoken.borrow_mut().should(cue, live::kind(&act.icon), &words);
            drop(d);
            if fresh {
                crate::uia::announce(&words);
            }
            return Ok(());
        }
        if let Some(look) = cmd {
            // The compact command card replaces the icon / text / level parts.
            a.track.SetIsVisible(false)?;
            a.level.set(None);
            a.alert.stop_loops()?;
            *a.kind.borrow_mut() = Some(live::kind(&act.icon).to_string());
            let rects = command_view::CommandView::measure(&self.renderer, &act.text, &look)?;
            a.command.show(&rects, &act.icon, rgb_a(act.tint, 1.0), &act.text, &look)?;
            let words = command_view::CommandView::spoken(&act.text, &look);
            let fresh = a.spoken.borrow_mut().should(cue, live::kind(&act.icon), &words);
            drop(d);
            if cue {
                let springs = self.springs.get();
                let on_screen = self.mode() == Mode::Activity && !swapping;
                a.command.bounce(self.compositor(), &springs, on_screen)?;
                if on_screen && springs.glint && self.glass.rim_on() && self.cfg.borrow().glass.glint {
                    self.glass.sweep(rects.size.0, rects.size.1 / 2.0)?;
                }
            }
            if fresh {
                crate::uia::announce(&words);
            }
            return Ok(());
        }
        if let Some(al) = alert {
            // The alert card replaces the icon / text / level parts.
            a.track.SetIsVisible(false)?;
            a.level.set(None);
            *a.kind.borrow_mut() = Some(live::kind(&act.icon).to_string());
            let springs = self.springs.get();
            let lang = self.cfg.borrow().system.language;
            a.alert.show(&self.renderer, &al, &act.icon, rgb_a(act.tint, 1.0), &springs, act.id, lang)?;
            let words = speech::speech(&act.icon, &act.text, None);
            let fresh = a.spoken.borrow_mut().should(cue, live::kind(&act.icon), &words);
            drop(d);
            if cue {
                let on_screen = self.mode() == Mode::Activity && !swapping;
                a.alert.effect(self.compositor(), al.effect, &springs, on_screen)?;
                // Rex attention shine: a card replacing another on screen
                // (entering, the mode change glints already).
                if on_screen && springs.glint && self.glass.rim_on() && self.cfg.borrow().glass.glint {
                    let (w, h) = dyn_style::alert::SIZE;
                    self.glass.sweep(w, h / 2.0)?;
                }
            }
            if fresh {
                crate::uia::announce(&words);
            }
            return Ok(());
        }
        a.alert.stop_loops()?;
        if let Some(b) = banner {
            // The banner replaces the icon / text / level parts.
            a.track.SetIsVisible(false)?;
            let lang = self.cfg.borrow().system.language;
            a.banner.render(b, lang, d.banner_copied)?;
            a.level.set(None);
            *a.kind.borrow_mut() = Some(live::kind(&act.icon).to_string());
            let words = crate::banner::spoken(b, lang);
            let fresh = a.spoken.borrow_mut().should(cue, live::kind(&act.icon), &words);
            drop(d);
            if fresh {
                crate::uia::announce(&words);
            }
            return Ok(());
        }
        // A download lays its parts out as icon · name · bar · value; any
        // other pill as icon · bar or text (re-framed when that changes).
        let download = (act.icon == crate::glance::DOWNLOAD_ICON).then_some(act.level.is_some());
        if a.labeled.get() != download {
            let size = self.activity_content_size(self.size_for(Mode::Activity)?);
            let r = match download {
                Some(level) => crate::glance::download_rects(size, level),
                None => layout::activity_rects(size),
            };
            a.text.set_frame(r.text)?;
            a.value.set_frame(r.value)?;
            frame(&a.track, r.track, self.scale(), None)?;
            set_round(&a.track_clip, (r.track.w, r.track.h), r.track.h / 2.0)?;
            a.text.set_style(a.text.style().align(HAlign::Left))?;
            a.labeled.set(download);
        }
        let c = self.compositor();
        let tint = rgb_a(act.tint, 1.0);
        a.icon.set_text(&glyph_str(&act.icon))?;
        a.icon.set_color(tint)?;
        let new_kind = live::arrives(a.kind.borrow().as_deref(), &act.icon);
        if new_kind {
            *a.kind.borrow_mut() = Some(live::kind(&act.icon).to_string());
        }
        // The attention bounce fires once per arbiter arrival (an empty slot
        // or another kind, `dyn_core::activity::Push::arrival`) shown here
        // first (`cue`), never on a level tick, a promotion from the bubble
        // or an activity that returns from under a HUD.
        let arrived = cue;
        if arrived {
            // On screen already (a kind change): bounce now; else once the
            // content has started to move in.
            self.attention(self.mode() == Mode::Activity)?;
        }
        let has_level = act.level.is_some();
        let parts = download.map(|_| crate::glance::download_parts(act));
        // A level bar replaces the text (an empty label hides itself); a
        // download keeps its name beside the bar.
        a.text.set_text(match &parts {
            Some((name, _)) => name,
            None if has_level => "",
            None => &act.text,
        })?;
        a.text.visual().SetIsVisible(!a.text.text().is_empty())?;
        let shown = if arrived || new_kind { None } else { a.level.get() };
        match act.level.map(|l| l.clamp(0.0, 1.0)) {
            // The download's value: "45%" rolls like the level, a size jumps.
            _ if parts.is_some() => {
                let text = parts.as_ref().map(|p| p.1.clone()).unwrap_or_default();
                let how = match (shown, act.level) {
                    (Some(prev), Some(level)) if level >= prev => {
                        digits::change_for(&a.value.text(), &text, true, &self.springs.get(), Some(dyn_style::roll::RollDir::Up))
                    }
                    _ => digits::Change::Jump,
                };
                a.value.set_text(c, &text, how)?;
            }
            Some(level) => {
                let text = tokens::level_value(level);
                // Only the changed digits roll, up while the level rises
                // (`DigitRow` coalesces a burst of ticks).
                let how = match shown {
                    None => digits::Change::Jump,
                    Some(prev) => {
                        let dir = if level >= prev { dyn_style::roll::RollDir::Up } else { dyn_style::roll::RollDir::Down };
                        digits::change_for(&a.value.text(), &text, true, &self.springs.get(), Some(dir))
                    }
                };
                a.value.set_text(c, &text, how)?;
            }
            None => a.value.set_text(c, "", digits::Change::Jump)?,
        }
        a.track.SetIsVisible(has_level)?;
        if let Some(level) = act.level {
            a.fill_brush.SetColor(color(tint))?;
            let level = level.clamp(0.0, 1.0);
            if a.level.replace(Some(level)) != Some(level) {
                if self.reduce_motion.get() {
                    motion::rest(&a.fill, "Scale.X", level)?;
                    a.fill.SetScale(Vector3 { X: level, Y: 1.0, Z: 1.0 })?;
                } else {
                    // No overshoot: the bar never rebounds past the value.
                    let anim = motion::natural_motion(c, self.springs.get().collapse.without_bounce())?;
                    motion::spring_to(&a.fill, "Scale.X", level, &anim)?;
                }
            }
        } else {
            a.level.set(None);
        }
        // Screen readers hear each arrival and its level ticks (rapid ones
        // collapse to the latest, see `uia::announce`), not a returning one.
        let words = speech::speech(&act.icon, &act.text, act.level);
        let fresh = a.spoken.borrow_mut().should(cue, live::kind(&act.icon), &words);
        // Not while holding the display: UIA may pump messages.
        drop(d);
        if fresh {
            crate::uia::announce(&words);
        }
        Ok(())
    }

    /// Grow `v` in out of the island (`timing::MATERIALIZE` under the motion
    /// budget; its centre point is the island's) after `hold` seconds (a
    /// card waits for its shape, `morph::content_hold`, so it isn't drawn
    /// full size inside the small pill). Nothing on the fade path.
    fn materialize(&self, v: &ContainerVisual, hold: f64) -> Result<()> {
        let springs = self.springs.get();
        let m = timing::Materialize::under(&springs);
        if springs.fade || m.scale_from >= 1.0 {
            return Ok(());
        }
        let c = self.compositor();
        v.SetOpacity(0.0)?;
        for p in ["Scale.X", "Scale.Y"] {
            motion::spring_from(c, v, p, m.scale_from as f32, 0.0, 1.0, springs.pop, hold)?;
        }
        motion::ease(c, v, "Opacity", 1.0, m.opacity_duration(springs.pop), hold, Some(motion::CONTENT_EASE))
    }

    /// The activity's face becomes `face` ([`face_swap`]): on screen the old
    /// one fades and shrinks out now and the new one waits, hidden, for
    /// [`Island::apply`] ([`Island::face_in`]); otherwise both are set at
    /// once. Whether a fade runs.
    fn swap_face(&self, face: Face) -> Result<bool> {
        let a = &self.views.activity;
        let on_screen = self.mode() == Mode::Activity && !self.suppressed.get();
        let grows = on_screen && face == Face::Banner && self.size_for(Mode::Activity)?.1 > self.shown_size.get().1 + 0.5;
        let host = |f: Face| &a.hosts[f as usize];
        let rest = |f: Face, o: f32, sc: f32| -> Result<()> {
            let h = host(f);
            for p in ["Opacity", "Scale.X", "Scale.Y"] {
                motion::stop(h, p)?;
            }
            h.SetOpacity(o)?;
            h.SetScale(Vector3 { X: sc, Y: sc, Z: 1.0 })
        };
        match face_swap(a.face.replace(Some(face)), face, on_screen, grows) {
            FaceSwap::Same => Ok(false),
            FaceSwap::Hold => {
                rest(face, 0.0, timing::CONTENT.scale as f32)?;
                a.face_pending.set(true);
                Ok(true)
            }
            FaceSwap::AtOnce => {
                a.fading.set(None);
                a.face_pending.set(false);
                for f in Face::ALL {
                    rest(f, 1.0, 1.0)?;
                }
                Ok(false)
            }
            FaceSwap::Fade(old) => {
                let how = self.springs.get().mode_motion(Mode::Activity);
                let center = content_center(self.shown_size.get(), (0.0, 0.0));
                host(old).SetCenterPoint(center)?;
                move_content(self.compositor(), host(old), content_move(false, Some(how)))?;
                // Hidden at the incoming content's resting scale until `face_in`.
                rest(face, 0.0, timing::CONTENT.scale as f32)?;
                a.fading.set(Some(old));
                a.face_pending.set(true);
                Ok(true)
            }
        }
    }

    /// A face waiting from [`Island::swap_face`] comes in: on the content
    /// move `how` after `hold` while the island stays an activity, else at once.
    fn face_in(&self, mode: Mode, prev: Mode, how: Option<Motion>, hold: f64, size: (f32, f32)) -> Result<()> {
        let a = &self.views.activity;
        if !a.face_pending.replace(false) {
            return Ok(());
        }
        let Some(face) = a.face.get() else { return Ok(()) };
        let h = &a.hosts[face as usize];
        let swap = mode == Mode::Activity && prev == Mode::Activity;
        h.SetCenterPoint(content_center(size, (0.0, 0.0)))?;
        move_content(self.compositor(), h, held_move(content_move(true, how.filter(|_| swap)), true, hold))
    }

    /// The activity icon's attention bounce (`timing::ATTENTION`): it jumps
    /// to `scale` and springs back to 1 on the attention spring — after the
    /// content's `in_delay` unless the activity is `on_screen` already.
    /// None under reduce motion.
    fn attention(&self, on_screen: bool) -> Result<()> {
        let root = &self.views.activity.icon_root;
        let springs = self.springs.get();
        if !SymbolEffect::Bounce.allowed(&springs) {
            for p in ["Scale.X", "Scale.Y"] {
                motion::rest(root, p, 1.0)?;
            }
            return root.SetScale(Vector3 { X: 1.0, Y: 1.0, Z: 1.0 });
        }
        let t = timing::ATTENTION;
        let delay = if on_screen { 0.0 } else { timing::CONTENT.in_delay };
        for p in ["Scale.X", "Scale.Y"] {
            motion::spring_from(self.compositor(), root, p, t.scale as f32, 0.0, 1.0, springs.pop, delay)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_face_on_screen_fades_and_otherwise_jumps() {
        assert_eq!(face_swap(Some(Face::Alert), Face::Alert, true, false), FaceSwap::Same);
        // A card ending into the resting pill; a banner over a pill.
        assert_eq!(face_swap(Some(Face::Alert), Face::Pill, true, false), FaceSwap::Fade(Face::Alert));
        assert_eq!(face_swap(Some(Face::Pill), Face::Banner, true, true), FaceSwap::Fade(Face::Pill));
        // Arriving afresh (the root materializes) or off screen: at once.
        assert_eq!(face_swap(None, Face::Banner, true, true), FaceSwap::AtOnce);
        assert_eq!(face_swap(Some(Face::Pill), Face::Alert, false, false), FaceSwap::AtOnce);
        // A taller banner replacing one on screen waits for its card; the
        // same height (or off screen) redraws in place.
        assert_eq!(face_swap(Some(Face::Banner), Face::Banner, true, true), FaceSwap::Hold);
        assert_eq!(face_swap(Some(Face::Banner), Face::Banner, true, false), FaceSwap::Same);
        assert_eq!(face_swap(Some(Face::Banner), Face::Banner, false, true), FaceSwap::Same);
    }

    #[test]
    fn ring_follows_a_replaced_or_part_way_run() {
        let run = |fraction, secs, at| Some(RingRun { running: true, fraction, secs, at });
        // First draw, pause / resume.
        assert!(ring_restarts(None, true, 1.0, 60.0, 0.0));
        assert!(ring_restarts(run(1.0, 60.0, 0.0), false, 0.9, 54.0, 6.0));
        // A run ticking as the animation expects: left alone.
        assert!(!ring_restarts(run(1.0, 60.0, 0.0), true, 0.9, 54.0, 6.0));
        assert!(!ring_restarts(run(0.5, 30.0, 10.0), true, 0.25, 15.0, 25.0));
        // 25 min replaced by 1 min skipped to 0:10: re-based (the audit's
        // full circle at 0:03).
        assert!(ring_restarts(run(1.0, 1500.0, 0.0), true, 10.0 / 60.0, 10.0, 2.0));
        // A fresh run of the same length restarted from full: re-based.
        assert!(ring_restarts(run(1.0, 60.0, 0.0), true, 1.0, 60.0, 20.0));
        // Paused: only a moved fraction.
        let paused = Some(RingRun { running: false, fraction: 0.4, secs: 0.0, at: 0.0 });
        assert!(!ring_restarts(paused, false, 0.4, 0.0, 9.0));
        assert!(ring_restarts(paused, false, 0.3, 0.0, 9.0));
    }

    #[test]
    fn pages_follow_the_content_height() {
        use layout::{page_heights, size_for, PageState};
        let st = |has_media, lyrics, shelf_count| PageState { has_media, lyrics, shelf_count, translation: false, battery: false, picker: None, quota_rows: 0, dev_rows: [0; 4] };
        let size = |page, s| size_for(Mode::Expanded, &SizeInput { page, page_state: Some(s), ..SizeInput::default() });
        for (page, s, h) in [
            (Page::Media, st(true, false, 0), page_heights::MEDIA),
            (Page::Media, st(true, true, 0), page_heights::MEDIA_LYRICS),
            (Page::Media, st(false, true, 0), page_heights::NOT_PLAYING),
            (Page::Shelf, st(true, true, 0), page_heights::SHELF_EMPTY),
            (Page::Shelf, st(false, false, 2), page_heights::SHELF),
            (Page::Timer, st(true, false, 0), page_heights::TIMER),
            (Page::System, st(true, true, 3), page_heights::SYSTEM),
            (Page::System, PageState { battery: true, ..st(false, false, 0) }, page_heights::SYSTEM_BATTERY),
        ] {
            let sz = size(page, s);
            let r = pages_rect(sz);
            assert_eq!(sz.1, h + TAB_ROW, "{page:?} {s:?}");
            // The container is as tall as the island, starting under its top pad.
            assert_eq!((r.y, r.h), (4.0, sz.1));
            assert_eq!(r.w, layout::EXPANDED.0);
        }
        // The legacy rect for the fixed heights is unchanged.
        let legacy = (layout::EXPANDED.0, layout::EXPANDED.1 + layout::LYRIC_ROW + TAB_ROW);
        assert_eq!(pages_rect(legacy), layout::pages_rect(legacy, true));
    }

    #[test]
    fn not_playing_keeps_only_the_tab_row_live() {
        use layout::Control;
        for c in [Control::Prev, Control::Toggle, Control::Next, Control::Seek(0.5)] {
            assert!(live_control(c, true, false));
            assert!(!live_control(c, false, false), "{c:?}");
        }
        for c in [Control::Tab(Page::Shelf), Control::Gear, Control::Pin] {
            assert!(live_control(c, false, false));
        }
        // The lyric nudge only with lyrics (and media).
        for c in [Control::NudgeEarlier, Control::NudgeReset, Control::NudgeLater] {
            assert!(live_control(c, true, true));
            assert!(!live_control(c, true, false), "{c:?}");
            assert!(!live_control(c, false, true), "{c:?}");
        }
        // "Not playing" is too short for the transport: it would be clipped.
        let not_playing = layout::page_heights::NOT_PLAYING;
        assert!(media::PREV.bottom() > not_playing && media::TRACK.y < not_playing);
        assert!(media::ART.bottom() < not_playing && media::TITLE.bottom() < not_playing);
    }

    #[test]
    fn lyric_row_fades_out_fast_and_in_late() {
        let (on, in_d, in_delay) = lyric_row_fade(true);
        let (off, out_d, out_delay) = lyric_row_fade(false);
        assert_eq!((on, off), (1.0, 0.0));
        assert!(out_d < in_d && out_delay == 0.0 && in_delay > 0.0);
        // The row sits wholly in the extra height the lyrics add.
        assert!(media::LYRIC.y >= layout::page_heights::MEDIA && media::LYRIC.bottom() <= layout::page_heights::MEDIA_LYRICS);
    }

    #[test]
    fn track_grows_about_its_centre_on_hover() {
        let (rest, r0) = track_look(false);
        let (hover, r1) = track_look(true);
        assert_eq!((rest.h, hover.h), (layout::TRACK_REST, layout::TRACK_HOVER));
        assert_eq!((r0, r1), (rest.h / 2.0, hover.h / 2.0), "round caps");
        assert_eq!((rest.x, rest.w), (hover.x, hover.w));
        assert!((rest.y + rest.h / 2.0 - (hover.y + hover.h / 2.0)).abs() < 1e-6);
    }

    #[test]
    fn knob_sits_on_the_track_at_the_fraction() {
        let t = media::TRACK;
        let k = knob_rect(0.5);
        assert_eq!((k.w, k.h), (KNOB, KNOB));
        assert!((k.x + KNOB / 2.0 - (t.x + t.w / 2.0)).abs() < 1e-4);
        assert!((k.y + KNOB / 2.0 - (t.y + t.h / 2.0)).abs() < 1e-4);
        assert_eq!(knob_rect(2.0), knob_rect(1.0), "clamped");
        assert_eq!(knob_rect(-1.0).x, t.x - KNOB / 2.0);
    }

    #[test]
    fn track_identity_ignores_position() {
        let a = Display { title: "T".into(), artist: "A".into(), source: "S".into(), position: 1.0, ..Default::default() };
        let b = Display { position: 99.0, ..a.clone() };
        assert_eq!(track_identity(&a), track_identity(&b));
        let c = Display { title: "U".into(), ..a.clone() };
        assert_ne!(track_identity(&a), track_identity(&c));
    }

    #[test]
    fn colors_round_to_bytes() {
        assert_eq!(color((1.0, 0.5, 0.0, 0.16)), Color { A: 41, R: 255, G: 128, B: 0 });
        assert_eq!(color((2.0, -1.0, 0.0, 1.0)), Color { A: 255, R: 255, G: 0, B: 0 });
    }

    #[test]
    fn rim_tinted_only_while_media_shows() {
        assert!(shows_media(Mode::Compact, Page::Shelf, true));
        assert!(shows_media(Mode::Expanded, Page::Media, true));
        assert!(!shows_media(Mode::Expanded, Page::Timer, true));
        assert!(!shows_media(Mode::Activity, Page::Media, true));
        assert!(!shows_media(Mode::Idle, Page::Media, true));
        assert!(!shows_media(Mode::Compact, Page::Media, false));
    }

    #[test]
    fn content_moves_like_ios_with_a_spring() {
        let t = timing::CONTENT;
        let how = Some(Motion::Spring(Spring::SNAPPY));
        let out = content_move(false, how);
        assert_eq!(out.opacity, Step { to: 0.0, duration: t.out_duration, delay: 0.0 });
        assert_eq!(out.scale, Step { to: t.scale as f32, duration: t.out_duration, delay: 0.0 });
        let inn = content_move(true, how);
        assert_eq!(inn.opacity, Step { to: 1.0, duration: t.in_duration, delay: t.in_delay });
        assert_eq!(inn.scale, Step { to: 1.0, duration: t.in_duration, delay: t.in_delay });
    }

    #[test]
    fn reduce_motion_cross_fades_without_visible_scaling() {
        let how = Some(dyn_style::motion(Spring::BOUNCY, true));
        let d = timing::REDUCED_FADE;
        let inn = content_move(true, how);
        // Full size at once (it is still invisible), then fade in.
        assert_eq!(inn.scale, Step::now(1.0));
        assert_eq!(inn.opacity, Step { to: 1.0, duration: d, delay: 0.0 });
        let out = content_move(false, how);
        assert_eq!(out.opacity, Step { to: 0.0, duration: d, delay: 0.0 });
        // Shrunk only once faded out, ready to grow in next time.
        assert_eq!(out.scale, Step { to: timing::CONTENT.scale as f32, duration: 0.0, delay: d });
    }

    #[test]
    fn jumps_set_content_at_once() {
        assert_eq!(content_move(true, None), ContentMove { opacity: Step::now(1.0), scale: Step::now(1.0) });
        let off = content_move(false, None);
        assert_eq!((off.opacity, off.scale), (Step::now(0.0), Step::now(timing::CONTENT.scale as f32)));
    }

    #[test]
    fn incoming_content_waits_for_the_shape_outgoing_leaves_now() {
        let how = Some(Motion::Spring(Spring::SMOOTH));
        let inn = held_move(content_move(true, how), true, 0.25);
        assert_eq!((inn.opacity.delay, inn.scale.delay), (0.25, 0.25));
        let out = held_move(content_move(false, how), false, 0.25);
        assert_eq!(out, content_move(false, how));
        // A short hold never shortens the iOS in-delay.
        assert_eq!(held_move(content_move(true, how), true, 0.0), content_move(true, how));
    }

    #[test]
    fn expanded_content_grows_from_the_top_edge() {
        let c = content_top((420.0, 216.0), (0.0, 4.0));
        assert_eq!((c.X, c.Y), (210.0, -4.0));
    }

    #[test]
    fn content_scales_about_the_island_centre() {
        let c = content_center((420.0, 216.0), (0.0, 0.0));
        assert_eq!((c.X, c.Y), (210.0, 108.0));
        let c = content_center((420.0, 216.0), (20.0, 8.0));
        assert_eq!((c.X, c.Y), (190.0, 100.0));
    }

    #[test]
    fn glint_on_expand_and_activity_pop_only_while_springing() {
        assert!(glint_fires(Mode::Compact, Mode::Expanded, true));
        assert!(glint_fires(Mode::Compact, Mode::Activity, true));
        assert!(glint_fires(Mode::Expanded, Mode::Activity, true));
        assert!(!glint_fires(Mode::Activity, Mode::Activity, true), "re-asserting an activity");
        assert!(!glint_fires(Mode::Expanded, Mode::Expanded, true));
        assert!(!glint_fires(Mode::Expanded, Mode::Compact, true));
        assert!(!glint_fires(Mode::Compact, Mode::Expanded, false), "reduce motion / no animation");
    }

    #[test]
    fn press_shrinks_without_dim_then_restores() {
        let p = timing::GLYPH_PRESS;
        assert_eq!(press_look(true, false), p.scale as f32);
        assert_eq!(press_look(true, true), 1.0, "no scaling on the fade path");
        assert_eq!(press_look(false, false), 1.0);
        assert_eq!(press_look(false, true), 1.0);
    }

    #[test]
    fn measured_text_gets_slack_never_less() {
        assert_eq!(fit_width(0.0), 0.0);
        assert_eq!(fit_width(120.0), 120.0 + MEASURE_SLACK);
        const { assert!(MEASURE_SLACK > 0.0 && MEASURE_SLACK <= 1.0) };
    }

    #[test]
    fn time_labels_align_towards_the_track() {
        assert_eq!(ELAPSED.align, HAlign::Right);
        assert_eq!(REMAINING.align, HAlign::Left);
        assert_eq!(SOURCE.align, HAlign::Left);
        // The player's name in sentence case (no tracked caps eyebrow).
        const { assert!(!SOURCE.caps && SOURCE.tracking == 0.0) };
    }

    #[test]
    fn wing_only_with_the_timer_pill_never_over_the_lyric() {
        // Media + lyric attached, focus timer detached into the bubble.
        let d = Display {
            has_media: true,
            title: "Song".into(),
            lyric: Some("A long lyric line".into()),
            timer: Some("24:45".into()),
            timer_attached: false,
            ..Default::default()
        };
        assert!(!d.timer_compact());
        assert_eq!(d.wing_text(), "");
        assert_eq!(d.compact_text(), "A long lyric line");
        // Timer pill (no media, or attached over paused media): the wing
        // shows the countdown and no text shares the line.
        for d in [
            Display { has_media: false, ..d.clone() },
            Display { timer_attached: true, ..d.clone() },
        ] {
            assert!(d.timer_compact());
            assert_eq!(d.wing_text(), "24:45");
            assert_eq!(d.compact_text(), "");
        }
        // (The text box reserves only the EQ's width, not the wider wing's:
        // the two never share the pill, as on macOS.)
    }

    #[test]
    fn white_tints_move_up_the_contrast_ramp_accents_stay() {
        // Paused EQ / fill: white on the label ramp → the High Contrast ramp.
        let paused = eq_tint(None, false, false);
        assert_eq!(eq_tint(None, false, true).3, crate::contrast::alpha(paused.3, true));
        assert!(eq_tint(None, false, true).3 > paused.3);
        let fill = fill_tint(None, false, false);
        assert_eq!(fill_tint(None, false, true).3, crate::contrast::alpha(fill.3, true));
        // Off: the token as is.
        assert_eq!(paused, rgba(look::eq_tint(None, false)));
        // An accent passes through (macOS `contrast_rgba`).
        let accent = Some((0.9, 0.2, 0.4));
        assert_eq!(eq_tint(accent, true, true), eq_tint(accent, true, false));
        // The placeholder tile (Quaternary) brightens too.
        let tile = label(Label::Quaternary);
        assert!(contrast_tint(tile, true).3 > tile.3);
        assert_eq!(contrast_tint(tile, false), tile);
    }

    #[test]
    fn toggle_dot_sits_under_the_glyph_inside_its_box() {
        let r = media::SHUFFLE;
        let d = state_dot_rect(r);
        assert_eq!(d.x + d.w / 2.0, r.x + r.w / 2.0);
        assert!(d.bottom() <= r.bottom() && d.y > r.y + r.h / 2.0 + media::MODE_GLYPH_PT / 2.0);
    }

    #[test]
    fn untitled_media_rests_idle_not_as_an_empty_pill() {
        let media = Display { has_media: true, title: "Midnight City".into(), ..Display::default() };
        assert!(media.compact_has_content());
        let untitled = Display { title: "  ".into(), ..media.clone() };
        assert!(!untitled.compact_has_content());
        let lyric = Display { lyric: Some("la".into()), ..untitled.clone() };
        assert!(lyric.compact_has_content());
        assert!(!Display::default().compact_has_content());
    }

    #[test]
    fn compact_line_is_dim_only_under_a_fill() {
        assert_eq!(compact_base(true), KARAOKE_BASE);
        assert_eq!(compact_base(false), COMPACT_TEXT.color);
        assert!(COMPACT_TEXT.color.3 > KARAOKE_BASE.3);
    }

    #[test]
    fn lyric_tint_is_white_without_accent() {
        assert_eq!(lyric_tint(None), (1.0, 1.0, 1.0, Label::Primary.alpha() as f32));
    }

    #[test]
    fn tab_glyphs_sit_on_their_track_capsules() {
        for n in 0..4 {
            let (g, cap) = (tab_glyph_rect(n), layout::tab_track::capsule(n));
            assert!((g.x + g.w / 2.0 - (cap.x + cap.w / 2.0)).abs() < 1e-4, "{n}");
            assert!((g.y + g.h / 2.0 - (cap.y + cap.h / 2.0)).abs() < 1e-4, "{n}");
        }
        // Each glyph's centre (and its whole capsule) hits its own tab.
        for n in 0..4 {
            let cap = layout::tab_track::capsule(n);
            assert_eq!(tab_at((cap.x + cap.w / 2.0, cap.y + cap.h / 2.0), 4), Some(n));
            assert_eq!(tab_at((cap.x + 0.5, cap.y + 0.5), 4), Some(n));
            assert_eq!(tab_at((cap.x + cap.w - 0.5, cap.y + cap.h - 0.5), 4), Some(n));
        }
        assert_eq!(tab_at((5.0, 14.0), 4), None, "the corner is not a tab");
        assert_eq!(tab_at((layout::gear_rect().x + 4.0, 14.0), 4), None);
        // Clear of the expanded card's corner (Rex `left` = 28).
        assert_eq!(tab_glyph_rect(0).x, 30.0);
        let track = layout::tab_track::rect(4);
        assert!(track.x + track.w < layout::pin_rect(true).x, "the track ends before the pin");
    }

    #[test]
    fn tab_capsule_springs_only_when_animating_on_screen() {
        let n = Springs::NATURAL;
        assert_eq!(capsule_spring(true, &n, true), Some(n.expand));
        let off = springs_for(dyn_settings::MotionStyle::Off, false, false);
        assert_eq!(capsule_spring(true, &off, true), None);
        assert_eq!(capsule_spring(false, &n, true), None);
        // Expanding (page changed while collapsed): set at once, no slide.
        assert_eq!(capsule_spring(true, &n, false), None);
    }

    #[test]
    fn placeholder_glyph_never_below_ten_points() {
        assert_eq!(placeholder_pt(64.0), 28.0);
        assert_eq!(placeholder_pt(22.0), 10.0);
        assert_eq!(placeholder_pt(BUBBLE - 10.0), 11.0);
        assert_eq!(placeholder_pt(0.0), layout::MIN_GLYPH_PT);
    }

    #[test]
    fn wing_is_system_orange_times() {
        assert_eq!(COMPACT_WING.color, rgb_const(look::SYSTEM_ORANGE));
        const { assert!(COMPACT_WING.tabular) };
        assert_eq!(COMPACT_WING.size, token(TextRole::Times).size);
    }

    #[test]
    fn progress_bar_has_no_press_feedback() {
        use layout::Control;
        for c in [Control::Prev, Control::Toggle, Control::Next, Control::Gear, Control::Pin, Control::Tab(Page::Shelf)] {
            assert!(pressable(c));
        }
        assert!(!pressable(Control::Seek(0.5)));
    }

    fn slot(member: dyn_core::pair::Member) -> PairSlot {
        PairSlot {
            member,
            content: dyn_core::pair::SlotContent::glyph(""),
            icon: String::new(),
            tint: (1.0, 1.0, 1.0),
            ring_secs: None,
            since: None,
            activity: None,
        }
    }

    #[test]
    fn a_trailing_side_opens_its_own_page() {
        use dyn_core::activity::Kind;
        use dyn_core::pair::Member;
        assert_eq!(slot(Member::Media).page(), Some(Page::Media));
        assert_eq!(slot(Member::Timer).page(), Some(Page::Timer));
        assert_eq!(slot(Member::Agents).page(), Some(Page::Dev));
        assert_eq!(slot(Member::Activity(Kind::DevRunning, 0)).page(), Some(Page::Dev));
        assert_eq!(slot(Member::Activity(Kind::Download, 3)).page(), None, "a download keeps the page");
    }

    #[test]
    fn trailing_changes_follow_the_pair_rules() {
        use dyn_core::activity::Kind;
        use dyn_core::pair::{Change, Member};
        let (timer, dl) = (slot(Member::Timer), slot(Member::Activity(Kind::Download, 1)));
        assert_eq!(trailing_change(None, Some(&timer)), Change::In);
        assert_eq!(trailing_change(Some(&timer), None), Change::Out);
        assert_eq!(trailing_change(Some(&dl), Some(&timer)), Change::Replaced);
        let mut later = timer.clone();
        later.content = dyn_core::pair::SlotContent::timer(60.0, 300.0, true);
        assert_eq!(trailing_change(Some(&timer), Some(&later)), Change::Same, "a value change rolls in place");
        assert_eq!(trailing_change(None, None), Change::Same);
    }
}
