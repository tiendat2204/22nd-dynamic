//! The island: window, layer tree, presentation modes and hover behaviour.
//!
//! View tree (all layer-backed):
//! ```text
//! NSPanel (borderless, transparent, above menu bar)
//! └─ HostView (full panel, tracks the mouse over the island's hot rect)
//!    └─ lift (full panel, casts the drop shadow)
//!       ├─ body (the island shape: clips to continuous rounded rect, springs)
//!       │  ├─ glass   NSGlassEffectView (macOS 26+) / NSVisualEffectView
//!       │  └─ black   solid black — compact notch mode merges with the hardware notch
//!       └─ clip (full panel, never resized; masked to the shape while it springs)
//!          ├─ idle / compact / expanded content views (cross-faded)
//!          └─ rim     sublayers on clip.layer: Rex-style gradient edge + glint sweep
//! ```

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{define_class, msg_send, sel, AllocAnyThread, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAutoresizingMaskOptions, NSButton, NSColor, NSEvent, NSFont,
    NSFontWeightMedium, NSFontWeightRegular, NSFontWeightSemibold, NSGlassEffectView, NSImage, NSImageScaling,
    NSEventPhase, NSImageSymbolConfiguration, NSImageView, NSLineBreakMode, NSPanel,
    NSStatusWindowLevel, NSTextField, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{MainThreadMarker, NSArray, NSNumber, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{
    kCACornerCurveContinuous, kCAMediaTimingFunctionEaseInEaseOut, CABasicAnimation,
    CACornerMask, CAGradientLayer, CALayer, CAMediaTiming, CAMediaTimingFunction,
};

use dyn_style::look::{Label, GLINT, LYRIC_ACCENT_MIX, RIM, SYSTEM_GREEN, SYSTEM_ORANGE};
use dyn_style::speech;
use dyn_style::text::{self as tokens, TextRole};
use dyn_style::layout::ProgressPlan;
use dyn_style::{layout as tok_layout, timing};

use crate::morph::{self, Action, Element, Slot};
use crate::split;
use crate::motion::{self, ContentTransition, Spring};
use crate::screen::Geometry;

/// Island modes and expanded pages: the shared `dyn_style::layout` ones
/// (Idle, Compact, Expanded, Activity; Media, Shelf, Timer).
pub use dyn_style::layout::{Mode, Page};

#[path = "media_extras.rs"]
mod extras;
use extras::SliderHit;
#[path = "lyric_area.rs"]
mod lyric_area;
#[path = "idle_glance.rs"]
mod idle_glance;
#[path = "pair_slots.rs"]
mod pair_slots;

use dyn_core::pair::{Change, Side};

/// A transient live activity.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Activity {
    /// SF Symbol name for the leading icon.
    pub icon: String,
    /// Trailing text ("Charging 85%", "AirPods", …).
    pub text: String,
    /// Optional level bar 0..=1 (volume, brightness, battery).
    pub level: Option<f32>,
    /// Tint for icon + level bar (sRGB).
    pub tint: (f64, f64, f64),
    /// Unique per event (assigned by the controller) so repeats are re-shown.
    pub id: u64,
    /// A new arrival (empty slot or another kind), not a level tick
    /// (`dyn_core::activity::Push::arrival`).
    pub arrival: bool,
    /// Rex status (`dyn_style::status`): an arriving activity with one is
    /// presented as the alert card (title `text`, subtitle `detail`).
    pub status: Option<dyn_style::status::Status>,
    pub detail: Option<String>,
    /// The glyph's effect on arrival, instead of the status's own.
    pub effect: Option<dyn_style::symbol::SymbolEffect>,
    /// A progress ring around the glyph instead of the level bar (downloads):
    /// `text` beside it, the ring's label at the right end.
    pub ring: Option<crate::glance::Ring>,
    /// Action fired by a click on the island while this activity (or its
    /// card) shows, instead of opening it ("reveal-download").
    pub click: Option<String>,
    /// Buttons on the alert card (a meeting: Join and ×).
    pub buttons: Option<CardButtons>,
    /// The card's dwell in seconds instead of `alert::DWELL` (a meeting card
    /// stays until a minute after the start).
    pub dwell: Option<f64>,
    /// What VoiceOver says instead of the text (the meeting pill shows
    /// "in 5 min" but says "Standup, in 5 min").
    pub speech: Option<String>,
    /// An AI agent's permission request: the card is the ask card
    /// (`dyn_style::agent`) with Allow / Deny, and stays until answered.
    pub ask: Option<AgentAsk>,
    /// A long command finished: the card is the compact command card
    /// (`dyn_style::dev::command_rects`), `text` in the monospaced face.
    pub command: Option<CommandLook>,
    /// The alert card's title in a monospaced face (a dev server's
    /// `localhost:5173`).
    pub mono: bool,
    /// A dev tool's logo token (`dyn_style::logo`, `logo:vite`) shown in
    /// the glyph's place; on the command card `icon` (the status glyph)
    /// becomes a badge on the logo's corner. `icon` stays the activity's
    /// glyph name (VoiceOver wording, effects).
    pub logo: Option<String>,
    /// The plain alert card's trailing slot (Apple's trailing presentation):
    /// a battery level, a charger's watts.
    pub trailing: Option<String>,
    /// A developer / agent card: the time it came trails it (when no
    /// `trailing` value does).
    pub timed: bool,
    /// An app bundle whose icon fills the card's glyph tile (the hot
    /// process card, `crate::hot`), untinted on a clear tile.
    pub app_icon: Option<String>,
    /// The value it shows as a side of a pair (`dyn_core::pair`; the
    /// meeting's `5m`); `None`: its level, if any.
    pub slot_value: Option<String>,
    /// Small capsules stacked in the alert card's trailing slot
    /// (`dyn_style::alert::buttons`): (label, action), at most two — a Rex
    /// card's Later / Mute once Rex takes client actions.
    pub stacked: Vec<(String, String)>,
}

/// The compact command card's parts besides the glyph and the command.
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
    /// A live card (`dyn_style::dev::live_rects`, fixed width): a later
    /// activity with the same key updates the card in place (its dwell
    /// runs on, nothing re-arrives) and the pill without a bounce.
    pub live: Option<u64>,
}

impl Activity {
    /// What VoiceOver says for it.
    pub fn spoken(&self) -> String {
        self.speech.clone().unwrap_or_else(|| speech::speech(&self.icon, &self.text, self.level))
    }
}

/// An action card's buttons (`polish::action_rects`): an optional action
/// capsule at the card's trailing end and a × on the tile's corner that
/// shows on hover (VoiceOver reaches it any time).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CardButtons {
    /// The action's label ("Join"); `None` = only the ×.
    pub primary: Option<String>,
    /// The glyph before the label (a meeting's camera, Update's arrow).
    pub glyph: Option<String>,
    /// The capsule's fill; `None`: the card's status tint.
    pub fill: Option<(f64, f64, f64)>,
    /// Action fired by the primary button.
    pub on_primary: String,
    /// What VoiceOver calls the × ("Dismiss").
    pub close_label: String,
    /// Action fired by the ×.
    pub on_close: String,
}

/// The permission request an ask card answers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentAsk {
    /// The session's arbiter key (`dyn_core::agent::session_key`).
    pub key: u64,
    /// The request on the card: every answer names it.
    pub ask_id: u64,
    /// The command as rows (`dyn_style::agent::rows`).
    pub rows: Vec<String>,
    /// Every character is on the card: Allow is offered.
    pub full: bool,
    /// The rule "Always Allow" saves (offered only with one).
    pub always_rule: Option<String>,
}

/// What the detached bubble beside the island shows (the arbiter's second
/// activity, `dyn_core::activity`).
#[derive(Clone, Debug, PartialEq)]
pub enum Bubble {
    /// The media artwork.
    Media,
    /// The focus timer.
    Timer,
    /// A pushed activity: its arbiter id, whether it is the unspent arrival
    /// (`Activity::arrival`), its icon in its tint, and what VoiceOver says.
    Activity { id: u64, arrival: bool, icon: String, tint: (f64, f64, f64), label: String },
}

/// Panel big enough for the expanded island; the transparent rest lets clicks through.
/// Tall enough for the expanded island at the largest Size (1.25×).
const PANEL: NSSize = NSSize { width: tok_layout::PANEL.0 as CGFloat, height: tok_layout::PANEL.1 as CGFloat };
/// Height of the tab row on top of the expanded island.
const TAB_ROW: CGFloat = tok_layout::TAB_ROW as CGFloat;
/// Diameter of the minimal bubble.
const BUBBLE: CGFloat = tok_layout::BUBBLE as CGFloat;
/// Notch Mac, expanded: island width, the tab row's distance from the screen
/// top, and the island height beyond tab row + page (that top pad plus 10 pt
/// under the page) — the page height itself follows content (`page_h`).
const NOTCH_EXPANDED_W: CGFloat = 440.0;
const NOTCH_TOP_PAD: CGFloat = 8.0;
const NOTCH_EXPANDED_PAD: CGFloat = NOTCH_TOP_PAD + 10.0;
/// The command card's tile corner, × its side (Rex's tab tile, as the Dev rows).
const CMD_TILE_RADIUS: f32 = 0.3;
/// Karaoke: the current line's alpha before the fill reaches it.
const KARAOKE_BASE_ALPHA: f64 = 0.45;

/// Extra height of the compact notch island when it shows the lyric line.
const COMPACT_LYRIC_ROW: CGFloat = 22.0;
/// Download pill: ring diameter, the glyph inside it, and the label's width
/// ("100%", "12.3 MB").
const RING_D: CGFloat = 20.0;
const RING_GLYPH_PT: CGFloat = 9.0;
const RING_VALUE_W: f32 = 56.0;
/// The secondary-control hover band reaches this far past the controls
/// (`timing::REVEAL.slack`, shared with Windows).
const REVEAL_SLOP: CGFloat = dyn_style::timing::REVEAL.slack;

/// What the island currently shows. Filled by `app` from feature events.
#[derive(Clone, Debug, Default)]
pub struct Display {
    pub title: String,
    pub artist: String,
    pub source: String,
    /// The player's bundle id (its app icon leads the source line; empty:
    /// no icon).
    pub source_id: String,
    pub playing: bool,
    pub has_media: bool,
    pub position: f64,
    pub duration: f64,
    /// Playback rate (1 = normal; 0 / unknown counts as 1).
    pub rate: f64,
    pub lyric: Option<String>,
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
    pub activity: Option<Activity>,
    /// The artwork's accent: only the compact equalizer takes it (ambient);
    /// the progress fill, lyrics and toggles stay neutral (`look::progress_fill`).
    pub accent: Option<(f64, f64, f64)>,
    /// Focus timer countdown ("24:59") while a timer is active.
    pub timer: Option<String>,
    /// The focus timer owns the compact island (any media is in the bubble).
    pub timer_attached: bool,
    /// The detached bubble (second activity), if any.
    pub bubble: Option<Bubble>,
    /// Side by side (`island.multi_activity` = Pair): the two activities
    /// sharing the compact island (no bubble then).
    pub pair: Option<crate::pair_view::Pair>,
    /// Battery / CPU & RAM text for the idle pill (empty = none).
    pub status: String,
    /// Camera, microphone in use (privacy dots).
    pub privacy: (bool, bool),
    /// Who uses them ("Zoom is using the microphone",
    /// `dyn_core::privacy::summary`): the dots' tooltip and VoiceOver label.
    pub privacy_text: String,
    /// Lines after `lyric` for a multi-line lyric pill (`pill_lines` − 1 of them).
    pub lyric_next: Vec<String>,
    /// The expanded lyric area's previous and next lines, and the active
    /// line's index (a step of one scrolls the area up).
    pub lyric_prev: Option<String>,
    pub lyric_after: Option<String>,
    pub lyric_idx: Option<usize>,
    /// The active line's karaoke fill (`Transition::Karaoke` only).
    pub karaoke: Option<dyn_core::karaoke::LineFill>,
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
    /// The per-app mixer's apps (`Some` while `media.per_app_volume` is on
    /// and supported: the picker gets its Apps view).
    pub mixer: Option<dyn_core::mixer::MixerState>,
    // ---- Wave C (`crate::glance`)
    /// "Up Next" peek: "Title · Artist" for a moment after a track change —
    /// the compact pill widens to it (floating) or shows it in the row under
    /// the notch.
    pub peek: Option<String>,
    /// Keep Awake cup and weather glyph + temperature beside the idle clock.
    pub idle_glance: crate::glance::IdleGlance,
}

pub struct Island {
    geo: Cell<Geometry>,
    /// How the floating island is pinned in the panel (the position setting, `crate::dock`).
    anchor: Cell<dyn_style::position::Anchor>,
    panel: Retained<NSPanel>,
    host: Retained<HostView>,
    /// Unclipped parent of `body` that carries the drop shadow.
    lift: Retained<NSView>,
    /// Full-panel file-drop catcher (resized with the Size setting).
    catcher: Retained<NSView>,
    body: Retained<NSView>,
    /// Holds the content roots, above `body`. Never resized (it spans the
    /// panel; its bounds origin tracks the body), because AppKit drops the
    /// drawn text of views outside their ancestors' model bounds — expanded
    /// text would vanish the moment the body's model frame shrinks on a
    /// collapse. Clipped to the shape by `clip_mask`, which springs with it —
    /// only while something moves: at rest all content lies inside the shape,
    /// and a mask would cost an offscreen pass for every frame the live
    /// content (equalizer, progress, timer) draws.
    clip: Retained<ClipView>,
    clip_mask: Retained<CALayer>,
    /// Liquid Glass / vibrancy filling the body.
    glass: Retained<NSView>,
    black: Retained<NSView>,
    rim: Rim,
    idle: Retained<NSView>,
    /// Keep Awake cup and weather beside the idle clock (`idle_glance`).
    idle_glance: idle_glance::IdleGlanceView,
    compact: CompactView,
    expanded: ExpandedView,
    activity: ActivityView,
    /// Expanded container: tab row + pages.
    pages: Retained<NSView>,
    tabbar: Retained<NSView>,
    /// Shuffle / repeat, the output button and picker ([`extras`]).
    extras: extras::MediaExtras,
    tabs: [Retained<NSButton>; 5],
    gear: Retained<NSButton>,
    /// Keep expanded (pin), left of the gear; the neutral capsule behind it
    /// shows while pinned.
    pin: Retained<NSButton>,
    pin_capsule: Retained<NSView>,
    /// Pinned as last applied ([`Island::apply_settings`]).
    pinned: Cell<bool>,
    /// Pointer in the secondary-control band (tab row, shelf header):
    /// gear, unselected tabs and shelf pills fade up (`timing::REVEAL`).
    reveal: Cell<bool>,
    reveal_area: RefCell<Option<Retained<NSTrackingArea>>>,
    /// Increase Contrast as last styled (see [`Island::accessibility_changed`]).
    high_contrast: Cell<bool>,
    /// Neutral capsule behind the selected tab (springs between tabs).
    tab_capsule: Retained<NSView>,
    shelf: Retained<crate::widgets::shelf::ShelfView>,
    timer: Retained<crate::widgets::timer::TimerView>,
    system: crate::widgets::system::SystemView,
    /// The Dev page (`crate::dev_page`).
    dev: crate::dev_page::DevPageView,
    /// The Dev tab shows (`Config::dev_tab_shown`).
    dev_tab: Cell<bool>,
    /// The tab track (its width follows the tab count).
    tab_track: Retained<NSView>,
    /// The same recessed track behind the header buttons (pin, output,
    /// gear: `layout::tab_track::trailing`), so the chrome reads as one style.
    head_track: Retained<NSView>,
    /// The accent dot on the Dev tab: an agent waits for you.
    dev_badge: Retained<NSView>,
    page: Cell<Page>,
    /// Progress-bar drag in flight: (track identity, position) to seek to on mouse-up.
    pending_seek: RefCell<Option<(String, f64)>>,
    /// Pointer over the progress track (its own tracking area) / scrubbing it:
    /// either keeps the track at its hover height.
    track_area: RefCell<Option<Retained<NSTrackingArea>>>,
    track_hover: Cell<bool>,
    scrubbing: Cell<bool>,
    /// Released scrub: (position, when). Until the player reports it, the
    /// island keeps showing it instead of the stale position (no rubber band).
    seek_hold: Cell<Option<(f64, std::time::Instant)>>,
    /// Where the progress fill's running animation started from.
    progress: Progress,
    /// Bubble content (art / icon) over the bubble's material: a host
    /// subview moving with the bubble in the split path (see `layout_split`).
    bubble: Retained<NSView>,
    bubble_art: Retained<NSImageView>,
    bubble_icon: Retained<NSImageView>,
    /// Metaball outline of island + bubble (`crate::split`): the body's mask
    /// while a bubble is out or travelling, so the bubble shares the body's
    /// glass / black / solid fill. Detached at rest without a bubble.
    split_mask: Retained<objc2_quartz_core::CAShapeLayer>,
    /// The split mask is attached.
    split_on: Cell<bool>,
    /// The bubble's travel (0 docked, 1 split) as it springs, for its velocity.
    travel: Cell<dyn_style::SpringTrack>,
    /// Holds the rim; masked by `rim_cut_mask` while the bubble passes over
    /// the island's right edge (no rim seam inside the merged shape).
    rim_cut: Retained<CALayer>,
    rim_cut_mask: Retained<objc2_quartz_core::CAShapeLayer>,
    /// Last artwork set (restored on the compact tile after the timer held it).
    artwork: RefCell<Option<Retained<NSImage>>>,
    /// The compact tile shows the timer symbol.
    compact_timer: Cell<bool>,
    /// Camera (green) / microphone (orange) dots beside the island.
    dots: Retained<NSView>,
    dot_cam: Retained<CALayer>,
    dot_mic: Retained<CALayer>,
    shown_translation: RefCell<String>,
    shown_playing: Cell<Option<bool>>,
    mode: Cell<Mode>,
    display: RefCell<Display>,
    tracking: RefCell<Option<Retained<NSTrackingArea>>>,
    /// Darkening over the glass (0 = clear glass, 1 = solid). "Glass Opacity" setting.
    glass_dim: Cell<f32>,
    /// The dim on a card / the expanded island (a higher density floor).
    glass_dim_card: Cell<f32>,
    /// Liquid Glass view (macOS 26+) for the preset tint.
    glass_effect: Option<Retained<NSGlassEffectView>>,
    /// Trackpad scroll → volume steps.
    scroll: RefCell<dyn_core::input::ScrollAccumulator>,
    /// Cancels a pending hover-open when the pointer leaves first.
    hover_gen: Cell<u64>,
    /// Owner of the pending hover-open: bumped by every hover event and by a
    /// scroll over the island (which must not touch `hover_gen`: the
    /// missed-leave recheck keys on it).
    hover_open_gen: Cell<u64>,
    /// The current trackpad touch over the island has moved (Began / Changed).
    scroll_moved: Cell<bool>,
    /// Pointer is over the island's hot zone (auto-hide reveals while true).
    hover_inside: Cell<bool>,
    /// Cancels a pending fullscreen hide.
    suppress_gen: Cell<u64>,
    /// Hidden for any reason (a fullscreen app, the status menu's "Hide island"): [`Island::sync_hidden`].
    suppressed: Cell<bool>,
    /// Why it is hidden: a fullscreen app, the status menu's "Hide island"
    /// (this session only). Hidden while either holds.
    hidden_for: Cell<(bool, bool)>,
    /// Bumped by every `apply`; a pending glass trim only runs if still current.
    apply_gen: Cell<u64>,
    /// W4 shared-element morph (see `morph`): host-space layer in the
    /// content clip holding a ghost per shared element (artwork, title).
    morph: Retained<CALayer>,
    ghosts: [Ghost; 2],
    /// Bumped whenever a morph is (re)planned; a pending finish only runs if current.
    morph_gen: Cell<u64>,
    /// When the pending morph finish runs (`CACurrentMediaTime` seconds).
    morph_end: Cell<Option<f64>>,
    /// Kind (`speech::kind`) of the activity whose value is on screen: a
    /// value of another kind jumps in, it does not roll (as Windows).
    value_kind: RefCell<String>,
    /// Cancels a pending settled-value announcement (see [`announcement`]).
    announce_gen: Cell<u64>,
    /// Progress slider as last exposed to VoiceOver: (position, duration)
    /// in whole seconds, `None` while hidden (Not playing).
    shown_slider: Cell<Option<Option<(i64, i64)>>>,
    // ---- Apple + Rex polish
    /// The activity's level value and the compact timer countdown: drawn
    /// digit by digit so only changed digits roll (`crate::digits`).
    value_roll: crate::digits::DigitRoll,
    wing_roll: crate::digits::DigitRoll,
    /// The idle clock / status line (centred), digit by digit too.
    clock_roll: crate::digits::DigitRoll,
    /// A press on the island itself is held (it swells, `timing::ISLAND_PRESS`).
    pressed: Cell<bool>,
    /// Cancels a pending press-and-hold expand.
    press_gen: Cell<u64>,
    /// The pointer is over the resting island: it bulges before it opens
    /// (`dyn_style::gesture::HOVER_BULGE`).
    bulged: Cell<bool>,
    /// Spring for the next `apply` (a press swell / release), taken once.
    press_spring: Cell<Option<Spring>>,
    /// A press on the island waiting for its release to click (open).
    click_pending: Cell<bool>,
    /// Rex tab track: the 1 px dividers between unselected tabs.
    tab_dividers: Vec<Retained<CALayer>>,
    /// The alert card on screen (`dyn_style::alert`), if any.
    alert: RefCell<Option<AlertCard>>,
    /// Cancels a pending alert dwell expiry.
    alert_gen: Cell<u64>,
    alert_view: AlertView,
    /// An alert just replaced another in place: its content materializes.
    alert_arrived: Cell<bool>,
    /// When the ask card's request (content) last changed: its buttons arm
    /// `dyn_style::agent::ARM_SECS` later.
    ask_since: Cell<f64>,
    /// The command laid out in more lines than rows (Allow hidden).
    ask_overflow: Cell<bool>,
    /// `--glass-merge` (macOS 26): island and bubble glass merged by an
    /// `NSGlassEffectContainerView` instead of the metaball mask.
    glass_merge: Option<GlassMerge>,
    /// Language the Shelf / Timer pages' text was last set in.
    page_language: Cell<Option<dyn_settings::Language>>,
    /// Side by side: the two sides' views in the compact root (`pair_slots`).
    pair: pair_slots::PairViews,
    /// The side a press landed on (its click, `open_on_click`), the side
    /// scaled by that press, and the side the pointer entered (hover-open
    /// opens its page).
    pair_press: Cell<Option<Side>>,
    pair_scaled: Cell<Option<Side>>,
    pair_hover: Cell<Option<Side>>,
    /// A clock minute / lyric line came while hidden: drawn on the next show.
    clock_stale: Cell<bool>,
    lyric_stale: Cell<bool>,
    /// Compact / expanded sizes before the lyric changed (taken once, before
    /// the first change since the last draw), so the draw can tell a resize.
    lyric_base: Cell<Option<(NSSize, NSSize, bool)>>,
}

/// The lyric parts of the display ([`Island::set_lyric`]: a line change
/// redraws only these).
#[derive(Clone, Debug, Default)]
pub struct LyricLine {
    pub lyric: Option<String>,
    /// The multi-line pill's next lines.
    pub next: Vec<String>,
    pub translation: Option<String>,
    pub prev: Option<String>,
    pub after: Option<String>,
    pub idx: Option<usize>,
    pub karaoke: Option<dyn_core::karaoke::LineFill>,
}

/// The alert card's activity and its dwell (hover pauses it).
struct AlertCard {
    act: Activity,
    dwell: dyn_style::alert::Dwell,
    /// The compact command card's layout (measured once on arrival).
    cmd: Option<dyn_style::dev::CommandRects>,
    /// An action card's layout (`Activity::buttons`; measured on arrival).
    action: Option<crate::polish::ActionRects>,
    /// The time it came ("9:41"), for a timed card's trailing slot.
    came: Option<String>,
}

/// Alert card content: a concentric tile with the glyph, title, subtitle.
struct AlertView {
    root: Retained<NSView>,
    tile: Retained<NSView>,
    icon: Retained<NSImageView>,
    title: Retained<NSTextField>,
    subtitle: Retained<NSTextField>,
    /// The card's buttons (`Activity::buttons`): the primary capsule and the ×.
    primary: Retained<NSButton>,
    close: Retained<NSButton>,
    /// The glyph shown (re-set only on change: setting it ends an effect).
    shown_icon: RefCell<String>,
    /// The ask card's command block (an inset fill), its rows (monospaced)
    /// and the Always footnote (symbol + text).
    code: Retained<NSView>,
    command: Retained<NSTextField>,
    caption_icon: Retained<NSImageView>,
    caption: Retained<NSTextField>,
    /// The ask card's buttons (`dyn_style::agent`): hidden on other cards.
    allow: Retained<NSButton>,
    deny: Retained<NSButton>,
    always: Retained<NSButton>,
    /// The compact command card (`Activity::command`): the command in the
    /// monospaced face, the trailing duration (tabular figures) and the
    /// "jump to the Rex block" hint. Hidden on other cards.
    cmd_title: Retained<NSTextField>,
    cmd_trailing: Retained<NSTextField>,
    cmd_hint: Retained<NSImageView>,
    /// Program output on the second row (monospaced; the subtitle hides).
    cmd_line: Retained<NSTextField>,
    /// The running card's progress bar: the track and its fill.
    cmd_bar: Retained<NSView>,
    cmd_fill: Retained<NSView>,
    /// The status badge on a dev tool's logo (`Activity::logo`): the status
    /// glyph on a disc of the card's surface, at the logo's corner.
    badge: Retained<NSImageView>,
    /// The plain card's trailing value (a level, the time it came): tabular
    /// digits, secondary, right-aligned in the slot.
    trailing: Retained<NSTextField>,
    /// `Activity::stacked`: Later over Mute in the trailing slot.
    stacked: [Retained<NSButton>; 2],
}

/// The `--glass-merge` experiment's views (see `GlassMerge::build`).
struct GlassMerge {
    /// The bubble's own glass (the island's is the usual `glass` view).
    bubble: Retained<NSView>,
}

thread_local! {
    static ISLAND: RefCell<Option<std::rc::Rc<Island>>> = const { RefCell::new(None) };
}

/// A scroll event's phase flags (`gestures::classify_scroll`, `ends_live_gesture`).
pub fn phase_bits(e: &NSEvent) -> crate::gestures::PhaseBits {
    let (phase, momentum) = (e.phase(), e.momentumPhase());
    crate::gestures::PhaseBits {
        momentum: momentum != NSEventPhase::None,
        none: phase == NSEventPhase::None,
        may_begin: phase.contains(NSEventPhase::MayBegin),
        began: phase.contains(NSEventPhase::Began),
        changed: phase.contains(NSEventPhase::Changed),
        ended: phase.contains(NSEventPhase::Ended),
        cancelled: phase.contains(NSEventPhase::Cancelled),
    }
}

/// Shift is held for this event (drag without magnetic snap).
fn shift_held(e: &NSEvent) -> bool {
    e.modifierFlags().contains(objc2_app_kit::NSEventModifierFlags::Shift)
}

/// Access the island from AppKit callbacks.
pub fn with<R>(f: impl FnOnce(&Island) -> R) -> Option<R> {
    ISLAND.with(|i| i.borrow().as_ref().map(|i| f(i)))
}

// ---------------------------------------------------------------- host view

/// Button / gesture callback: receives an action name.
pub type ActionFn = Box<dyn Fn(&str)>;

pub struct HostIvars {
    /// Called for button actions: "prev", "toggle", "next", "settings".
    pub on_action: RefCell<Option<ActionFn>>,
}

define_class!(
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = HostIvars]
    pub struct HostView;

    unsafe impl NSObjectProtocol for HostView {}

    impl HostView {
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, e: &NSEvent) {
            with(|i| {
                if i.is_track_area(e) {
                    i.set_track_hover(true)
                } else if i.is_reveal_area(e) {
                    i.set_reveal(true)
                } else {
                    i.hover(true)
                }
            });
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, e: &NSEvent) {
            with(|i| {
                if i.is_track_area(e) {
                    i.set_track_hover(false)
                } else if i.is_reveal_area(e) {
                    i.set_reveal(false)
                } else if !i.pointer_in_hover_area() {
                    // In the menu bar (menu bar island) AppKit sends an exit while
                    // the pointer is still on the island: it cancelled the hover
                    // open, and the island bulged and sprang back over and over.
                    i.hover(false)
                }
            });
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, e: &NSEvent) {
            if !with(|i| i.event_in_island(e)).unwrap_or(false) {
                return;
            }
            with(|i| i.scroll_seen(phase_bits(e)));
            // Trackpad: one volume step per 26 pt of travel, glide ignored. Wheel: one per notch.
            if e.phase().contains(NSEventPhase::Began) {
                with(|i| i.scroll.borrow_mut().reset());
            }
            // A two-finger sideways swipe is taken by `input` (stretch, commit).
            let dyn_style::gesture::SwipeStep::Vertical(dy) = crate::input::scroll(e) else { return };
            let momentum = e.momentumPhase() != NSEventPhase::None;
            let steps = with(|i| i.scroll.borrow_mut().feed(dy, e.hasPreciseScrollingDeltas(), momentum))
                .unwrap_or(0);
            // Over the open output picker the wheel scrolls its rows.
            if steps != 0 && with(|i| i.scroll_picker(-steps)).unwrap_or(false) {
                return;
            }
            // Over a Dev page taller than the island the wheel scrolls it.
            if steps != 0 && with(|i| i.scroll_dev_page(-steps)).unwrap_or(false) {
                return;
            }
            let name = if steps > 0 { "volume-up" } else { "volume-down" };
            for _ in 0..steps.unsigned_abs() {
                self.fire(name);
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            // Clicks on the shadow halo or empty panel never act on the island.
            if !with(|i| i.event_in_island(e)).unwrap_or(false) {
                return;
            }
            if with(|i| i.mixer_from_event(e, true)).unwrap_or(false) {
                return;
            }
            if with(|i| i.seek_from_event(e)).unwrap_or(false) {
                return;
            }
            if e.clickCount() == 2 {
                self.fire("activate-source");
            } else if e.clickCount() == 1 {
                // Press-and-drag moves the floating island (where a drag can
                // arm); a click opens it on release (the only way when "Open
                // on hover" is off). Until then the island swells under the
                // finger — notch or not — and, held, it opens.
                with(|i| {
                    i.drag_begin();
                    i.click_pending.set(true);
                    // Side by side: the press and its click belong to a side.
                    i.pair_press.set(i.pair_side_at(i.host.convertPoint_fromView(e.locationInWindow(), None)));
                    i.press_island();
                });
            }
        }

        /// Middle click anywhere on the island = play / pause.
        #[unsafe(method(otherMouseDown:))]
        fn other_mouse_down(&self, e: &NSEvent) {
            if e.buttonNumber() == 2 && with(|i| i.event_in_island(e)).unwrap_or(false) {
                self.fire("toggle");
            }
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            if with(|i| i.drag_move(e)).unwrap_or(false) {
                return;
            }
            if with(|i| i.mixer_from_event(e, false)).unwrap_or(false) {
                return;
            }
            with(|i| i.seek_from_event(e));
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            with(|i| i.pointer_moved(e));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            with(|i| {
                i.release_press();
                let pending = i.click_pending.replace(false);
                if crate::polish::click_on_release(i.drag_end(e), pending) {
                    i.open_on_click();
                }
            });
            with(|i| i.commit_seek());
            with(|i| i.commit_mixer());
        }

        #[unsafe(method(actionPrev:))]
        fn action_prev(&self, _s: Option<&AnyObject>) { self.fire("prev"); }
        #[unsafe(method(actionToggle:))]
        fn action_toggle(&self, _s: Option<&AnyObject>) { self.fire("toggle"); }
        #[unsafe(method(actionNext:))]
        fn action_next(&self, _s: Option<&AnyObject>) { self.fire("next"); }
        #[unsafe(method(actionTabMedia:))]
        fn action_tab_media(&self, _s: Option<&AnyObject>) { with(|i| i.set_page(Page::Media)); }
        #[unsafe(method(actionTabShelf:))]
        fn action_tab_shelf(&self, _s: Option<&AnyObject>) { with(|i| i.set_page(Page::Shelf)); }
        #[unsafe(method(actionTabTimer:))]
        fn action_tab_timer(&self, _s: Option<&AnyObject>) { with(|i| i.set_page(Page::Timer)); }
        #[unsafe(method(actionTabSystem:))]
        fn action_tab_system(&self, _s: Option<&AnyObject>) { with(|i| i.set_page(Page::System)); }
        #[unsafe(method(actionTabDev:))]
        fn action_tab_dev(&self, _s: Option<&AnyObject>) { with(|i| i.set_page(Page::Dev)); }
        /// A Dev page row (its tag is the visible slot).
        #[unsafe(method(actionDevRow:))]
        fn action_dev_row(&self, s: Option<&AnyObject>) {
            let Some(slot) = s.and_then(|s| s.downcast_ref::<NSButton>()).map(|b| b.tag()) else { return };
            if let Some(name) = with(|i| i.dev.click(slot.max(0) as usize, false)).flatten() {
                self.fire(&name);
            }
        }
        /// A Dev page port row's Open.
        #[unsafe(method(actionDevOpen:))]
        fn action_dev_open(&self, s: Option<&AnyObject>) {
            let Some(slot) = s.and_then(|s| s.downcast_ref::<NSButton>()).map(|b| b.tag()) else { return };
            if let Some(name) = with(|i| i.dev.click(slot.max(0) as usize, true)).flatten() {
                self.fire(&name);
            }
        }
        #[unsafe(method(actionSettings:))]
        fn action_settings(&self, _s: Option<&AnyObject>) { self.fire("settings"); }
        #[unsafe(method(actionPin:))]
        fn action_pin(&self, _s: Option<&AnyObject>) {
            // The setting is the state: persisted, and the island follows it (`pin_changed`).
            crate::settings::update(|c| c.island.keep_expanded = !c.island.keep_expanded);
        }
        #[unsafe(method(actionShuffle:))]
        fn action_shuffle(&self, _s: Option<&AnyObject>) { self.fire("shuffle"); }
        #[unsafe(method(actionRepeat:))]
        fn action_repeat(&self, _s: Option<&AnyObject>) { self.fire("repeat"); }
        #[unsafe(method(actionOutput:))]
        fn action_output(&self, _s: Option<&AnyObject>) { self.fire("picker"); }
        /// An output picker row (its tag is the visible slot).
        #[unsafe(method(actionDevice:))]
        fn action_device(&self, s: Option<&AnyObject>) {
            let Some(slot) = s.and_then(|s| s.downcast_ref::<NSButton>()).map(|b| b.tag()) else { return };
            if let Some(id) = with(|i| i.picker_device(slot.max(0) as usize)).flatten() {
                self.fire(&format!("output:{id}"));
            }
        }
        /// The picker's "Sound Settings…" row.
        #[unsafe(method(actionSoundSettings:))]
        fn action_sound_settings(&self, _s: Option<&AnyObject>) { self.fire("sound-settings"); }
        /// A caption of the picker's title row (tag 0 = Output, 1 = Apps).
        #[unsafe(method(actionPickerView:))]
        fn action_picker_view(&self, s: Option<&AnyObject>) {
            let Some(tag) = s.and_then(|s| s.downcast_ref::<NSButton>()).map(|b| b.tag()) else { return };
            let view = if tag == 1 { tok_layout::PickerView::Apps } else { tok_layout::PickerView::Outputs };
            with(|i| i.set_picker_view(view));
        }
        /// A mixer row's mute toggle (its tag is the visible slot).
        #[unsafe(method(actionMixerMute:))]
        fn action_mixer_mute(&self, s: Option<&AnyObject>) {
            let Some(slot) = s.and_then(|s| s.downcast_ref::<NSButton>()).map(|b| b.tag()) else { return };
            if let Some(name) = with(|i| i.mixer_mute(slot.max(0) as usize)).flatten() {
                self.fire(&name);
            }
        }
        #[unsafe(method(actionLyricsEarlier:))]
        fn action_lyrics_earlier(&self, _s: Option<&AnyObject>) { self.fire("lyrics-earlier"); }
        #[unsafe(method(actionLyricsLater:))]
        fn action_lyrics_later(&self, _s: Option<&AnyObject>) { self.fire("lyrics-later"); }
        #[unsafe(method(actionLyricsReset:))]
        fn action_lyrics_reset(&self, _s: Option<&AnyObject>) { self.fire("lyrics-offset-reset"); }
        /// The alert card's primary button (a meeting's Join).
        #[unsafe(method(actionCardPrimary:))]
        fn action_card_primary(&self, _s: Option<&AnyObject>) {
            if let Some(a) = with(|i| i.card_action(true)).flatten() {
                self.fire(&a);
            }
            with(|i| i.close_card(None));
        }
        /// The alert card's ×.
        #[unsafe(method(actionCardClose:))]
        fn action_card_close(&self, _s: Option<&AnyObject>) {
            if let Some(a) = with(|i| i.card_action(false)).flatten() {
                self.fire(&a);
            }
            with(|i| i.close_card(None));
        }

        /// A Rex card's Later / Mute (`Activity::stacked`).
        #[unsafe(method(actionCardStack0:))]
        fn action_card_stack0(&self, _s: Option<&AnyObject>) { self.stacked(0); }
        #[unsafe(method(actionCardStack1:))]
        fn action_card_stack1(&self, _s: Option<&AnyObject>) { self.stacked(1); }

        /// The ask card's buttons (`dyn_style::agent`): the card's session answers.
        #[unsafe(method(actionAgentAllow:))]
        fn action_agent_allow(&self, _s: Option<&AnyObject>) { self.answer_ask(dyn_style::agent::AskButton::Allow.action()); }
        #[unsafe(method(actionAgentDeny:))]
        fn action_agent_deny(&self, _s: Option<&AnyObject>) { self.answer_ask(dyn_style::agent::AskButton::Deny.action()); }
        #[unsafe(method(actionAgentAlways:))]
        fn action_agent_always(&self, _s: Option<&AnyObject>) { self.answer_ask(dyn_style::agent::AskButton::Always.action()); }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool { true }
    }
);

impl HostView {
    /// The alert card's stacked button `n` (Later, Mute): its action, then
    /// the card goes.
    fn stacked(&self, n: usize) {
        let action = with(|i| i.alert.borrow().as_ref().and_then(|c| c.act.stacked.get(n).map(|(_, a)| a.clone()))).flatten();
        if let Some(a) = action {
            self.fire(&a);
        }
        with(|i| i.close_card(None));
    }

    /// Fire `<verb>:<session key>:<request>` for the ask card on screen —
    /// only for a press that began on this same request, after the card had
    /// been up `ARM_SECS` (a click aimed at a card that just changed counts
    /// for nothing).
    fn answer_ask(&self, verb: &str) {
        let Some((ask, since)) = with(|i| i.ask_ref().map(|a| (a, i.ask_since.get()))).flatten() else { return };
        let now = objc2_quartz_core::CACurrentMediaTime();
        // A click: the press must have begun on this request, once armed.
        // VoiceOver / Full Keyboard Access (no mouse event): the card must
        // have been up `ARM_SECS` when the press is performed.
        use objc2_app_kit::NSEventType;
        let event = MainThreadMarker::new().and_then(|mtm| objc2_app_kit::NSApplication::sharedApplication(mtm).currentEvent()).map(|e| e.r#type());
        // The keyboard answers nothing (Space / Return on a focused button
        // with Full Keyboard Access included): only Esc, which passes.
        if matches!(event, Some(NSEventType::KeyDown | NSEventType::KeyUp)) {
            return;
        }
        let by_mouse = matches!(event, Some(NSEventType::LeftMouseUp | NSEventType::LeftMouseDown));
        let (pressed_at, pressed_on) = if by_mouse { LAST_PRESS.with(Cell::get) } else { (now, ask.ask_id) };
        if pressed_on != ask.ask_id || !dyn_style::agent::armed(since, pressed_at) {
            return;
        }
        self.fire(&dyn_style::agent::action(verb, ask.key, ask.ask_id));
    }

    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(HostIvars { on_action: RefCell::new(None) });
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    pub(crate) fn fire(&self, action: &str) {
        if let Some(cb) = self.ivars().on_action.borrow().as_ref() {
            cb(action);
        }
    }
}

// ---------------------------------------------------------------- seek track

define_class!(
    /// The expanded progress track: a plain layer view that VoiceOver sees as
    /// an adjustable slider (increment / decrement seek ±`SEEK_STEP`).
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    struct SeekTrack;

    unsafe impl NSObjectProtocol for SeekTrack {}

    impl SeekTrack {
        #[unsafe(method(accessibilityPerformIncrement))]
        fn ax_increment(&self) -> bool {
            with(|i| i.seek_by(SEEK_STEP)).unwrap_or(false)
        }

        #[unsafe(method(accessibilityPerformDecrement))]
        fn ax_decrement(&self) -> bool {
            with(|i| i.seek_by(-SEEK_STEP)).unwrap_or(false)
        }
    }
);

/// A layer-backed [`SeekTrack`] as a plain view.
fn seek_track(mtm: MainThreadMarker) -> Retained<NSView> {
    let t: Retained<SeekTrack> = unsafe { msg_send![SeekTrack::alloc(mtm), initWithFrame: NSRect::ZERO] };
    t.setWantsLayer(true);
    Retained::into_super(t)
}

/// VoiceOver seek step (seconds) on the progress slider.
const SEEK_STEP: f64 = 10.0;

// ---------------------------------------------------------------- content clip

pub struct ClipIvars {
    /// The body's model frame (superview space): the only area that takes clicks.
    shape: Cell<NSRect>,
}

define_class!(
    /// Holds the content roots (see [`Island::apply`]). It spans the panel and
    /// is never resized, but takes clicks only inside the island's frame —
    /// exactly where the body would have (outgoing content outside the new
    /// shape stays unclickable, and the rest of the panel behaves as before).
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ClipIvars]
    pub struct ClipView;

    unsafe impl NSObjectProtocol for ClipView {}

    impl ClipView {
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            if shape_hit(point, self.ivars().shape.get()) {
                unsafe { msg_send![super(self), hitTest: point] }
            } else {
                None
            }
        }
    }
);

impl ClipView {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ClipIvars { shape: Cell::new(NSRect::ZERO) });
        let v: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        v.setWantsLayer(true);
        v
    }

    /// Follow the body's model `frame`: child frames stay body-relative, and
    /// clicks are taken inside it only.
    fn track(&self, frame: NSRect) {
        self.ivars().shape.set(frame);
        self.setBoundsOrigin(clip_bounds_origin(frame));
    }
}

/// A `dyn_style::layout` rect (top-left origin) as an AppKit frame inside a
/// container `container_h` high (bottom-left origin).
fn flip(rect: tok_layout::Rect, container_h: CGFloat) -> CGRect {
    let h = CGFloat::from(rect.h);
    CGRect::new(
        CGPoint::new(CGFloat::from(rect.x), container_h - CGFloat::from(rect.y) - h),
        CGSize::new(CGFloat::from(rect.w), h),
    )
}

/// Bounds origin of the content clip for a body at `frame` (both in the same
/// superview space, the clip's frame at the origin): a child at body-relative
/// `p` then lands where it would inside the body.
fn clip_bounds_origin(frame: NSRect) -> NSPoint {
    NSPoint::new(-frame.origin.x, -frame.origin.y)
}

/// `point` (superview space) hits a view whose frame is `shape` — AppKit's
/// `NSMouseInRect` for an unflipped superview, so the clip takes exactly the
/// clicks the body did.
fn shape_hit(point: NSPoint, shape: NSRect) -> bool {
    point.x >= shape.origin.x
        && point.x < shape.origin.x + shape.size.width
        && point.y > shape.origin.y
        && point.y <= shape.origin.y + shape.size.height
}

/// How long after a tracking-area swap the pointer is re-checked (AppKit
/// settles a new area on its next event-loop pass, well inside this).
const HOVER_RECHECK: f64 = 0.12;

/// After a tracking-area swap: the island still believes the pointer is over
/// it, but the pointer is outside the new area, so the exit was lost. Not
/// while a button is held (drags / scrubs own the pointer).
fn missed_leave(believed_inside: bool, pointer_inside: bool, buttons_down: bool) -> bool {
    believed_inside && !pointer_inside && !buttons_down
}

// ---------------------------------------------------------------- helpers

fn color(r: f64, g: f64, b: f64, a: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a)
}

/// White at a level of the shared label ramp (the high-contrast ramp under
/// Increase Contrast).
fn ramp(level: Label) -> Retained<NSColor> {
    color(1.0, 1.0, 1.0, level.alpha_for(crate::accessibility::increase_contrast()))
}

/// Set a role label's text in its style: all caps and letter spacing
/// (`TextStyle::caps` / `tracking`) need an attributed string.
fn set_role_text(t: &NSTextField, role: TextRole, text: &str) {
    let s = tokens::style(role);
    if !s.caps && s.tracking == 0.0 {
        t.setStringValue(&NSString::from_str(text));
        return;
    }
    let text = if s.caps { text.to_uppercase() } else { text.to_owned() };
    let (Some(font), Some(fg)) = (t.font(), t.textColor()) else { return };
    t.setAttributedStringValue(&crate::widgets::tracked(&text, &font, &fg, s.tracking));
}

/// Set a plain label's text only when it differs (a same-text set still
/// invalidates and redraws the label).
fn set_text_if_changed(t: &NSTextField, text: &str) {
    if t.stringValue().to_string() != text {
        t.setStringValue(&NSString::from_str(text));
    }
}

fn layer_view(mtm: MainThreadMarker, frame: NSRect) -> Retained<NSView> {
    let v = NSView::initWithFrame(NSView::alloc(mtm), frame);
    v.setWantsLayer(true);
    v
}

fn layer(v: &NSView) -> Retained<CALayer> {
    v.layer().expect("layer-backed view")
}

fn label(mtm: MainThreadMarker, size: CGFloat, weight: CGFloat, alpha: f64) -> Retained<NSTextField> {
    let t = NSTextField::labelWithString(&NSString::from_str(""), mtm);
    t.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
    t.setTextColor(Some(&color(1.0, 1.0, 1.0, alpha)));
    t.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    t
}

/// `weight` as an AppKit font weight.
fn ns_weight(weight: tokens::Weight) -> CGFloat {
    unsafe {
        match weight {
            tokens::Weight::Regular => NSFontWeightRegular,
            tokens::Weight::Medium => NSFontWeightMedium,
            tokens::Weight::Semibold => NSFontWeightSemibold,
        }
    }
}

/// A label styled by a shared text role (`dyn_style::text`).
fn role_label(mtm: MainThreadMarker, role: TextRole) -> Retained<NSTextField> {
    let s = tokens::style(role);
    if s.mono_digits {
        mono_label(mtm, s.size, s.alpha)
    } else {
        label(mtm, s.size, ns_weight(s.weight), s.alpha)
    }
}

/// The alert card's title font: the title role's (`role_label`), or
/// monospaced throughout for `Activity::mono`.
fn alert_title_font(mono: bool) -> Retained<NSFont> {
    let s = tokens::style(TextRole::Title);
    if mono {
        NSFont::monospacedSystemFontOfSize_weight(s.size, ns_weight(s.weight))
    } else if s.mono_digits {
        NSFont::monospacedDigitSystemFontOfSize_weight(s.size, unsafe { NSFontWeightMedium })
    } else {
        NSFont::systemFontOfSize_weight(s.size, ns_weight(s.weight))
    }
}

fn mono_label(mtm: MainThreadMarker, size: CGFloat, alpha: f64) -> Retained<NSTextField> {
    let t = label(mtm, size, unsafe { NSFontWeightMedium }, alpha);
    t.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(size, unsafe { NSFontWeightMedium })));
    t
}

/// Width a label needs to show its text untruncated: the cell's own size for
/// its text with unbounded room (insets included, independent of the label's
/// current frame, unlike `fittingSize`), plus slack for pixel alignment.
pub(crate) fn label_width(t: &NSTextField) -> CGFloat {
    let free = NSRect::new(NSPoint::ZERO, NSSize::new(1.0e6, 1.0e6));
    t.cell().map_or(0.0, |c| c.cellSizeForBounds(free).width + ALIGN_SLACK).ceil()
}

/// Room for `align` snapping the text frame to whole pixels.
const ALIGN_SLACK: CGFloat = 1.0;

/// Cache key of an SF Symbol image: name, point size and weight (as bits).
type SymbolKey = (String, u64, u64);

thread_local! {
    /// SF Symbol images by (name, size, weight). Main thread only; the set of
    /// symbols the island uses is small and fixed, so it never needs evicting.
    static SYMBOLS: RefCell<std::collections::HashMap<SymbolKey, Option<Retained<NSImage>>>> =
        RefCell::new(std::collections::HashMap::new());
}

thread_local! {
    /// Symbol names already reported missing (logged once each).
    static MISSING_SYMBOLS: RefCell<std::collections::HashSet<String>> = RefCell::new(std::collections::HashSet::new());
}

/// `img`, or — the first time `name` resolves to nothing on this system
/// (a newer SF Symbols name, a typo) — a note on stderr.
fn found(name: &str, img: Option<Retained<NSImage>>) -> Option<Retained<NSImage>> {
    if img.is_none() && MISSING_SYMBOLS.with(|m| m.borrow_mut().insert(name.to_owned())) {
        eprintln!("SF Symbol {name:?} not found on this system");
    }
    img
}

/// A glyph at `points`, built once and then served from a cache: a vector
/// mark (`dyn_style::mark`: the Phosphor UI icon an SF Symbol name maps to,
/// an AI tool's brand mark, a dev tool's logo) or else a semibold SF Symbol.
pub(crate) fn symbol(name: &str, points: CGFloat) -> Option<Retained<NSImage>> {
    if let Some(mark) = dyn_style::mark::Mark::resolve(name) {
        return Some(cached_mark(mark, points));
    }
    let weight = unsafe { NSFontWeightSemibold };
    let key = (name.to_owned(), points.to_bits(), weight.to_bits());
    SYMBOLS.with(|cache| {
        cache
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| {
                let img = found(name, NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None))?;
                let cfg = NSImageSymbolConfiguration::configurationWithPointSize_weight(points, weight);
                img.imageWithSymbolConfiguration(&cfg)
            })
            .clone()
    })
}

thread_local! {
    /// Addresses of the drawn mark images (cached for the process, so the
    /// addresses stay theirs): SF Symbol effects do nothing on them
    /// (`fx::symbol_effect` runs its Core Animation stand-in instead).
    static DRAWN: RefCell<std::collections::HashSet<usize>> = RefCell::new(std::collections::HashSet::new());
}

/// Is `img` a drawn mark (not an SF Symbol)?
pub(crate) fn is_drawn(img: &NSImage) -> bool {
    DRAWN.with(|d| d.borrow().contains(&(img as *const NSImage as usize)))
}

/// Mark `img` (kept alive by its owner's cache) as drawn: no native SF
/// Symbol effects on it (an app icon).
pub(crate) fn mark_drawn(img: &NSImage) {
    DRAWN.with(|d| d.borrow_mut().insert(img as *const NSImage as usize));
}

/// `mark` at `points`, built once per (mark, size, Increase Contrast).
fn cached_mark(mark: dyn_style::mark::Mark, points: CGFloat) -> Retained<NSImage> {
    let hc = crate::accessibility::increase_contrast();
    let key = (format!("{}@{hc}", mark.key()), points.to_bits(), 0);
    SYMBOLS.with(|cache| {
        let img = cache.borrow_mut().entry(key).or_insert_with(|| Some(mark_image(mark, points, hc))).clone().expect("drawn mark");
        DRAWN.with(|d| d.borrow_mut().insert(&*img as *const NSImage as usize));
        img
    })
}

/// A vector mark (`dyn_style::mark`) as an image `mark.side(points)` square,
/// drawn at the backing scale wherever it lands (crisp on Retina and at any
/// island Size). A UI icon is a template image (it takes the view's tint, as
/// an SF Symbol does); a brand mark or logo is drawn in its own colour, and
/// under Increase Contrast becomes a template too (monochrome).
fn mark_image(mark: dyn_style::mark::Mark, points: CGFloat, high_contrast: bool) -> Retained<NSImage> {
    use dyn_style::brand::Seg;
    use objc2_app_kit::NSBezierPath;
    let segs = mark.segments();
    let view_box = mark.view_box();
    let own = mark.color(high_contrast).filter(|_| !high_contrast);
    let (r, g, b) = own.unwrap_or((0.0, 0.0, 0.0));
    let side = mark.side(points);
    let draw = block2::RcBlock::new(move |rect: NSRect| -> objc2::runtime::Bool {
        let k = rect.size.height / view_box;
        let p = |x: f64, y: f64| NSPoint::new(rect.origin.x + x * k, rect.origin.y + y * k);
        let path = NSBezierPath::bezierPath();
        let mut cur = NSPoint::ZERO;
        for s in &segs {
            match *s {
                Seg::Move(x, y) => {
                    cur = p(x, y);
                    path.moveToPoint(cur);
                }
                Seg::Line(x, y) => {
                    cur = p(x, y);
                    path.lineToPoint(cur);
                }
                Seg::Cubic(a, b2, c, d, e, f) => {
                    cur = p(e, f);
                    path.curveToPoint_controlPoint1_controlPoint2(cur, p(a, b2), p(c, d));
                }
                Seg::Quad(qx, qy, e, f) => {
                    // Quadratic → cubic: controls two thirds of the way to the control point.
                    let (q, end) = (p(qx, qy), p(e, f));
                    let c1 = NSPoint::new(cur.x + 2.0 / 3.0 * (q.x - cur.x), cur.y + 2.0 / 3.0 * (q.y - cur.y));
                    let c2 = NSPoint::new(end.x + 2.0 / 3.0 * (q.x - end.x), end.y + 2.0 / 3.0 * (q.y - end.y));
                    path.curveToPoint_controlPoint1_controlPoint2(end, c1, c2);
                    cur = end;
                }
                Seg::Close => path.closePath(),
            }
        }
        if mark.even_odd() {
            path.setWindingRule(objc2_app_kit::NSWindingRule::EvenOdd);
        }
        color(r, g, b, 1.0).setFill();
        path.fill();
        objc2::runtime::Bool::YES
    });
    let img = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(side, side), true, &draw);
    img.setTemplate(own.is_none());
    img
}

/// A glyph at `points` drawn with `variableValue` (0..=1): the Phosphor
/// stand-in for the level (`Mark::resolve_level`), or a semibold SF Symbol
/// whose variable layers (speaker waves, …) fill up to the value. Cached
/// with the symbols, keyed by the value in whole percent (at most 101 per
/// symbol).
fn variable_symbol(name: &str, points: CGFloat, value: f64) -> Option<Retained<NSImage>> {
    if let Some(mark) = dyn_style::mark::Mark::resolve_level(name, value) {
        return Some(cached_mark(mark, points));
    }
    let pct = (value.clamp(0.0, 1.0) * 100.0).round();
    let weight = unsafe { NSFontWeightSemibold };
    let key = (format!("{name}@{pct}"), points.to_bits(), weight.to_bits());
    SYMBOLS.with(|cache| {
        cache
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| {
                let img = found(
                    name,
                    NSImage::imageWithSystemSymbolName_variableValue_accessibilityDescription(&NSString::from_str(name), pct / 100.0, None),
                )?;
                let cfg = NSImageSymbolConfiguration::configurationWithPointSize_weight(points, weight);
                // SF Symbols 7 Variable Draw (macOS 26+): the value draws the
                // variable layers' length, instead of switching them on/off.
                let cfg = if crate::fx::variable_draw() {
                    cfg.configurationByApplyingConfiguration(&NSImageSymbolConfiguration::configurationWithVariableValueMode(
                        objc2_app_kit::NSImageSymbolVariableValueMode::Draw,
                    ))
                } else {
                    cfg
                };
                img.imageWithSymbolConfiguration(&cfg)
            })
            .clone()
    })
}

thread_local! {
    /// The last button press: (media time it began, the ask card's request then).
    static LAST_PRESS: Cell<(f64, u64)> = const { Cell::new((f64::NEG_INFINITY, 0)) };
}

define_class!(
    /// Borderless symbol button with press feedback (`motion::press`).
    #[unsafe(super(NSButton, objc2_app_kit::NSControl, NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    struct PressButton;

    unsafe impl NSObjectProtocol for PressButton {}

    impl PressButton {
        /// AppKit tracks the click inside `super`'s `mouseDown:` (it returns on
        /// mouse-up, after firing the action), so down / up bracket it.
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            // When this press began and on which ask card (`answer_ask` arms on it).
            let ask = with(|i| i.ask_ref().map(|a| a.ask_id)).flatten().unwrap_or(0);
            LAST_PRESS.with(|p| p.set((objc2_quartz_core::CACurrentMediaTime(), ask)));
            let at = self.convertPoint_fromView(e.locationInWindow(), None);
            self.pressed(true, Some(at));
            unsafe {
                let _: () = msg_send![super(self), mouseDown: e];
            }
            self.pressed(false, None);
        }
    }
);

impl PressButton {
    fn pressed(&self, down: bool, pointer: Option<NSPoint>) {
        let Some(l) = self.layer() else { return };
        motion::press(&l, down);
        crate::fx::glyph_press(self, down, pointer);
        if down {
            // The tracking loop runs before this transaction would commit.
            objc2_quartz_core::CATransaction::flush();
        }
    }
}

fn symbol_button(_mtm: MainThreadMarker, name: &str, points: CGFloat, target: &HostView, action: Sel) -> Retained<NSButton> {
    let img = symbol(name, points).expect("SF Symbol");
    let b = press_button(&img, target, action);
    b.setContentTintColor(Some(&ramp(Label::Primary)));
    b
}

/// Borderless text button with press feedback: the nudge's readout, in the
/// mono times style.
fn title_button(title: &str, target: &HostView, action: Sel) -> Retained<NSButton> {
    let b: Retained<PressButton> = unsafe {
        msg_send![<PressButton as objc2::ClassType>::class(), buttonWithTitle: &*NSString::from_str(title), target: target, action: action]
    };
    let b: Retained<NSButton> = Retained::into_super(b);
    b.setBordered(false);
    let size = tokens::style(TextRole::Times).size;
    b.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(size, unsafe { NSFontWeightMedium })));
    b.setContentTintColor(Some(&ramp(Label::Secondary)));
    b
}

/// Borderless image button with press feedback (scale 0.92, spring back),
/// shared with the widgets (timer controls).
pub(crate) fn press_button(img: &NSImage, target: &NSView, action: Sel) -> Retained<NSButton> {
    let b: Retained<PressButton> =
        unsafe { msg_send![<PressButton as objc2::ClassType>::class(), buttonWithImage: img, target: target, action: action] };
    let b: Retained<NSButton> = Retained::into_super(b);
    b.setBordered(false);
    b
}

// ---------------------------------------------------------------- rim (Rex-style)

/// Gradient edge light + a glint that sweeps along the rim.
struct Rim {
    container: Retained<CALayer>,
    edge: Retained<CAGradientLayer>,
    mask: Retained<CALayer>,
    glint: Retained<CAGradientLayer>,
    /// Increase Contrast hairline (`look::HC`): a solid border on the shape,
    /// independent of the rim-light setting; hidden otherwise.
    stroke: Retained<CALayer>,
    /// Edge light colour now (sRGB), see [`dyn_style::look::rim_color`].
    color: Cell<(f64, f64, f64)>,
    /// The rim-intensity setting, and the size gain on it (`look::rim_for`:
    /// bigger glass, a brighter edge); the edge shows their product.
    base: Cell<f32>,
    gain: Cell<f32>,
    /// Pointer-following specular (`look::SPECULAR`): a radial spot on the
    /// top edge, seen through the rim's hairline mask.
    spot: Retained<CAGradientLayer>,
    /// The spot's parent: the rim's size, springing with it, with flipped
    /// geometry so y = 0 is its top edge — the spot rides the edge while the
    /// shape springs instead of waiting at the target height.
    spot_top: Retained<CALayer>,
    /// When the spot last moved (`CACurrentMediaTime`), for the throttle.
    spot_at: Cell<Option<f64>>,
}

impl Rim {
    fn new() -> Self {
        let container = CALayer::new();
        container.setZPosition(100.0);

        // Edge light: bright top edge, fading down the sides, faint bottom lip.
        let edge = CAGradientLayer::new();
        edge.setAutoresizingMask(objc2_quartz_core::CAAutoresizingMask::LayerWidthSizable | objc2_quartz_core::CAAutoresizingMask::LayerHeightSizable);
        // `RIM.stops` run top → bottom; AppKit layers are not flipped, so reverse them.
        let white = dyn_style::look::rim_color(None, false);
        set_gradient_colors(&edge, &rim_stops(white));
        let locations: Vec<_> = RIM.stops.iter().rev().map(|&(pos, _)| NSNumber::new_f64(1.0 - pos)).collect();
        edge.setLocations(Some(&NSArray::from_retained_slice(&locations)));
        // AppKit layers are not flipped: y=0 is bottom, so start at bottom, end at top.
        edge.setStartPoint(CGPoint::new(0.5, 0.0));
        edge.setEndPoint(CGPoint::new(0.5, 1.0));
        container.addSublayer(&edge);

        // Glint: a soft diagonal band of light that travels along the top edge.
        let glint = CAGradientLayer::new();
        set_gradient_colors(&glint, &[
            color(1.0, 1.0, 1.0, 0.0),
            color(1.0, 1.0, 1.0, GLINT.peak * 0.45),
            color(1.0, 1.0, 1.0, GLINT.peak),
            color(1.0, 1.0, 1.0, GLINT.peak * 0.45),
            color(1.0, 1.0, 1.0, 0.0),
        ]);
        glint.setOpacity(0.0);
        container.addSublayer(&glint);

        // Mask = hairline border of the island shape → only the rim is visible.
        let mask = CALayer::new();
        mask.setBorderWidth(RIM.width);
        mask.setBorderColor(Some(&objc2_core_graphics::CGColor::new_generic_gray(0.0, 1.0)));
        mask.setCornerCurve(unsafe { kCACornerCurveContinuous });
        unsafe { container.setMask(Some(&mask)) };

        let stroke = CALayer::new();
        stroke.setZPosition(101.0);
        stroke.setCornerCurve(unsafe { kCACornerCurveContinuous });
        stroke.setBorderWidth(dyn_style::look::HC.stroke_width);
        stroke.setBorderColor(Some(&color(1.0, 1.0, 1.0, dyn_style::look::HC.stroke_alpha).CGColor()));
        stroke.setOpacity(0.0);

        let spot = CAGradientLayer::new();
        unsafe { spot.setType(objc2_quartz_core::kCAGradientLayerRadial) };
        let spec = dyn_style::look::SPECULAR;
        set_gradient_colors(&spot, &spec.falloff.map(|(_, share)| color(1.0, 1.0, 1.0, spec.alpha * share)));
        let locations: Vec<_> = spec.falloff.iter().map(|&(pos, _)| NSNumber::new_f64(pos)).collect();
        spot.setLocations(Some(&NSArray::from_retained_slice(&locations)));
        spot.setStartPoint(CGPoint::new(0.5, 0.5));
        spot.setEndPoint(CGPoint::new(1.0, 1.0));
        spot.setOpacity(0.0);
        let spot_top = CALayer::new();
        spot_top.setGeometryFlipped(true);
        spot_top.addSublayer(&spot);
        container.addSublayer(&spot_top);

        Rim {
            container,
            edge,
            mask,
            glint,
            stroke,
            color: Cell::new(white),
            base: Cell::new(0.0),
            gain: Cell::new(1.0),
            spot,
            spot_top,
            spot_at: Cell::new(None),
        }
    }

    /// Layers that spring with the body (see [`Island::apply`]).
    fn layers(&self) -> [&CALayer; 5] {
        [&self.container, &self.edge, &self.mask, &self.stroke, &self.spot_top]
    }

    /// Increase Contrast switched: edge light stops at `HC.rim` strength
    /// (see [`rim_stops`]), at once.
    fn restyle(&self) {
        motion::no_actions(|| set_gradient_colors(&self.edge, &rim_stops(self.color.get())));
    }

    /// The Increase Contrast hairline on (not over the notch-black island).
    fn set_stroke(&self, on: bool) {
        let to = if on { 1.0 } else { 0.0 };
        if (self.stroke.opacity() - to).abs() > 1e-3 {
            motion::fade(&self.stroke, to, timing::RIM_FADE, 0.0);
        }
    }

    /// Model geometry for the island `bounds`; the caller springs it.
    fn set_geometry(&self, bounds: CGRect, radius: CGFloat, corners: CACornerMask) {
        let local = CGRect::new(CGPoint::ZERO, bounds.size);
        self.container.setFrame(bounds);
        self.edge.setFrame(local);
        self.spot_top.setFrame(local);
        self.mask.setFrame(local);
        self.mask.setCornerRadius(radius);
        self.mask.setMaskedCorners(corners);
        self.stroke.setFrame(bounds);
        self.stroke.setCornerRadius(radius);
        self.stroke.setMaskedCorners(corners);
    }

    /// Brightness of the edge light (0..1), faded over `RIM_FADE`.
    fn set_intensity(&self, v: f32) {
        self.base.set(v.clamp(0.0, 1.0));
        let v = self.level();
        if (self.edge.opacity() - v).abs() > 1e-3 {
            motion::fade(&self.edge, v, timing::RIM_FADE, 0.0);
        }
    }

    fn level(&self) -> f32 {
        (self.base.get() * self.gain.get()).clamp(0.0, 1.0)
    }

    /// The size gain on the edge light (`look::rim_for`), on the shape's
    /// spring so the rim thickens as the glass grows (a fade when the shape
    /// does not spring).
    fn set_gain(&self, gain: f32, spring: Spring, fades: bool) {
        if (self.gain.replace(gain) - gain).abs() < 1e-3 {
            return;
        }
        let to = self.level();
        let from = unsafe { self.edge.presentationLayer() }.map_or(self.edge.opacity(), |p| p.opacity());
        if fades || spring.duration < 0.01 {
            motion::fade(&self.edge, to, timing::RIM_FADE, 0.0);
            return;
        }
        self.edge.removeAnimationForKey(&NSString::from_str("fade"));
        motion::no_actions(|| self.edge.setOpacity(to));
        motion::spring_key(&self.edge, spring, 0.0, 0.0, "opacity", "rimGain", f64::from(from), f64::from(to));
    }

    /// The pointer is at `x` (island coordinates) over an island of `size`:
    /// the specular spot slides there on the interactive spring, at most
    /// `SPECULAR.max_hz` times a second, fading in on its first move.
    fn spot_move(&self, x: CGFloat, size: CGSize, spring: Spring) {
        let spec = dyn_style::look::SPECULAR;
        let now = objc2_quartz_core::CACurrentMediaTime();
        if !spec.due(self.spot_at.get(), now) {
            return;
        }
        let first = self.spot_at.replace(Some(now)).is_none();
        let r = CGFloat::from(spec.radius(size.width as f32));
        let to = CGFloat::from(spec.spot_x(x as f32, size.width as f32));
        let from = unsafe { self.spot.presentationLayer() }.map_or(self.spot.position().x, |p| p.position().x);
        motion::no_actions(|| {
            self.spot.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(2.0 * r, 2.0 * r)));
            // In `spot_top` (flipped): y = 0 is the top edge wherever the
            // spring has it now.
            self.spot.setPosition(CGPoint::new(to, 0.0));
        });
        if first {
            motion::fade(&self.spot, 1.0, timing::RIM_FADE, 0.0);
        } else {
            motion::spring_key(&self.spot, spring, 0.0, 0.0, "position.x", "spot", from, to);
        }
    }

    /// The pointer left (or the shape changed): the spot fades out.
    fn spot_leave(&self) {
        if self.spot_at.take().is_some() {
            motion::fade(&self.spot, 0.0, timing::RIM_FADE, 0.0);
        }
    }

    /// Tint the edge light `rgb`, cross-fading the colours over `RIM_FADE`.
    fn set_color(&self, rgb: (f64, f64, f64)) {
        if self.color.replace(rgb) == rgb {
            return;
        }
        let from = unsafe { self.edge.presentationLayer() }
            .and_then(|p| p.downcast::<CAGradientLayer>().ok())
            .and_then(|p| p.colors())
            .or_else(|| self.edge.colors());
        motion::no_actions(|| set_gradient_colors(&self.edge, &rim_stops(rgb)));
        let Some(from) = from else { return };
        let anim = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("colors")));
        unsafe {
            anim.setFromValue(Some(&from));
            anim.setToValue(self.edge.colors().as_deref().map(|c| &***c));
            anim.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseInEaseOut)));
        }
        anim.setDuration(motion::secs(timing::RIM_FADE));
        self.edge.addAnimation_forKey(&anim, Some(&NSString::from_str("tint")));
    }

    fn set_visible(&self, on: bool) {
        motion::fade(&self.container, if on { 1.0 } else { 0.0 }, timing::RIM_FADE, if on { timing::RIM_FADE_DELAY } else { 0.0 });
    }

    /// Sweep the glint once along the top edge of an island of `bounds` with
    /// corner `radius`: a band tilted by `GLINT.tilt` over the top `radius`
    /// points only (see [`glint_frame`]), so the rim mask leaves just the top
    /// edge and its corners lit, as on Windows.
    fn sweep(&self, bounds: CGRect, radius: CGFloat) {
        let (frame, band) = glint_frame(bounds.size, radius);
        let (w, r) = (frame.size.width, frame.size.height);
        let (start, end) = glint_points(w, r, band, GLINT.tilt);
        motion::no_actions(|| {
            self.glint.setFrame(frame);
            self.glint.setStartPoint(start);
            self.glint.setEndPoint(end);
        });
        let begin = objc2_quartz_core::CACurrentMediaTime() + motion::secs(GLINT.delay);
        let anim = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("position.x")));
        unsafe {
            anim.setFromValue(Some(&NSNumber::new_f64(-w / 2.0)));
            anim.setToValue(Some(&NSNumber::new_f64(bounds.size.width + w / 2.0)));
            anim.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseInEaseOut)));
            anim.setFillMode(objc2_quartz_core::kCAFillModeBoth);
        }
        anim.setDuration(motion::secs(GLINT.duration));
        anim.setBeginTime(begin);
        self.glint.addAnimation_forKey(&anim, Some(&NSString::from_str("sweep")));

        let kf = objc2_quartz_core::CAKeyframeAnimation::animationWithKeyPath(Some(&NSString::from_str("opacity")));
        let num = |v: f64| Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_f64(v))));
        unsafe {
            kf.setValues(Some(&NSArray::from_retained_slice(&[num(0.0), num(1.0), num(0.0)])));
        }
        kf.setDuration(motion::secs(GLINT.duration));
        kf.setBeginTime(begin);
        self.glint.addAnimation_forKey(&kf, Some(&NSString::from_str("sweepFade")));
    }

    /// Reduce Motion: stop a sweep in flight.
    fn stop_sweep(&self) {
        for k in ["sweep", "sweepFade"] {
            self.glint.removeAnimationForKey(&NSString::from_str(k));
        }
    }
}

/// Edge light gradient colours (bottom → top, see `Rim::new`) in `rgb`;
/// stronger (`HC.rim`) under Increase Contrast.
fn rim_stops((r, g, b): (f64, f64, f64)) -> Vec<Retained<NSColor>> {
    let high = crate::accessibility::increase_contrast();
    RIM.stops.iter().rev().map(|&(_, alpha)| color(r, g, b, rim_alpha(alpha, high))).collect()
}

/// A rim stop alpha for the contrast setting.
fn rim_alpha(alpha: f64, high_contrast: bool) -> f64 {
    if high_contrast { dyn_style::look::HC.rim(alpha) } else { alpha }
}

/// `startPoint` / `endPoint` (unit coordinates) for a glint layer `w` × `h`
/// points whose bands lean `tilt` radians off vertical (top towards +x, y up)
/// and whose gradient runs 0 → 1 over `band` points measured horizontally.
/// Glint layer frame (parked just left of the island) and band width for an
/// island of `size` with corner `radius`: the top `radius.min(h / 2)` points
/// (never thinner than the hairline), wide enough for the tilted band. AppKit
/// layers are not flipped, so the top edge is at `y = h`.
fn glint_frame(size: CGSize, radius: CGFloat) -> (CGRect, CGFloat) {
    let r = radius.min(size.height / 2.0).max(2.0 * RIM.width);
    let band = (size.width * GLINT.band_ratio).max(GLINT.band_min);
    let w = band + r * GLINT.tilt.tan();
    (CGRect::new(CGPoint::new(-w, size.height - r), CGSize::new(w, r)), band)
}

fn glint_points(w: CGFloat, h: CGFloat, band: CGFloat, tilt: f64) -> (CGPoint, CGPoint) {
    let (sin, cos) = tilt.sin_cos();
    // Isolines of a gradient (du, dv) in unit space have the point-space
    // normal (du / w, dv / h); make it (cos, −sin)·k, scaled so the value
    // changes by 1 over `band` points along x.
    let k = band * cos / (w * w * cos * cos + h * h * sin * sin);
    let (du, dv) = (k * w * cos, -k * h * sin);
    (CGPoint::new(0.5 - du / 2.0, 0.5 - dv / 2.0), CGPoint::new(0.5 + du / 2.0, 0.5 + dv / 2.0))
}

fn set_gradient_colors(layer: &CAGradientLayer, colors: &[Retained<NSColor>]) {
    let cg: Vec<Retained<AnyObject>> = colors
        .iter()
        .map(|c| unsafe { Retained::cast_unchecked::<AnyObject>(c.CGColor()) })
        .collect();
    let arr = NSArray::from_retained_slice(&cg);
    unsafe { layer.setColors(Some(&arr)) };
}

// ---------------------------------------------------------------- tab track (Rex)

/// The recessed track behind the four tabs (`layout::tab_track`) and its
/// three 1 px dividers (shown between unselected tabs only).
fn build_tab_track(mtm: MainThreadMarker, tabs: usize) -> (Retained<NSView>, Vec<Retained<CALayer>>) {
    use tok_layout::tab_track as tt;
    let rect = tt::rect(tabs);
    let track = layer_view(mtm, flip(rect, TAB_ROW));
    let l = layer(&track);
    l.setBackgroundColor(Some(&color(1.0, 1.0, 1.0, tt::FILL_WHITE).CGColor()));
    l.setCornerRadius(CGFloat::from(tt::RADIUS));
    l.setCornerCurve(unsafe { kCACornerCurveContinuous });
    crate::accessibility::set_decorative(&track);
    let h = CGFloat::from(tt::H * tt::DIVIDER_H);
    let dividers = (0..tabs - 1)
        .map(|i| {
            let (a, b) = (tt::capsule(i), tt::capsule(i + 1));
            let x = CGFloat::from((a.right() + b.x) / 2.0 - rect.x);
            let d = CALayer::new();
            // A device pixel on Retina (Rex's 1 px), half a point.
            d.setFrame(CGRect::new(CGPoint::new(x - 0.25, (CGFloat::from(tt::H) - h) / 2.0), CGSize::new(0.5, h)));
            d.setBackgroundColor(Some(&color(1.0, 1.0, 1.0, tt::DIVIDER_WHITE).CGColor()));
            l.addSublayer(&d);
            d
        })
        .collect();
    (track, dividers)
}

/// Style the selected tab's capsule as Rex's raised one: the lighter fill,
/// a 1 px highlight on its top edge, a soft short shadow onto the track
/// (with a path: no offscreen pass). Fill and shadow are on a plain
/// sublayer: AppKit manages a backing layer's shadow properties and may
/// reset them (see `layout_shadow`); the capsule's size never changes.
fn raise_capsule(capsule: &NSView) {
    use tok_layout::tab_track as tt;
    let l = layer(capsule);
    let r = CGFloat::from(tt::capsule_radius());
    let size = CGSize::new(CGFloat::from(tok_layout::TAB_CAPSULE.0), CGFloat::from(tok_layout::TAB_CAPSULE.1));
    let bounds = CGRect::new(CGPoint::ZERO, size);
    let plate = CALayer::new();
    plate.setFrame(bounds);
    plate.setBackgroundColor(Some(&color(1.0, 1.0, 1.0, tt::CAPSULE_WHITE).CGColor()));
    plate.setCornerRadius(r);
    plate.setCornerCurve(unsafe { kCACornerCurveContinuous });
    let s = tt::CAPSULE_SHADOW;
    plate.setShadowColor(Some(&objc2_core_graphics::CGColor::new_generic_gray(0.0, 1.0)));
    plate.setShadowOpacity(s.opacity as f32);
    plate.setShadowRadius(s.radius);
    plate.setShadowOffset(CGSize::new(0.0, -s.offset_y));
    let path = unsafe { objc2_core_graphics::CGPath::with_rounded_rect(bounds, r, r, std::ptr::null()) };
    plate.setShadowPath(Some(&path));
    l.addSublayer(&plate);
    // Top highlight: a top-bright gradient seen only through a hairline
    // border of the capsule's shape (as the island's rim).
    let edge = CAGradientLayer::new();
    edge.setFrame(bounds);
    set_gradient_colors(&edge, &[color(1.0, 1.0, 1.0, 0.0), color(1.0, 1.0, 1.0, 0.0), color(1.0, 1.0, 1.0, tt::CAPSULE_RIM_TOP)]);
    let locations: Vec<_> = [0.0, 0.5, 1.0].iter().map(|&v| NSNumber::new_f64(v)).collect();
    edge.setLocations(Some(&NSArray::from_retained_slice(&locations)));
    // Not flipped: y = 0 is the bottom, so the bright end is at the top.
    edge.setStartPoint(CGPoint::new(0.5, 0.0));
    edge.setEndPoint(CGPoint::new(0.5, 1.0));
    let mask = CALayer::new();
    mask.setFrame(bounds);
    mask.setCornerRadius(r);
    mask.setCornerCurve(unsafe { kCACornerCurveContinuous });
    mask.setBorderWidth(RIM.width);
    mask.setBorderColor(Some(&objc2_core_graphics::CGColor::new_generic_gray(0.0, 1.0)));
    unsafe { edge.setMask(Some(&mask)) };
    l.addSublayer(&edge);
}

// ---------------------------------------------------------------- alert card

/// The alert card's content (`dyn_style::alert::rects`): a concentric tile
/// with the status glyph, a title and a subtitle.
fn build_alert_view(mtm: MainThreadMarker, host: &HostView) -> AlertView {
    let r = dyn_style::alert::rects();
    let h = CGFloat::from(dyn_style::alert::SIZE.1);
    let root = layer_view(mtm, NSRect::ZERO);
    let tile = layer_view(mtm, flip(r.tile, h));
    {
        let l = layer(&tile);
        l.setCornerRadius(CGFloat::from(r.tile_radius));
        l.setCornerCurve(unsafe { kCACornerCurveContinuous });
        l.setBackgroundColor(Some(&ramp(Label::Quaternary).CGColor()));
    }
    let pt = CGFloat::from(dyn_style::alert::GLYPH_PT);
    let icon = NSImageView::imageViewWithImage(&symbol("checkmark.circle.fill", pt).expect("SF Symbol"), mtm);
    icon.setWantsLayer(true);
    icon.setImageScaling(NSImageScaling::ScaleNone);
    icon.setFrame(NSRect::new(NSPoint::ZERO, tile.frame().size));
    tile.addSubview(&icon);
    let title = role_label(mtm, TextRole::Title);
    title.setFrame(flip(r.title, h));
    let subtitle = role_label(mtm, TextRole::Artist);
    subtitle.setFrame(flip(r.subtitle, h));
    root.addSubview(&tile);
    root.addSubview(&title);
    root.addSubview(&subtitle);
    for v in [&*tile as &NSView, &icon, &title, &subtitle] {
        crate::accessibility::set_decorative(v);
    }
    // The meeting card's buttons: a filled capsule ("Join") and a × disc.
    let primary: Retained<NSButton> = unsafe {
        let b: Retained<PressButton> =
            msg_send![<PressButton as objc2::ClassType>::class(), buttonWithTitle: &*NSString::from_str(""), target: host, action: sel!(actionCardPrimary:)];
        Retained::into_super(b)
    };
    primary.setBordered(false);
    primary.setWantsLayer(true);
    primary.setFont(Some(&NSFont::systemFontOfSize_weight(CGFloat::from(dyn_style::calendar::JOIN_PT), unsafe { NSFontWeightSemibold })));
    primary.setContentTintColor(Some(&ramp(Label::Primary)));
    primary.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
    // The glyph sits beside its label, the pair centred in the capsule (it
    // was pinned to the capsule's leading edge, the label centred alone).
    primary.setImageHugsTitle(true);
    {
        let l = layer(&primary);
        let (r, g, b) = dyn_style::look::SYSTEM_GREEN;
        l.setBackgroundColor(Some(&color(r, g, b, 0.9).CGColor()));
        l.setCornerRadius(CGFloat::from(crate::polish::ACTION_H) / 2.0);
        l.setCornerCurve(unsafe { kCACornerCurveContinuous });
    }
    // The ×: a dark disc with a hairline (it sits over the tile's corner),
    // shown while the pointer is over the card.
    let close = symbol_button(mtm, "xmark", 9.0, host, sel!(actionCardClose:));
    close.setWantsLayer(true);
    {
        let l = layer(&close);
        l.setBackgroundColor(Some(&color(0.18, 0.18, 0.2, 0.96).CGColor()));
        l.setCornerRadius(CGFloat::from(crate::polish::CLOSE_SIDE) / 2.0);
        l.setBorderWidth(0.5);
        l.setBorderColor(Some(&color(1.0, 1.0, 1.0, 0.22).CGColor()));
        l.setOpacity(0.0);
    }
    for b in [&primary, &close] {
        b.setHidden(true);
        root.addSubview(b);
    }
    // The ask card's command block: a subtle inset fill behind the rows.
    let code = layer_view(mtm, NSRect::ZERO);
    {
        let l = layer(&code);
        l.setBackgroundColor(Some(&color(1.0, 1.0, 1.0, dyn_style::agent::CODE_FILL).CGColor()));
        l.setCornerRadius(CGFloat::from(dyn_style::agent::CODE_RADIUS));
        l.setCornerCurve(unsafe { kCACornerCurveContinuous });
    }
    code.setHidden(true);
    crate::accessibility::set_decorative(&code);
    root.addSubview(&code);
    let command = role_label(mtm, TextRole::Artist);
    command.setFont(Some(&NSFont::monospacedSystemFontOfSize_weight(CGFloat::from(dyn_style::agent::COMMAND_PT), unsafe { NSFontWeightRegular })));
    command.setMaximumNumberOfLines(dyn_style::agent::MAX_ROWS as isize);
    // Rows are pre-wrapped by display width; character wrapping shows any
    // overflow as an extra line, which the render then counts.
    command.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByCharWrapping);
    command.setUsesSingleLineMode(false);
    // The footnote: smaller, tertiary, wrapping to a second line rather
    // than cutting the rule.
    let caption = label(mtm, CGFloat::from(dyn_style::agent::FOOTNOTE_PT), unsafe { NSFontWeightRegular }, Label::Tertiary.alpha());
    caption.setTextColor(Some(&ramp(Label::Tertiary)));
    caption.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByWordWrapping);
    caption.setUsesSingleLineMode(false);
    caption.setMaximumNumberOfLines(2);
    let caption_icon = NSImageView::imageViewWithImage(
        &symbol(dyn_style::agent::FOOTNOTE_SYMBOL, CGFloat::from(dyn_style::agent::FOOTNOTE_SYMBOL_PT)).expect("SF Symbol"),
        mtm,
    );
    caption_icon.setImageScaling(NSImageScaling::ScaleNone);
    caption_icon.setContentTintColor(Some(&ramp(Label::Tertiary)));
    caption_icon.setHidden(true);
    crate::accessibility::set_decorative(&caption_icon);
    root.addSubview(&caption_icon);
    for t in [&command, &caption] {
        t.setHidden(true);
        crate::accessibility::set_decorative(t);
        root.addSubview(t);
    }
    let allow = ask_button(host, sel!(actionAgentAllow:), dyn_style::agent::AskButton::Allow.style());
    let deny = ask_button(host, sel!(actionAgentDeny:), dyn_style::agent::AskButton::Deny.style());
    let always = ask_button(host, sel!(actionAgentAlways:), dyn_style::agent::AskButton::Always.style());
    for b in [&allow, &deny, &always] {
        b.setHidden(true);
        root.addSubview(b);
    }
    // The compact command card (`dyn_style::dev::layout`): Rex's monospaced
    // command, the duration in tabular figures, the jump hint.
    // The program's name in the UI font, semibold (Rex: mono only for output).
    let cmd_title = label(mtm, CGFloat::from(dyn_style::dev::layout::TITLE_PT), unsafe { NSFontWeightSemibold }, 1.0);
    cmd_title.setTextColor(Some(&ramp(Label::Primary)));
    // Keeps the program and the end of a long name.
    cmd_title.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
    let cmd_trailing = mono_label(mtm, CGFloat::from(dyn_style::dev::layout::TRAILING_PT), 1.0);
    cmd_trailing.setTextColor(Some(&ramp(Label::Secondary)));
    cmd_trailing.setAlignment(objc2_app_kit::NSTextAlignment::Right);
    let hint_img = symbol(dyn_style::dev::FOCUS_HINT_ICON, CGFloat::from(dyn_style::dev::layout::HINT_PT));
    let cmd_hint = match hint_img {
        Some(img) => NSImageView::imageViewWithImage(&img, mtm),
        None => NSImageView::new(mtm),
    };
    cmd_hint.setImageScaling(NSImageScaling::ScaleNone);
    cmd_hint.setContentTintColor(Some(&ramp(Label::Tertiary)));
    // Program output (a running command's last line, a failure's first
    // error): the monospaced face, secondary, cut at the end.
    let cmd_line = label(mtm, CGFloat::from(dyn_style::dev::layout::MONO_LINE_PT), unsafe { NSFontWeightRegular }, 1.0);
    cmd_line.setFont(Some(&NSFont::monospacedSystemFontOfSize_weight(CGFloat::from(dyn_style::dev::layout::MONO_LINE_PT), unsafe { NSFontWeightRegular })));
    cmd_line.setTextColor(Some(&ramp(Label::Secondary)));
    // The progress bar: a quiet track, a neutral fill (working takes no colour).
    let cmd_bar = NSView::new(mtm);
    let cmd_fill = NSView::new(mtm);
    for (v, alpha) in [(&cmd_bar, dyn_style::dev::layout::BAR_TRACK_ALPHA), (&cmd_fill, dyn_style::dev::layout::BAR_FILL_ALPHA)] {
        v.setWantsLayer(true);
        let l = layer(v);
        l.setBackgroundColor(Some(&color(1.0, 1.0, 1.0, alpha).CGColor()));
        l.setCornerRadius(CGFloat::from(dyn_style::dev::layout::BAR_H) / 2.0);
    }
    cmd_bar.addSubview(&cmd_fill);
    for v in [&*cmd_title as &NSView, &cmd_trailing, &cmd_hint, &cmd_line, &cmd_bar] {
        v.setHidden(true);
        crate::accessibility::set_decorative(v);
        root.addSubview(v);
    }
    // The logo's status badge: drawn over the tile's corner, ringed by the
    // card's surface so it reads apart from the logo.
    let badge = NSImageView::new(mtm);
    badge.setWantsLayer(true);
    badge.setImageScaling(NSImageScaling::ScaleNone);
    {
        let l = layer(&badge);
        let (r, g, b) = dyn_style::logo::SURFACE;
        l.setBackgroundColor(Some(&color(r, g, b, 1.0).CGColor()));
        l.setCornerRadius(CGFloat::from(dyn_style::logo::BADGE) / 2.0);
    }
    badge.setHidden(true);
    crate::accessibility::set_decorative(&badge);
    root.addSubview(&badge);
    // A Rex card's Later / Mute (hidden on other cards).
    let stacked = [
        ask_button(host, sel!(actionCardStack0:), dyn_style::agent::ButtonStyle::Secondary),
        ask_button(host, sel!(actionCardStack1:), dyn_style::agent::ButtonStyle::Secondary),
    ];
    for b in &stacked {
        b.setHidden(true);
        root.addSubview(b);
    }
    // The plain card's trailing value (hidden on other cards).
    let trailing = mono_label(mtm, 15.0, 1.0);
    trailing.setTextColor(Some(&ramp(Label::Secondary)));
    trailing.setAlignment(objc2_app_kit::NSTextAlignment::Right);
    trailing.setHidden(true);
    crate::accessibility::set_decorative(&trailing);
    root.addSubview(&trailing);
    root.setAccessibilityElement(true);
    root.setAccessibilityRole(Some(unsafe { objc2_app_kit::NSAccessibilityGroupRole }));
    layer(&root).setOpacity(0.0);
    root.setHidden(true);
    AlertView {
        root,
        tile,
        icon,
        title,
        subtitle,
        primary,
        close,
        shown_icon: RefCell::new(String::new()),
        code,
        command,
        caption_icon,
        caption,
        allow,
        deny,
        always,
        cmd_title,
        cmd_trailing,
        cmd_hint,
        cmd_line,
        cmd_bar,
        cmd_fill,
        badge,
        trailing,
        stacked,
    }
}

/// The alert card's subtitle: the detail, else the status's word.
fn alert_subtitle(a: &Activity) -> String {
    a.detail.clone().or_else(|| a.status.map(|s| crate::settings::t(s.key()).to_owned())).unwrap_or_default()
}

/// The command label shows its text in `rows` lines (no wrapped overflow):
/// measured at the label's width.
fn command_fits(label: &NSTextField, rows: usize) -> bool {
    let Some(cell) = label.cell() else { return false };
    let bounds = NSRect::new(NSPoint::ZERO, NSSize::new(label.frame().size.width, 10_000.0));
    let text = label.stringValue();
    let need = cell.cellSizeForBounds(bounds).height;
    // The same label holding exactly `rows` one-cell lines.
    label.setStringValue(&NSString::from_str(&vec!["x"; rows.max(1)].join("\n")));
    let room = cell.cellSizeForBounds(bounds).height;
    label.setStringValue(&text);
    need <= room + 0.5
}

/// A capsule button of the ask card (`dyn_style::agent::ButtonStyle`):
/// Allow on the system accent with white semibold text (filled in
/// `render_alert`, so an accent change shows), Deny a quiet capsule,
/// Always Allow plain secondary text. None is the default (Return does nothing).
fn ask_button(host: &HostView, action: Sel, style: dyn_style::agent::ButtonStyle) -> Retained<NSButton> {
    use dyn_style::agent::ButtonStyle;
    let b: Retained<PressButton> = unsafe {
        msg_send![<PressButton as objc2::ClassType>::class(), buttonWithTitle: &*NSString::from_str(""), target: host, action: action]
    };
    let b: Retained<NSButton> = Retained::into_super(b);
    b.setBordered(false);
    // Never takes keyboard focus (no Space / Return answer via Full Keyboard Access).
    b.setRefusesFirstResponder(true);
    b.setWantsLayer(true);
    let weight = if style == ButtonStyle::Primary { unsafe { NSFontWeightSemibold } } else { unsafe { NSFontWeightMedium } };
    b.setFont(Some(&NSFont::systemFontOfSize_weight(CGFloat::from(dyn_style::agent::BUTTON_PT), weight)));
    let (fg, bg) = match style {
        ButtonStyle::Primary => (color(1.0, 1.0, 1.0, 1.0), ask_accent()),
        ButtonStyle::Secondary => (ramp(Label::Primary), ramp(Label::Quaternary)),
        ButtonStyle::Plain => (ramp(Label::Secondary), color(0.0, 0.0, 0.0, 0.0)),
    };
    b.setContentTintColor(Some(&fg));
    if style == ButtonStyle::Plain {
        // A text button: its label lines up with the code block's edge.
        b.setAlignment(objc2_app_kit::NSTextAlignment::Left);
    }
    let l = layer(&b);
    l.setCornerRadius(CGFloat::from(dyn_style::agent::BUTTON_H) / 2.0);
    l.setCornerCurve(unsafe { kCACornerCurveContinuous });
    l.setBackgroundColor(Some(&bg.CGColor()));
    b
}

/// The system accent as the Dev page's waiting rows and badge use it.
pub(crate) fn accent_color() -> Retained<NSColor> {
    ask_accent()
}

/// The Dev tab's badge dot: side, points.
const DEV_BADGE: f32 = 6.0;

/// The badge dot on the Dev tab, top right of its glyph (tab-row coordinates).
fn dev_badge_rect() -> tok_layout::Rect {
    let c = tok_layout::tab_track::capsule(4);
    tok_layout::Rect::new(c.right() - DEV_BADGE - 5.0, c.y + 3.0, DEV_BADGE, DEV_BADGE)
}

/// The primary button's fill: the system accent, darkened if needed so
/// white text reads (`dyn_style::agent::on_accent`).
fn ask_accent() -> Retained<NSColor> {
    let accent = NSColor::controlAccentColor()
        .colorUsingColorSpace(&objc2_app_kit::NSColorSpace::sRGBColorSpace())
        .map_or(dyn_style::agent::DEFAULT_ACCENT, |c| (c.redComponent(), c.greenComponent(), c.blueComponent()));
    let (r, g, b) = dyn_style::agent::on_accent(accent);
    color(r, g, b, 1.0)
}

/// What Always Allow saves, spelled out ("Always Allow saves Bash(npm test)").
fn ask_footnote(q: &AgentAsk) -> Option<String> {
    q.always_rule.as_deref().map(|rule| crate::settings::t(dyn_style::agent::ALWAYS_RULE_KEY).replace("{n}", rule))
}

/// The ask card's parts for `q` (the footnote's lines in the UI language).
fn ask_rects(q: &AgentAsk) -> dyn_style::agent::AskRects {
    let foot = ask_footnote(q).map_or(0, |t| dyn_style::agent::footnote_lines(&t));
    dyn_style::agent::rects(q.rows.len(), q.full, foot)
}

// ---------------------------------------------------------------- glass merge

impl GlassMerge {
    /// `--glass-merge` on macOS 26: the island's Liquid Glass moves into an
    /// `NSGlassEffectContainerView` (filling the body) next to a second glass
    /// view for the bubble, so the system merges the two with real lensing
    /// in the bridge instead of our metaball mask. `None` without the flag,
    /// before macOS 26, or on the vibrancy fallback.
    fn build(mtm: MainThreadMarker, body: &NSView, glass: &NSView, effect: Option<&NSGlassEffectView>) -> Option<GlassMerge> {
        if !crate::polish::glass_merge_flag(&std::env::args().collect::<Vec<_>>()) {
            return None;
        }
        let effect = effect?;
        let cls = objc2::runtime::AnyClass::get(c"NSGlassEffectContainerView")?;
        let full = NSRect::new(NSPoint::ZERO, PANEL);
        let container: Retained<NSView> = unsafe { msg_send![cls, new] };
        container.setFrame(full);
        // Merge distance: the bubble's gap (plus a little, so the bridge forms).
        let spacing = CGFloat::from(dyn_style::split::GAP) + 4.0;
        let content = layer_view(mtm, full);
        unsafe {
            let _: () = msg_send![&container, setSpacing: spacing];
            let _: () = msg_send![&container, setContentView: &*content];
        }
        // The island glass keeps its frame logic (`apply`); only its parent changes.
        glass.removeFromSuperview();
        content.addSubview(glass);
        let bubble = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(mtm), NSRect::new(NSPoint::ZERO, NSSize::new(BUBBLE, BUBBLE)));
        bubble.setTintColor(effect.tintColor().as_deref());
        bubble.setCornerRadius(BUBBLE / 2.0);
        bubble.setHidden(true);
        let bubble: Retained<NSView> = Retained::into_super(bubble);
        content.addSubview(&bubble);
        // Bottom-most in the body: the black / dim layer stays above it.
        body.addSubview_positioned_relativeTo(&container, objc2_app_kit::NSWindowOrderingMode::Below, None);
        Some(GlassMerge { bubble })
    }
}

// ---------------------------------------------------------------- content

struct ActivityView {
    root: Retained<NSView>,
    icon: Retained<NSImageView>,
    text: Retained<NSTextField>,
    track: Retained<NSView>,
    fill: Retained<NSView>,
    /// Level value ("62", mono, Secondary) right of the bar (floating pill).
    value: Retained<NSTextField>,
    /// Progress ring around the glyph (`Activity::ring`).
    ring: crate::ring::ProgressRing,
    /// The segmented HUD bar (`system.hud_style`): every segment dim, and
    /// the filled ones over them — one path each, rebuilt per level.
    segs_empty: Retained<objc2_quartz_core::CAShapeLayer>,
    segs_fill: Retained<objc2_quartz_core::CAShapeLayer>,
}

impl ActivityView {
    /// Bar or segments: the track's own background and the fill view are
    /// the bar; the two shape layers the segments.
    fn set_segmented(&self, on: bool) {
        if self.segs_empty.isHidden() != on {
            return;
        }
        motion::no_actions(|| {
            self.segs_empty.setHidden(!on);
            self.segs_fill.setHidden(!on);
            let bg = (!on).then(|| ramp(Label::Quaternary).CGColor());
            layer(&self.track).setBackgroundColor(bg.as_deref());
        });
        self.fill.setHidden(on);
    }

    /// The segments for `level` in a track of `size`, filled in `tint`.
    fn draw_segments(&self, size: NSSize, level: f32, tint: &NSColor) {
        use objc2_core_graphics::CGMutablePath;
        let h = size.height;
        let empty = CGMutablePath::new();
        let filled = CGMutablePath::new();
        for s in crate::polish::hud_segments(size.width, level) {
            let add = |path: &CGMutablePath, w: CGFloat| {
                if w <= 0.0 {
                    return;
                }
                // CGPathAddRoundedRect asserts on corners wider than half the rect.
                let r = 1.5_f64.min(w / 2.0).min(h / 2.0);
                unsafe { CGMutablePath::add_rounded_rect(Some(path), std::ptr::null(), CGRect::new(CGPoint::new(s.x, 0.0), CGSize::new(w, h)), r, r) };
            };
            add(&empty, s.w);
            add(&filled, s.w * s.fill);
        }
        motion::no_actions(|| {
            for l in [&self.segs_empty, &self.segs_fill] {
                l.setFrame(CGRect::new(CGPoint::ZERO, size));
            }
            self.segs_empty.setPath(Some(&empty));
            self.segs_empty.setFillColor(Some(&color(1.0, 1.0, 1.0, crate::polish::HUD_SEGMENT_EMPTY_ALPHA).CGColor()));
            self.segs_fill.setPath(Some(&filled));
            self.segs_fill.setFillColor(Some(&tint.CGColor()));
        });
    }
}

struct CompactView {
    root: Retained<NSView>,
    art: Retained<NSImageView>,
    eq: Retained<NSView>,
    text: Retained<NSTextField>,
    /// Right-wing text (timer countdown).
    wing: Retained<NSTextField>,
    /// Current lyric line under the notch (notch displays only).
    lyric: Retained<NSTextField>,
}

struct ExpandedView {
    root: Retained<NSView>,
    /// Everything on the media page but the output picker's sheet.
    content: Retained<NSView>,
    /// The equalizer trailing the title (`media::EQ`), as in the compact pill.
    eq: Retained<NSView>,
    art: Retained<NSImageView>,
    title: Retained<NSTextField>,
    artist: Retained<NSTextField>,
    source: Retained<NSTextField>,
    /// The player's app icon before `source`, and the bundle id it shows.
    source_icon: Retained<NSImageView>,
    source_id: RefCell<String>,
    elapsed: Retained<NSTextField>,
    remaining: Retained<NSTextField>,
    track: Retained<NSView>,
    /// Progress fill: a plain sublayer of `track` anchored at its left edge,
    /// so its width animates linearly (see [`Island::sync_progress`]).
    fill: Retained<CALayer>,
    /// Scrub knob on the fill's end, shown only while dragging.
    knob: Retained<CALayer>,
    /// Box around `title`: trailing fade / marquee while it overflows.
    marquee: crate::marquee::TitleMarquee,
    toggle: Retained<NSButton>,
    /// Previous / current / next lyric lines and the karaoke fill.
    lyrics: lyric_area::LyricArea,
    /// The current line's translation, under the lyric.
    translation: Retained<NSTextField>,
    /// Per-track lyric offset nudge: earlier (−), the readout (resets), later (+).
    nudge: [Retained<NSButton>; 3],
    /// Times, track and transport: hidden on the shorter "Not playing" page.
    playback_rows: [Retained<NSView>; 6],
}

// ---------------------------------------------------------------- island

/// Panel frame: where the position setting docks it on the island's screen
/// (centred at the top of a notch screen).
fn panel_frame(geo: &Geometry) -> NSRect {
    crate::dock::frame(geo, PANEL).0
}

impl Island {
    pub fn install(mtm: MainThreadMarker, geo: Geometry) -> std::rc::Rc<Island> {
        let island = std::rc::Rc::new(Self::build(mtm, geo));
        ISLAND.with(|i| *i.borrow_mut() = Some(island.clone()));
        island.restyle_contrast();
        island.apply(Mode::Idle, false);
        island.panel.orderFrontRegardless();
        island
    }

    pub fn host(&self) -> &HostView {
        &self.host
    }

    /// Push Studio settings into the island (called at launch and on every change).
    pub fn apply_settings(&self, cfg: &crate::settings::Config) {
        // macOS 27: the Liquid Glass follows the system's clear ↔ opaque
        // slider (System Settings › Appearance); our darkening on top would
        // fight it, so it goes (Increase Contrast keeps its floor,
        // `black_opacity`). Older systems / the vibrancy fallback: our dim.
        let follow = cfg.glass.follow_system && self.glass_effect.is_some() && crate::fx::system_glass_slider();
        // Liquid Glass (macOS 26) with our own dim: at least the density
        // floors of the shared look (capsule / card), so light presets stay
        // legible over a light desktop (UI/UX audit #1). The vibrancy
        // fallback is dark already: the plain dim.
        let (dim, dim_card) = if follow {
            (0.0, 0.0)
        } else if self.glass_effect.is_some() {
            let g = &cfg.glass;
            let f = |floor| crate::polish::glass_dim_floor(g.preset.tint(), g.preset.default_dim(), g.dim, floor);
            (f(dyn_style::glass::COMPACT_FLOOR), f(dyn_style::glass::CARD_FLOOR))
        } else {
            (cfg.glass.dim as f32, cfg.glass.dim as f32)
        };
        self.glass_dim_card.set(dim_card);
        let dim_changed = (self.glass_dim.replace(dim) - dim).abs() > 1e-4;
        if let Some(g) = &self.glass_effect {
            let (r, gr, b, a) = cfg.glass.preset.tint();
            let tint = color(r, gr, b, a);
            // The glass draws its tint internally (not CA-animatable): cross-fade it.
            if g.tintColor().is_some_and(|old| !old.isEqual(Some(&tint))) {
                cross_fade(g, timing::RIM_FADE);
            }
            g.setTintColor(Some(&tint));
        }
        self.rim.set_intensity(cfg.glass.rim_intensity as f32);
        // Studio switched the language: the Shelf and Timer pages re-set their text.
        let lang = cfg.system.language;
        if self.page_language.replace(Some(lang)).is_some_and(|l| l != lang) {
            self.shelf.localize();
            self.timer.localize();
            self.localize_labels();
        }
        // The Dev tab follows its setting and the features that feed it.
        self.set_dev_tab(cfg.dev_tab_shown() || crate::dev_page::demo_on());
        self.dev_badge_restyle();
        // Ghost mode: hidden from screenshots and screen sharing.
        self.panel.setSharingType(if cfg.island.ghost_mode {
            objc2_app_kit::NSWindowSharingType::None
        } else {
            objc2_app_kit::NSWindowSharingType::ReadOnly
        });
        self.redock();
        self.apply_scale();
        self.render_content();
        self.apply(self.mode(), false);
        // Keep expanded: the pin's look, and open / rest the island.
        if self.pinned.replace(cfg.island.keep_expanded) != cfg.island.keep_expanded {
            self.pin_changed(cfg.island.keep_expanded);
        }
        // A new Glass Opacity eases in over the rim fade. Intentional override:
        // `apply` above just faded the black layer to the same target over
        // BLACK_FADE; this replaces that animation (same "fade" key, starting
        // from what is on screen) with a RIM_FADE one, so settings changes ease
        // like the rim. Notch-black / solid fills have no dim to animate.
        let black = self.geo.get().has_notch() && self.mode() != Mode::Expanded;
        let solid = crate::accessibility::reduce_transparency();
        if dim_changed && !black && !solid {
            let dim = black_opacity(black, solid, self.shape_dim(self.mode()), crate::accessibility::increase_contrast());
            motion::fade(&layer(&self.black), dim, timing::RIM_FADE, 0.0);
        }
    }

    /// The glass dim for the shape `mode` shows: the card floor on the
    /// expanded island and on an alert card, the capsule's otherwise.
    fn shape_dim(&self, mode: Mode) -> f32 {
        let card = mode == Mode::Expanded || (mode == Mode::Activity && self.alert.borrow().is_some());
        if card {
            self.glass_dim_card.get()
        } else {
            self.glass_dim.get()
        }
    }

    /// Keep expanded (the pin) was switched, or the app started pinned: restyle
    /// the pin, then open the island (pinned) or let a pointer-less one rest
    /// (unpinned). An activity on screen is left alone: it gives the island
    /// back when it ends (`dyn_style::pin::reopens_after_activity`).
    fn pin_changed(&self, pinned: bool) {
        if let Some(img) = symbol(if pinned { "pin.fill" } else { "pin" }, CGFloat::from(tok_layout::PIN_GLYPH_PT)) {
            self.pin.setImage(Some(&img));
        }
        motion::fade(&layer(&self.pin_capsule), if pinned { 1.0 } else { 0.0 }, timing::RIM_FADE, 0.0);
        self.style_secondary(timing::RIM_FADE);
        let mode = self.mode();
        if dyn_style::pin::expands_on_pin(pinned, matches!(mode, Mode::Expanded | Mode::Activity)) {
            self.apply(Mode::Expanded, true);
        } else if !pinned && dyn_style::pin::collapses_on_unpin(mode == Mode::Expanded, self.mouse_inside()) {
            self.apply(self.resting_mode(), true);
        }
    }

    /// Move to another display (or the same one with a new resolution).
    pub fn set_geometry(&self, geo: Geometry) {
        self.geo.set(geo);
        let (frame, anchor) = crate::dock::frame(&geo, PANEL);
        self.anchor.set(anchor);
        self.panel.setFrame_display(frame, true);
        self.apply_scale();
        self.apply(self.mode(), false);
    }

    fn build(mtm: MainThreadMarker, geo: Geometry) -> Island {
        // Key only while the hotkey gave it the keyboard (`crate::input`).
        let panel = crate::input::new_panel(
            mtm,
            panel_frame(&geo),
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
        );
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(false);
        // Above the menu bar (and the notch area), below screensavers.
        panel.setLevel(NSStatusWindowLevel + 2);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        panel.setFloatingPanel(true);
        panel.setHidesOnDeactivate(false);
        panel.setMovable(false);

        let host = HostView::new(mtm, NSRect::new(NSPoint::ZERO, PANEL));
        host.setWantsLayer(true);
        panel.setContentView(Some(&host));

        // Body ------------------------------------------------------------
        // `lift` wraps the body only to cast its drop shadow: the body clips to
        // its shape, so the shadow (derived from the body's alpha) has to live on
        // an unclipped parent. It then follows every spring for free.
        let lift = layer_view(mtm, NSRect::new(NSPoint::ZERO, PANEL));
        let ll = layer(&lift);
        ll.setShadowColor(Some(&objc2_core_graphics::CGColor::new_generic_gray(0.0, 1.0)));
        ll.setShadowOpacity(0.0);
        host.addSubview(&lift);
        let body = layer_view(mtm, NSRect::ZERO);
        let bl = layer(&body);
        // Through the view: AppKit re-applies its `clipsToBounds` to the
        // backing layer's `masksToBounds` on geometry changes.
        body.setClipsToBounds(true);
        bl.setMasksToBounds(true);
        bl.setCornerCurve(unsafe { kCACornerCurveContinuous });
        lift.addSubview(&body);

        let full = NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable;

        // Glass: Liquid Glass on macOS 26+, vibrancy otherwise.
        let mut glass_effect: Option<Retained<NSGlassEffectView>> = None;
        let glass: Retained<NSView> = if objc2::runtime::AnyClass::get(c"NSGlassEffectView").is_some() {
            let g = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(mtm), NSRect::new(NSPoint::ZERO, PANEL));
            let (tr, tg, tb, ta) = dyn_settings::GlassPreset::Liquid.tint();
            g.setTintColor(Some(&color(tr, tg, tb, ta)));
            // Its own corner radius is set at rest only (see `apply`).
            g.setCornerRadius(0.0);
            glass_effect = Some(g.clone());
            Retained::into_super(g)
        } else {
            let v = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), NSRect::new(NSPoint::ZERO, PANEL));
            v.setMaterial(NSVisualEffectMaterial::HUDWindow);
            v.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
            v.setState(NSVisualEffectState::Active);
            Retained::into_super(v)
        };
        glass.setWantsLayer(true);
        layer(&glass).setCornerCurve(unsafe { kCACornerCurveContinuous });
        glass.setAutoresizingMask(full);
        body.addSubview(&glass);

        let black = layer_view(mtm, NSRect::new(NSPoint::ZERO, PANEL));
        layer(&black).setBackgroundColor(Some(&objc2_core_graphics::CGColor::new_generic_gray(0.0, 1.0)));
        black.setAutoresizingMask(full);
        body.addSubview(&black);

        // Content ---------------------------------------------------------
        // Content roots live in `clip` (see the field), a sibling above the
        // body clipped to the same shape by a mask that springs with it.
        let clip = ClipView::new(mtm, NSRect::new(NSPoint::ZERO, PANEL));
        clip.setAutoresizingMask(full);
        let clip_mask = CALayer::new();
        clip_mask.setBackgroundColor(Some(&objc2_core_graphics::CGColor::new_generic_gray(0.0, 1.0)));
        clip_mask.setCornerCurve(unsafe { kCACornerCurveContinuous });
        unsafe { layer(&clip).setMask(Some(&clip_mask)) };
        lift.addSubview(&clip);
        let idle = layer_view(mtm, NSRect::ZERO);
        let idle_clock = role_label(mtm, TextRole::Clock);
        idle_clock.setAlignment(objc2_app_kit::NSTextAlignment::Center);
        idle_clock.setTag(1);
        idle.addSubview(&idle_clock);
        let idle_glance = idle_glance::IdleGlanceView::build(mtm, &idle);
        clip.addSubview(&idle);

        let compact = {
            let root = layer_view(mtm, NSRect::ZERO);
            let art = NSImageView::imageViewWithImage(&placeholder(COMPACT_ART_TILE).unwrap(), mtm);
            art.setWantsLayer(true);
            art.setImageScaling(NSImageScaling::ScaleNone);
            art.setContentTintColor(Some(&ramp(Label::Tertiary)));
            let al = layer(&art);
            al.setCornerRadius(CGFloat::from(tok_layout::COMPACT_ART_RADIUS));
            al.setCornerCurve(unsafe { kCACornerCurveContinuous });
            al.setMasksToBounds(true);
            al.setBackgroundColor(Some(&ramp(Label::Quaternary).CGColor()));
            root.addSubview(&art);
            let eq = build_eq(mtm);
            root.addSubview(&eq);
            crate::accessibility::set_decorative(&art);
            crate::accessibility::set_decorative(&eq);
            let text = role_label(mtm, TextRole::Compact);
            crate::marquee::clip_text(&text);
            root.addSubview(&text);
            let wing = mono_label(mtm, 11.0, Label::Primary.alpha());
            wing.setTextColor(Some(&color(SYSTEM_ORANGE.0, SYSTEM_ORANGE.1, SYSTEM_ORANGE.2, 1.0)));
            wing.setAlignment(objc2_app_kit::NSTextAlignment::Right);
            wing.setHidden(true);
            root.addSubview(&wing);
            let lyric = role_label(mtm, TextRole::Compact);
            crate::marquee::clip_text(&lyric);
            lyric.setHidden(true);
            root.addSubview(&lyric);
            clip.addSubview(&root);
            CompactView { root, art, eq, text, wing, lyric }
        };
        let pair = pair_slots::PairViews::build(mtm, &compact.root);

        let expanded = {
            let root = layer_view(mtm, NSRect::ZERO);
            // The page's own views, in one container the open output picker
            // fades out (its sheet is the root's other child). Root
            // coordinates: at the origin, `EXPANDED` big, not clipping (the
            // lyric row hangs below it).
            let content = layer_view(mtm, NSRect::new(NSPoint::ZERO, crate::widgets::EXPANDED));
            content.setClipsToBounds(false);
            root.addSubview(&content);
            let art = NSImageView::imageViewWithImage(&placeholder(tok_layout::media::ART.w).unwrap(), mtm);
            art.setWantsLayer(true);
            art.setImageScaling(NSImageScaling::ScaleNone);
            art.setContentTintColor(Some(&ramp(Label::Tertiary)));
            let al = layer(&art);
            al.setCornerRadius(CGFloat::from(tok_layout::media::ART_RADIUS));
            al.setCornerCurve(unsafe { kCACornerCurveContinuous });
            al.setMasksToBounds(true);
            al.setBackgroundColor(Some(&ramp(Label::Quaternary).CGColor()));
            content.addSubview(&art);

            let title = role_label(mtm, TextRole::Title);
            let artist = role_label(mtm, TextRole::Artist);
            let source = role_label(mtm, TextRole::Source);
            let source_icon = NSImageView::new(mtm);
            source_icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            source_icon.setHidden(true);
            content.addSubview(&source_icon);
            // Times hug the track: elapsed ends, remaining starts `TIME_GAP` from it.
            let elapsed = role_label(mtm, TextRole::Times);
            elapsed.setAlignment(objc2_app_kit::NSTextAlignment::Right);
            let remaining = role_label(mtm, TextRole::Times);
            remaining.setAlignment(objc2_app_kit::NSTextAlignment::Left);
            let track = seek_track(mtm);
            layer(&track).setBackgroundColor(Some(&ramp(Label::Quaternary).CGColor()));
            layer(&track).setCornerRadius(CGFloat::from(tok_layout::track_radius(false)));
            let fill = CALayer::new();
            fill.setAnchorPoint(CGPoint::ZERO);
            fill.setPosition(CGPoint::ZERO);
            fill.setBackgroundColor(Some(&ramp(Label::Primary).CGColor()));
            fill.setCornerRadius(CGFloat::from(tok_layout::track_radius(false)));
            layer(&track).addSublayer(&fill);
            let knob = CALayer::new();
            let kd = CGFloat::from(tok_layout::KNOB);
            knob.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(kd, kd)));
            knob.setCornerRadius(kd / 2.0);
            knob.setBackgroundColor(Some(&color(1.0, 1.0, 1.0, 1.0).CGColor()));
            knob.setOpacity(0.0);
            // On the page, above the track (whose view clips its sublayers).
            knob.setZPosition(10.0);
            layer(&content).addSublayer(&knob);
            let translation = role_label(mtm, TextRole::Artist);
            translation.setAlignment(objc2_app_kit::NSTextAlignment::Center);
            translation.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            // A compact stepper on the source line, shown with the tab glyphs
            // (`style_secondary`).
            let nudge_pt = CGFloat::from(tok_layout::media::NUDGE_GLYPH_PT);
            let nudge = [
                symbol_button(mtm, "minus", nudge_pt, &host, sel!(actionLyricsEarlier:)),
                title_button("0.0s", &host, sel!(actionLyricsReset:)),
                symbol_button(mtm, "plus", nudge_pt, &host, sel!(actionLyricsLater:)),
            ];
            for b in &nudge {
                b.setWantsLayer(true);
                layer(b).setOpacity(0.0);
            }

            let prev = symbol_button(mtm, "backward.fill", 18.0, &host, sel!(actionPrev:));
            let toggle = symbol_button(mtm, "play.fill", 24.0, &host, sel!(actionToggle:));
            // Its own layer from the start: the play/pause swap animates it
            // (`motion::replace`), and with the island pinned open that can
            // run before the first draw would have given it an implicit one.
            toggle.setWantsLayer(true);
            let next = symbol_button(mtm, "forward.fill", 18.0, &host, sel!(actionNext:));
            {
                use crate::accessibility::{label as ax, set_decorative, set_label};
                set_label(&prev, ax::t(ax::PREVIOUS));
                set_label(&toggle, ax::t(ax::PLAY));
                set_label(&next, ax::t(ax::NEXT));
                set_decorative(&art);
                set_label(&nudge[0], crate::settings::t("lyrics.nudge.earlier"));
                set_label(&nudge[2], crate::settings::t("lyrics.nudge.later"));
            }

            // Fixed layout inside the expanded page (`EXPANDED`, origin bottom-left).
            use tok_layout::media as m;
            let r = |rect| flip(rect, crate::widgets::EXPANDED.height);
            let marquee = crate::marquee::TitleMarquee::new(mtm, title.clone(), role_label(mtm, TextRole::Title), r(m::title_with_eq()));
            // The compact equalizer trails the title here too (compact → expanded continuity).
            let eq = build_eq(mtm);
            eq.setFrame(r(m::EQ));
            crate::accessibility::set_decorative(&eq);
            content.addSubview(&eq);

            for v in [&*marquee.boxv as &NSView, &artist, &source, &elapsed, &remaining, &track, &translation, &prev, &toggle, &next] {
                content.addSubview(v);
            }
            for (b, rect) in nudge.iter().zip([m::NUDGE_EARLIER, m::NUDGE_VALUE, m::NUDGE_LATER]) {
                content.addSubview(b);
                b.setFrame(r(rect));
                b.setHidden(true);
            }

            art.setFrame(r(m::ART));
            artist.setFrame(r(m::ARTIST));
            source.setFrame(r(m::SOURCE));
            source_icon.setFrame(r(m::SOURCE_ICON));
            crate::accessibility::set_decorative(&source_icon);
            elapsed.setFrame(r(m::ELAPSED));
            track.setFrame(track_frame(false));
            remaining.setFrame(r(m::REMAINING));
            prev.setFrame(r(m::PREV));
            toggle.setFrame(r(m::TOGGLE));
            next.setFrame(r(m::NEXT));
            // Lyric row lives below the controls (negative y); the root's bounds
            // origin is shifted down when lyrics exist (see layout_content).
            let lyrics = lyric_area::LyricArea::new(mtm, &content);
            translation.setFrame(r(m::TRANSLATION));
            translation.setWantsLayer(true);
            translation.setHidden(true);

            body.addSubview(&root);
            let playback_rows = [
                Retained::into_super(Retained::into_super(elapsed.clone())),
                Retained::into_super(Retained::into_super(remaining.clone())),
                track.clone(),
                Retained::into_super(Retained::into_super(prev.clone())),
                Retained::into_super(Retained::into_super(toggle.clone())),
                Retained::into_super(Retained::into_super(next.clone())),
            ];
            ExpandedView { root, content, art, title, artist, source, source_icon, source_id: RefCell::new(String::new()), elapsed, remaining, track, fill, knob, marquee, toggle, lyrics, translation, nudge, playback_rows, eq }
        };

        // Expanded container: tab row + media / shelf / timer pages.
        let pages = layer_view(mtm, NSRect::ZERO);
        expanded.root.removeFromSuperview();
        pages.addSubview(&expanded.root);
        let page_frame = NSRect::new(NSPoint::ZERO, crate::widgets::EXPANDED);
        let shelf = crate::widgets::shelf::ShelfView::new(mtm, page_frame, crate::widgets::shelf::shared());
        // Empty ↔ full changes the shelf page's height: re-fit while it shows.
        shelf.set_on_empty_change(|| {
            with(|i| {
                if i.mode() == Mode::Expanded && i.page.get() == Page::Shelf {
                    i.apply(Mode::Expanded, true);
                }
            });
        });
        shelf.setWantsLayer(true);
        shelf.setHidden(true);
        shelf.label_controls();
        pages.addSubview(&shelf);
        let timer = crate::widgets::timer::TimerView::new(mtm, page_frame);
        timer.setWantsLayer(true);
        timer.setHidden(true);
        pages.addSubview(&timer);
        let system = crate::widgets::system::SystemView::new(mtm, page_frame);
        system.root.setHidden(true);
        pages.addSubview(&system.root);
        let dev = crate::dev_page::DevPageView::new(mtm, page_frame, &host);
        dev.root.setHidden(true);
        pages.addSubview(&dev.root);
        let tabbar = layer_view(mtm, NSRect::ZERO);
        // Rex tab track: the tabs sit in a recessed pill (glass + a little
        // white), concentric with the card's corner; the selected tab is a
        // raised capsule (lighter, a 1 px top highlight, a short shadow)
        // that springs between them (accent is for state only).
        let (tab_track, tab_dividers) = build_tab_track(mtm, Page::ALL.len());
        tabbar.addSubview(&tab_track);
        let head_track = {
            use tok_layout::tab_track as tt;
            let v = layer_view(mtm, flip(tt::trailing(3), TAB_ROW));
            let l = layer(&v);
            l.setBackgroundColor(Some(&color(1.0, 1.0, 1.0, tt::FILL_WHITE).CGColor()));
            l.setCornerRadius(CGFloat::from(tt::RADIUS));
            l.setCornerCurve(unsafe { kCACornerCurveContinuous });
            crate::accessibility::set_decorative(&v);
            tabbar.addSubview(&v);
            v
        };
        let tab_capsule = layer_view(mtm, flip(tok_layout::tab_track::capsule(0), TAB_ROW));
        raise_capsule(&tab_capsule);
        tabbar.addSubview(&tab_capsule);
        // Per-glyph point sizes so the three glyphs read optically equal.
        let pt = |n: usize| CGFloat::from(tok_layout::TAB_GLYPH_PT[n]);
        let tabs = [
            symbol_button(mtm, "music.note", pt(0), &host, sel!(actionTabMedia:)),
            symbol_button(mtm, "tray.full.fill", pt(1), &host, sel!(actionTabShelf:)),
            symbol_button(mtm, "timer", pt(2), &host, sel!(actionTabTimer:)),
            symbol_button(mtm, "cpu", pt(3), &host, sel!(actionTabSystem:)),
            symbol_button(mtm, dyn_style::dev_page::TAB_ICON, pt(4), &host, sel!(actionTabDev:)),
        ];
        for (n, t) in tabs.iter().enumerate() {
            t.setFrame(flip(tok_layout::tab_track::tab(n), TAB_ROW));
            tabbar.addSubview(t);
        }
        let gear = symbol_button(mtm, "gearshape.fill", CGFloat::from(tok_layout::GEAR_GLYPH_PT), &host, sel!(actionSettings:));
        gear.setContentTintColor(Some(&ramp(Label::Tertiary)));
        gear.setFrame(flip(tok_layout::gear_rect(), TAB_ROW));
        tabbar.addSubview(&gear);
        // Pin: a neutral capsule (like the selected tab's) lights up behind it while pinned.
        let pin_capsule = layer_view(mtm, flip(tok_layout::pin_capsule_rect(false), TAB_ROW));
        {
            let l = layer(&pin_capsule);
            l.setBackgroundColor(Some(&color(1.0, 1.0, 1.0, dyn_style::look::TAB_CAPSULE_WHITE).CGColor()));
            l.setCornerRadius(CGFloat::from(tok_layout::TAB_CAPSULE_RADIUS));
            l.setCornerCurve(unsafe { kCACornerCurveContinuous });
            l.setOpacity(0.0);
        }
        tabbar.addSubview(&pin_capsule);
        let pin = symbol_button(mtm, "pin", CGFloat::from(tok_layout::PIN_GLYPH_PT), &host, sel!(actionPin:));
        pin.setContentTintColor(Some(&ramp(Label::Tertiary)));
        pin.setFrame(flip(tok_layout::pin_rect(false), TAB_ROW));
        tabbar.addSubview(&pin);
        {
            use crate::accessibility::{label as ax, set_label};
            for (t, name) in tabs.iter().zip(ax::TABS) {
                set_label(t, ax::t(name));
            }
            set_label(&gear, ax::t(ax::SETTINGS));
            set_label(&pin, ax::t(ax::KEEP_EXPANDED));
        }
        crate::accessibility::set_label(&tabs[4], crate::settings::t(dyn_style::dev_page::TAB_KEY));
        // The Dev tab's dot (an agent waits): top right of its glyph.
        let dev_badge = layer_view(mtm, flip(dev_badge_rect(), TAB_ROW));
        {
            let l = layer(&dev_badge);
            l.setCornerRadius(CGFloat::from(DEV_BADGE / 2.0));
            l.setBackgroundColor(Some(&ask_accent().CGColor()));
        }
        dev_badge.setHidden(true);
        crate::accessibility::set_decorative(&dev_badge);
        tabbar.addSubview(&dev_badge);
        let extras = extras::MediaExtras::build(mtm, &host, &expanded.root, &expanded.content, &tabbar);
        pages.addSubview(&tabbar);
        clip.addSubview(&pages);

        let activity = {
            let root = layer_view(mtm, NSRect::ZERO);
            let icon = NSImageView::imageViewWithImage(&symbol("speaker.wave.2.fill", 14.0).unwrap(), mtm);
            // Own layer: the attention bounce scales it (`motion::attention`).
            icon.setWantsLayer(true);
            icon.setContentTintColor(Some(&ramp(Label::Primary)));
            let text = role_label(mtm, TextRole::Activity);
            text.setAlignment(objc2_app_kit::NSTextAlignment::Right);
            let track = layer_view(mtm, NSRect::ZERO);
            layer(&track).setBackgroundColor(Some(&ramp(Label::Quaternary).CGColor()));
            layer(&track).setCornerRadius(2.5);
            let fill = layer_view(mtm, NSRect::ZERO);
            layer(&fill).setCornerRadius(2.5);
            track.addSubview(&fill);
            let value = mono_label(mtm, tokens::style(TextRole::Activity).size, Label::Secondary.alpha());
            value.setAlignment(objc2_app_kit::NSTextAlignment::Right);
            value.setHidden(true);
            root.addSubview(&icon);
            root.addSubview(&text);
            root.addSubview(&track);
            root.addSubview(&value);
            // One element read as "Volume 62%" (see `render_activity`).
            for v in [&*icon as &NSView, &text, &track, &value] {
                crate::accessibility::set_decorative(v);
            }
            root.setAccessibilityElement(true);
            root.setAccessibilityRole(Some(unsafe { objc2_app_kit::NSAccessibilityGroupRole }));
            clip.addSubview(&root);
            let ring = crate::ring::ProgressRing::new(&layer(&root));
            let segs_empty = objc2_quartz_core::CAShapeLayer::new();
            let segs_fill = objc2_quartz_core::CAShapeLayer::new();
            motion::no_actions(|| {
                for l in [&segs_empty, &segs_fill] {
                    l.setHidden(true);
                    layer(&track).addSublayer(l);
                }
            });
            ActivityView { root, icon, text, track, fill, value, ring, segs_empty, segs_fill }
        };
        let alert_view = build_alert_view(mtm, &host);
        clip.addSubview(&alert_view.root);
        let value_roll = crate::digits::DigitRoll::attach(&activity.value);
        let wing_roll = crate::digits::DigitRoll::attach(&compact.wing);
        let clock_roll = crate::digits::DigitRoll::attach(&idle_clock);
        let glass_merge = GlassMerge::build(mtm, &body, &glass, glass_effect.as_deref());

        // Minimal bubble: the arbiter's second activity beside the island.
        // Its material is the body's (the split mask joins it to the island);
        // this view only carries its content.
        let bubble = layer_view(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(BUBBLE, BUBBLE)));
        {
            let l = layer(&bubble);
            l.setOpacity(0.0);
            // Increase Contrast: a hairline of its own (the metaball path is
            // fill only), see `restyle_contrast`.
            l.setCornerRadius(BUBBLE / 2.0);
            l.setBorderColor(Some(&color(1.0, 1.0, 1.0, dyn_style::look::HC.stroke_alpha).CGColor()));
            l.setBorderWidth(0.0);
        }
        let bubble_art = NSImageView::imageViewWithImage(&placeholder(BUBBLE_ART_TILE).unwrap(), mtm);
        bubble_art.setWantsLayer(true);
        bubble_art.setImageScaling(NSImageScaling::ScaleNone);
        bubble_art.setContentTintColor(Some(&ramp(Label::Tertiary)));
        layer(&bubble_art).setMasksToBounds(true);
        let inset = (BUBBLE - CGFloat::from(BUBBLE_ART_TILE)) / 2.0;
        bubble_art.setFrame(NSRect::new(NSPoint::new(inset, inset), NSSize::new(BUBBLE - 2.0 * inset, BUBBLE - 2.0 * inset)));
        layer(&bubble_art).setCornerRadius((BUBBLE - 2.0 * inset) / 2.0);
        bubble.addSubview(&bubble_art);
        crate::accessibility::set_decorative(&bubble_art);
        bubble.setAccessibilityRole(Some(unsafe { objc2_app_kit::NSAccessibilityImageRole }));
        let bubble_icon = NSImageView::imageViewWithImage(&symbol("timer", BUBBLE_GLYPH_PT).unwrap(), mtm);
        bubble_icon.setImageScaling(NSImageScaling::ScaleNone);
        bubble_icon.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(BUBBLE, BUBBLE)));
        bubble_icon.setHidden(true);
        bubble.addSubview(&bubble_icon);
        host.addSubview(&bubble);
        let split_mask = objc2_quartz_core::CAShapeLayer::new();
        split_mask.setAnchorPoint(CGPoint::ZERO);
        split_mask.setPosition(CGPoint::ZERO);
        split_mask.setFillColor(Some(&objc2_core_graphics::CGColor::new_generic_gray(0.0, 1.0)));

        let dots = layer_view(mtm, NSRect::ZERO);
        let make_dot = |(r, g, b): (f64, f64, f64)| {
            let d = CALayer::new();
            d.setBackgroundColor(Some(&color(r, g, b, 1.0).CGColor()));
            d.setCornerRadius(3.0);
            layer(&dots).addSublayer(&d);
            d
        };
        let dot_cam = make_dot(SYSTEM_GREEN);
        let dot_mic = make_dot(SYSTEM_ORANGE);
        layer(&dots).setOpacity(0.0);
        host.addSubview(&dots);

        // Transparent drop target on top: catches file drags only, never clicks.
        let catcher = crate::widgets::shelf::DropCatcherView::new(mtm, NSRect::new(NSPoint::ZERO, PANEL));
        catcher.setAutoresizingMask(full);
        catcher.set_on_drag_hover(|on| {
            with(|i| i.drag_hover(on));
        });
        catcher.set_on_drop(|paths| {
            with(|i| i.drop_files(paths));
        });
        host.addSubview(&catcher);
        let catcher_view: Retained<NSView> = Retained::into_super(catcher);

        // The rim lights the edge above the content (zPosition keeps it on top
        // of the content roots' layers), clipped to the shape with them.
        let rim = Rim::new();
        // Inside a wrapper at the clip's origin (same coordinates), which the
        // split masks while the bubble crosses the island's edge.
        let rim_cut = CALayer::new();
        rim_cut.setAnchorPoint(CGPoint::ZERO);
        // Real bounds (a zero-size layer's mask is ignored), local
        // coordinates equal to the clip's.
        let reach = CGFloat::from(tok_layout::PANEL.0 + tok_layout::PANEL.1);
        rim_cut.setBounds(CGRect::new(CGPoint::new(-reach, -reach), CGSize::new(3.0 * reach, 3.0 * reach)));
        rim_cut.setPosition(CGPoint::new(-reach, -reach));
        rim_cut.setZPosition(100.0);
        rim_cut.addSublayer(&rim.container);
        rim_cut.addSublayer(&rim.stroke);
        layer(&clip).addSublayer(&rim_cut);
        let rim_cut_mask = objc2_quartz_core::CAShapeLayer::new();
        rim_cut_mask.setAnchorPoint(CGPoint::ZERO);
        rim_cut_mask.setPosition(CGPoint::ZERO);
        rim_cut_mask.setFillColor(Some(&objc2_core_graphics::CGColor::new_generic_gray(0.0, 1.0)));
        rim_cut_mask.setFillRule(unsafe { objc2_quartz_core::kCAFillRuleEvenOdd });
        // Shared-element ghosts fly above the content roots, under the rim,
        // clipped to the shape with them.
        let morph = CALayer::new();
        morph.setAnchorPoint(CGPoint::ZERO);
        morph.setZPosition(50.0);
        let ghosts = [Ghost::new(Element::Art), Ghost::new(Element::Title)];
        for g in &ghosts {
            morph.addSublayer(&g.wrap);
        }
        layer(&clip).addSublayer(&morph);
        // Content transitions blur these views' layers (CIFilter in `filters`).
        for v in [&*idle, &*compact.root, &*pages, &*activity.root, &*expanded.root, &*shelf, &*timer, &*system.root, &*alert_view.root, &*bubble] {
            v.setLayerUsesCoreImageFilters(true);
        }

        Island {
            geo: Cell::new(geo),
            anchor: Cell::new(crate::dock::frame(&geo, PANEL).1),
            panel,
            host,
            lift,
            catcher: catcher_view,
            body,
            clip,
            clip_mask,
            glass,
            black,
            rim,
            idle,
            idle_glance,
            compact,
            expanded,
            activity,
            pages,
            tabbar,
            extras,
            tabs,
            gear,
            pin,
            pin_capsule,
            pinned: Cell::new(false),
            reveal: Cell::new(false),
            reveal_area: RefCell::new(None),
            high_contrast: Cell::new(false),
            tab_capsule,
            shelf,
            timer,
            system,
            dev,
            dev_tab: Cell::new(true),
            tab_track,
            head_track,
            dev_badge,
            page: Cell::new(Page::Media),
            pending_seek: RefCell::new(None),
            track_area: RefCell::new(None),
            track_hover: Cell::new(false),
            scrubbing: Cell::new(false),
            seek_hold: Cell::new(None),
            progress: Progress::default(),
            bubble,
            bubble_art,
            bubble_icon,
            split_mask,
            split_on: Cell::new(false),
            travel: Cell::new(dyn_style::SpringTrack { spring: Spring::SMOOTH, start: 0.0, from: 0.0, to: 0.0, v0: 0.0 }),
            rim_cut,
            rim_cut_mask,
            artwork: RefCell::new(None),
            compact_timer: Cell::new(false),
            dots,
            dot_cam,
            dot_mic,
            shown_translation: RefCell::new(String::new()),
            shown_playing: Cell::new(None),
            mode: Cell::new(Mode::Idle),
            display: RefCell::new(Display::default()),
            tracking: RefCell::new(None),
            glass_dim: Cell::new(dyn_settings::Glass::default().dim as f32),
            glass_dim_card: Cell::new(dyn_settings::Glass::default().dim as f32),
            glass_effect,
            scroll: RefCell::new(dyn_core::input::ScrollAccumulator::default()),
            hover_gen: Cell::new(0),
            hover_open_gen: Cell::new(0),
            scroll_moved: Cell::new(false),
            hover_inside: Cell::new(false),
            suppress_gen: Cell::new(0),
            suppressed: Cell::new(false),
            hidden_for: Cell::new((false, false)),
            apply_gen: Cell::new(0),
            morph,
            ghosts,
            morph_gen: Cell::new(0),
            morph_end: Cell::new(None),
            value_kind: RefCell::new(String::new()),
            announce_gen: Cell::new(0),
            shown_slider: Cell::new(None),
            value_roll,
            wing_roll,
            clock_roll,
            pressed: Cell::new(false),
            bulged: Cell::new(false),
            press_gen: Cell::new(0),
            press_spring: Cell::new(None),
            click_pending: Cell::new(false),
            tab_dividers,
            alert: RefCell::new(None),
            alert_gen: Cell::new(0),
            alert_view,
            alert_arrived: Cell::new(false),
            ask_since: Cell::new(f64::INFINITY),
            ask_overflow: Cell::new(false),
            glass_merge,
            page_language: Cell::new(None),
            pair,
            pair_press: Cell::new(None),
            pair_scaled: Cell::new(None),
            pair_hover: Cell::new(None),
            clock_stale: Cell::new(false),
            lyric_stale: Cell::new(false),
            lyric_base: Cell::new(None),
        }
    }

    // ------------------------------------------------------------ geometry

    /// Island rect in panel coordinates for a mode.
    fn rect_for(&self, mode: Mode) -> NSRect {
        let size = self.size_for(mode);
        let space = self.space();
        let notch = self.geo.get().has_notch();
        let tucked = self.tucked(mode);
        if notch {
            return self.swollen(NSRect::new(NSPoint::new((space.width - size.width) / 2.0, space.height - size.height), size), mode, true);
        }
        // Pinned where the position setting docks it (top-left maths, flipped).
        let anchor = self.anchor.get();
        let sp = (space.width as f32, space.height as f32);
        let top = if tucked {
            // Auto-hide at top edge: only a 4 pt sliver stays on screen; hovering it opens.
            space.height + size.height - 4.0
        } else {
            space.height - CGFloat::from(anchor.island_y(sp, size.height as f32))
        };
        self.swollen(NSRect::new(NSPoint::new(CGFloat::from(anchor.island_x(sp, size.width as f32)), top - size.height), size), mode, false)
    }

    /// `r` swollen by a press on the island (`timing::ISLAND_PRESS`): about
    /// its centre, or (hanging from the notch) its top edge.
    fn swollen(&self, r: NSRect, mode: Mode, hangs: bool) -> NSRect {
        // The hover bulge only with elastic motion (never under Reduce Motion / Low Power / Off).
        let bulged = self.bulged.get() && crate::gestures::bulges(mode, motion::springs().elastic);
        let k = crate::gestures::swell_scale(self.pressed.get(), bulged);
        if k == 1.0 || mode == Mode::Expanded {
            return r;
        }
        let (w, h) = (r.size.width * k, r.size.height * k);
        let dy = if hangs { h - r.size.height } else { (h - r.size.height) / 2.0 };
        NSRect::new(NSPoint::new(r.origin.x - (w - r.size.width) / 2.0, r.origin.y - dy), NSSize::new(w, h))
    }

    /// The panel hangs from the screen's top edge (a top preset): auto-hide and
    /// the hover zones reaching up to the edge apply.
    fn at_top_edge(&self) -> bool {
        let a = self.anchor.get();
        a.top_edge && !a.up
    }

    /// Re-dock the panel where the position setting says (a notch screen keeps
    /// it centred). The setting may name another screen, or the menu bar island
    /// may have been switched: re-detect.
    fn redock(&self) {
        let mut geo = self.geo.get();
        if let Some(mtm) = MainThreadMarker::new() {
            geo = crate::screen::detect_current(mtm);
            self.geo.set(geo);
        }
        let (frame, anchor) = crate::dock::frame(&geo, PANEL);
        self.anchor.set(anchor);
        self.panel.setFrame_display(frame, true);
    }

    /// The island's rect on screen (global points).
    fn island_on_screen(&self) -> NSRect {
        let r = self.rect_for(self.mode());
        let s = self.scale();
        let o = self.panel.frame().origin;
        NSRect::new(
            NSPoint::new(o.x + r.origin.x * s, o.y + r.origin.y * s),
            NSSize::new(r.size.width * s, r.size.height * s),
        )
    }

    /// A press on the island no control took: arm a drag (floating pill only,
    /// unless the position is locked). The click then waits for the release.
    fn drag_begin(&self) -> bool {
        !self.geo.get().has_notch() && crate::dock::begin(self.island_on_screen(), self.panel.frame().origin)
    }

    /// The pointer moved with the button down: the island follows an armed
    /// press past the slop. Returns whether the event was the drag's.
    fn drag_move(&self, e: &NSEvent) -> bool {
        match crate::dock::moved(shift_held(e)) {
            crate::dock::Moved::NotArmed => false,
            crate::dock::Moved::Slop => true,
            crate::dock::Moved::To(origin) => {
                // No hover open on the way, no swell or hold-open either.
                self.hover_gen.set(self.hover_gen.get() + 1);
                self.release_press();
                self.panel.setFrameOrigin(origin);
                true
            }
        }
    }

    /// The button was released: `Some(false)` = an armed press that never
    /// moved (a click), `Some(true)` = dropped (saved and re-docked).
    fn drag_end(&self, e: &NSEvent) -> Option<bool> {
        let dropped = crate::dock::end(self.panel.frame().origin, shift_held(e))?;
        if dropped {
            // Also when the setting did not change (dropped back onto its preset).
            self.redock();
            self.apply_scale();
            self.apply(self.mode(), false);
        }
        Some(dropped)
    }

    /// Auto-hide at top edge (as DynamicRust): the floating pill tucks up while
    /// resting (idle or now playing) and not hovered; activities and the expanded
    /// island always show.
    fn tucked(&self, mode: Mode) -> bool {
        !self.geo.get().has_notch()
            && self.at_top_edge()
            && matches!(mode, Mode::Idle | Mode::Compact)
            && !self.hover_inside.get()
            && crate::settings::read(|c| c.island.auto_hide_top_edge)
    }

    /// The event lies on the island (small slack), not on the shadow halo or the
    /// transparent rest of the panel.
    fn event_in_island(&self, e: &NSEvent) -> bool {
        let mode = self.mode();
        let p = self.host.convertPoint_fromView(e.locationInWindow(), None);
        let r = self.rect_for(mode);
        let slack = 4.0;
        p.x >= r.origin.x - slack
            && p.x <= r.origin.x + r.size.width + slack
            && p.y >= r.origin.y - slack
            && p.y <= r.origin.y + r.size.height + slack
    }

    /// Soft drop shadow that follows the shape: the split outline (the body's
    /// continuous-corner outline, plus the bubble when it is out), its path
    /// sprung with the body's spring and `velocity`, its opacity faded in and out.
    fn layout_shadow(&self, frame: NSRect, outline: &[crate::shape::El], spring: Spring, velocity: f64, on: bool) {
        let l = layer(&self.lift);
        // Re-set every time: AppKit manages a backing layer's shadow properties.
        motion::no_actions(|| l.setShadowColor(Some(&objc2_core_graphics::CGColor::new_generic_gray(0.0, 1.0))));
        // Bigger glass casts deeper (`look::shadow_for`): radius, offset and
        // opacity spring with the shape, the path below rides the same spring.
        let s = dyn_style::look::shadow_for((frame.size.width as f32, frame.size.height as f32));
        motion::spring_shadow(&l, s.radius, s.offset_y, if on { s.opacity as f32 } else { 0.0 }, spring, velocity, s.fade);
        // The split outline (island + bubble + bridge, `layout_split`) in host space.
        let path = crate::shape::build(outline, (frame.origin.x, frame.origin.y));
        motion::spring_shadow_path(&l, spring, velocity, &path);
    }

    /// `rect` (host / body space) snapped to whole backing pixels, so the
    /// island and its content are crisp once the springs settle.
    fn align(&self, rect: NSRect) -> NSRect {
        self.lift.backingAlignedRect_options(rect, objc2_foundation::NSAlignmentOptions::AlignAllEdgesNearest)
    }

    /// Size setting: floating pill only (the notch island must match the hardware notch).
    fn scale(&self) -> CGFloat {
        if self.geo.get().has_notch() {
            1.0
        } else {
            crate::settings::read(|c| c.island.scale)
        }
    }

    /// Host coordinate space: the panel shrunk by the scale, so everything drawn
    /// in it (and hit-tested) is magnified by `scale`.
    fn space(&self) -> NSSize {
        let s = self.scale();
        NSSize::new(PANEL.width / s, PANEL.height / s)
    }

    fn apply_scale(&self) {
        let space = self.space();
        self.host.setBoundsSize(space);
        let full = NSRect::new(NSPoint::ZERO, space);
        self.lift.setFrame(full);
        // File drops are caught near the island only (the old 260 pt band).
        let band = 260.0_f64.min(space.height);
        let y = if self.anchor.get().up { 0.0 } else { space.height - band };
        self.catcher.setFrame(NSRect::new(NSPoint::new(0.0, y), NSSize::new(space.width, band)));
        // Rolled digits draw at the new pixel density (scale or display).
        for r in [&self.value_roll, &self.wing_roll, &self.clock_roll] {
            r.rescale();
        }
        self.pair.lead.rescale();
        self.pair.trail.rescale();
    }

    fn size_for(&self, mode: Mode) -> NSSize {
        match (self.geo.get().notch, mode) {
            // The bare notch; the Keep Awake cup / weather glance adds a
            // wing on each side (never content over the camera housing).
            (Some(n), Mode::Idle) => NSSize::new(self.resting_idle_w(), n.height),
            // Side by side: the mirrored wings (`dyn_style::pair`), wider
            // while either side shows a value; media keeps its lyric row.
            (Some(n), Mode::Compact) if self.display.borrow().pair.is_some() => {
                let wide = self.display.borrow().pair.as_ref().is_some_and(|p| p.any_wide());
                let row = if self.compact_lyric_visible() { COMPACT_LYRIC_ROW } else { 0.0 };
                NSSize::new(CGFloat::from(dyn_style::pair::notch_pair_width(n.width as f32, wide)), n.height + row)
            }
            (Some(n), Mode::Compact) if self.peek_shows() => {
                // The peek's row is wider than the lyric's: a title and artist.
                NSSize::new(n.width + 2.0 * 90.0, n.height + COMPACT_LYRIC_ROW)
            }
            (Some(n), Mode::Compact) if self.compact_lyric_visible() => {
                NSSize::new(n.width + 2.0 * 46.0, n.height + COMPACT_LYRIC_ROW)
            }
            (Some(n), Mode::Compact) => NSSize::new(n.width + 2.0 * 46.0, n.height),
            (Some(n), Mode::Activity) if self.alert.borrow().is_some() => {
                // Under the notch: the card hangs below the notch's own height.
                let card = self.card_size();
                NSSize::new(card.width.max(n.width + 2.0 * 78.0), n.height + card.height - self.notch_card_lift())
            }
            (None, Mode::Activity) if self.alert.borrow().is_some() => self.card_size(),
            (Some(n), Mode::Activity) => NSSize::new(n.width + 2.0 * self.notch_activity_wing(), n.height),
            (Some(_), Mode::Expanded) => {
                let pad = self.notch_top_pad() + (NOTCH_EXPANDED_PAD - NOTCH_TOP_PAD);
                NSSize::new(NOTCH_EXPANDED_W, pad + TAB_ROW + self.page_h())
            }
            (None, Mode::Compact) => self.floating_compact_size(),
            (None, Mode::Activity) if self.text_only_activity().is_some() => {
                let t = &self.activity.text;
                let old = t.stringValue();
                t.setStringValue(&NSString::from_str(&self.text_only_activity().unwrap_or_default()));
                let w = label_width(t);
                t.setStringValue(&old);
                NSSize::new(CGFloat::from(tok_layout::activity_text_width(w as f32)), CGFloat::from(tok_layout::ACTIVITY.1))
            }
            (None, mode) => {
                let (w, h) = tok_layout::size_for(tok_mode(mode), &self.size_input());
                NSSize::new(CGFloat::from(w), CGFloat::from(h))
            }
        }
    }

    /// What the floating sizes depend on besides the mode (`dyn_style::layout`).
    fn size_input(&self) -> tok_layout::SizeInput {
        tok_layout::SizeInput {
            idle_text_w: self.idle_text_w(),
            lyric_pill: self.lyric_pill_spec(),
            has_lyrics: self.display.borrow().has_lyrics,
            page: tok_page(self.page.get()),
            page_state: Some(self.page_state()),
        }
    }

    /// What the expanded pages' heights depend on (`layout::page_height`).
    fn page_state(&self) -> tok_layout::PageState {
        let d = self.display.borrow();
        tok_layout::PageState {
            has_media: d.has_media,
            lyrics: d.has_lyrics,
            shelf_count: self.shelf.count(),
            translation: d.has_translation,
            battery: d.monitor.battery.is_some(),
            picker: self.extras.picker_rows(&d),
            quota_rows: d.quota_rows.len(),
            dev_rows: crate::dev_page::counts(),
        }
    }

    /// Height of the shown expanded page, without the tab row.
    /// Height of the media page under the tab row (the output picker's room).
    fn media_page_h(&self) -> f32 {
        tok_layout::page_height(Page::Media, self.page_state())
    }

    /// Open / close the output picker (the output button).
    pub fn toggle_picker(&self) {
        let open = !self.extras.is_open() && self.mode() == Mode::Expanded;
        if open && self.page.get() != Page::Media {
            self.set_page(Page::Media);
        }
        let before = self.size_for(Mode::Expanded);
        self.extras.set_open(open);
        self.render_content();
        self.style_secondary(0.0);
        // The Apps list may be taller than the media page: follow it.
        if self.mode() == Mode::Expanded && self.size_for(Mode::Expanded) != before {
            self.apply(Mode::Expanded, true);
        }
    }

    /// `--demo-output=hover`: the picker's second row as under the pointer.
    pub fn demo_picker_hover(&self) {
        self.extras.demo_hover();
        self.render_content();
    }

    /// Studio switched the language: the VoiceOver labels set at build follow
    /// (the play / pause one on the next render).
    fn localize_labels(&self) {
        use crate::accessibility::{label as ax, set_label};
        for (t, name) in self.tabs.iter().zip(ax::TABS) {
            set_label(t, ax::t(name));
        }
        self.dev_badge_restyle();
        set_label(&self.gear, ax::t(ax::SETTINGS));
        set_label(&self.pin, ax::t(ax::KEEP_EXPANDED));
        let rows = &self.expanded.playback_rows;
        set_label(&rows[3], ax::t(ax::PREVIOUS));
        set_label(&rows[5], ax::t(ax::NEXT));
        set_label(&self.expanded.nudge[0], crate::settings::t("lyrics.nudge.earlier"));
        set_label(&self.expanded.nudge[2], crate::settings::t("lyrics.nudge.later"));
        self.extras.localize();
        self.shown_playing.set(None);
        self.shown_slider.set(None);
    }

    /// `--demo-reveal`: the top band as under the pointer (tab glyphs, gear,
    /// pin and the lyric nudge at full strength).
    pub fn demo_reveal(&self) {
        self.set_reveal(true);
    }

    /// Close the output picker if it is open (its "Sound Settings…" row).
    pub fn close_picker(&self) {
        if self.extras.is_open() {
            self.toggle_picker();
        }
    }

    /// Expand on the media page with the picker open on its Apps list (the
    /// mixer's forgotten-mute cue was clicked).
    pub fn show_mixer_apps(&self) {
        if self.mode() != Mode::Expanded {
            self.apply(Mode::Expanded, true);
        }
        if !self.extras.is_open() {
            self.toggle_picker();
        }
        self.set_picker_view(tok_layout::PickerView::Apps);
    }

    /// Show the picker's Outputs or Apps list (a caption was clicked); the
    /// island follows the Apps list's height.
    pub fn set_picker_view(&self, view: tok_layout::PickerView) {
        // Measured before the switch: the page's height follows the view.
        let before = self.size_for(Mode::Expanded);
        if !self.extras.set_view(view) {
            return;
        }
        self.render_content();
        if self.mode() == Mode::Expanded && self.size_for(Mode::Expanded) != before {
            self.apply(Mode::Expanded, true);
        }
    }

    /// Mute toggle of the mixer row in visible `slot`: flips the app at once
    /// and returns the action to send.
    pub fn mixer_mute(&self, slot: usize) -> Option<String> {
        let (key, muted) = {
            let d = self.display.borrow();
            let (_, a) = self.extras.app_at(&d, slot)?;
            (a.key.clone(), !a.muted)
        };
        self.update_mixer_app(&key, |a| a.muted = muted);
        Some(dyn_core::mixer::MixerAction::Mute { key, muted }.encode())
    }

    /// Press (`down`) or drag on a picker slider (the output volume or an
    /// app's level): the slider holds the level under the pointer and the
    /// system / app follows at once. Whether the event was taken.
    fn mixer_from_event(&self, e: &NSEvent, down: bool) -> bool {
        let held_app = self.extras.drag().map(|(key, _)| key);
        let held = match (self.extras.volume_drag(), &held_app) {
            (Some(_), _) => Some(true),
            (None, Some(_)) => Some(false),
            (None, None) => None,
        };
        if !down && held.is_none() {
            return false;
        }
        if self.mode() != Mode::Expanded || self.page.get() != Page::Media || !self.extras.is_open() {
            return false;
        }
        let hit = self.extras.slider_at(e.locationInWindow(), &self.display.borrow(), self.media_page_h(), held);
        let Some(hit) = hit else { return false };
        let (i, f) = match hit {
            SliderHit::Volume(f) => {
                // Whole percent, as the readout shows it.
                let level = (f * 100.0).round() / 100.0;
                if self.extras.volume_drag() != Some(level) {
                    self.extras.set_volume_drag(Some(level));
                    self.render_content();
                    self.host.fire(&format!("output-volume:{level:.2}"));
                }
                return true;
            }
            SliderHit::App(i, f) => (i, f),
        };
        let level = dyn_core::mixer::level_from_fraction(f);
        let key = match (held_app, i) {
            (Some(key), _) => key,
            (None, Some(i)) => match self.display.borrow().mixer.as_ref().and_then(|m| m.apps.get(i)) {
                Some(a) => a.key.clone(),
                None => return false,
            },
            (None, None) => return false,
        };
        if self.extras.drag() != Some((key.clone(), level)) {
            self.extras.set_drag(Some((key.clone(), level)));
            self.render_content();
            self.host.fire(&dyn_core::mixer::MixerAction::Level { key, level }.encode());
        }
        true
    }

    /// A slider was let go: it keeps the level until the system / mixer
    /// reports it.
    fn commit_mixer(&self) {
        if let Some(level) = self.extras.volume_drag() {
            self.extras.set_volume_drag(None);
            {
                let mut d = self.display.borrow_mut();
                // Raising unmutes (`set_volume`); lowering keeps a mute.
                let muted = d.volume.is_some_and(|(was, m)| m && level <= was);
                d.volume = Some((level, muted));
            }
            self.render_content();
            self.host.fire("output-volume-done");
        }
        let Some((key, level)) = self.extras.drag() else { return };
        self.extras.set_drag(None);
        self.update_mixer_app(&key, |a| a.level = level);
    }

    fn update_mixer_app(&self, key: &str, f: impl Fn(&mut dyn_core::mixer::MixerApp)) {
        if let Some(a) = self.display.borrow_mut().mixer.as_mut().and_then(|m| m.apps.iter_mut().find(|a| a.key == key)) {
            f(a);
        }
        self.render_content();
    }

    /// Device id behind the picker's visible row `slot`.
    pub fn picker_device(&self, slot: usize) -> Option<u32> {
        self.extras.device_at(slot)
    }

    /// Wheel over the Dev page: scroll its rows (`steps` + = down). Whether
    /// the page took the wheel (it has more rows than it shows).
    pub fn scroll_dev_page(&self, steps: i32) -> bool {
        if self.mode() != Mode::Expanded || self.page.get() != Page::Dev {
            return false;
        }
        self.dev.scroll(steps, self.page_h() as f32)
    }

    /// A Dev page key while the island has the keyboard: select a row, or
    /// open the selected one (`gestures::dev_key`).
    pub fn dev_key(&self, key: crate::gestures::DevKey) {
        use crate::gestures::DevKey;
        use dyn_style::dev_page::nav::Step;
        if self.mode() != Mode::Expanded || self.page.get() != Page::Dev {
            return;
        }
        let h = self.page_h() as f32;
        match key {
            DevKey::Up => self.dev.select(Step::Up, h),
            DevKey::Down => self.dev.select(Step::Down, h),
            DevKey::Open => {
                if let Some(action) = self.dev.open_selected() {
                    self.host.fire(&action);
                }
            }
        }
    }

    /// `--demo-dev=hover`: a row as under the pointer.
    pub fn demo_dev_hover(&self, slot: usize) {
        self.dev.demo_hover(slot, self.page_h() as f32);
    }

    /// The Dev page is on screen (its clocks tick).
    pub fn dev_page_visible(&self) -> bool {
        self.mode() == Mode::Expanded && self.page.get() == Page::Dev && !self.pages.isHidden()
    }

    /// A second passed on the Dev page: its clocks.
    pub fn dev_page_tick(&self) {
        self.dev.render(self.page_h() as f32, false);
    }

    /// The Dev page's board changed: the badge, and the page (refit while
    /// it shows).
    pub fn dev_page_changed(&self) {
        self.dev_badge_restyle();
        if self.page.get() != Page::Dev {
            return;
        }
        if self.mode() == Mode::Expanded {
            let before = self.pages.frame().size.height;
            let want = self.page_h() + TAB_ROW;
            if (before - want).abs() > 0.5 {
                self.apply(Mode::Expanded, true);
            } else {
                self.dev.render(self.page_h() as f32, false);
            }
            crate::dev_page::kick();
        } else {
            self.dev.render(self.page_h() as f32, false);
        }
    }

    /// Show / hide the Dev tab (Studio, and what feeds it).
    fn set_dev_tab(&self, on: bool) {
        if self.dev_tab.replace(on) == on {
            return;
        }
        self.tabs[4].setHidden(!on);
        self.tab_track.setFrame(flip(tok_layout::tab_track::rect(Page::tabs(on).len()), TAB_ROW));
        if !on && self.page.get() == Page::Dev {
            self.set_page(Page::Media);
        }
        self.dev_badge_restyle();
        if self.mode() == Mode::Expanded {
            self.apply(Mode::Expanded, true);
        }
    }

    /// The Dev tab shows.
    pub fn dev_tab_shown(&self) -> bool {
        self.dev_tab.get()
    }

    /// The dot on the Dev tab: an agent waits for you (the tab shows).
    fn dev_badge_restyle(&self) {
        let waiting = self.dev_tab.get() && crate::dev_page::waiting();
        self.dev_badge.setHidden(!waiting);
        layer(&self.dev_badge).setBackgroundColor(Some(&ask_accent().CGColor()));
        let name = crate::settings::t(dyn_style::dev_page::TAB_KEY);
        let label = if waiting { format!("{name}, {}", crate::settings::t(dyn_style::dev_page::WAITING_BADGE_KEY)) } else { name.to_string() };
        crate::accessibility::set_label(&self.tabs[4], &label);
    }

    /// Wheel over the open picker: scroll its rows (`steps` + = down).
    /// Whether the picker took the wheel.
    pub fn scroll_picker(&self, steps: i32) -> bool {
        if !self.extras.is_open() {
            return false;
        }
        let moved = self.extras.scroll(steps, &self.display.borrow(), self.media_page_h());
        if moved {
            self.render_content();
        }
        true
    }

    fn page_h(&self) -> CGFloat {
        CGFloat::from(tok_layout::page_height(tok_page(self.page.get()), self.page_state()))
    }

    /// Floating idle pill width: fits clock + battery + CPU/RAM text.
    fn idle_width(&self) -> CGFloat {
        CGFloat::from(tok_layout::idle_width(self.idle_text_w()))
    }

    /// The idle island's width: the floating pill's, or the notch plus its
    /// glance wings.
    fn resting_idle_w(&self) -> CGFloat {
        match self.geo.get().notch {
            Some(n) => n.width + 2.0 * CGFloat::from(self.idle_glance.notch_wing()),
            None => self.idle_width(),
        }
    }

    /// Measured width of the idle line: the clock / status text and the
    /// glyphs beside it (`idle_glance`).
    fn idle_text_w(&self) -> f32 {
        self.idle_glance.line_w(self.idle_clock_w())
    }

    /// Measured width of the idle clock / status text alone (0 when empty).
    fn idle_clock_w(&self) -> f32 {
        let label = self.idle.viewWithTag(1).and_then(|v| v.downcast::<NSTextField>().ok());
        label.filter(|l| l.stringValue().length() > 0).map_or(0.0, |l| l.fittingSize().width as f32)
    }

    /// Line count and alignment of the compact text: a lyric pill
    /// (`Some(lines)`) follows the lyric settings, a title is one left line.
    fn set_compact_text_mode(&self, lyric_lines: Option<u8>) {
        use objc2_app_kit::NSTextAlignment;
        let t = &self.compact.text;
        t.setMaximumNumberOfLines(isize::from(lyric_lines.unwrap_or(1)));
        t.setAlignment(match lyric_lines.map(|_| crate::settings::read(|c| c.lyrics.align)) {
            Some(crate::settings::Align::Center) => NSTextAlignment::Center,
            Some(crate::settings::Align::Right) => NSTextAlignment::Right,
            Some(crate::settings::Align::Left) | None => NSTextAlignment::Left,
        });
    }

    /// The floating lyric pill as `dyn_style::layout` sees it: measured line
    /// width and the lyric settings. `None` when no lyric pill shows.
    fn lyric_pill_spec(&self) -> Option<tok_layout::LyricPill> {
        if !self.lyric_pill() {
            return None;
        }
        let (lines, width, icon) = if self.peek_shows() {
            // The peek: one line, as wide as it reads, with the artwork.
            (1, crate::settings::config::PillWidth::Auto, true)
        } else {
            crate::settings::read(|c| (c.lyrics.pill_lines, c.lyrics.pill_width, c.lyrics.show_icon))
        };
        // Measure in the mode the pill draws in: a centred line needs a few
        // points more than a natural-aligned one.
        self.set_compact_text_mode(Some(lines.max(1)));
        let text_w = label_width(&self.compact.text) as f32;
        Some(tok_layout::LyricPill { text_w, lines, width, icon })
    }

    fn radius_for(&self, mode: Mode, size: NSSize) -> CGFloat {
        match (self.geo.get().has_notch(), mode) {
            (true, Mode::Expanded) => 32.0,
            (true, Mode::Compact) if self.compact_lyric_visible() => 14.0,
            (true, _) => 10.0,
            // Apple's island: 44 at <= 160 tall; ours is taller (`EXPANDED_RADIUS`).
            (false, Mode::Expanded) => CGFloat::from(tok_layout::EXPANDED_RADIUS),
            // The ask card is a rounded card, not a capsule (its buttons sit in the corners).
            (false, Mode::Activity) if self.ask_key().is_some() => CGFloat::from(dyn_style::agent::RADIUS),
            (false, _) => size.height / 2.0,
        }
    }

    /// Notch mode attaches to the screen top: only the bottom corners are round.
    fn corners_for(&self) -> CACornerMask {
        if self.geo.get().has_notch() {
            CACornerMask::LayerMinXMinYCorner | CACornerMask::LayerMaxXMinYCorner
        } else {
            CACornerMask::LayerMinXMinYCorner
                | CACornerMask::LayerMaxXMinYCorner
                | CACornerMask::LayerMinXMaxYCorner
                | CACornerMask::LayerMaxXMaxYCorner
        }
    }

    /// Notch displays can't show text in the compact pill (the notch hides the
    /// centre), so the lyric goes in a row below the notch.
    fn compact_lyric_visible(&self) -> bool {
        let notch = self.geo.get().has_notch();
        // The menu bar island keeps the song in the menu bar: a lyric row under
        // it would cover the top of app windows for the whole song. The peek
        // (3–4 s) still shows.
        let menu_bar = self.geo.get().menu_bar;
        // Kept for the whole song (no height jump at every instrumental break);
        // breaks show the title instead, as DynamicRust does.
        let lyrics = notch && !menu_bar && crate::settings::read(|c| c.lyrics.enabled) && {
            let d = self.display.borrow();
            // Paired, media keeps its row whichever side it holds.
            (compact_media(&d) || d.pair.as_ref().is_some_and(|p| p.has_media())) && d.has_lyrics
        };
        notch_lyric_row(notch, self.peek_shows(), lyrics)
    }

    // ------------------------------------------------------------ state

    pub fn mode(&self) -> Mode {
        self.mode.get()
    }

    /// The mode the island rests in when not hovered.
    fn resting_mode(&self) -> Mode {
        let d = self.display.borrow();
        if d.activity.is_some() || self.alert.borrow().is_some() {
            Mode::Activity
        } else if d.has_media || d.timer.is_some() || d.pair.is_some() {
            Mode::Compact
        } else {
            Mode::Idle
        }
    }

    fn hover(&self, inside: bool) {
        if std::env::var_os("DYN_DEBUG").is_some() {
            eprintln!("hover inside={inside} mode={:?}", self.mode());
        }
        self.hover_gen.set(self.hover_gen.get() + 1);
        let was_tucked = self.tucked(self.mode());
        self.hover_inside.set(inside);
        if was_tucked != self.tucked(self.mode()) {
            // Auto-hide: reveal on hover (even with "Open on hover" off), tuck on leave.
            self.apply(self.mode(), true);
        }
        if self.alert_hover(inside) {
            return;
        }
        if !inside {
            self.rim.spot_leave();
            self.release_press();
        }
        let (open, delay_ms) = crate::settings::read(|c| (c.island.hover_open, c.island.hover_delay_ms));
        // Two-stage hover: the resting island bulges (and taps the trackpad), then opens
        // after the delay or on a click; leaving first springs it back.
        self.set_bulge(inside && !(open && delay_ms == 0));
        match (inside, self.mode()) {
            (true, Mode::Idle | Mode::Compact | Mode::Activity) => {
                // Side by side: hover opens the page of the side it entered.
                self.pair_hover.set(self.pair_side_at_pointer());
                if !open {
                    return;
                }
                if delay_ms == 0 {
                    self.open_pair_page();
                    self.apply(Mode::Expanded, true);
                    return;
                }
                self.arm_hover_open(delay_ms);
            }
            (false, Mode::Expanded) => {
                // Pinned: the island stays open (`dyn_style::pin`).
                if dyn_style::pin::collapses_on_leave(self.pinned.get()) {
                    self.apply(self.resting_mode(), true);
                }
            }
            _ => {}
        }
    }

    /// Open after the hover delay if the pointer is still there and no newer
    /// hover event, scroll ([`Island::scroll_seen`]) or other input took its
    /// place. Where a swipe acts (the compact media pill, an activity) the
    /// delay is at least `SWIPE_HOVER_FLOOR_MS`, time for two fingers to land.
    fn arm_hover_open(&self, delay_ms: u32) {
        let gen = self.hover_gen.get();
        let open_gen = self.hover_open_gen.get() + 1;
        self.hover_open_gen.set(open_gen);
        let swipeable = crate::gestures::swipes(self.mode(), self.has_media());
        let delay = crate::gestures::hover_open_delay_ms(delay_ms, swipeable);
        dispatch_after(f64::from(delay) / 1000.0, move || {
            with(|i| {
                let current = i.hover_gen.get() == gen && i.hover_open_gen.get() == open_gen;
                if current && i.mode() != Mode::Expanded && i.mouse_inside() {
                    i.open_pair_page();
                    i.apply(Mode::Expanded, true);
                }
            });
        });
    }

    /// A scroll event over the island: fingers landing on the trackpad (or a
    /// wheel notch) cancel a pending hover-open, so a two-finger swipe on the
    /// compact pill skips the track instead of opening it first; fingers that
    /// rest and lift without scrolling let hover-open count again.
    pub fn scroll_seen(&self, bits: crate::gestures::PhaseBits) {
        use crate::gestures::HoverOnScroll;
        let (phase, moved) = crate::gestures::classify_scroll(bits, self.scroll_moved.get());
        self.scroll_moved.set(moved);
        match crate::gestures::hover_on_scroll(self.mode() == Mode::Expanded, phase) {
            HoverOnScroll::Hold => self.hover_open_gen.set(self.hover_open_gen.get() + 1),
            HoverOnScroll::Rearm => {
                let (open, delay_ms) = crate::settings::read(|c| (c.island.hover_open, c.island.hover_delay_ms));
                if open && delay_ms > 0 && self.hover_inside.get() {
                    self.arm_hover_open(delay_ms);
                }
            }
            HoverOnScroll::Keep => {}
        }
    }

    /// Bulge the resting island under the pointer, or spring it back.
    fn set_bulge(&self, on: bool) {
        let mode = self.mode();
        let springs = motion::springs();
        // Without elastic motion it never bulges (nor stays bulged when that changes).
        let on = on && crate::gestures::bulges(mode, springs.elastic);
        if self.bulged.replace(on) == on {
            return;
        }
        if on {
            crate::input::hover_haptic();
        }
        self.press_spring.set(Some(if on { springs.interactive } else { springs.pop }));
        self.apply(mode, true);
    }

    // ------------------------------------------------------------ input hooks (`crate::input`)

    pub fn panel(&self) -> &NSPanel {
        &self.panel
    }

    /// Keep expanded (the pin) is on.
    pub fn pinned(&self) -> bool {
        self.pinned.get()
    }

    /// Hidden (a fullscreen app, "Hide island").
    pub fn hidden(&self) -> bool {
        self.suppressed.get()
    }

    pub fn page(&self) -> Page {
        self.page.get()
    }

    pub fn has_media(&self) -> bool {
        self.display.borrow().has_media
    }

    /// The island's frame on screen (screen points).
    pub fn screen_rect(&self) -> NSRect {
        self.panel.convertRectToScreen(self.host.convertRect_toView(self.rect_for(self.mode()), None))
    }

    /// The hotkey opened the island: always the island (never an activity's own click,
    /// such as the Done card's Finder reveal).
    pub fn open_from_key(&self) {
        if self.mode() != Mode::Expanded {
            self.hover_gen.set(self.hover_gen.get() + 1);
            self.apply(Mode::Expanded, true);
        }
    }

    /// Esc / the hotkey closed it: it rests (a pinned island stays open).
    pub fn close_from_key(&self) {
        if self.mode() == Mode::Expanded && dyn_style::pin::collapses_on_leave(self.pinned.get()) {
            self.hover_gen.set(self.hover_gen.get() + 1);
            self.apply(self.resting_mode(), true);
        }
    }

    /// The ask card on screen, if one is.
    pub fn ask_ref(&self) -> Option<AgentAsk> {
        self.alert.borrow().as_ref().and_then(|c| c.act.ask.clone())
    }

    /// The session key of the ask card on screen, if one is.
    pub fn ask_key(&self) -> Option<u64> {
        self.ask_ref().map(|a| a.key)
    }

    /// Esc over an ask card: no decision (the agent asks in its terminal).
    /// Returns whether one was up.
    pub fn dismiss_ask(&self) -> bool {
        let Some(a) = self.ask_ref() else { return false };
        self.host.fire(&dyn_style::agent::action(dyn_style::agent::DISMISS_ACTION, a.key, a.ask_id));
        true
    }

    /// The alert card or activity was swiped away: it goes now, not at its deadline.
    pub fn dismiss_activity(&self) {
        let id = self.alert.borrow().as_ref().map(|c| c.act.id).or_else(|| self.display.borrow().activity.as_ref().map(|a| a.id));
        self.drop_alert();
        if let Some(id) = id {
            self.host.fire(&format!("dismiss:{id}"));
        }
        if self.mode() == Mode::Activity {
            self.apply(self.resting_mode(), true);
        }
    }

    fn open_on_click(&self) {
        // Side by side: the side under the press acts (its own click, else
        // it opens on its page).
        let pressed = self.pair_press.take().filter(|_| self.mode() == Mode::Compact).and_then(|s| self.pair_side(s));
        if let Some(side) = pressed {
            if let Some(action) = side.click {
                self.host.fire(&action);
                return;
            }
            if let Some(page) = side.page {
                self.set_page(page);
            }
        }
        // An activity with its own click (a finished download: show it in
        // Finder) takes the click instead of opening the island.
        if self.mode() == Mode::Activity {
            let click = self.alert.borrow().as_ref().map_or_else(
                || self.display.borrow().activity.as_ref().and_then(|a| a.click.clone()),
                |c| c.act.click.clone(),
            );
            if let Some(action) = click {
                self.host.fire(&action);
                return;
            }
        }
        if self.mode() != Mode::Expanded {
            self.hover_gen.set(self.hover_gen.get() + 1);
            self.apply(Mode::Expanded, true);
        }
    }

    // ------------------------------------------------------------ polish

    /// The Activity mode's content root and the other one: the alert card
    /// while one shows, else the activity pill.
    fn activity_roots(&self) -> (&NSView, &NSView) {
        if self.alert.borrow().is_some() {
            (&self.alert_view.root, &self.activity.root)
        } else {
            (&self.activity.root, &self.alert_view.root)
        }
    }

    /// Present `act` as the alert card (`dyn_style::alert`): it dwells
    /// `DWELL` seconds, held while the pointer is over it.
    fn show_alert(&self, act: Activity) {
        let replacing = self.alert.borrow().is_some();
        // A new request (or new content) on the card: its buttons re-arm.
        let before = self.ask_ref();
        if act.ask.is_some() && act.ask != before {
            self.ask_since.set(objc2_quartz_core::CACurrentMediaTime());
        }
        let now = objc2_quartz_core::CACurrentMediaTime();
        let mut dwell = dyn_style::alert::Dwell::start(now, act.dwell.unwrap_or(dyn_style::alert::DWELL));
        if self.mouse_inside() {
            dwell.pause(now);
        }
        let cmd = act.command.as_ref().map(|c| self.measure_command(&act.text, c));
        let action = self.measure_action(&act);
        let came = act.timed.then(|| crate::app::clock_at(std::time::SystemTime::now()));
        *self.alert.borrow_mut() = Some(AlertCard { act, dwell, cmd, action, came });
        self.alert_arrived.set(replacing);
        self.arm_alert();
    }

    /// The compact command card's layout for its texts, measured in the
    /// card's own fonts.
    fn measure_command(&self, title: &str, c: &CommandLook) -> dyn_style::dev::CommandRects {
        let v = &self.alert_view;
        let width = |t: &NSTextField, s: &str| {
            if s.is_empty() {
                return 0.0;
            }
            t.setStringValue(&NSString::from_str(s));
            label_width(t) as f32
        };
        let title_w = width(&v.cmd_title, title);
        let trailing_w = width(&v.cmd_trailing, &c.trailing);
        if c.live.is_some() {
            return dyn_style::dev::live_rects(title_w, trailing_w, c.hint, c.progress.is_some());
        }
        let line_w = width(if c.mono_line { &v.cmd_line } else { &v.subtitle }, &c.line);
        dyn_style::dev::command_rects(title_w, trailing_w, line_w, c.hint)
    }

    /// An action card's layout (`Activity::buttons`: the capsule at the
    /// trailing end, the × on the tile), measured in the card's own fonts;
    /// `None` for other cards.
    fn measure_action(&self, act: &Activity) -> Option<crate::polish::ActionRects> {
        let b = act.buttons.as_ref().filter(|_| act.ask.is_none() && act.command.is_none())?;
        let v = &self.alert_view;
        v.title.setFont(Some(&alert_title_font(act.mono)));
        v.title.setStringValue(&NSString::from_str(&act.text));
        let mut title_w = label_width(&v.title) as f32;
        // The subtitle may be the wider line ("312% CPU · 3 min").
        let sub_text = alert_subtitle(act);
        if !sub_text.is_empty() {
            let old = v.subtitle.stringValue();
            v.subtitle.setStringValue(&NSString::from_str(&sub_text));
            // A long subtitle (release notes) truncates instead of widening the card.
            title_w = title_w.max((label_width(&v.subtitle) as f32).min(200.0));
            v.subtitle.setStringValue(&old);
        }
        let capsule_w = b.primary.as_deref().map(|label| {
            self.dress_primary(label, b.glyph.as_deref());
            v.primary.fittingSize().width.ceil() as f32 + 2.0 * dyn_style::calendar::JOIN_PAD
        });
        Some(crate::polish::action_rects(capsule_w, title_w, alert_subtitle(act).is_empty()))
    }

    /// The action capsule's label and glyph.
    fn dress_primary(&self, label: &str, glyph: Option<&str>) {
        let p = &self.alert_view.primary;
        p.setTitle(&NSString::from_str(label));
        p.setImage(glyph.and_then(|g| symbol(g, 11.0)).as_deref());
    }

    /// The live key of the card up, if it is a live card.
    fn card_live_key(&self) -> Option<u64> {
        live_key(self.alert.borrow().as_ref().map(|c| &c.act))
    }

    /// Whether a live card with `key` is up now (the running card shows:
    /// its output is worth reading often).
    pub fn live_card_showing(&self, key: u64) -> bool {
        self.mode() == Mode::Activity && self.card_live_key() == Some(key)
    }

    /// A live card's update (same `CommandLook::live` key): new content in
    /// place, the dwell running on. Returns whether its size changed.
    fn update_live_card(&self, act: Activity) -> bool {
        let before = self.card_size();
        let cmd = act.command.as_ref().map(|c| self.measure_command(&act.text, c));
        let action = self.measure_action(&act);
        if let Some(card) = self.alert.borrow_mut().as_mut() {
            card.act = act;
            card.cmd = cmd;
            card.action = action;
        }
        self.render_alert();
        self.card_size() != before
    }

    /// (Re-)arm the card's expiry for its dwell's deadline.
    fn arm_alert(&self) {
        let gen = self.alert_gen.get() + 1;
        self.alert_gen.set(gen);
        // An ask card stays until answered (its arbiter entry times it out).
        if self.ask_key().is_some() {
            return;
        }
        let Some(deadline) = self.alert.borrow().as_ref().and_then(|c| c.dwell.deadline()) else { return };
        let wait = (deadline - objc2_quartz_core::CACurrentMediaTime()).max(0.0);
        dispatch_after(wait, move || {
            with(|i| {
                let expired = i.alert.borrow().as_ref().is_some_and(|c| c.dwell.expired(objc2_quartz_core::CACurrentMediaTime()));
                if i.alert_gen.get() == gen && expired {
                    i.drop_alert();
                    if i.mode() == Mode::Activity {
                        i.apply(i.resting_mode(), true);
                    }
                }
            });
        });
    }

    /// The card goes (dwell over, or a HUD took the island).
    fn drop_alert(&self) {
        if self.alert.borrow_mut().take().is_some() {
            self.alert_gen.set(self.alert_gen.get() + 1);
            crate::fx::stop_effects(&self.alert_view.icon);
        }
    }

    /// Hover over a card holds its dwell (leaving runs the rest). Whether
    /// the hover was the card's (no hover-open over an alert).
    fn alert_hover(&self, inside: bool) -> bool {
        let now = objc2_quartz_core::CACurrentMediaTime();
        let shown = self.mode() == Mode::Activity;
        let held = {
            let mut a = self.alert.borrow_mut();
            let Some(card) = a.as_mut() else { return false };
            if inside {
                card.dwell.pause(now);
            } else {
                card.dwell.resume(now);
            }
            inside && shown
        };
        if !inside {
            self.arm_alert();
        }
        self.show_close(inside, true);
        held
    }

    /// An action card's × shows only while the pointer is over the card
    /// (Apple / Rex); hidden it still takes VoiceOver's press.
    fn show_close(&self, on: bool, animate: bool) {
        let l = layer(&self.alert_view.close);
        let to = if on { 1.0 } else { 0.0 };
        if (l.opacity() - to).abs() < f32::EPSILON {
            return;
        }
        if animate {
            motion::fade(&l, to, timing::RIM_FADE, 0.0);
        } else {
            motion::no_actions(|| {
                l.removeAllAnimations();
                l.setOpacity(to);
            });
        }
    }

    /// Fill the card from its activity: the glyph on a tile of its status
    /// tint, the title and the detail (or the status's word).
    fn render_alert(&self) {
        let card = self.alert.borrow();
        let Some(c) = card.as_ref() else { return };
        let (a, v) = (&c.act, &self.alert_view);
        let (r, g, b) = a.status.map_or(a.tint, |s| {
            let (r, g, b, _) = s.tint();
            (r, g, b)
        });
        let cmd = c.cmd.zip(a.command.as_ref());
        // A dev tool's logo takes the glyph's place (`dyn_style::logo`); on
        // the command card the status glyph becomes its badge.
        let logo = a.logo.as_deref().filter(|l| dyn_style::logo::Logo::from_token(l).is_some());
        let pt = match (cmd.is_some(), logo.is_some()) {
            (true, true) => dyn_style::logo::LOGO_PT,
            (true, false) => dyn_style::dev::layout::GLYPH_PT,
            (false, _) => dyn_style::alert::GLYPH_PT,
        };
        // The command card: one tile in every state, the tool's logo (or the
        // terminal glyph) on it and the status as a badge on its corner.
        let cmd_status = cmd
            .and_then(|_| dyn_style::status::Status::ALL.into_iter().find(|s| s.symbol() == a.icon))
            .filter(|s| *s != dyn_style::status::Status::Working);
        let program = if cmd_status.is_some() { dyn_style::dev::FINISHED_ICON } else { a.icon.as_str() };
        let glyph = logo.unwrap_or(if cmd.is_some() { program } else { &a.icon });
        let app_icon = a.app_icon.as_deref().filter(|_| cmd.is_none());
        let shown = match app_icon {
            Some(path) => format!("app:{path}"),
            None => format!("{glyph}@{pt}"),
        };
        if *v.shown_icon.borrow() != shown {
            let img = match app_icon {
                // The icon fills the well (it comes at 32 pt).
                Some(path) => Some(crate::hot::app_icon_image(path, v.tile.frame().size)),
                None => symbol(glyph, CGFloat::from(pt)),
            };
            if let Some(img) = img {
                v.icon.setImage(Some(&img));
                *v.shown_icon.borrow_mut() = shown;
            }
        }
        let neutral = cmd.is_some() && (cmd_status.is_some() || logo.is_some());
        let icon_tint = if neutral { ramp(Label::Primary) } else { color(r, g, b, 1.0) };
        v.icon.setContentTintColor(if app_icon.is_some() { None } else { Some(icon_tint) }.as_deref());
        v.icon.setFrame(NSRect::new(NSPoint::ZERO, v.tile.frame().size));
        let fill = if cmd.is_some() { dyn_style::dev::layout::DISC_ALPHA } else { 0.18 };
        // Behind a logo: the neutral tile (the brand colour carries it); an
        // app icon stands on its own.
        let tile_fill = if app_icon.is_some() {
            color(0.0, 0.0, 0.0, 0.0)
        } else if logo.is_some() || neutral {
            ramp(Label::Quaternary)
        } else {
            color(r, g, b, fill)
        };
        layer(&v.tile).setBackgroundColor(Some(&tile_fill.CGColor()));
        v.badge.setHidden(cmd.is_none() || (logo.is_none() && cmd_status.is_none()));
        let subtitle = alert_subtitle(a);
        v.title.setStringValue(&NSString::from_str(&a.text));
        v.title.setFont(Some(&alert_title_font(a.mono)));
        v.subtitle.setStringValue(&NSString::from_str(&subtitle));
        // The plain card's trailing slot: its value, else the time it came.
        let plain = c.action.is_none() && a.buttons.is_none() && a.ask.is_none() && cmd.is_none() && a.stacked.is_empty();
        let trailing = crate::polish::alert_trailing(a.trailing.as_deref(), c.came.as_deref()).filter(|_| plain);
        v.trailing.setHidden(trailing.is_none());
        let slot_w = match &trailing {
            Some(t) => {
                v.trailing.setStringValue(&NSString::from_str(t));
                let w = crate::polish::trailing_slot_w(label_width(&v.trailing) as f32);
                v.trailing.setFrame(flip(crate::polish::trailing_rect(w), CGFloat::from(dyn_style::alert::SIZE.1)));
                w
            }
            None => 0.0,
        };
        match c.action {
            Some(r) => self.layout_action(&r, a),
            None => self.layout_plain(slot_w, subtitle.is_empty()),
        }
        self.layout_stacked(&a.stacked, c.action.is_none() && a.buttons.is_none() && a.ask.is_none() && cmd.is_none());
        let words = match &trailing {
            Some(t) if !subtitle.is_empty() => format!("{}, {subtitle}, {t}", a.text),
            Some(t) => format!("{}, {t}", a.text),
            None if subtitle.is_empty() => a.text.clone(),
            None => format!("{}, {}", a.text, subtitle),
        };
        // The status badge's tint (the command card's).
        let status_tint = color(r, g, b, 1.0);
        // The ask card: its own layout (`dyn_style::agent`) and the buttons.
        let ask = a.ask.clone();
        let h = self.card_size().height;
        v.subtitle.setHidden(ask.is_some());
        v.command.setHidden(ask.is_none());
        v.code.setHidden(ask.is_none());
        v.caption.setHidden(ask.as_ref().is_none_or(|q| q.always_rule.is_none()));
        v.caption_icon.setHidden(v.caption.isHidden());
        let mut words = words;
        let (tile_r, title_r, sub_r) = match &ask {
            Some(q) => {
                let r = ask_rects(q);
                v.code.setFrame(flip(r.code, h));
                // The accent may have changed since the card was built.
                layer(&v.allow).setBackgroundColor(Some(&ask_accent().CGColor()));
                let place = |b: &NSButton, rect: Option<tok_layout::Rect>, key: &'static str| {
                    b.setHidden(rect.is_none());
                    if let Some(rect) = rect {
                        b.setFrame(flip(rect, h));
                        b.setTitle(&NSString::from_str(crate::settings::t(key)));
                    }
                };
                // The whole command, row by row; what Always Allow saves, spelled out.
                v.command.setStringValue(&NSString::from_str(&q.rows.join("\n")));
                v.command.setFrame(flip(r.detail, h));
                // Laid out in more lines than rows (a glyph wider than its
                // cells): not every character shows, so no Allow.
                let fits = command_fits(&v.command, q.rows.len());
                self.ask_overflow.set(!fits);
                // The rows set a little tighter than `ROW_H`: centre them in the block.
                if fits {
                    if let Some(cell) = v.command.cell() {
                        let need = cell.cellSizeForBounds(NSRect::new(NSPoint::ZERO, NSSize::new(CGFloat::from(r.detail.w), 10_000.0))).height as f32;
                        if need < r.code.h {
                            let y = r.code.y + ((r.code.h - need) / 2.0).round();
                            v.command.setFrame(flip(tok_layout::Rect::new(r.detail.x, y, r.detail.w, need.ceil()), h));
                        }
                    }
                }
                place(&v.allow, r.allow.filter(|_| fits), dyn_style::agent::ALLOW_KEY);
                place(&v.deny, Some(r.deny), dyn_style::agent::DENY_KEY);
                place(&v.always, r.always.filter(|_| fits), dyn_style::agent::ALWAYS_KEY);
                let rule = ask_footnote(q).filter(|_| fits);
                v.caption.setHidden(rule.is_none());
                v.caption_icon.setHidden(rule.is_none());
                if let (Some(c), Some(i), Some(text)) = (r.caption, r.caption_icon, rule.as_ref()) {
                    v.caption.setStringValue(&NSString::from_str(text));
                    v.caption.setFrame(flip(c, h));
                    v.caption_icon.setFrame(flip(i, h));
                }
                v.always.setToolTip(rule.as_deref().map(NSString::from_str).as_deref());
                if let Some(text) = &rule {
                    v.always.setAccessibilityLabel(Some(&NSString::from_str(text)));
                }
                words = format!("{}, {}", a.text, q.rows.join(" "));
                if let Some(text) = &rule {
                    words = format!("{words}. {text}");
                }
                layer(&v.tile).setCornerRadius(CGFloat::from(r.tile_radius));
                (r.tile, r.title, r.detail)
            }
            None => {
                for b in [&v.allow, &v.deny, &v.always] {
                    b.setHidden(true);
                }
                let r = dyn_style::alert::rects();
                layer(&v.tile).setCornerRadius(CGFloat::from(r.tile_radius));
                (r.tile, r.title, r.subtitle)
            }
        };
        v.tile.setFrame(flip(tile_r, h));
        v.icon.setFrame(NSRect::new(NSPoint::ZERO, v.tile.frame().size));
        // Other cards keep the text column `layout_card_buttons` fitted
        // (narrower beside a meeting's Join / ×).
        if ask.is_some() {
            v.title.setFrame(flip(title_r, h));
            v.subtitle.setFrame(flip(sub_r, h));
        }
        // The compact command card: the leading status glyph, the
        // monospaced command, the trailing duration, state and place below.
        v.title.setHidden(cmd.is_some());
        v.cmd_title.setHidden(cmd.is_none());
        v.cmd_trailing.setHidden(cmd.is_none_or(|(_, l)| l.trailing.is_empty()));
        v.cmd_hint.setHidden(cmd.is_none_or(|(r, _)| r.hint.is_none()));
        v.cmd_line.setHidden(cmd.is_none_or(|(_, l)| !l.mono_line));
        v.cmd_bar.setHidden(cmd.is_none_or(|(r, l)| r.bar.is_none() || l.progress.is_none()));
        if let Some((r, look)) = cmd {
            // Program output replaces the state line (VoiceOver still reads both).
            if look.mono_line {
                v.subtitle.setHidden(true);
                v.cmd_line.setStringValue(&NSString::from_str(&look.line));
                v.cmd_line.setFrame(flip(r.line, h));
            }
            if let (Some(bar), Some(p)) = (r.bar, look.progress) {
                v.cmd_bar.setFrame(flip(bar, h));
                let w = CGFloat::from(bar.w) * CGFloat::from(p.clamp(0.0, 1.0));
                let fl = layer(&v.cmd_fill);
                // SMOOTH: the fill glides to each new reading.
                motion::spring_change(&fl, motion::springs().collapse, || {
                    v.cmd_fill.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(w, CGFloat::from(bar.h))));
                });
            }
            let hint_icon = if look.open_hint { dyn_style::dev::OPEN_HINT_ICON } else { dyn_style::dev::FOCUS_HINT_ICON };
            if let Some(img) = symbol(hint_icon, CGFloat::from(dyn_style::dev::layout::HINT_PT)) {
                if v.cmd_hint.image().is_none_or(|on| !std::ptr::eq(&*on, &*img)) {
                    v.cmd_hint.setImage(Some(&img));
                }
            }
            v.tile.setFrame(flip(r.disc, h));
            layer(&v.tile).setCornerRadius(CGFloat::from(r.disc.w * CMD_TILE_RADIUS));
            v.icon.setFrame(NSRect::new(NSPoint::ZERO, v.tile.frame().size));
            if logo.is_some() || cmd_status.is_some() {
                if let Some(img) = symbol(&a.icon, CGFloat::from(dyn_style::logo::BADGE_PT)) {
                    v.badge.setImage(Some(&img));
                }
                v.badge.setContentTintColor(Some(&status_tint));
                v.badge.setFrame(flip(dyn_style::logo::badge_rect(r.disc), h));
            }
            v.cmd_title.setStringValue(&NSString::from_str(&a.text));
            v.cmd_title.setFrame(flip(r.title, h));
            v.cmd_trailing.setStringValue(&NSString::from_str(&look.trailing));
            v.cmd_trailing.setFrame(flip(r.trailing, h));
            v.subtitle.setStringValue(&NSString::from_str(&look.line));
            v.subtitle.setFrame(flip(r.line, h));
            if let Some(hint) = r.hint {
                v.cmd_hint.setFrame(flip(hint, h));
            }
        }
        let words = if ask.is_some() { format!("{words}. {}", crate::settings::t(dyn_style::agent::HINT_KEY)) } else { words };
        crate::accessibility::set_label(&v.root, &words);
    }

    /// A card without buttons: the text column before the trailing slot
    /// (`slot_w`, 0: none), a lone title centred.
    fn layout_plain(&self, slot_w: f32, one_line: bool) {
        let v = &self.alert_view;
        let h = CGFloat::from(dyn_style::alert::SIZE.1);
        let (title, subtitle) = crate::polish::alert_text_rects(slot_w, one_line);
        v.title.setFrame(flip(title, h));
        v.subtitle.setFrame(flip(subtitle, h));
        v.primary.setHidden(true);
        v.close.setHidden(true);
    }

    /// An action card (`polish::action_rects`): the action capsule at the
    /// trailing end on its fill, the × on the tile's corner (hover only).
    fn layout_action(&self, r: &crate::polish::ActionRects, a: &Activity) {
        let v = &self.alert_view;
        let h = CGFloat::from(r.size.1);
        v.title.setFrame(flip(r.title, h));
        v.subtitle.setFrame(flip(r.subtitle, h));
        let Some(b) = a.buttons.as_ref() else { return };
        v.primary.setHidden(r.action.is_none());
        if let (Some(rect), Some(label)) = (r.action, b.primary.as_deref()) {
            self.dress_primary(label, b.glyph.as_deref());
            v.primary.setFrame(flip(rect, h));
            let (cr, cg, cb) = b.fill.unwrap_or_else(|| {
                a.status.map_or(dyn_style::look::SYSTEM_GREEN, |s| {
                    let (r, g, b, _) = s.tint();
                    (r, g, b)
                })
            });
            // The label is white: keep it readable on a pastel status tint.
            let (cr, cg, cb) = dyn_style::look::white_label_fill((cr, cg, cb));
            layer(&v.primary).setBackgroundColor(Some(&color(cr, cg, cb, 0.9).CGColor()));
        }
        v.close.setFrame(flip(r.close, h));
        v.close.setHidden(false);
        v.close.setAccessibilityLabel(Some(&NSString::from_str(&b.close_label)));
        self.show_close(self.mouse_inside(), false);
    }

    /// A Rex card's Later / Mute stacked in the trailing slot
    /// (`dyn_style::alert::buttons`), the text column stopping before it;
    /// hidden on every other card (`on`: the plain alert card).
    fn layout_stacked(&self, stacked: &[(String, String)], on: bool) {
        let v = &self.alert_view;
        let on = on && !stacked.is_empty();
        for (n, b) in v.stacked.iter().enumerate() {
            b.setHidden(!on || n >= stacked.len());
        }
        if !on {
            return;
        }
        let h = CGFloat::from(dyn_style::alert::SIZE.1);
        let r = dyn_style::alert::rects_with(dyn_style::alert::BUTTON_W);
        v.title.setFrame(flip(r.title, h));
        v.subtitle.setFrame(flip(r.subtitle, h));
        let rects = dyn_style::alert::buttons();
        // One button: centred in the slot.
        let one = stacked.len() == 1;
        for (n, (b, (label, _))) in v.stacked.iter().zip(stacked).enumerate() {
            let mut rect = rects[n];
            if one {
                let slot = dyn_style::alert::slot(dyn_style::alert::BUTTON_W);
                rect.y = slot.y + (slot.h - rect.h) / 2.0;
            }
            b.setTitle(&NSString::from_str(label));
            b.setFrame(flip(rect, h));
        }
    }

    /// Take the alert card down now (its entry `id`, or whichever shows) and
    /// let the island rest: a meeting card joined, dismissed or switched off.
    pub fn close_card(&self, id: Option<u64>) {
        let matches = self.alert.borrow().as_ref().is_some_and(|c| id.is_none_or(|id| c.act.id == id));
        if matches {
            self.drop_alert();
            if self.mode() == Mode::Activity {
                self.apply(self.resting_mode(), true);
            }
        }
    }

    /// The card's button was clicked: its action (primary or ×).
    fn card_action(&self, primary: bool) -> Option<String> {
        let card = self.alert.borrow();
        let b = card.as_ref()?.act.buttons.as_ref()?;
        Some(if primary { b.on_primary.clone() } else { b.on_close.clone() })
    }

    /// The card's size: the ask card's (it grows with the command), or the alert card's.
    /// How far a card's content rises into the band under the notch: its own
    /// top margin sat below the notch's height, a tall empty black band
    /// ("too long and big"). A plain or action card's tile is `INSET` from
    /// its top: all but 4 pt of it overlaps, the content stays below the notch (and the
    /// menu bar, where clicks would not reach it). Command and agent cards
    /// already start close to their top: unchanged.
    fn notch_card_lift(&self) -> CGFloat {
        let plain = self.alert.borrow().as_ref().is_some_and(|c| c.cmd.is_none()) && self.ask_ref().is_none();
        // The tile keeps 4 pt below the band.
        if plain { CGFloat::from(dyn_style::alert::INSET) - 4.0 } else { 0.0 }
    }

    /// Each wing of a notch activity: 78 pt, wider for a longer trailing text
    /// ("Camera · Zoom" was cut), at most 150 pt.
    /// The current activity's label when it is text only (no level bar, no
    /// ring): the floating pill then fits it.
    fn text_only_activity(&self) -> Option<String> {
        let d = self.display.borrow();
        let a = d.activity.as_ref()?;
        (a.level.is_none() && a.ring.is_none() && !a.text.is_empty()).then(|| a.text.clone())
    }

    fn notch_activity_wing(&self) -> CGFloat {
        const WING: CGFloat = 78.0;
        // What the right wing shows: a ring's label ("46%"), nothing beside a
        // level bar, else the text.
        let text = self.display.borrow().activity.as_ref().map_or(String::new(), |a| match (&a.ring, a.level) {
            (Some(ring), _) => ring.label.clone(),
            (None, Some(_)) => String::new(),
            (None, None) => a.text.clone(),
        });
        if text.is_empty() {
            return WING;
        }
        let t = &self.activity.text;
        let old = t.stringValue();
        t.setStringValue(&NSString::from_str(&text));
        let w = label_width(t);
        t.setStringValue(&old);
        // The text runs from 14 pt inside the wing to 12 pt before its end.
        (w + 26.0).clamp(WING, 150.0)
    }

    fn card_size(&self) -> NSSize {
        let (cmd, action) = self.alert.borrow().as_ref().map_or((None, None), |c| (c.cmd, c.action));
        let (w, h) = match (self.ask_ref(), cmd) {
            (Some(q), _) => ask_rects(&q).size,
            (None, Some(r)) => r.size,
            (None, None) => action.map_or(dyn_style::alert::SIZE, |r| r.size),
        };
        NSSize::new(CGFloat::from(w), CGFloat::from(h))
    }

    /// A press on the resting island (not on a control): it swells on the
    /// interactive spring; held `ISLAND_PRESS.hold` it opens.
    fn press_island(&self) {
        let springs = motion::springs();
        let mode = self.mode();
        // Side by side: the pressed side's content dips, not the whole island.
        let side = self.pair_press.get().filter(|_| mode == Mode::Compact);
        if let Some(side) = side {
            if self.pair_scaled.replace(Some(side)).is_none() {
                self.press_pair(side, true);
            }
        } else if crate::polish::swells(springs.elastic, mode == Mode::Expanded) && !self.pressed.replace(true) {
            self.press_spring.set(Some(springs.interactive));
            self.apply(mode, true);
        }
        let gen = self.press_gen.get() + 1;
        self.press_gen.set(gen);
        dispatch_after(timing::ISLAND_PRESS.hold, move || {
            with(|i| {
                // A release or a drag bumped the generation.
                if i.press_gen.get() != gen {
                    return;
                }
                let hover_open = crate::settings::read(|c| c.island.hover_open);
                if crate::polish::hold_expands(hover_open, i.mode() == Mode::Expanded, true, false) {
                    // Opened by the hold: the rest of the press neither
                    // drags the open island nor clicks.
                    crate::dock::cancel();
                    i.click_pending.set(false);
                    i.pressed.set(false);
                    i.hover_gen.set(i.hover_gen.get() + 1);
                    i.apply(Mode::Expanded, true);
                }
            });
        });
    }

    /// The press ended (release, drag, pointer gone): the swell springs back.
    fn release_press(&self) {
        self.press_gen.set(self.press_gen.get() + 1);
        if let Some(side) = self.pair_scaled.take() {
            self.press_pair(side, false);
        }
        if self.pressed.replace(false) && self.mode() != Mode::Expanded {
            self.press_spring.set(Some(motion::springs().pop));
            self.apply(self.mode(), true);
        }
    }

    /// The pointer-following rim spot runs (`polish::specular_on`).
    fn specular_on(&self) -> bool {
        let (setting, rim) = crate::settings::read(|c| (c.motion.specular, c.glass.rim_light));
        let black = self.geo.get().has_notch() && self.mode() != Mode::Expanded;
        crate::polish::specular_on(setting, &motion::springs(), crate::accessibility::increase_contrast(), rim && !black)
    }

    /// The pointer moved over the hover area: the spot follows it along the
    /// island's top edge (throttled in `Rim::spot_move`).
    fn pointer_moved(&self, e: &NSEvent) {
        // The Dev page's row under the pointer gets its hover look.
        if self.page.get() == Page::Dev {
            let over = (self.mode() == Mode::Expanded && self.event_in_island(e)).then(|| e.locationInWindow());
            self.dev.hover_at(over, self.page_h() as f32);
        }
        // The open picker's row under the pointer gets its hover look.
        if self.extras.is_open() {
            let over = (self.mode() == Mode::Expanded && self.page.get() == Page::Media && self.event_in_island(e)).then(|| e.locationInWindow());
            let changed = self.extras.hover_at(over, &self.display.borrow(), self.media_page_h());
            if changed {
                self.render_content();
            }
        }
        if !self.specular_on() || !self.event_in_island(e) {
            self.rim.spot_leave();
            return;
        }
        let p = self.host.convertPoint_fromView(e.locationInWindow(), None);
        let r = self.rect_for(self.mode());
        self.rim.spot_move(p.x - r.origin.x, r.size, motion::springs().interactive);
    }

    pub fn display_snapshot(&self) -> Display {
        self.display.borrow().clone()
    }

    pub fn set_display(&self, d: Display) {
        let (old, old_bubble) = {
            let o = self.display.borrow();
            (o.activity.clone(), o.bubble.clone())
        };
        // An ask card lives exactly as long as its request: answered, timed
        // out or covered, it goes (a covered one comes back as an arrival).
        let ask_id = self.alert.borrow().as_ref().filter(|c| c.act.ask.is_some()).map(|c| c.act.id);
        if ask_id.is_some() && d.activity.as_ref().map(|a| a.id) != ask_id {
            self.drop_alert();
        }
        let mut live_resized = false;
        // A statused arrival is presented as the alert card; any other
        // arrival (a HUD) takes the island back from it.
        if let Some(a) = d.activity.as_ref().filter(|a| attention_fires(old.as_ref(), Some(a))) {
            if crate::polish::shows_card(a.status, a.arrival) {
                self.show_alert(a.clone());
            } else {
                self.drop_alert();
            }
        } else if let Some(a) = d.activity.as_ref().filter(|a| live_key(Some(a)).is_some() && live_key(Some(a)) == self.card_live_key()) {
            // A live card's update (a running command's output): in place.
            live_resized = self.update_live_card(a.clone());
        } else if let Some(a) = d.activity.as_ref() {
            // Another notice of the same kind (no arrival) while a card is
            // up: the card takes its content and dwells afresh.
            let card_id = self.alert.borrow().as_ref().map(|c| c.act.id);
            // An ask card back from under a HUD (no arrival) is still a card:
            // its buttons must be there.
            let ask_back = a.ask.is_some() && card_id != Some(a.id);
            if crate::polish::refreshes_card(card_id, a.status, a.id) || ask_back {
                self.show_alert(a.clone());
            }
        }
        self.update_display(d);
        if live_resized && self.mode() == Mode::Activity {
            // The running card grew its progress bar (or lost it).
            self.apply(Mode::Activity, true);
        }
        let (new, new_bubble) = {
            let n = self.display.borrow();
            (n.activity.clone(), n.bubble.clone())
        };
        if bubble_arrives(old_bubble.as_ref(), new_bubble.as_ref()) {
            // An activity arriving straight into the bubble (charging,
            // AirPods beside playing media): say it once.
            if let Some(Bubble::Activity { label, .. }) = &new_bubble {
                crate::accessibility::announce(label);
            }
        }
        if attention_fires(old.as_ref(), new.as_ref()) {
            // Arriving from hidden: bounce as the content lands (half-way
            // through its fade-in), not unseen under the fade.
            // The root the effect lands on (card or pill) decides.
            let carded = self.alert.borrow().is_some();
            let root = if carded { &self.alert_view.root } else { &self.activity.root };
            let shown = unsafe { layer(root).presentationLayer() }.is_some_and(|p| p.opacity() > 0.5);
            let c = timing::CONTENT;
            let delay = if shown && self.mode() == Mode::Activity { 0.0 } else { c.in_delay + c.in_duration / 2.0 };
            // SF Symbol effects where AppKit has them (macOS 14+), else CA.
            let a = new.as_ref().expect("attention_fires: an activity");
            let effect = a.effect.or(a.status.map(|s| s.effect())).unwrap_or(dyn_style::symbol::SymbolEffect::Bounce);
            let icon = if carded { &self.alert_view.icon } else { &self.activity.icon };
            crate::fx::arrival_effect(icon, effect, delay);
        } else if old.is_some() && new.is_none() {
            // The pill went: no pulse (or a pending effect) on its hidden icon.
            crate::fx::stop_effects(&self.activity.icon);
        }
        // VoiceOver: the island replaces the system HUD, so speak activities
        // — on arrival at once, level ticks only as the settled final value.
        let gen = self.announce_gen.get() + 1;
        match announcement(old.as_ref(), new.as_ref()) {
            Announcement::None => {}
            Announcement::Now => {
                self.announce_gen.set(gen); // a pending settle is stale now
                if let Some(a) = &new {
                    crate::accessibility::announce(&a.spoken());
                }
            }
            Announcement::Settled => {
                // Latest only: every tick restarts the wait; the last one
                // speaks — the attached activity's settled value, whatever
                // arrived in the bubble meanwhile (as Windows), as long as
                // the same kind is still attached.
                self.announce_gen.set(gen);
                let kind = new.as_ref().map(|a| speech::kind(&a.icon).to_owned()).unwrap_or_default();
                dispatch_after(ANNOUNCE_SETTLE, move || {
                    with(|i| {
                        if i.announce_gen.get() != gen {
                            return;
                        }
                        let words = i.display.borrow().activity.as_ref().filter(|a| speech::kind(&a.icon) == kind).map(|a| a.spoken());
                        if let Some(w) = words {
                            crate::accessibility::announce(&w);
                        }
                    });
                });
            }
        }
    }

    fn update_display(&self, mut d: Display) {
        // Mid-drag the pointer owns the position; after a release the
        // released position holds until the player reports it.
        let same_track = track_identity(&d) == track_identity(&self.display.borrow());
        let dragging = self.pending_seek.borrow().as_ref().map(|(_, secs)| *secs);
        let held = self.seek_hold.get().and_then(|(target, at)| {
            let rate = if d.rate.is_finite() && d.rate > 0.0 { d.rate } else { 1.0 };
            held_position(d.position, target, at.elapsed().as_secs_f64(), d.playing, rate)
        });
        if held.is_none() || !same_track {
            self.seek_hold.set(None);
        }
        d.position = scrub_position(d.position, dragging.filter(|_| same_track), held.filter(|_| same_track));
        let (old_activity, old_privacy, old_idle, old_bubble) = {
            let o = self.display.borrow();
            (o.activity.clone(), o.privacy, (idle_text(&o), o.idle_glance.clone()), o.bubble.is_some())
        };
        let privacy_changed = old_privacy != d.privacy;
        let idle_changed = old_idle != (idle_text(&d), d.idle_glance.clone());
        let activity_changed = !same_activity(old_activity.as_ref(), d.activity.as_ref());
        let bubble_changed = old_bubble != d.bubble.is_some();
        let old_compact = self.size_for(Mode::Compact);
        let old_expanded = self.size_for(Mode::Expanded);
        let old_pill = self.lyric_pill();
        let old_idle_w = self.resting_idle_w();
        // Side by side: a side whose member changes in place cross-fades
        // (set up before its new content lands).
        let old_pair = self.display.borrow().pair.clone();
        let pair_live = self.mode() == Mode::Compact && on_screen(&self.compact.root);
        self.pair_replacing(old_pair.as_ref(), d.pair.as_ref(), pair_live);
        *self.display.borrow_mut() = d;
        self.render_content();
        self.pair_moved(old_pair.as_ref(), pair_live);
        self.update_rim_color();
        // Text changed but the pill keeps its width: the label update is enough.
        let idle_changed = idle_changed && self.resting_idle_w() != old_idle_w;
        if privacy_changed {
            let mode = self.mode();
            self.layout_dots(mode, self.rect_for(mode), motion::springs().collapse);
        }
        if idle_changed && self.mode() == Mode::Idle && self.resting_mode() == Mode::Idle {
            // The floating idle pill resizes to its text (clock, battery,
            // CPU/RAM); the notch island grows / drops its glance wings.
            self.apply(Mode::Idle, true);
            return;
        }
        if self.mode() == Mode::Compact
            && self.resting_mode() == Mode::Compact
            && (self.size_for(Mode::Compact) != old_compact || self.lyric_pill() != old_pill)
        {
            // Lyric pill stretches to each line; notch island grows its lyric row.
            self.apply(Mode::Compact, true);
            return;
        }
        let mode = self.mode();
        let new_activity = activity_changed && self.display.borrow().activity.is_some();
        if mode == Mode::Expanded && new_activity {
            // A HUD / charging / Bluetooth activity must be visible even while
            // expanded (the system HUD is swallowed); it settles back after.
            self.apply(Mode::Activity, true);
        } else if mode == Mode::Expanded {
            // The page's content height changed (lyric row, "Not playing").
            if self.size_for(Mode::Expanded) != old_expanded {
                self.apply(Mode::Expanded, true);
            }
        } else if mode == Mode::Activity
            && self.resting_mode() != Mode::Activity
            && dyn_style::pin::reopens_after_activity(
                self.mouse_inside(),
                crate::settings::read(|c| c.island.hover_open),
                self.pinned.get(),
            )
        {
            // Activity ended with the pointer still over the island (or the island pinned): reopen.
            self.apply(Mode::Expanded, true);
        } else if self.resting_mode() != mode {
            self.apply(self.resting_mode(), true);
        } else if mode == Mode::Activity && activity_changed {
            // Same mode, new activity: a small bounce re-asserts it.
            self.apply(Mode::Activity, true);
        } else if bubble_changed && mode != Mode::Expanded {
            // A second activity came or went: the bubble splits / merges.
            self.apply(mode, true);
        }
    }

    /// Move to `mode`, springing the shape and cross-fading content.
    pub fn apply(&self, mode: Mode, animate: bool) {
        if mode != Mode::Expanded {
            self.extras.set_open(false);
        }
        if std::env::var_os("DYN_DEBUG").is_some() {
            eprintln!("apply {mode:?} (from {:?})", self.mode());
        }
        // Where the shared elements are on screen before anything moves.
        let morph_before = self.morph_before();
        let prev = self.mode.replace(mode);
        if prev == Mode::Expanded && mode != Mode::Expanded {
            // Closed some way other than the keys (pointer left, a HUD): if the hotkey gave
            // the island the keyboard, it goes back now, not on the next key press.
            crate::input::give_back_keyboard();
        }
        if mode != Mode::Activity {
            // The download pill's ring spins only while the pill is the island.
            self.activity.ring.stop();
        }
        if mode != Mode::Compact {
            // Likewise a side's spinning ring (`layout_pair` resumes it).
            self.pair.lead.stop_ring();
            self.pair.trail.stop_ring();
        }
        let expanding = mode == Mode::Expanded && prev != Mode::Expanded;
        // The motion style's springs (Snappy / Natural / Off), Reduce
        // Motion and the low-power budget, resolved once for this move.
        let springs = motion::springs();
        let press = self.press_spring.take();
        let spring = if !animate {
            Spring { duration: 0.001, bounce: 0.0 }
        } else if let Some(s) = press {
            // A press swell / release (`press_island`).
            s
        } else {
            springs.for_mode(mode)
        };

        let frame = self.align(self.rect_for(mode));
        // The shape's height on screen before this move (collapse content timing).
        let shown_h = {
            let bl = layer(&self.body);
            unsafe { bl.presentationLayer() }.map_or(bl.bounds().size.height, |p| p.bounds().size.height)
        };
        let radius = self.radius_for(mode, frame.size);
        let corners = self.corners_for();

        // Split island: is the bubble out, and where is it on its travel?
        let out = split::bubble_out(mode, self.display.borrow().bubble.is_some(), self.tucked(mode));
        let to_t = if out { 1.0 } else { 0.0 };
        let now = objc2_quartz_core::CACurrentMediaTime();
        let (travel_now, travel_vel) = self.travel.get().state(now);
        let travels = animate && split::travels(travel_now, travel_vel, to_t);
        let was_split = self.split_on.get();
        let attach = split::needs_mask(out, travel_now, was_split);
        // Only the bubble moves: the activity spring (gooey). Its overshoot
        // is safe: a broken neck is a point inside the bubble
        // (`dyn_style::split::metaball`).
        let spring = if travels && prev == mode { springs.pop } else { spring };
        let reach = if attach { split::REACH } else { 0.0 };
        let bounds = NSRect::new(NSPoint::ZERO, frame.size);
        // While an alert card shows, its content is the Activity mode's root
        // (the pill's goes out, and the other way round).
        let (act_root, act_other) = self.activity_roots();
        let views: [(&NSView, Mode); 4] = [
            (&self.idle, Mode::Idle),
            (&self.compact.root, Mode::Compact),
            (&self.pages, Mode::Expanded),
            (act_root, Mode::Activity),
        ];

        // Everything inside the shape springs with it, as one group led by the
        // body (shared spring and velocity → no gap opens between the shape and
        // its glass, black layer, rim or content, even when retargeted).
        // Content roots stay pinned to the shape's top centre — where the
        // island hangs from — so content holds still on screen while the shape
        // morphs around it.
        let bl = layer(&self.body);
        let kl = layer(&self.black);
        let root_layers: Vec<Retained<CALayer>> = views.iter().map(|(v, _)| layer(v)).collect();
        // The content clip moves with the body through its bounds origin, and
        // its mask is the shape — both in the group, so content stays clipped
        // to exactly what is on screen. The mask is attached for the move and
        // dropped once shape and content are at rest (below).
        let cl = layer(&self.clip);
        let mut members: Vec<&CALayer> = vec![&bl, &kl, &cl, &self.clip_mask];
        members.extend(self.rim.layers());
        members.extend(root_layers.iter().map(|l| &**l));
        let incoming = views.iter().position(|&(_, m)| m == mode).unwrap_or(0);
        let incoming_visible = unsafe { root_layers[incoming].presentationLayer() }.is_some_and(|p| p.opacity() > 0.01);
        let page_layers: Vec<Retained<CALayer>> = if pages_children_spring(mode, incoming_visible) {
            let shelf_view: &NSView = &self.shelf;
            let timer_view: &NSView = &self.timer;
            [&*self.tabbar, &*self.expanded.root, shelf_view, timer_view, &*self.system.root].map(layer).into()
        } else {
            Vec::new()
        };
        members.extend(page_layers.iter().map(|l| &**l));
        // The morph layer holds host coordinates: its frame tracks the clip's
        // bounds origin on the same spring, so the two cancel on screen.
        members.push(&self.morph);
        let mut group = motion::Group::take(&members);
        let shown = group.bounds_of(&bl).map_or(frame.size, |b| b.size);
        let old_size = self.body.frame().size;
        let old_roots: Vec<NSRect> = views.iter().map(|(v, _)| v.frame()).collect();
        // The glass can't spring: NSGlassEffectView renders through internal
        // (SwiftUI) layers laid out at its model size, so springing its backing
        // layer would leave the material at the target size at once — a gap
        // while the shape is still bigger. Instead it covers both the on-screen
        // and the target shape (plus room for overshoot) while the spring runs;
        // the body clips it to the shape. It is trimmed to the shape once settled.
        // (Reduce Motion: no spring, so the glass goes straight to the shape.)
        let in_flight = animate && !springs.fade;
        let glass = glass_size(shown, frame.size, self.glass.frame().size, in_flight);
        // A bubble may be out: the material reaches past the island's right
        // end (the split mask trims it), and square (the mask rounds it).
        let merge = attach && self.glass_merge.is_some();
        let glass = if merge {
            // `--glass-merge`: no mask trims the material, so it is the island.
            frame.size
        } else if attach {
            NSSize::new(glass.width.max(shown.width.max(frame.size.width) + reach), glass.height)
        } else {
            glass
        };
        let glass_radius = glass_corner_radius(glass == frame.size, radius, corners == ALL_CORNERS);
        let gen = self.apply_gen.get() + 1;
        self.apply_gen.set(gen);
        motion::no_actions(|| {
            if cl.mask().is_none() {
                unsafe { cl.setMask(Some(&self.clip_mask)) };
            }
            bl.setMaskedCorners(corners);
            self.body.setFrame(frame);
            self.clip.track(frame);
            self.morph.setFrame(CGRect::new(clip_bounds_origin(frame), self.space()));
            self.clip_mask.setFrame(bounds);
            self.clip_mask.setCornerRadius(radius);
            self.clip_mask.setMaskedCorners(corners);
            bl.setCornerRadius(radius);
            self.glass.setFrame(NSRect::new(NSPoint::ZERO, glass));
            self.set_glass_radius(glass_radius);
            let black_w = frame.size.width + if merge { 0.0 } else { reach };
            self.black.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(black_w, frame.size.height)));
            if self.glass_merge.is_some() {
                // Unmasked (merge): the dim layer rounds itself to the island.
                kl.setCornerRadius(if merge { radius } else { 0.0 });
                kl.setMasksToBounds(merge);
            }
            self.rim.set_geometry(bounds, radius, corners);
            self.layout_content(mode, frame.size);
            for (n, (v, m)) in views.iter().enumerate() {
                if *m != mode {
                    v.setFrame(self.align(pin_top_centre(old_roots[n], old_size, frame.size)));
                }
            }
            if attach {
                // The split path (set below, same transaction) shapes the
                // body. Last: AppKit re-clips a resized view's layer.
                self.body.setClipsToBounds(false);
                bl.setMasksToBounds(false);
                if !was_split {
                    if !merge {
                        unsafe { bl.setMask(Some(&self.split_mask)) };
                    }
                    self.split_on.set(true);
                }
            }
        });
        if !incoming_visible {
            // Coming in from invisible: start where it already lines up with the
            // on-screen shape, not from wherever it was last shown.
            let target = views[incoming].0.frame();
            group.start_from_frame(&root_layers[incoming], pin_top_centre(target, frame.size, shown));
        }
        let body_moves = group.moved();
        let shown_radius = group.radius_of(&bl).unwrap_or(radius);
        // Expand widens, then drips down; collapse retracts the height first
        // (`polish::axes`). Everything after rides the height's spring.
        let axes = crate::polish::stagger(springs.elastic, animate, attach, prev == Mode::Expanded, mode == Mode::Expanded)
            .map(|expanding| crate::polish::axes(spring, expanding));
        let velocity = match axes {
            Some(a) => group.spring_axes(a.w, a.h, a.h_delay),
            None => group.spring(spring),
        };
        let (spring, h_lag) = axes.map_or((spring, 0.0), |a| (a.h, motion::secs(a.h_delay)));
        let split_move = SplitMove { out, to_t, now, travel_now, travels, attach, was_split, body_moves, shown, shown_radius };
        let (split_outline, split_velocity) = self.layout_split(&split_move, frame, radius, spring, velocity, animate);
        // Shape settled, outgoing content hidden, incoming content faded in:
        // nothing overhangs the shape any more, so drop the mask. (Lyric
        // slides at rest are clipped by their own labels, see `push_transition`.)
        let hold = (h_lag + motion::settle_secs(spring, velocity)).max(motion::secs(content_settle(&timing::CONTENT)));
        dispatch_after(hold, move || {
            with(|i| {
                if i.apply_gen.get() == gen {
                    motion::no_actions(|| unsafe { layer(&i.clip).setMask(None) });
                }
            });
        });
        if glass != frame.size || attach {
            let settle = h_lag + motion::settle_secs(spring, velocity).max(motion::settle_secs(spring, split_velocity));
            dispatch_after(settle, move || {
                with(|i| {
                    if i.apply_gen.get() != gen {
                        return;
                    }
                    if out {
                        // Split at rest: the material keeps covering the bubble
                        // (`--glass-merge`: no split mask, so the island's glass
                        // keeps its own shape; the bubble has its own glass).
                        let (size, r) = settled_split_glass(merge, bounds.size, radius, corners == ALL_CORNERS);
                        motion::no_actions(|| {
                            i.glass.setFrame(NSRect::new(NSPoint::ZERO, size));
                            i.set_glass_radius(r);
                        });
                        i.bubble_hairline(crate::accessibility::increase_contrast() && !i.geo.get().has_notch());
                    } else {
                        // At rest: the glass takes the exact shape, and its
                        // own (continuous) corners so Liquid Glass lenses the edge.
                        let r = glass_corner_radius(true, radius, corners == ALL_CORNERS);
                        motion::no_actions(|| {
                            i.detach_split(bounds);
                            i.glass.setFrame(bounds);
                            i.set_glass_radius(r);
                        });
                    }
                    i.close_rim_cut(gen);
                });
            });
        }

        // Material: notch compact/idle = pure black (merges with the hardware notch);
        // everything else = glass.
        // Reduce Transparency: a solid fill instead of glass.
        let black = self.geo.get().has_notch() && mode != Mode::Expanded;
        let solid = crate::accessibility::reduce_transparency();
        self.set_solid(solid);
        let high_contrast = crate::accessibility::increase_contrast();
        // While split, the black layer also carries the solid fill (the
        // body's own background covers the island only, not the bubble).
        let fill = fill_color(black, solid, attach);
        motion::no_actions(|| kl.setBackgroundColor(Some(&fill.CGColor())));
        let dim = fill_opacity(black, solid, self.shape_dim(mode), high_contrast, attach);
        motion::fade(&kl, dim, timing::BLACK_FADE, if black { timing::BLACK_FADE_DELAY } else { 0.0 });
        let (rim_on, glint_on, shadow_on) = crate::settings::read(|c| (c.glass.rim_light, c.glass.glint, c.glass.shadow));
        // Shadow only under glass (the notch-black island merges with the bezel).
        self.layout_shadow(frame, &split_outline, spring, split_velocity, shadow_on && !black && !self.tucked(mode));
        self.rim.set_visible(!black && rim_on);
        // Bigger glass, a brighter edge (`look::rim_for`), on the shape's spring.
        let gain = dyn_style::look::rim_for((frame.size.width as f32, frame.size.height as f32)).stops[0].1 / RIM.stops[0].1;
        self.rim.set_gain(gain as f32, spring, springs.fade);
        self.rim.set_stroke(high_contrast && !black);
        if prev != mode {
            // The pointer spot belongs to the shape it was on.
            self.rim.spot_leave();
        }
        self.update_rim_color();
        // An alert card replacing another in place also shines (Rex).
        let alert_arrived = self.alert_arrived.replace(false);
        let new_activity = mode == Mode::Activity && (prev != Mode::Activity || alert_arrived);
        let still = !springs.glint || high_contrast;
        if glint_fires(animate && (expanding || new_activity), rim_on && glint_on && !black, still) {
            self.rim.sweep(bounds, radius);
        } else if still {
            self.rim.stop_sweep();
        }

        // Content transition (fade + scale + blur). Incoming content waits for
        // the shape to open.
        let no_delay = ContentTransition { in_delay: 0.0, ..timing::CONTENT };
        // A HUD / alert arriving grows out of the island (scale 0.6 → 1, blur
        // off at rest) instead of the plain content cross-fade.
        let materialize = crate::polish::materialize(timing::Materialize::under(&springs));
        for (v, m) in views {
            let on = m == mode;
            v.setHidden(false);
            if on {
                let t = if !animate {
                    no_delay
                } else if m == Mode::Activity && (prev != Mode::Activity || alert_arrived) {
                    materialize
                } else if prev == Mode::Expanded && m == Mode::Compact && !springs.fade {
                    // Collapse: the compact content resolves as the shape
                    // nears its height, not at its final place while the
                    // shape is still tall around the flying art (shape first).
                    let h = crate::polish::axes(spring, false).h;
                    let delay = crate::polish::collapse_content_delay(h, shown_h, frame.size.height);
                    ContentTransition { in_delay: delay, in_duration: 0.2, ..timing::CONTENT }
                } else {
                    timing::CONTENT
                };
                if animate && m == Mode::Activity && prev == Mode::Activity && alert_arrived {
                    // A new card over a visible one: it materializes again
                    // (`content_in` would settle where it already is).
                    motion::content_replay(&layer(v), &t);
                } else {
                    motion::content_in(&layer(v), &t);
                }
            } else {
                motion::content_out(&layer(v), &timing::CONTENT);
            }
        }
        if !act_other.isHidden() {
            motion::content_out(&layer(act_other), &timing::CONTENT);
        }
        // Artwork and title fly from their old rects to their new ones.
        self.layout_morph(prev, mode, animate, spring, &morph_before);
        // Hide inactive views after the fade so they never catch clicks.
        let token = mode;
        let hide = move || {
            with(|i| {
                if i.mode() == token {
                    let (act_root, act_other) = i.activity_roots();
                    for (v, m) in [
                        (&*i.idle, Mode::Idle),
                        (&*i.compact.root, Mode::Compact),
                        (&*i.pages, Mode::Expanded),
                        (act_root, Mode::Activity),
                    ] {
                        v.setHidden(m != token);
                    }
                    act_other.setHidden(true);
                    // Collapsed: the marquee stops once the content has faded.
                    i.update_title();
                }
            });
        };
        dispatch_after(motion::secs(HIDE_AFTER), hide);
        if mode == Mode::Expanded {
            self.update_title();
        }

        self.layout_dots(mode, frame, spring);
        self.update_tracking(mode);
        self.sync_progress();
        // The System page is sampled only while it is on screen.
        if prev != mode {
            self.host.fire("sampling");
        }
    }

    /// The "Up Next" peek is on (media in the compact island).
    fn peek_shows(&self) -> bool {
        let d = self.display.borrow();
        // Paired: no peek (a 3–4 s extra beside two activities).
        compact_media(&d) && d.peek.is_some() && d.pair.is_none()
    }

    /// A lyric line (or the peek, sized the same way) is showing in the
    /// floating compact pill.
    fn lyric_pill(&self) -> bool {
        if self.geo.get().has_notch() {
            return false;
        }
        if self.peek_shows() {
            return true;
        }
        if !crate::settings::read(|c| c.lyrics.enabled) {
            return false;
        }
        let d = self.display.borrow();
        compact_media(&d) && d.lyric.as_deref().is_some_and(|l| !l.trim().is_empty())
    }

    /// Floating compact pill (`dyn_style::layout::compact_size`): 250×34 for a
    /// title; as a lyric pill it follows the lyric settings (width Auto =
    /// art + gap + measured line + gap + equalizer, lines 1–3, icon).
    fn floating_compact_size(&self) -> NSSize {
        use crate::settings::config::PillWidth;
        let (w, h) = if self.display.borrow().pair.is_some() {
            // Side by side: always the title pill's width (a lyric pill with
            // width Auto springs to it); a leading lyric keeps its height.
            dyn_style::pair::pill_size(self.lyric_pill_spec())
        } else {
            tok_layout::compact_size(self.lyric_pill_spec())
        };
        // The peek widens the pill, never narrows it below the title pill.
        let w = if self.peek_shows() { w.max(tok_layout::compact_size(None).0) } else { w };
        // Keep room for the shadow and privacy dots inside the *scaled* panel too.
        let max = (self.space().width - 80.0).max(PillWidth::MIN);
        NSSize::new(CGFloat::from(w).min(max), CGFloat::from(h))
    }

    /// The System Monitor page is on screen (expanded on it, not hidden for a
    /// fullscreen app): the controller samples CPU / RAM only then (and for the idle pill).
    pub fn system_page_visible(&self) -> bool {
        !self.suppressed.get() && dyn_style::sysmon::system_page_visible(self.mode(), self.page.get())
    }

    /// The floating idle pill (which shows battery / CPU & RAM) is what rests on screen.
    pub fn shows_idle_status(&self) -> bool {
        !self.geo.get().has_notch() && self.resting_mode() == Mode::Idle
    }

    /// Privacy dots just right of the island (after the minimal bubble if shown).
    fn layout_dots(&self, mode: Mode, island: NSRect, spring: Spring) {
        let (cam, mic) = self.display.borrow().privacy;
        let enabled = crate::settings::read(|c| c.island.privacy_dots);
        let show = enabled && (cam || mic) && mode != Mode::Expanded && !self.tucked(mode);
        let bubble = split::bubble_out(mode, self.display.borrow().bubble.is_some(), self.tucked(mode));
        let x = island.origin.x + island.size.width + 6.0 + if bubble { BUBBLE + 10.0 } else { 0.0 };
        let band = island.size.height.min(32.0);
        let y = island.origin.y + island.size.height - band / 2.0 - 3.0;
        let n = cam as u8 + mic as u8;
        let w = if n == 2 { 16.0 } else { 6.0 };
        let dl = layer(&self.dots);
        let frame = self.align(NSRect::new(NSPoint::new(x, y), NSSize::new(w, 6.0)));
        motion::spring_change(&dl, spring, || self.dots.setFrame(frame));
        // Plain sublayers: without this, frame and hidden would animate implicitly.
        motion::no_actions(|| {
            self.dot_cam.setFrame(CGRect::new(CGPoint::ZERO, CGSize::new(6.0, 6.0)));
            self.dot_cam.setHidden(!cam);
            self.dot_mic.setFrame(CGRect::new(CGPoint::new(if cam { 10.0 } else { 0.0 }, 0.0), CGSize::new(6.0, 6.0)));
            self.dot_mic.setHidden(!mic);
        });
        let was = dl.opacity() > 0.5;
        motion::fade(&dl, if show { 1.0 } else { 0.0 }, timing::DOTS, 0.0);
        crate::privacy_cue::dots_shown(&self.dots, show, was, &self.display.borrow().privacy_text);
    }

    /// The island as the split path sees it: its size and corners, and the
    /// row the bubble centres on (the notch row on a notch display).
    fn split_island(&self, size: NSSize, radius: CGFloat) -> split::Island {
        let notch = self.geo.get().notch;
        split::Island {
            w: size.width,
            h: size.height,
            radius,
            corners: if notch.is_some() { crate::shape::Corners::BOTTOM } else { crate::shape::Corners::ALL },
            band: notch.map_or(size.height, |n| n.height),
        }
    }

    /// Spring the split outline (island + bubble + bridge) to the bubble's
    /// travel end: the body's mask while attached, the shadow's path always
    /// (returned, with the path's initial velocity). The bubble content and
    /// the path move on one progress curve: the body's velocity while the
    /// body moves (so the outline stays on the springing glass, rim and
    /// content), else the bubble's own carried travel velocity. Merge = the
    /// bubble springs into the island's right end while the neck widens;
    /// split = the reverse. Reduce Motion: no neck, a cross-fade.
    fn layout_split(&self, m: &SplitMove, frame: NSRect, radius: CGFloat, spring: Spring, body_v: f64, animate: bool) -> (Vec<crate::shape::El>, f64) {
        let island = self.split_island(frame.size, radius);
        let outline = split::outline(island, m.to_t);
        let reduce = motion::fades();
        let real = motion::real(spring);
        let travel_v = if m.travels { self.travel.get().retarget(m.now, m.to_t, real).initial_velocity_ratio() } else { 0.0 };
        let v = split::path_velocity(m.body_moves, body_v, travel_v);
        self.travel.set(if m.travels && !reduce {
            dyn_style::SpringTrack { spring: real, start: m.now, from: m.travel_now, to: m.to_t, v0: v * (m.to_t - m.travel_now) }
        } else {
            dyn_style::SpringTrack { spring: real, start: m.now, from: m.to_t, to: m.to_t, v0: 0.0 }
        });

        if m.attach {
            let to = crate::shape::build(&outline, (0.0, 0.0));
            let shown = self.split_island(m.shown, m.shown_radius);
            let from = if m.was_split {
                unsafe { self.split_mask.presentationLayer() }.and_then(|p| p.downcast::<objc2_quartz_core::CAShapeLayer>().ok()).and_then(|p| p.path())
            } else {
                None
            }
            .unwrap_or_else(|| crate::shape::build(&split::outline(shown, m.travel_now), (0.0, 0.0)).into());
            motion::no_actions(|| self.split_mask.setPath(Some(&to)));
            motion::spring_path(&self.split_mask, "path", spring, v, &from, &to);

            // The rim's right cap would be a seam inside the merged shape:
            // cut it while the bubble crosses it (closed again at rest).
            let cut_on = self.rim_cut.mask().is_some();
            if (m.travels || cut_on) && !reduce {
                let to = crate::shape::build(&split::rim_cut(island, true), (0.0, 0.0));
                let from = if cut_on {
                    unsafe { self.rim_cut_mask.presentationLayer() }.and_then(|p| p.downcast::<objc2_quartz_core::CAShapeLayer>().ok()).and_then(|p| p.path())
                } else {
                    None
                }
                // Newly cut: open at once (the bubble starts right under the cap).
                .unwrap_or_else(|| crate::shape::build(&split::rim_cut(shown, true), (0.0, 0.0)).into());
                motion::no_actions(|| {
                    self.rim_cut_mask.setPath(Some(&to));
                    unsafe { self.rim_cut.setMask(Some(&self.rim_cut_mask)) };
                });
                motion::spring_path(&self.rim_cut_mask, "path", spring, v, &from, &to);
            }
        }
        if reduce && m.travels && !m.body_moves {
            // Only the bubble changed: the lift's picture cross-fades (the
            // group fades it when the body moves).
            if let motion::Motion::Fade { duration } = motion::motion_for(spring, true) {
                cross_fade(&self.lift, duration);
            }
        }

        // The bubble's content rides on its circle.
        let b = island.bubble(m.to_t);
        let target = self.align(NSRect::new(NSPoint::new(frame.origin.x + b.origin.x, frame.origin.y + b.origin.y), b.size));
        let bl = layer(&self.bubble);
        let group = motion::Group::take(&[&bl]);
        motion::no_actions(|| self.bubble.setFrame(target));
        if let Some(gm) = &self.glass_merge {
            // `--glass-merge`: the bubble's own glass, at its travel's end in
            // the body (the container merges it with the island's glass).
            // Glass views can't spring (see `apply`): it moves at once.
            motion::no_actions(|| {
                gm.bubble.setFrame(self.align(NSRect::new(b.origin, b.size)));
                gm.bubble.setHidden(!m.out);
            });
        }
        if animate && !reduce {
            group.spring_with(spring, v);
        } else {
            motion::no_actions(|| bl.removeAllAnimations());
        }
        if (bl.opacity() > 0.5) != m.out {
            // Materializes out of the island (scale 0.6 -> 1 from its left
            // edge, blur gone at rest); goes back the same way.
            let mat = crate::polish::materialize(timing::Materialize::under(&motion::springs()));
            let t = ContentTransition { in_duration: timing::BUBBLE_IN, in_delay: timing::BUBBLE_IN_DELAY, out_duration: timing::BUBBLE_OUT, ..mat };
            motion::content_about(&bl, &t, m.out, (0.0, 0.5));
        }
        // Increase Contrast hairline: only around a bubble resting out (a
        // second edge while it docks or travels); `apply`'s settle puts it back.
        if m.travels || !m.out {
            self.bubble_hairline(false);
        }
        if !m.attach && self.rim_cut.mask().is_some() {
            // No bubble any more: a rim cut left by an interrupted settle goes.
            motion::no_actions(|| unsafe { self.rim_cut.setMask(None) });
        }
        // VoiceOver: the bubble is an element (its second activity) while out.
        self.bubble.setAccessibilityElement(m.out);
        if m.out {
            if let Some(label) = bubble_label(&self.display.borrow()) {
                crate::accessibility::set_label(&self.bubble, &label);
            }
        }
        (outline, v)
    }

    /// At rest with the bubble docked: the body clips to its own shape again
    /// (the split mask would cost an offscreen pass per frame) and the black
    /// layer covers just the island. Call inside `no_actions`.
    fn detach_split(&self, bounds: NSRect) {
        if !self.split_on.replace(false) {
            return;
        }
        let bl = layer(&self.body);
        unsafe { bl.setMask(None) };
        self.body.setClipsToBounds(true);
        bl.setMasksToBounds(true);
        self.black.setFrame(bounds);
        let black = self.geo.get().has_notch() && self.mode() != Mode::Expanded;
        let solid = crate::accessibility::reduce_transparency();
        let kl = layer(&self.black);
        kl.removeAnimationForKey(&NSString::from_str("fade"));
        kl.setBackgroundColor(Some(&fill_color(black, solid, false).CGColor()));
        kl.setOpacity(fill_opacity(black, solid, self.glass_dim.get(), crate::accessibility::increase_contrast(), false));
    }

    /// At rest: close the rim cut (the right cap's rim draws back in), then
    /// drop its mask — unless a newer `apply` (`gen`) owns it by then.
    fn close_rim_cut(&self, gen: u64) {
        if self.rim_cut.mask().is_none() {
            return;
        }
        let size = self.body.frame().size;
        let island = self.split_island(size, self.radius_for(self.mode(), size));
        let to = crate::shape::build(&split::rim_cut(island, false), (0.0, 0.0));
        let from = unsafe { self.rim_cut_mask.presentationLayer() }
            .and_then(|p| p.downcast::<objc2_quartz_core::CAShapeLayer>().ok())
            .and_then(|p| p.path());
        motion::no_actions(|| self.rim_cut_mask.setPath(Some(&to)));
        if let Some(from) = from {
            motion::ease_path(&self.rim_cut_mask, "path", timing::RIM_FADE, &from, &to);
        }
        dispatch_after(motion::secs(timing::RIM_FADE), move || {
            with(|i| {
                if i.apply_gen.get() == gen {
                    motion::no_actions(|| unsafe { i.rim_cut.setMask(None) });
                }
            });
        });
    }

    /// The bubble's own Increase Contrast hairline (the metaball path is fill
    /// only); never over the notch-black bubble, like the island's stroke.
    fn bubble_hairline(&self, on: bool) {
        let w = if on { dyn_style::look::HC.stroke_width } else { 0.0 };
        let l = layer(&self.bubble);
        if (l.borderWidth() - w).abs() > 1e-3 {
            motion::no_actions(|| l.setBorderWidth(w));
        }
    }

    /// The bubble's content: the artwork, or the timer / activity symbol.
    fn render_bubble(&self) {
        let d = self.display.borrow();
        let Some(b) = d.bubble.as_ref() else { return };
        let (icon, tint) = match b {
            Bubble::Media => (None, None),
            Bubble::Timer => (Some("timer"), Some(SYSTEM_ORANGE)),
            Bubble::Activity { icon, tint, .. } => (Some(icon.as_str()), Some(*tint)),
        };
        self.bubble_art.setHidden(icon.is_some());
        self.bubble_icon.setHidden(icon.is_none());
        if let (Some(name), Some((r, g, b))) = (icon, tint) {
            if let Some(img) = symbol(name, BUBBLE_GLYPH_PT) {
                self.bubble_icon.setImage(Some(&img));
            }
            self.bubble_icon.setContentTintColor(Some(&color(r, g, b, 1.0)));
        }
    }

    // ------------------------------------------------------------ side by side

    /// Lay the pair out in the compact island of `size` (`band_h`: the
    /// notch row the wings sit in; `pill`: a leading lyric pill). Media on
    /// the leading side keeps the compact art / title (the title stops before
    /// the trailing segment; under a notch the art and equalizer move into the
    /// left wing); any other leading side and the trailing side are
    /// `pair_slots`.
    fn layout_pair(&self, size: NSSize, band_h: CGFloat, pill: Option<tok_layout::LyricPill>) {
        let d = self.display.borrow();
        let Some(p) = d.pair.as_ref() else { return };
        let (w, h) = (size.width as f32, size.height as f32);
        let scale = self.panel.backingScaleFactor();
        let r = |rect| self.align(flip(rect, size.height));
        let lead_media = p.leading.is_media();
        let g = dyn_style::pair::GLYPH;
        match self.geo.get().notch {
            Some(n) => {
                let band = band_h as f32;
                let rects = dyn_style::pair::notch_pair_rects(n.width as f32, band, p.leading.wide(), p.trailing.wide());
                let wing = dyn_style::pair::notch_wing(p.any_wide());
                if lead_media {
                    self.compact.art.setFrame(r(rects.lead_glyph));
                    if let Some(v) = rects.lead_value {
                        // The equalizer hugs the notch.
                        self.compact.eq.setFrame(r(tok_layout::Rect::new(v.right() - 20.0, v.y + (v.h - 14.0) / 2.0, 20.0, 14.0)));
                    }
                } else {
                    let parts = pair_slots::Parts { glyph: rects.lead_glyph, value: rects.lead_value, eq_right: true, text: None };
                    self.pair.lead.layout(tok_layout::Rect::new(0.0, 0.0, wing, band), size.height, parts, scale);
                }
                let parts = pair_slots::Parts { glyph: rects.trail_glyph, value: rects.trail_value, eq_right: false, text: None };
                self.pair.trail.layout(tok_layout::Rect::new(w - wing, 0.0, wing, band), size.height, parts, scale);
                // VoiceOver's buttons: each half (as the pointer's `hit_notch`).
                self.pair.set_ax_frame(Side::Leading, tok_layout::Rect::new(0.0, 0.0, w / 2.0, h), size.height);
                self.pair.set_ax_frame(Side::Trailing, tok_layout::Rect::new(w / 2.0, 0.0, w / 2.0, h), size.height);
            }
            None => {
                let rects = dyn_style::pair::pair_rects((w, h), pill, p.trailing.wide(), scale as f32);
                if lead_media {
                    self.compact.text.setFrame(r(rects.lead_text));
                } else {
                    let a = rects.lead_art;
                    let glyph = tok_layout::Rect::new(a.x + (a.w - g) / 2.0, (h - g) / 2.0, g, g);
                    let text = tok_layout::Rect::new(rects.lead_text.x, (h - 16.0) / 2.0, rects.lead_text.w, 16.0);
                    let parts = pair_slots::Parts { glyph, value: None, eq_right: false, text: Some(text) };
                    self.pair.lead.layout(tok_layout::Rect::new(0.0, 0.0, rects.segment.x, h), size.height, parts, scale);
                }
                let parts = pair_slots::Parts { glyph: rects.b_glyph, value: rects.b_value, eq_right: false, text: None };
                self.pair.trail.layout(rects.segment, size.height, parts, scale);
                self.pair.set_divider(rects.divider, size.height);
                // VoiceOver's buttons: the segment and the rest (`hit_floating`).
                self.pair.set_ax_frame(Side::Leading, tok_layout::Rect::new(0.0, 0.0, rects.segment.x, h), size.height);
                self.pair.set_ax_frame(Side::Trailing, rects.segment, size.height);
            }
        }
        self.pair.trail.resume_ring();
        // A leading side that is not media is drawn by its slot.
        if !lead_media {
            self.pair.lead.resume_ring();
            self.compact.art.setHidden(true);
            self.compact.text.setHidden(true);
        }
    }

    /// Draw the pair's content (`render_content`); the compact equalizer
    /// steps aside while paired (the trailing side owns that edge), except
    /// under a notch where leading media shows it in its wing.
    fn render_pair(&self) {
        let d = self.display.borrow();
        let notch = self.geo.get().has_notch();
        let eq_shown = d.pair.as_ref().is_none_or(|p| notch && p.leading.is_media() && p.leading.eq);
        let el = layer(&self.compact.eq);
        if (el.opacity() > 0.5) != eq_shown {
            let c = timing::CONTENT;
            let live = self.mode() == Mode::Compact && on_screen(&self.compact.root);
            let to = if eq_shown { 1.0 } else { 0.0 };
            match (live, eq_shown) {
                (false, _) => motion::no_actions(|| {
                    el.removeAllAnimations();
                    el.setOpacity(to);
                }),
                (true, true) => motion::fade(&el, to, c.in_duration, c.in_delay),
                (true, false) => motion::fade(&el, to, c.out_duration, 0.0),
            }
        }
        // VoiceOver: one button per side (its press is the side's click);
        // the compact title is read through the leading button then.
        self.pair.set_ax(d.pair.as_ref().map(|p| (p.leading.label.as_str(), p.trailing.label.as_str())));
        if let Some(cell) = self.compact.text.cell() {
            let readable = d.pair.is_none();
            if cell.isAccessibilityElement() != readable {
                cell.setAccessibilityElement(readable);
            }
        }
        let Some(p) = d.pair.as_ref() else { return };
        let eq_style = crate::settings::read(|c| c.media.visualizer_style);
        let eq_on = d.playing && eq_style != dyn_settings::VisualizerStyle::Off && motion::springs().loops;
        let high = crate::accessibility::increase_contrast();
        let eq_look = rgba(contrast_rgba(dyn_style::look::eq_tint(d.accent, d.playing), high));
        let live = self.mode() == Mode::Compact && on_screen(&self.compact.root);
        if !p.leading.is_media() {
            self.pair.lead.render(&p.leading, !notch, live && self.pair.lead.is_on(), eq_on, &eq_look);
        }
        self.pair.trail.render(&p.trailing, false, live && self.pair.trail.is_on(), eq_on, &eq_look);
    }

    /// Before the new display lands: a side whose member changes in place
    /// cross-fades (`live`: the compact island is on screen).
    fn pair_replacing(&self, old: Option<&crate::pair_view::Pair>, new: Option<&crate::pair_view::Pair>, live: bool) {
        if !live {
            return;
        }
        use crate::pair_view::change;
        if change(old.map(|p| &p.trailing), new.map(|p| &p.trailing)) == Change::Replaced {
            self.pair.trail.replace();
        }
        fn lead(p: Option<&crate::pair_view::Pair>) -> Option<&crate::pair_view::PairSide> {
            p.map(|p| &p.leading).filter(|s| !s.is_media())
        }
        match change(lead(old), lead(new)) {
            Change::Replaced => self.pair.lead.replace(),
            // The leading side changes hands with the compact content (the
            // timer's tile ↔ its ring and line, media's art and title ↔ a
            // slot): the compact island cross-fades instead of popping.
            Change::In | Change::Out => cross_fade(&self.compact.root, timing::CONTENT.in_duration),
            Change::Same => {}
        }
    }

    /// After the new display landed: the trailing side (and the hairline)
    /// comes in about its outer edge or goes, an arrival bounces and is
    /// spoken once, and a changed arrangement is laid out again. The
    /// survivor never moves; Reduce Motion cross-fades (`motion::content_about`).
    fn pair_moved(&self, old: Option<&crate::pair_view::Pair>, live: bool) {
        use crate::pair_view::change;
        let new = self.display.borrow().pair.clone();
        let notch = self.geo.get().has_notch();
        // Another arrangement (who leads, a side's width): lay it out again
        // first, so a side comes in at its place.
        let key = |p: Option<&crate::pair_view::Pair>| p.map(|p| (p.leading.member, p.leading.wide(), p.trailing.wide()));
        if key(old) != key(new.as_ref()) && self.mode() == Mode::Compact {
            let size = self.body.frame().size;
            motion::no_actions(|| self.layout_content(Mode::Compact, size));
        }
        let trail = change(old.map(|p| &p.trailing), new.as_ref().map(|p| &p.trailing));
        match trail {
            Change::In => {
                self.pair.trail.present(true, live);
                self.pair.divider_on(!notch, live);
            }
            Change::Out => {
                self.pair.trail.present(false, live);
                self.pair.divider_on(false, live);
            }
            Change::Same | Change::Replaced => {}
        }
        if let Some(t) = new.as_ref().map(|p| &p.trailing) {
            let fresh = t.arrival && old.map(|p| p.trailing.id) != Some(t.id);
            if fresh && matches!(trail, Change::In | Change::Replaced) {
                if live {
                    self.pair.trail.attention();
                }
                crate::accessibility::announce(&t.label);
            }
        }
        let lead = |p: Option<&crate::pair_view::Pair>| p.map(|p| p.leading.clone()).filter(|s| !s.is_media());
        match change(lead(old).as_ref(), lead(new.as_ref()).as_ref()) {
            // The leading side changes hands with the island's mode or the
            // pair forming: no slide of its own.
            Change::In => self.pair.lead.present(true, false),
            Change::Out => self.pair.lead.present(false, false),
            Change::Same | Change::Replaced => {}
        }
    }

    /// The side of the paired compact island under `p` (host coordinates).
    fn pair_side_at(&self, p: NSPoint) -> Option<Side> {
        if self.mode() != Mode::Compact {
            return None;
        }
        let wide = self.display.borrow().pair.as_ref()?.trailing.wide();
        let r = self.rect_for(Mode::Compact);
        let size = (r.size.width as f32, r.size.height as f32);
        let at = ((p.x - r.origin.x) as f32, (r.origin.y + r.size.height - p.y) as f32);
        match self.geo.get().notch {
            Some(_) => dyn_style::pair::hit_notch(size, at),
            None => dyn_style::pair::hit_floating(size, wide, at),
        }
    }

    /// The side under the pointer now.
    fn pair_side_at_pointer(&self) -> Option<Side> {
        let window = self.panel.convertPointFromScreen(NSEvent::mouseLocation());
        self.pair_side_at(self.host.convertPoint_fromView(window, None))
    }

    /// What `side` of the pair shows.
    fn pair_side(&self, side: Side) -> Option<crate::pair_view::PairSide> {
        let d = self.display.borrow();
        let p = d.pair.as_ref()?;
        Some(match side {
            Side::Leading => p.leading.clone(),
            Side::Trailing => p.trailing.clone(),
        })
    }

    /// VoiceOver pressed a side of the pair (`pair_slots::PairAxView`): what
    /// a click on that side does — its own action, else its page, open.
    fn press_pair_side(&self, side: Side) -> bool {
        if self.mode() != Mode::Compact {
            return false;
        }
        let Some(s) = self.pair_side(side) else { return false };
        if let Some(action) = s.click {
            self.host.fire(&action);
            return true;
        }
        if let Some(page) = s.page {
            self.set_page(page);
        }
        self.hover_gen.set(self.hover_gen.get() + 1);
        self.apply(Mode::Expanded, true);
        true
    }

    /// Hover-open on a pair: the page of the side the pointer entered.
    fn open_pair_page(&self) {
        let page = self.pair_hover.take().and_then(|s| self.pair_side(s)).and_then(|s| s.page);
        if let Some(page) = page {
            self.set_page(page);
        }
    }

    /// Press feedback on one side (`timing::GLYPH_PRESS`): its content dips.
    fn press_pair(&self, side: Side, down: bool) {
        let lead_media = self.display.borrow().pair.as_ref().is_some_and(|p| p.leading.is_media());
        let views: Vec<&NSView> = match side {
            Side::Leading if lead_media => vec![&self.compact.art, &self.compact.text],
            Side::Leading => vec![&self.pair.lead.root],
            Side::Trailing => vec![&self.pair.trail.root],
        };
        for v in views {
            motion::press(&layer(v), down);
        }
    }

    fn layout_content(&self, mode: Mode, size: NSSize) {
        self.sync_karaoke();
        let full = NSRect::new(NSPoint::ZERO, size);
        match mode {
            Mode::Idle => {
                self.idle.setFrame(full);
                if let Some(c) = self.idle.viewWithTag(1) {
                    let notch_w = self.geo.get().notch.map(|n| n.width);
                    // Floating: the full pill. Notch: the notch itself, never the
                    // glance wings (`glance::notch_label_span`).
                    let (x, w) = match notch_w {
                        Some(n) => crate::glance::notch_label_span(size.width as f32, n as f32),
                        None => (0.0, size.width as f32),
                    };
                    c.setFrame(self.align(NSRect::new(NSPoint::new(CGFloat::from(x), (size.height - 16.0) / 2.0), NSSize::new(CGFloat::from(w), 16.0))));
                    // The cup / weather glyphs, when shown, take their places beside it.
                    self.idle_glance.layout(size, notch_w, &c, self.idle_clock_w(), |r| self.align(r));
                }
                self.clock_roll.relayout(&ramp(Label::Primary));
            }
            Mode::Compact => {
                // Under a notch the art / equalizer move when a pair forms or
                // goes (`notch_pair_rects`): they glide there with the island.
                let before = [self.compact.art.frame(), self.compact.eq.frame()];
                self.layout_compact(size);
                let glide = self.geo.get().has_notch() && self.mode() == Mode::Compact && on_screen(&self.compact.root);
                if glide {
                    let spring = motion::springs().for_mode(Mode::Compact);
                    for (v, was) in [&*self.compact.art as &NSView, &self.compact.eq].into_iter().zip(before) {
                        let now = v.frame();
                        if now != was && was.size.width > 0.0 {
                            motion::no_actions(|| v.setFrame(was));
                            motion::spring_change(&layer(v), spring, || v.setFrame(now));
                        }
                    }
                }
            }
            Mode::Expanded => self.layout_expanded(size),
            Mode::Activity if self.alert.borrow().is_some() => {
                // The card's content sits under the notch (notch island) or
                // fills the card (floating).
                let card = self.card_size();
                let x = (size.width - card.width) / 2.0;
                self.alert_view.root.setFrame(self.align(NSRect::new(NSPoint::new(x, 0.0), card)));
                self.render_alert();
            }
            Mode::Activity => self.layout_activity(size),
        }
    }

    fn layout_compact(&self, size: NSSize) {
        let full = NSRect::new(NSPoint::ZERO, size);
        self.compact.root.setFrame(full);
        // With the lyric row, the wings keep the notch-height top row.
        let lyric_row = self.compact_lyric_visible();
        let h = match self.geo.get().notch {
            Some(n) if lyric_row => n.height,
            _ => size.height,
        };
        // Text only fits on floating pills (the notch hides the centre).
        let show_text = !self.geo.get().has_notch();
        let lyric_pill = self.lyric_pill();
        // Laid out in the top band (`h` high); flipping in the full
        // height puts the band at the top.
        // The same spec `floating_compact_size` sized the pill from
        // (real line width and settings), so rects and size agree.
        let pill = self.lyric_pill_spec();
        debug_assert_eq!(pill.is_some(), lyric_pill);
        let rects = tok_layout::compact_rects((size.width as f32, h as f32), pill);
        let r = |rect| self.align(flip(rect, size.height));
        self.compact.art.setFrame(r(rects.art));
        self.compact.eq.setFrame(r(rects.eq));
        self.compact.wing.setFrame(r(rects.wing));
        self.wing_roll.relayout(&color(SYSTEM_ORANGE.0, SYSTEM_ORANGE.1, SYSTEM_ORANGE.2, 1.0));
        self.compact.lyric.setHidden(!lyric_row);
        let lyric_y = CGFloat::from(tok_layout::NOTCH_LYRIC_BOTTOM);
        self.compact.lyric.setFrame(self.align(NSRect::new(NSPoint::new(12.0, lyric_y), NSSize::new(size.width - 24.0, 16.0))));
        self.compact.lyric.setAlignment(crate::settings::read(|c| match c.lyrics.align {
            crate::settings::Align::Left => objc2_app_kit::NSTextAlignment::Left,
            crate::settings::Align::Center => objc2_app_kit::NSTextAlignment::Center,
            crate::settings::Align::Right => objc2_app_kit::NSTextAlignment::Right,
        }));
        self.compact.text.setHidden(!show_text);
        // Lyric pill without icon: artwork hidden, text uses the room.
        self.compact.art.setHidden(!rects.show_art);
        self.set_compact_text_mode(lyric_pill.then_some(rects.lines));
        self.compact.text.setFrame(r(rects.text));
        self.layout_pair(size, h, pill);
        self.update_text_fades();
    }

    /// Space above the expanded notch island's tab row. The menu bar island
    /// keeps the tab row below the menu bar: macOS gives clicks in the menu
    /// bar strip to the menu bar, never to the island (the tabs did nothing).
    fn notch_top_pad(&self) -> CGFloat {
        let geo = self.geo.get();
        match geo.notch {
            Some(n) if geo.menu_bar => n.height + 4.0,
            _ => NOTCH_TOP_PAD,
        }
    }

    fn layout_expanded(&self, size: NSSize) {
        // The pages keep their `EXPANDED` (420 × 178) coordinates, top
        // pinned under the tab row; the island shows the shown page's
        // `page_height` of them (a lyric row hangs below, a shorter page
        // stops early) through each page root's bounds origin.
        let page = self.page.get();
        let (has_media, lyrics, translation) = {
            let d = self.display.borrow();
            (d.has_media, d.has_lyrics, d.has_translation)
        };
        let top_pad = if self.geo.get().has_notch() { self.notch_top_pad() } else { 4.0 };
        let f = expanded_frames(size, self.page_h(), top_pad);
        self.pages.setFrame(self.align(f.pages));
        self.tabbar.setFrame(self.align(f.tabbar));
        let shelf_view: &NSView = &self.shelf;
        let timer_view: &NSView = &self.timer;
        for v in [&*self.expanded.root, shelf_view, timer_view, &*self.system.root, &*self.dev.root] {
            v.setFrame(self.align(f.page));
            v.setBoundsOrigin(NSPoint::new(0.0, f.page_origin_y));
        }
        if page == Page::Dev {
            self.dev.render(self.page_h() as f32, false);
            crate::dev_page::kick();
        }
        let lyric_row = has_media && lyrics && page == Page::Media;
        self.expanded.lyrics.set_hidden(!lyric_row);
        self.expanded.lyrics.set_frame(lyric_row && translation);
        self.expanded.translation.setHidden(!(lyric_row && translation));
        for b in &self.expanded.nudge {
            b.setHidden(!lyric_row);
        }
        for v in &self.expanded.playback_rows {
            v.setHidden(!has_media);
        }
        self.extras.layout(self.media_page_h());
        // The capsule springs to the selected tab (Reduce Motion:
        // cross-fade) — only while the tab row is on screen. Coming
        // in (first expand, page changed while collapsed) it is
        // simply there, not sliding over from the old tab.
        let capsule = flip(tok_layout::tab_track::capsule(page as usize), TAB_ROW);
        for (i, d) in self.tab_dividers.iter().enumerate() {
            let on = crate::polish::divider_visible(i, page as usize) && i + 1 < Page::tabs(self.dev_tab.get()).len();
            if (d.opacity() > 0.5) != on {
                motion::fade(d, if on { 1.0 } else { 0.0 }, timing::RIM_FADE, 0.0);
            }
        }
        if self.tab_capsule.frame() != capsule {
            if tab_row_on_screen(self.pages.isHidden(), layer(&self.pages).opacity()) {
                motion::spring_change(&layer(&self.tab_capsule), motion::springs().expand, || self.tab_capsule.setFrame(capsule));
            } else {
                let l = layer(&self.tab_capsule);
                motion::no_actions(|| {
                    l.removeAllAnimations();
                    self.tab_capsule.setFrame(capsule);
                });
            }
        }
        self.style_secondary(timing::RIM_FADE);
    }

    fn layout_activity(&self, size: NSSize) {
        let full = NSRect::new(NSPoint::ZERO, size);
        let a = &self.activity;
        a.root.setFrame(full);
        let h = size.height;
        let wing = if let Some(n) = self.geo.get().notch { (size.width - n.width) / 2.0 } else { size.width / 2.0 };
        a.icon.setFrame(self.align(NSRect::new(NSPoint::new(12.0, (h - 18.0) / 2.0), NSSize::new(22.0, 18.0))));
        let has_level = self.display.borrow().activity.as_ref().is_some_and(|x| x.level.is_some());
        let right_x = size.width - wing + 6.0;
        let right_w = wing - 18.0;
        if has_level {
            a.track.setHidden(false);
            a.text.setHidden(true);
            a.track.setFrame(self.align(NSRect::new(NSPoint::new(right_x, (h - 5.0) / 2.0), NSSize::new(right_w, 5.0))));
        } else {
            a.track.setHidden(true);
            a.text.setHidden(false);
            a.text.setFrame(self.align(NSRect::new(NSPoint::new(right_x - 20.0, (h - 16.0) / 2.0), NSSize::new(right_w + 20.0, 16.0))));
        }
        // Floating pill: the bar runs from just after the icon to a
        // mono level value (the notch wing has no room for the value).
        let floating = self.geo.get().notch.is_none();
        a.value.setHidden(!(floating && has_level));
        if floating {
            // The compact media pill's slots (`layout::activity_rects`).
            let rects = tok_layout::activity_rects((size.width as f32, h as f32));
            let r = |rect| self.align(flip(rect, h));
            a.icon.setFrame(r(rects.icon));
            // A text-only activity ("Caps Lock on") leads right after
            // its glyph (the shared rect starts there; `layout_ring`
            // left-aligns it), as Apple's.
            a.text.setFrame(r(rects.text));
            if has_level {
                a.track.setFrame(r(rects.track));
                a.value.setFrame(r(rects.value));
            }
        }
        self.layout_ring(size, floating);
        self.render_activity();
        self.value_roll.relayout(&ramp(Label::Secondary));
    }

    fn update_tracking(&self, mode: Mode) {
        if let Some(old) = self.tracking.borrow_mut().take() {
            self.host.removeTrackingArea(&old);
        }
        let mut r = self.rect_for(mode);
        if self.tucked(mode) {
            // A wide, 16 pt band along the top edge reveals the tucked pill.
            let w = r.size.width.max(160.0) + 16.0;
            let h = 16.0;
            r = NSRect::new(NSPoint::new(r.origin.x + r.size.width / 2.0 - w / 2.0, self.space().height - h), NSSize::new(w, h));
        } else if mode != Mode::Expanded {
            // Generous hot zone around the resting island, reaching the screen top
            // (docked lower: just around the island).
            let top = if self.at_top_edge() { self.space().height } else { r.origin.y + r.size.height + 6.0 };
            r = NSRect::new(NSPoint::new(r.origin.x - 8.0, r.origin.y - 6.0), NSSize::new(r.size.width + 16.0, top - r.origin.y + 6.0));
        } else if self.at_top_edge() {
            r.size.height = self.space().height - r.origin.y;
        }
        // Pointer moves feed the rim's specular spot (only when it runs).
        let moved = if self.specular_on() { NSTrackingAreaOptions::MouseMoved } else { NSTrackingAreaOptions::empty() };
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                r,
                NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveAlways | moved,
                Some(&self.host),
                None,
            )
        };
        self.host.addTrackingArea(&area);
        *self.tracking.borrow_mut() = Some(area);
        self.update_track_area(mode);
        self.update_reveal_area(mode);
        self.recheck_hover_after_swap(r);
    }

    /// Swapping tracking areas can swallow a leave: the old area is gone
    /// before AppKit reports its exit, and the new one only learns the pointer
    /// position on its first pass, so a pointer that left in between gets no
    /// "exited" ever (the island stays expanded). Once AppKit has settled the
    /// new area, compare the real pointer with it and deliver the missed leave.
    /// The pointer is inside the island's current hover area (screen check, not
    /// AppKit's tracking state).
    fn pointer_in_hover_area(&self) -> bool {
        let Some(area) = self.tracking.borrow().as_ref().map(|a| a.rect()) else { return false };
        let screen = self.panel.convertRectToScreen(self.host.convertRect_toView(area, None));
        shape_hit(NSEvent::mouseLocation(), screen)
    }

    fn recheck_hover_after_swap(&self, area: NSRect) {
        let (hover_gen, apply_gen) = (self.hover_gen.get(), self.apply_gen.get());
        dispatch_after(HOVER_RECHECK, move || {
            with(|i| {
                // A newer hover event or area swap owns the state now.
                if i.hover_gen.get() != hover_gen || i.apply_gen.get() != apply_gen {
                    return;
                }
                let screen = i.panel.convertRectToScreen(i.host.convertRect_toView(area, None));
                let pointer_inside = shape_hit(NSEvent::mouseLocation(), screen);
                let buttons_down = NSEvent::pressedMouseButtons() != 0;
                if std::env::var_os("DYN_DEBUG").is_some() {
                    eprintln!(
                        "hover recheck believed={} pointer_inside={pointer_inside} buttons={buttons_down}",
                        i.hover_inside.get()
                    );
                }
                if missed_leave(i.hover_inside.get(), pointer_inside, buttons_down) {
                    i.hover(false);
                }
            });
        });
    }

    /// The progress track's own hover area (expanded media page only), with
    /// the same generous slop as the seek hit test.
    fn update_track_area(&self, mode: Mode) {
        if let Some(old) = self.track_area.borrow_mut().take() {
            self.host.removeTrackingArea(&old);
        }
        if mode != Mode::Expanded || self.page.get() != Page::Media {
            self.set_track_hover(false);
            return;
        }
        let t = &self.expanded.track;
        let local = t.bounds();
        let slop = NSRect::new(NSPoint::new(-6.0, -8.0), NSSize::new(local.size.width + 12.0, local.size.height + 16.0));
        let r = t.convertRect_toView(slop, Some(&self.host));
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                r,
                NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveAlways,
                Some(&self.host),
                None,
            )
        };
        self.host.addTrackingArea(&area);
        *self.track_area.borrow_mut() = Some(area);
        // A new area sends no "entered" for a pointer already inside it.
        let p = self.host.convertPoint_fromView(self.panel.mouseLocationOutsideOfEventStream(), None);
        self.set_track_hover(shape_hit(p, r));
    }

    fn is_track_area(&self, e: &NSEvent) -> bool {
        let area = e.trackingArea();
        area.is_some() && self.track_area.borrow().as_deref().map(|a| a as *const NSTrackingArea) == area.as_deref().map(|a| a as *const NSTrackingArea)
    }

    /// The secondary-control band's own hover area (expanded only): the tab
    /// row plus `REVEAL_SLOP`, and on the shelf page down over its header.
    fn update_reveal_area(&self, mode: Mode) {
        if let Some(old) = self.reveal_area.borrow_mut().take() {
            self.host.removeTrackingArea(&old);
        }
        if mode != Mode::Expanded {
            self.set_reveal(false);
            return;
        }
        let mut r = self.tabbar.convertRect_toView(self.tabbar.bounds(), Some(&self.host));
        if self.page.get() == Page::Shelf {
            if let Some(h) = self.shelf.header_rect() {
                r = union(r, self.shelf.convertRect_toView(h, Some(&self.host)));
            }
        }
        if self.page.get() == Page::Media && !self.expanded.nudge[1].isHidden() {
            let n = flip(tok_layout::media::NUDGE, crate::widgets::EXPANDED.height);
            r = union(r, self.expanded.content.convertRect_toView(n, Some(&self.host)));
        }
        let r = NSRect::new(
            NSPoint::new(r.origin.x - REVEAL_SLOP, r.origin.y - REVEAL_SLOP),
            NSSize::new(r.size.width + 2.0 * REVEAL_SLOP, r.size.height + 2.0 * REVEAL_SLOP),
        );
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                r,
                NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveAlways,
                Some(&self.host),
                None,
            )
        };
        self.host.addTrackingArea(&area);
        *self.reveal_area.borrow_mut() = Some(area);
        // A new area sends no "entered" for a pointer already inside it.
        let p = self.host.convertPoint_fromView(self.panel.mouseLocationOutsideOfEventStream(), None);
        self.set_reveal(shape_hit(p, r));
    }

    fn is_reveal_area(&self, e: &NSEvent) -> bool {
        let area = e.trackingArea();
        area.is_some() && self.reveal_area.borrow().as_deref().map(|a| a as *const NSTrackingArea) == area.as_deref().map(|a| a as *const NSTrackingArea)
    }

    /// Pointer entered / left the secondary-control band: fade them over
    /// `REVEAL.fade` (a reversal mid-fade starts from what is on screen).
    fn set_reveal(&self, on: bool) {
        if self.reveal.replace(on) != on {
            self.style_secondary(timing::REVEAL.fade);
        }
    }

    /// Tint the tab glyphs, the gear and the shelf header pills for the
    /// selected page, the reveal state and the contrast setting; a changed
    /// tint cross-fades over `fade` (GPU only).
    fn style_secondary(&self, fade: f64) {
        let high = crate::accessibility::increase_contrast();
        let secondary = reveal_alpha(self.reveal.get(), high);
        let page = self.page.get() as usize;
        let gear: &NSButton = &self.gear;
        // The pin is the pinned state's indicator: full strength while pinned.
        let pin: &NSButton = &self.pin;
        let pin_alpha = if self.pinned.get() { Label::Primary.alpha_for(high) } else { secondary };
        let tabs = self.tabs.iter().enumerate().map(|(n, t)| (&**t, if n == page { Label::Primary.alpha_for(high) } else { secondary }));
        for (b, alpha) in tabs.chain([(gear, secondary), (pin, pin_alpha)]) {
            let was = b.contentTintColor().map(|c| c.alphaComponent());
            if was.is_some_and(|a| (a - alpha).abs() < 1e-3) {
                continue;
            }
            if was.is_some() && fade > 0.0 {
                cross_fade(b, fade);
            }
            b.setContentTintColor(Some(&color(1.0, 1.0, 1.0, alpha)));
        }
        self.shelf.style_header(secondary, fade, false);
        self.extras.style_output(secondary);
        self.style_nudge(fade);
    }

    /// The lyric nudge [− value +]: with the tab glyphs while the pointer is
    /// on the top band (or Increase Contrast is on); otherwise hidden, but a
    /// set offset keeps its readout showing, muted, so a shifted track says so.
    fn style_nudge(&self, fade: f64) {
        let high = crate::accessibility::increase_contrast();
        let shown = self.reveal.get() || high;
        let set = self.display.borrow().track_offset.abs() >= 0.05;
        let tint = color(1.0, 1.0, 1.0, reveal_alpha(self.reveal.get(), high));
        for (n, b) in self.expanded.nudge.iter().enumerate() {
            let on = shown || (n == 1 && set);
            b.setContentTintColor(Some(&tint));
            let l = layer(b);
            let to = if on { 1.0 } else { 0.0 };
            if (l.opacity() - to).abs() > 1e-3 {
                if fade > 0.0 && !crate::accessibility::reduce_motion() {
                    motion::fade(&l, to, fade, 0.0);
                } else {
                    motion::no_actions(|| l.setOpacity(to));
                }
            }
        }
    }

    /// Increase Contrast switched (and once at launch): restyle everything
    /// built with the label ramp, the rim and the bubble.
    pub fn accessibility_changed(&self) {
        // Reduce Transparency: the pair's hairline turns grey on the solid fill.
        self.pair.restyle(crate::accessibility::reduce_transparency());
        self.restyle_contrast();
        self.render_content();
        self.style_secondary(0.0);
        self.apply(self.mode(), false);
    }

    fn restyle_contrast(&self) {
        let high = crate::accessibility::increase_contrast();
        if self.high_contrast.replace(high) == high {
            return;
        }
        crate::accessibility::restyle_tree(&self.host, high);
        self.rim.restyle();
        // Sublayers and attributed titles the view walk can't reach: the
        // progress fill and EQ bars follow in `render_content` (called next,
        // through `contrast_rgba`), the shelf pills and timer chips here.
        self.shelf.style_header(reveal_alpha(self.reveal.get(), high), 0.0, true);
        self.timer.restyle();
        self.system.restyle();
        self.dev.restyle(self.page_h() as f32);
        self.dev_badge_restyle();
        // The bubble's material is the island's (HC dim included); its
        // hairline (its own outline) follows in `apply` / `bubble_hairline`.
        self.shelf.reload();
    }

    fn set_track_hover(&self, on: bool) {
        self.track_hover.set(on);
        self.layout_track();
    }

    /// Track at rest (4 pt) or hovered / scrubbed (7 pt), springing about its
    /// centre with `SNAPPY` (Reduce Motion: instant); the fill follows.
    fn layout_track(&self) {
        let grow = self.track_hover.get() || self.scrubbing.get();
        let frame = track_frame(grow);
        let t = &self.expanded.track;
        if t.frame() == frame {
            return;
        }
        let tl = layer(t);
        let radius = CGFloat::from(tok_layout::track_radius(grow));
        let fill = &self.expanded.fill;
        let from_h = unsafe { fill.presentationLayer() }.map_or(fill.bounds().size.height, |p| p.bounds().size.height);
        let springs = motion::springs();
        if springs.fade {
            motion::no_actions(|| {
                tl.removeAllAnimations();
                t.setFrame(frame);
                tl.setCornerRadius(radius);
            });
        } else {
            motion::spring_change(&tl, springs.expand, || {
                t.setFrame(frame);
                tl.setCornerRadius(radius);
            });
        }
        motion::no_actions(|| {
            let b = fill.bounds();
            fill.setBounds(CGRect::new(b.origin, CGSize::new(b.size.width, frame.size.height)));
            fill.setCornerRadius(radius);
        });
        motion::spring_scalar(fill, springs.expand, "bounds.size.height", from_h, frame.size.height);
    }

    /// Knob on the fill's end while scrubbing (`at` = fraction), hidden after.
    fn show_knob(&self, at: Option<f64>) {
        let k = &self.expanded.knob;
        if let Some(f) = at {
            // The track grows about its centre, so the knob's y never moves.
            let t = self.expanded.track.frame();
            motion::no_actions(|| k.setPosition(CGPoint::new(t.origin.x + t.size.width * f, t.origin.y + t.size.height / 2.0)));
        }
        let to = if at.is_some() { 1.0 } else { 0.0 };
        if (k.opacity() - to).abs() > 1e-3 {
            motion::fade(k, to, timing::PRESS.down, 0.0);
        }
    }

    /// Compact text / lyric pill / notch lyric: trailing fade while overflowing.
    fn update_text_fades(&self) {
        // Same measure as the pill sizing (`label_width`), so a pill sized
        // to its text never fades.
        for t in [&self.compact.text, &self.compact.lyric] {
            crate::marquee::trailing_fade(t, label_width(t));
        }
    }

    /// Expanded title: fit, faded or scrolling (only while the media page shows).
    fn update_title(&self) {
        let shown = self.mode() == Mode::Expanded && self.page.get() == Page::Media && !self.pages.isHidden();
        self.expanded.marquee.update(shown);
    }

    // ------------------------------------------------------------ content

    /// Run the expanded karaoke fill while the media page is on screen
    /// (Karaoke chosen); stop it otherwise.
    fn sync_karaoke(&self) {
        let karaoke = crate::settings::read(|c| c.lyrics.transition == crate::settings::Transition::Karaoke);
        let on = karaoke && self.mode.get() == Mode::Expanded && self.page.get() == Page::Media;
        // The fill is white, as Apple Music's lyrics: the artwork accent
        // stays ambient (`look::LYRIC_ACCENT_MIX`).
        let fill = self.display.borrow().karaoke.clone();
        let c = color(1.0, 1.0, 1.0, Label::Primary.alpha_for(crate::accessibility::increase_contrast()));
        self.expanded.lyrics.set_karaoke(fill.as_ref().filter(|_| on), &c);
    }

    pub fn render_content(&self) {
        let d = self.display.borrow();
        self.extras.render(&d, self.media_page_h());
        // The trailing buttons pack from the gear: the pin takes the output
        // button's place when that is hidden (`layout::pin_rect`).
        let output = self.extras.output_shown();
        let pin = flip(tok_layout::pin_rect(output), TAB_ROW);
        if self.pin.frame() != pin {
            self.pin.setFrame(pin);
            self.pin_capsule.setFrame(flip(tok_layout::pin_capsule_rect(output), TAB_ROW));
        }
        // The header track holds pin (+ output) + gear.
        let head = flip(tok_layout::tab_track::trailing(if output { 3 } else { 2 }), TAB_ROW);
        if self.head_track.frame() != head {
            motion::no_actions(|| self.head_track.setFrame(head));
        }
        {
            // The clock (and battery %) ticks roll digit by digit while shown.
            let text = idle_text(&d);
            let old = self.idle.viewWithTag(1).and_then(|c| c.downcast::<NSTextField>().ok()).map(|t| t.stringValue().to_string()).unwrap_or_default();
            let on_screen = self.mode() == Mode::Idle && !old.is_empty();
            let dir = (on_screen && old != text).then(|| dyn_style::roll::direction(&old, &text));
            self.clock_roll.set(&text, &ramp(Label::Primary), dir);
            // Keep Awake cup / weather (around the floating pill's line, or in
            // the wings beside the notch). An island that keeps its width is
            // laid out here; a resize lays out in `apply`.
            // New notch wings resize the island: `update_display`'s `apply`
            // lays it out at the new size (no pass at the old one).
            let wing = self.idle_glance.notch_wing();
            let changed = self.idle_glance.set(&d.idle_glance);
            let resized = self.geo.get().has_notch() && self.idle_glance.notch_wing() != wing;
            if changed && !resized && self.mode() == Mode::Idle {
                self.layout_content(Mode::Idle, self.idle.frame().size);
            }
        }
        let ns = |s: &str| NSString::from_str(s);
        self.render_compact_text(&d);
        // Playing: bars dance in the legible accent. Paused: they rest low in Tertiary.
        // No spectrum source on macOS: every visualizer style loops the bars, Off stills them.
        let eq_style = crate::settings::read(|c| c.media.visualizer_style);
        // Decorative loop: paused under Low Power Mode (`Springs::loops`).
        let eq_on = d.playing && eq_style != dyn_settings::VisualizerStyle::Off && motion::springs().loops;
        let high = crate::accessibility::increase_contrast();
        let eq_look = rgba(contrast_rgba(dyn_style::look::eq_tint(d.accent, d.playing), high));
        // The expanded page's equalizer (trailing the title) is the same one;
        // its loop renders only while its page is shown (a hidden root draws nothing).
        self.expanded.eq.setHidden(!d.has_media);
        for eq in [&self.compact.eq, &self.expanded.eq] {
            set_eq_running(eq, eq_on);
            set_eq_look(eq, &eq_look);
        }
        // Timer compact (the timer is attached; media, if any, is in the
        // bubble): timer icon on the left, countdown on the right wing.
        let timer_only = compact_shows_timer(&d);
        self.compact.eq.setHidden(timer_only);
        self.compact.wing.setHidden(!timer_only);
        if let Some(t) = &d.timer {
            // Per-digit roll: only the changing seconds move (down: a countdown).
            let old = self.compact.wing.stringValue().to_string();
            let on_screen = timer_only && self.mode() == Mode::Compact;
            let dir = (on_screen && old != *t && !old.is_empty()).then(|| dyn_style::roll::direction(&old, t));
            self.wing_roll.set(t, &color(SYSTEM_ORANGE.0, SYSTEM_ORANGE.1, SYSTEM_ORANGE.2, 1.0), dir);
        }
        // Only when the tile changes hands (not every refresh).
        if timer_only != self.compact_timer.get() {
            if timer_only {
                if let Some(img) = symbol("timer", f64::from(tok_layout::TIMER_GLYPH_PT)) {
                    self.compact.art.setImageScaling(NSImageScaling::ScaleNone);
                    self.compact.art.setImage(Some(&img));
                }
                self.compact.art.setContentTintColor(Some(&color(SYSTEM_ORANGE.0, SYSTEM_ORANGE.1, SYSTEM_ORANGE.2, 1.0)));
            } else {
                // The timer let go of the tile: the artwork comes back.
                set_art(&self.compact.art, self.artwork.borrow().as_deref(), COMPACT_ART_TILE);
            }
        }
        if !timer_only {
            let tint = ramp(Label::Tertiary);
            if self.compact.art.contentTintColor().is_none_or(|c| !c.isEqual(Some(&tint))) {
                self.compact.art.setContentTintColor(Some(&tint));
            }
        }
        self.compact_timer.set(timer_only);
        drop(d);
        self.render_pair();
        let d = self.display.borrow();

        // The System Monitor page (a no-op when nothing changed).
        self.system.apply(&d.monitor, &d.quota_rows, d.accent);
        let e = &self.expanded;
        set_text_if_changed(&e.title, if d.has_media { &d.title } else { crate::settings::t("island.not_playing") });
        self.update_title();
        set_text_if_changed(&e.artist, &d.artist);
        set_role_text(&e.source, TextRole::Source, &d.source);
        if *e.source_id.borrow() != d.source_id {
            let icon = (!d.source_id.is_empty()).then(|| app_icon(&d.source_id)).flatten();
            e.source_icon.setImage(icon.as_deref());
            e.source_icon.setHidden(icon.is_none());
            let rect = tok_layout::media::source_rect(icon.is_some());
            e.source.setFrame(flip(rect, crate::widgets::EXPANDED.height));
            *e.source_id.borrow_mut() = d.source_id.clone();
        }
        // Blank labels (no artist / source) are nothing to read.
        for (t, s) in [(&e.artist, &d.artist), (&e.source, &d.source)] {
            crate::accessibility::set_text_readable(t, s);
        }
        // The bubble's label follows the track while it is out.
        if self.bubble.isAccessibilityElement() {
            if let Some(label) = bubble_label(&d) {
                crate::accessibility::set_label(&self.bubble, &label);
            }
        }
        let elapsed = fmt_time(d.position);
        let remaining = format!("-{}", fmt_time((d.duration - d.position).max(0.0)));
        if e.elapsed.stringValue().to_string() != elapsed || e.remaining.stringValue().to_string() != remaining {
            e.elapsed.setStringValue(&ns(&elapsed));
            e.remaining.setStringValue(&ns(&remaining));
            layout_times(e);
        }
        let description = format!("{} of {}", fmt_time(d.position), fmt_time(d.duration));
        // Per tick: comparisons only, the slider is touched when its value moves.
        let slider = d.has_media.then(|| (d.position.round() as i64, d.duration.round() as i64));
        if self.shown_slider.replace(Some(slider)) != Some(slider) {
            if d.has_media {
                crate::accessibility::set_slider(&e.track, d.position, d.duration, &description);
            } else {
                // "Not playing" hides the track: no slider for VoiceOver either.
                crate::accessibility::set_decorative(&e.track);
            }
        }
        let was_playing = self.shown_playing.replace(Some(d.playing));
        if was_playing != Some(d.playing) {
            let glyph = |playing: bool| if playing { "pause.fill" } else { "play.fill" };
            if let Some(img) = symbol(glyph(d.playing), 24.0) {
                // SF Symbols' replace (fade + scale), as the system players.
                if crate::polish::replaces(was_playing.map(glyph), glyph(d.playing)) && self.mode() == Mode::Expanded {
                    motion::replace(&layer(&e.toggle));
                }
                e.toggle.setImage(Some(&img));
            }
            use crate::accessibility::label as ax;
            crate::accessibility::set_label(&e.toggle, ax::t(if d.playing { ax::PAUSE } else { ax::PLAY }));
        }
        // Paused media's expanded artwork settles back a little (Apple Music;
        // `look::expanded_art_scale`, as on Windows). The compact tile and the
        // "Not playing" placeholder stay full size.
        let art_scale = dyn_style::look::expanded_art_scale(d.has_media, d.playing);
        if (layer(&e.art).transform().m11 - art_scale).abs() > 1e-6 {
            motion::spring_scale(&layer(&e.art), art_scale, dyn_style::look::ART_SCALE_SPRING);
        }
        self.render_lyric_area(&d);
        // The nudge readout (its tint and visibility: `style_nudge`).
        let offset = dyn_settings::Lyrics::offset_label(d.track_offset);
        let offset_changed = e.nudge[1].title().to_string() != offset;
        if offset_changed {
            e.nudge[1].setTitle(&ns(&offset));
            crate::accessibility::set_label(&e.nudge[1], &format!("{} {offset}", crate::settings::t("lyrics.nudge")));
        }
        motion::fade_background(&e.fill, &rgba(contrast_rgba(dyn_style::look::progress_fill(d.accent, d.playing), high)).CGColor(), timing::RIM_FADE);
        self.render_lyric_colors(&d);
        drop(d);
        if offset_changed {
            self.style_nudge(timing::REVEAL.fade);
        }
        self.sync_karaoke();
        self.sync_progress();
        self.render_activity();
        self.render_bubble();
        self.refresh_ghosts();
    }

    /// The compact title / lyric line (and the notch's lyric row): an "Up
    /// Next" peek, the lyric (plus the multi-line pill's next lines), else
    /// the title. A change fades through (`swap_transition`).
    fn render_compact_text(&self, d: &Display) {
        let ns = |s: &str| NSString::from_str(s);
        let lyric = d.lyric.as_deref().filter(|l| !l.is_empty());
        // Multi-line lyric pill: the current line plus the next ones.
        let peek = d.peek.as_deref().filter(|_| compact_media(d));
        let compact_text = match (peek, lyric) {
            (Some(p), _) => p.to_string(),
            (None, Some(l)) if !d.lyric_next.is_empty() => std::iter::once(l.to_string()).chain(d.lyric_next.iter().cloned()).collect::<Vec<_>>().join("\n"),
            (None, Some(l)) => l.to_string(),
            (None, None) => d.title.clone(),
        };
        let mut faded_text_changed = false;
        if self.compact.text.stringValue().to_string() != compact_text {
            swap_transition(&self.compact.text);
            self.compact.text.setStringValue(&ns(&compact_text));
            faded_text_changed = true;
        }
        let notch_lyric = peek.or(d.lyric.as_deref().filter(|l| !l.trim().is_empty())).unwrap_or(&d.title);
        if self.compact.lyric.stringValue().to_string() != notch_lyric {
            swap_transition(&self.compact.lyric);
            self.compact.lyric.setStringValue(&ns(notch_lyric));
            faded_text_changed = true;
        }
        if faded_text_changed {
            self.update_text_fades();
        }
    }

    /// The media page's lyric area (previous / current / next lines) and the
    /// translation under it.
    fn render_lyric_area(&self, d: &Display) {
        let e = &self.expanded;
        let on_screen = self.mode.get() == Mode::Expanded && self.page.get() == Page::Media;
        let instant = crate::settings::read(|c| c.lyrics.transition == crate::settings::Transition::Instant);
        e.lyrics.set_lines(
            dyn_style::lyric_scroll::Lines {
                idx: d.lyric_idx,
                prev: d.lyric_prev.clone().unwrap_or_default(),
                cur: d.lyric.clone().unwrap_or_default(),
                next: d.lyric_after.clone().unwrap_or_default(),
            },
            on_screen && !instant,
        );
        let translation = d.translation.clone().unwrap_or_default();
        if *self.shown_translation.borrow() != translation {
            push_transition(&e.translation);
            e.translation.setStringValue(&NSString::from_str(&translation));
            *self.shown_translation.borrow_mut() = translation;
        }
    }

    /// The current lyric line's colour: the accent mixed in, or Karaoke's
    /// dim base waiting for its fill.
    fn render_lyric_colors(&self, d: &Display) {
        let high = crate::accessibility::increase_contrast();
        let (r, g, b) = d.accent.map(dyn_style::look::accent_on_dark).unwrap_or((1.0, 1.0, 1.0));
        let mix = |x: f64| x * LYRIC_ACCENT_MIX + (1.0 - LYRIC_ACCENT_MIX);
        let karaoke = crate::settings::read(|c| c.lyrics.transition == crate::settings::Transition::Karaoke);
        // Karaoke: the line waits dimmed for its fill — only a line that has
        // one (no word timing, a long line: full white, never stuck at 45 %).
        let karaoke = crate::polish::karaoke_dims(karaoke, d.karaoke.as_ref().map(|f| f.text.as_str()), d.lyric.as_deref());
        let current = if karaoke { color(1.0, 1.0, 1.0, KARAOKE_BASE_ALPHA) } else { color(mix(r), mix(g), mix(b), Label::Primary.alpha_for(high)) };
        self.expanded.lyrics.set_colors(&current, &ramp(Label::Primary));
    }

    /// A lyric line changed (the controller's line timer): only the lyric
    /// parts redraw, and the island resizes only if a lyric pill / row needs
    /// it — no full refresh. Off screen: kept, drawn on the next show.
    pub fn set_lyric(&self, l: LyricLine) {
        if self.lyric_base.get().is_none() {
            self.lyric_base.set(Some((self.size_for(Mode::Compact), self.size_for(Mode::Expanded), self.lyric_pill())));
        }
        {
            let mut d = self.display.borrow_mut();
            d.lyric = l.lyric;
            d.lyric_next = l.next;
            d.translation = l.translation;
            d.lyric_prev = l.prev;
            d.lyric_after = l.after;
            d.lyric_idx = l.idx;
            d.karaoke = l.karaoke;
        }
        if self.suppressed.get() {
            self.lyric_stale.set(true);
            return;
        }
        self.draw_lyric();
    }

    fn draw_lyric(&self) {
        let (old_compact, old_expanded, old_pill) = self
            .lyric_base
            .take()
            .unwrap_or_else(|| (self.size_for(Mode::Compact), self.size_for(Mode::Expanded), self.lyric_pill()));
        {
            let d = self.display.borrow();
            self.render_compact_text(&d);
            self.render_lyric_area(&d);
            self.render_lyric_colors(&d);
        }
        self.sync_karaoke();
        let mode = self.mode();
        // Title <-> lyric layout can switch at the same size (art, text frame).
        let relayout = self.size_for(Mode::Compact) != old_compact || self.lyric_pill() != old_pill;
        if mode == Mode::Compact && self.resting_mode() == Mode::Compact && relayout {
            // A lyric pill stretches to the line; the notch grows its lyric row.
            self.apply(Mode::Compact, true);
        } else if mode == Mode::Expanded && self.size_for(Mode::Expanded) != old_expanded {
            self.apply(Mode::Expanded, true);
        }
    }

    /// The minute ticked: only the idle line's text rolls (the pill resizes
    /// only if its width changes). Off screen: kept, drawn on the next show.
    pub fn set_clock(&self, clock: String) {
        if self.display.borrow().clock == clock {
            return;
        }
        self.display.borrow_mut().clock = clock;
        if self.suppressed.get() {
            self.clock_stale.set(true);
            return;
        }
        self.draw_clock();
    }

    fn draw_clock(&self) {
        let old_w = self.resting_idle_w();
        let text = idle_text(&self.display.borrow());
        let old = self.idle.viewWithTag(1).and_then(|c| c.downcast::<NSTextField>().ok()).map(|t| t.stringValue().to_string()).unwrap_or_default();
        if old == text {
            return;
        }
        let on_screen = self.mode() == Mode::Idle && !old.is_empty();
        let dir = on_screen.then(|| dyn_style::roll::direction(&old, &text));
        self.clock_roll.set(&text, &ramp(Label::Primary), dir);
        if self.resting_idle_w() != old_w && self.mode() == Mode::Idle && self.resting_mode() == Mode::Idle {
            // "9:59" → "10:00" widens the floating pill.
            self.apply(Mode::Idle, true);
        }
    }

    /// Keep the progress fill moving: while the media page shows, one linear
    /// animation from where playback is now to the end of the track (the
    /// shared `ProgressPlan`, as on Windows), re-armed only on a seek, pause /
    /// play, rate or track change — so the 2 Hz tick only updates the labels.
    /// Paused: still at the fraction. Hidden: frozen, nothing animates.
    fn sync_progress(&self) {
        let fill = &self.expanded.fill;
        let key = NSString::from_str("progress");
        let height = self.expanded.track.frame().size.height;
        let width = self.expanded.track.frame().size.width;
        let rearm = self.progress.observe(&self.display.borrow(), std::time::Instant::now());
        let visible = self.mode() == Mode::Expanded && self.page.get() == Page::Media;
        if !visible {
            if self.progress.armed.replace(false) {
                let shown = unsafe { fill.presentationLayer() }.map_or(fill.bounds().size.width, |p| p.bounds().size.width);
                motion::no_actions(|| {
                    fill.removeAnimationForKey(&key);
                    fill.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(shown, height)));
                });
            }
            return;
        }
        let plan = self.progress.plan(std::time::Instant::now());
        let at = |f: f32| CGRect::new(CGPoint::ZERO, CGSize::new(width * f64::from(f), height));
        if !rearm && self.progress.armed.get() {
            // Keep the model where the fill is on screen (one tick behind at
            // most): a snapshot — the Reduce Motion cross-fade — draws model
            // values, not the running animation. The animation keeps running.
            motion::no_actions(|| fill.setBounds(at(fill_model(plan))));
            return;
        }
        self.progress.armed.set(true);
        motion::no_actions(|| {
            fill.removeAnimationForKey(&key);
            fill.setBounds(at(fill_model(plan)));
        });
        if let ProgressPlan::Run { from, secs } = plan {
            // Real time: playback does not slow down with `DYN_SLOW`.
            let anim = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("bounds.size.width")));
            unsafe {
                anim.setFromValue(Some(&NSNumber::new_f64(width * f64::from(from))));
                anim.setToValue(Some(&NSNumber::new_f64(width)));
                anim.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(
                    objc2_quartz_core::kCAMediaTimingFunctionLinear,
                )));
            }
            anim.setDuration(secs);
            // The model trails behind (see above), so hold the end value
            // rather than fall back to it; every re-arm removes the animation.
            anim.setRemovedOnCompletion(false);
            unsafe { anim.setFillMode(objc2_quartz_core::kCAFillModeForwards) };
            fill.addAnimation_forKey(&anim, Some(&key));
        }
    }

    fn render_activity(&self) {
        let d = self.display.borrow();
        let Some(act) = d.activity.as_ref() else {
            // None on screen: the next value arrives afresh, and no ring spins.
            self.value_kind.borrow_mut().clear();
            self.activity.ring.hide();
            return;
        };
        let a = &self.activity;
        let (r, g, b) = act.tint;
        let img = match activity_symbol(&act.icon, act.level) {
            (name, Some(v)) => variable_symbol(name, 14.0, v),
            // Inside a progress ring the glyph is small.
            (name, None) if act.ring.is_some() => symbol(name, RING_GLYPH_PT),
            (name, None) => symbol(name, 14.0),
        };
        // Only a different glyph or variable value (images are cached, so the
        // same one is the same object): setting the image ends a running
        // symbol effect, which a HUD tick must not cut short.
        if let Some(img) = img.filter(|i| a.icon.image().is_none_or(|on| !std::ptr::eq(&*on, &**i))) {
            a.icon.setImage(Some(&img));
        }
        let tint = color(r, g, b, 1.0);
        if a.icon.contentTintColor().is_none_or(|c| !c.isEqual(Some(&tint))) {
            a.icon.setContentTintColor(Some(&tint));
        }
        set_text_if_changed(&a.text, &act.text);
        crate::accessibility::set_label(&a.root, &speech::with_bubble(act.spoken(), bubble_label(&d)));
        let kind = speech::kind(&act.icon);
        let same_kind = *self.value_kind.borrow() == kind;
        if !same_kind {
            *self.value_kind.borrow_mut() = kind.to_owned();
        }
        if let Some(level) = act.level {
            let text = tokens::level_value(level);
            let old = a.value.stringValue().to_string();
            if old != text {
                // Roll only a value already on screen (not the stale one of
                // the last activity while this one arrives) of the same kind
                // (volume → brightness jumps), at most once per
                // `ROLL.coalesce`; changes in between just land in the roll.
                let on_screen = self.mode() == Mode::Activity
                    && !a.value.isHidden()
                    && unsafe { layer(&a.root).presentationLayer() }.is_some_and(|p| p.opacity() > 0.5);
                // Digit by digit: only the changing digits roll (`digits`).
                let dir = roll_direction(&old, &text)
                    .filter(|_| on_screen && same_kind)
                    .map(|up| if up { dyn_style::roll::RollDir::Up } else { dyn_style::roll::RollDir::Down });
                self.value_roll.set(&text, &ramp(Label::Secondary), dir);
            }
            let tw = a.track.frame().size;
            // The volume / brightness HUD as 16 segments (macOS 27.2's look,
            // `system.hud_style`); other levels (battery) keep the bar.
            let hud = activity_symbol(&act.icon, act.level).1.is_some();
            let segmented = hud && crate::settings::read(|c| c.system.hud_style).segmented(crate::fx::system_hud_segmented());
            a.set_segmented(segmented);
            if segmented {
                // Instant per press, as the system's: one path per value, no tween.
                a.draw_segments(tw, level, &tint);
            } else {
                let fl = layer(&a.fill);
                fl.setBackgroundColor(Some(&tint.CGColor()));
                // SMOOTH: a HUD level glides (key repeat retargets from what is on screen).
                motion::spring_change(&fl, motion::springs().collapse, || {
                    a.fill.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(tw.width * level.clamp(0.0, 1.0) as f64, tw.height)));
                });
            }
        }
        match &act.ring {
            Some(ring) => {
                // Under the notch the right wing has room for the label only.
                if self.geo.get().notch.is_some() {
                    a.text.setStringValue(&NSString::from_str(&ring.label));
                }
                let old = a.value.stringValue().to_string();
                let on_screen = self.mode() == Mode::Activity
                    && same_kind
                    && unsafe { layer(&a.root).presentationLayer() }.is_some_and(|p| p.opacity() > 0.5);
                if old != ring.label {
                    let dir = crate::glance::ring_rolls_up(&old, &ring.label)
                        .filter(|_| on_screen)
                        .map(|up| if up { dyn_style::roll::RollDir::Up } else { dyn_style::roll::RollDir::Down });
                    self.value_roll.set(&ring.label, &ramp(Label::Secondary), dir);
                }
                // Out of Activity (expanded, resting) the pill is not shown: no spin; entering
                // Activity lays it out and sets it again.
                if self.mode() == Mode::Activity {
                    a.ring.set(ring.progress, act.tint, on_screen);
                } else {
                    a.ring.stop();
                }
                crate::accessibility::set_label(&a.root, &format!("{}, {}", act.text, ring.label));
            }
            None => a.ring.hide(),
        }
    }

    /// The download pill (`Activity::ring`): the ring around the glyph, the
    /// name after it (floating pill), the ring's label at the right end.
    fn layout_ring(&self, size: NSSize, floating: bool) {
        let a = &self.activity;
        let on = self.display.borrow().activity.as_ref().is_some_and(|x| x.ring.is_some());
        // Floating pill: the label leads after the glyph (ring or text-only
        // activity); under the notch it ends the right wing.
        a.text.setAlignment(if floating { objc2_app_kit::NSTextAlignment::Left } else { objc2_app_kit::NSTextAlignment::Right });
        if !on {
            a.ring.hide();
            return;
        }
        let h = size.height;
        if floating {
            let rects = tok_layout::activity_rects((size.width as f32, h as f32));
            let r = |rect| self.align(flip(rect, h));
            let value = tok_layout::Rect::new(rects.text.right() - RING_VALUE_W, rects.value.y, RING_VALUE_W, rects.value.h);
            let text_x = rects.icon.right() + 10.0;
            let text = tok_layout::Rect::new(text_x, rects.text.y, (value.x - 8.0 - text_x).max(0.0), rects.text.h);
            a.value.setHidden(false);
            a.value.setFrame(r(value));
            a.text.setFrame(r(text));
        }
        a.ring.layout(a.icon.frame(), RING_D, self.panel.backingScaleFactor());
    }

    pub fn set_page(&self, page: Page) {
        if page != Page::Media {
            self.extras.set_open(false);
        }
        let page = if page == Page::Dev && !self.dev_tab.get() { Page::Media } else { page };
        let prev = self.page.replace(page);
        if prev == Page::Dev && page != Page::Dev {
            self.dev.reset_scroll();
        }
        let views: [(&NSView, Page); 5] = [
            (&self.expanded.root, Page::Media),
            (&self.shelf, Page::Shelf),
            (&self.timer, Page::Timer),
            (&self.system.root, Page::System),
            (&self.dev.root, Page::Dev),
        ];
        for (v, p) in views {
            let on = p == page;
            if on {
                v.setHidden(false);
                motion::content_in(&layer(v), &if prev != page { timing::CONTENT } else { ContentTransition { in_delay: 0.0, ..timing::CONTENT } });
            } else {
                motion::content_out(&layer(v), &timing::CONTENT);
            }
        }
        let token = page;
        dispatch_after(motion::secs(timing::PAGE_HIDE_DELAY), move || {
            with(|i| {
                if i.page.get() == token {
                    let views: [(&NSView, Page); 5] = [
                        (&i.expanded.root, Page::Media),
                        (&i.shelf, Page::Shelf),
                        (&i.timer, Page::Timer),
                        (&i.system.root, Page::System),
                        (&i.dev.root, Page::Dev),
                    ];
                    for (v, p) in views {
                        v.setHidden(p != token);
                    }
                    i.update_title();
                }
            });
        });
        if self.mode() == Mode::Expanded {
            self.apply(Mode::Expanded, true);
        }
        if prev != page {
            self.host.fire("sampling");
        }
    }

    /// Files dragged over the island: open the shelf page.
    pub fn drag_hover(&self, on: bool) {
        self.shelf.set_drop_highlight(on);
        if on {
            if self.page.get() != Page::Shelf {
                self.set_page(Page::Shelf);
            }
            if self.mode() != Mode::Expanded {
                self.apply(Mode::Expanded, true);
            }
        } else {
            self.collapse_when_mouse_leaves();
        }
    }

    pub fn drop_files(&self, paths: Vec<std::path::PathBuf>) {
        self.shelf.set_drop_highlight(false);
        self.shelf.add_paths(paths);
        self.collapse_when_mouse_leaves();
    }

    /// Tracking areas get no enter/exit during a drag; watch the pointer until
    /// it leaves the island, then settle back.
    /// Is the pointer over the (expanded) island area?
    fn mouse_inside(&self) -> bool {
        let p = NSEvent::mouseLocation();
        let r = self.rect_for(Mode::Expanded);
        // From the island's bottom edge (4 pt slack) up to the panel top, in screen points.
        let zone = NSRect::new(
            NSPoint::new(r.origin.x, r.origin.y - 4.0),
            NSSize::new(r.size.width, self.space().height - r.origin.y + 4.0),
        );
        let s = self.panel.convertRectToScreen(self.host.convertRect_toView(zone, None));
        p.x >= s.origin.x && p.x <= s.origin.x + s.size.width && p.y >= s.origin.y && p.y <= s.origin.y + s.size.height
    }

    /// Click / drag on the progress bar (expanded media page) → seek.
    /// Returns true when the event was consumed.
    fn seek_from_event(&self, e: &NSEvent) -> bool {
        if self.mode() != Mode::Expanded || self.page.get() != Page::Media || self.extras.is_open() {
            return false;
        }
        let duration = self.display.borrow().duration;
        if duration <= 0.0 {
            return false;
        }
        let track = &self.expanded.track;
        let p = track.convertPoint_fromView(e.locationInWindow(), None);
        let size = track.frame().size;
        let Some(frac) = scrub_fraction(p, size, self.scrubbing.get()) else { return false };
        let secs = frac * duration;
        if !self.scrubbing.replace(true) {
            // A new drag: an earlier release's hold no longer applies.
            self.seek_hold.set(None);
            self.layout_track();
        }
        self.show_knob(Some(frac));
        let track = {
            let mut d = self.display.borrow_mut();
            d.position = secs;
            track_identity(&d)
        };
        // Follow the pointer exactly: a drag step is often under the seek
        // tolerance, which would otherwise leave the fill behind in steps.
        self.progress.reset();
        self.render_content();
        // Only the final position is sent (on mouse-up): one Seek per gesture,
        // so out-of-order delivery can't land the player on a stale spot.
        // Keep the identity from when the drag started.
        let mut pending = self.pending_seek.borrow_mut();
        let started_on = pending.as_ref().map_or(track, |(t, _)| t.clone());
        *pending = Some((started_on, secs));
        true
    }

    /// VoiceOver adjusted the progress slider: seek `delta` seconds (held
    /// like a released scrub). False when there is nothing to seek.
    pub(crate) fn seek_by(&self, delta: f64) -> bool {
        let target = {
            let d = self.display.borrow();
            seek_step(d.has_media, d.position, d.duration, delta)
        };
        let Some(to) = target else { return false };
        // Synchronous: nothing can change the track between here and the fire.
        self.display.borrow_mut().position = to;
        self.progress.reset();
        self.render_content();
        self.host.fire(&format!("seek:{to:.3}"));
        self.seek_hold.set(Some((to, std::time::Instant::now())));
        true
    }

    fn commit_seek(&self) {
        if self.scrubbing.replace(false) {
            self.show_knob(None);
            self.layout_track();
        }
        let Some((track, secs)) = self.pending_seek.borrow_mut().take() else { return };
        // The track changed mid-drag: that position belongs to the old track.
        if track != track_identity(&self.display.borrow()) {
            return;
        }
        self.host.fire(&format!("seek:{secs:.3}"));
        self.seek_hold.set(Some((secs, std::time::Instant::now())));
    }

    pub(crate) fn collapse_when_mouse_leaves(&self) {
        let inside = self.mouse_inside();
        if !inside {
            if self.mode() == Mode::Expanded && dyn_style::pin::collapses_on_leave(self.pinned.get()) {
                self.apply(self.resting_mode(), true);
            }
        } else {
            dispatch_after(0.3, || {
                with(|i| i.collapse_when_mouse_leaves());
            });
        }
    }

    /// Hide the island while a fullscreen app is frontmost (fades out/in).
    pub fn set_suppressed(&self, hide: bool) {
        let (fullscreen, user) = self.hidden_for.get();
        self.hidden_for.set((hide, user));
        if (fullscreen || user) != (hide || user) {
            self.sync_hidden(hide || user);
        }
    }

    /// The status menu's "Hide island" / "Show island": off screen like for a
    /// fullscreen app, until shown again or relaunch.
    pub fn set_user_hidden(&self, hide: bool) {
        let (fullscreen, user) = self.hidden_for.get();
        self.hidden_for.set((fullscreen, hide));
        if (fullscreen || user) != (fullscreen || hide) {
            self.sync_hidden(fullscreen || hide);
        }
    }

    /// Hidden from the status menu ([`Island::set_user_hidden`]).
    pub fn user_hidden(&self) -> bool {
        self.hidden_for.get().1
    }

    fn sync_hidden(&self, hide: bool) {
        // Never set `ignoresMouseEvents = false` explicitly: that makes the whole
        // panel (transparent areas too) swallow clicks. Fade, then take the panel
        // off screen; bring it back with orderFront.
        let gen = self.suppress_gen.get() + 1;
        self.suppress_gen.set(gen);
        // A hidden System page is not sampled.
        if self.suppressed.replace(hide) != hide {
            self.host.fire("sampling");
            // The AI quota feeder pauses while the island is off screen.
            crate::backends::set_visible(!hide);
            // The media fallback's reads and the lyric timer follow (after
            // this call: the controller reads the island back).
            dispatch_after(0.0, move || crate::controller::island_shown(!hide));
        }
        if !hide {
            // What ticked while hidden lands now.
            if self.clock_stale.take() {
                self.draw_clock();
            }
            if self.lyric_stale.take() {
                self.draw_lyric();
            }
        }
        motion::fade(&layer(&self.host), if hide { 0.0 } else { 1.0 }, timing::SUSPEND, 0.0);
        if hide {
            dispatch_after(motion::secs(timing::SUSPEND_HIDE_DELAY), move || {
                with(|i| {
                    if i.suppress_gen.get() == gen {
                        i.panel.orderOut(None);
                    }
                });
            });
        } else {
            self.panel.orderFrontRegardless();
        }
    }

    /// Rim tint: the accent while media shows, white otherwise.
    fn update_rim_color(&self) {
        let d = self.display.borrow();
        let media = rim_shows_media(self.mode(), self.page.get(), d.has_media && !(self.mode() == Mode::Compact && compact_shows_timer(&d)));
        self.rim.set_color(dyn_style::look::rim_color(d.accent, media));
    }

    /// Liquid Glass corner radius (no-op on the vibrancy fallback, which the
    /// body clips).
    fn set_glass_radius(&self, r: CGFloat) {
        if let Some(g) = &self.glass_effect {
            if (g.cornerRadius() - r).abs() > 0.01 {
                g.setCornerRadius(r);
            }
        }
    }

    /// Reduce Transparency: hide the glass and fill the body with the solid
    /// fallback colour; restore the glass when it is switched off.
    fn set_solid(&self, solid: bool) {
        if self.glass.isHidden() == solid {
            return;
        }
        motion::no_actions(|| {
            self.glass.setHidden(solid);
            let (r, g, b) = dyn_style::look::SOLID_FALLBACK;
            let fill = solid.then(|| color(f64::from(r), f64::from(g), f64::from(b), 1.0).CGColor());
            layer(&self.body).setBackgroundColor(fill.as_deref());
        });
    }

    pub fn set_artwork(&self, image: Option<&NSImage>) {
        *self.artwork.borrow_mut() = image.map(objc2::Message::retain);
        self.pair.set_artwork(image);
        for (v, tile) in [
            (&self.compact.art, COMPACT_ART_TILE),
            (&self.bubble_art, BUBBLE_ART_TILE),
            (&self.expanded.art, tok_layout::media::ART.w),
        ] {
            // The timer holds the compact tile; it gets the art back after.
            if !(std::ptr::eq(v, &self.compact.art) && self.compact_timer.get()) {
                set_art(v, image, tile);
            }
        }
        self.refresh_ghosts();
    }

    // ------------------------------------------------------------ morph (W4)

    /// The real views of a shared element: `[compact, expanded]`.
    fn morph_views(&self, el: Element) -> [&NSView; 2] {
        match el {
            Element::Art => [&self.compact.art, &self.expanded.art],
            Element::Title => [&self.compact.text, &self.expanded.marquee.boxv],
        }
    }

    /// `v`'s model frame in host coordinates (y-up), as `morph` sees it.
    fn host_rect(&self, v: &NSView) -> morph::Rect {
        let r = v.convertRect_toView(v.bounds(), Some(&self.host));
        morph::Rect { x: r.origin.x, y: r.origin.y, w: r.size.width, h: r.size.height }
    }

    /// Where the shared views rest and whether each mode's content is on
    /// screen — read before `apply` changes the model.
    fn morph_before(&self) -> MorphBefore {
        let rects = Element::ALL.map(|el| self.morph_views(el).map(|v| self.host_rect(v)));
        let visible = [
            on_screen(&self.compact.root),
            on_screen(&self.pages) && on_screen(&self.expanded.root),
        ];
        MorphBefore { rects, visible }
    }

    /// What the island shows in the shared places.
    fn morph_shows(&self) -> morph::Shows {
        let lyric_pill = self.lyric_pill();
        let icon = crate::settings::read(|c| c.lyrics.show_icon);
        morph::Shows {
            media: compact_media(&self.display.borrow()),
            page: self.page.get(),
            art_tile: !(lyric_pill && !icon),
            title_text: !self.geo.get().has_notch() && !lyric_pill,
        }
    }

    /// Plan the shared elements for a move from `prev` to `mode` (after the
    /// model and the content roots' transitions are set).
    fn layout_morph(&self, prev: Mode, mode: Mode, animate: bool, spring: Spring, before: &MorphBefore) {
        let change = morph::change(prev, mode, animate, motion::fades());
        let shows = self.morph_shows();
        let from_visible = morph::slot_for(prev).is_some_and(|s| before.visible[s as usize]);
        let mut finish = 0.0_f64;
        let mut acted = false;
        for el in Element::ALL {
            let g = &self.ghosts[el as usize];
            let act = morph::action(change, g.state.get().is_some(), morph::shared(el, shows), from_visible);
            let target = morph::slot_for(mode);
            acted |= act != Action::None;
            match (act, target) {
                (Action::Start, Some(cfg)) => {
                    let a = before.rects[el as usize][cfg.other() as usize];
                    finish = finish.max(self.ghost_start(el, cfg, a, spring));
                }
                (Action::Retarget, Some(cfg)) => finish = finish.max(self.ghost_retarget(el, cfg, spring)),
                (Action::Abort { fade }, _) => {
                    g.state.set(None);
                    if fade > 0.0 {
                        motion::fade(&g.wrap, 0.0, fade, 0.0);
                        let after = fade.max(HIDE_AFTER).max(timing::PAGE_HIDE_DELAY);
                        finish = finish.max(motion::secs(after + 1.0 / 60.0));
                    } else {
                        self.ghost_end(el);
                    }
                }
                _ => {}
            }
        }
        if !self.ghosts.iter().any(|g| g.holding.get()) {
            self.morph_end.set(None);
            return;
        }
        let now = objc2_quartz_core::CACurrentMediaTime();
        let Some(end) = morph::finish_at(self.morph_end.get(), now, finish, acted) else { return };
        self.morph_end.set(Some(end));
        let gen = self.morph_gen.get() + 1;
        self.morph_gen.set(gen);
        dispatch_after(end - now, move || {
            with(|i| {
                if i.morph_gen.get() == gen {
                    i.morph_end.set(None);
                    for el in Element::ALL {
                        i.ghost_end(el);
                    }
                }
            });
        });
    }

    /// Snapshot both views of `el`, hide them and fly from the outgoing
    /// view's rect `a` to the incoming (`cfg`) view's rect. Returns seconds
    /// until it is at rest.
    fn ghost_start(&self, el: Element, cfg: Slot, a: morph::Rect, spring: Spring) -> f64 {
        let g = &self.ghosts[el as usize];
        let views = self.morph_views(el);
        let from = cfg.other();
        let b = self.host_rect(views[cfg as usize]);
        let mut rects = [a, a];
        rects[cfg as usize] = b;
        let refs = match el {
            Element::Art => [rects[0].w, rects[1].w],
            Element::Title => title_refs(&self.compact.text, &self.expanded.marquee.label),
        };
        if el == Element::Title {
            // The still title is what flies: a scrolling marquee stops at
            // once (it only scrolls while expanded, so this matters on a
            // collapse). An expand restarts it after its dwell because
            // `apply` calls `update_title()` after `layout_morph`.
            self.expanded.marquee.update(false);
        }
        // The expanded title draws through its label (the box may hold the strip).
        let drawn: [&NSView; 2] = match el {
            Element::Art => views,
            Element::Title => [views[0], &self.expanded.marquee.label],
        };
        motion::no_actions(|| {
            for l in g.layers() {
                l.removeAllAnimations();
            }
            g.wrap.setOpacity(1.0);
            g.wrap.setHidden(false);
            for i in 0..2 {
                let real = layer(views[i]);
                let size = CGSize::new(rects[i].w, rects[i].h);
                let slot = &g.slots[i];
                slot.setBounds(CGRect::new(CGPoint::ZERO, size));
                slot.setPosition(CGPoint::ZERO);
                let tile = &g.tiles[i];
                tile.setFrame(CGRect::new(CGPoint::ZERO, size));
                match snapshot(drawn[i]) {
                    Some((img, s)) => {
                        tile.setContentsScale(s);
                        unsafe { tile.setContents(Some(&img)) };
                    }
                    None => unsafe { tile.setContents(None) },
                }
                tile.setBackgroundColor(real.backgroundColor().as_deref());
                if el == Element::Title {
                    crate::marquee::copy_fade(&real, tile);
                }
                // The real view hides while its picture flies.
                real.setOpacity(0.0);
            }
        });
        g.state.set(Some((cfg, refs)));
        g.holding.set(true);
        *g.key.borrow_mut() = self.ghost_key(el);
        // The paused artwork rests a little smaller, about its centre: both
        // tiles start at the outgoing view's scale (they coincide) and each
        // springs to its own with the morph.
        let shown = |v: &NSView| {
            let l = layer(v);
            unsafe { l.presentationLayer() }.map_or(l.transform().m11, |p| p.transform().m11)
        };
        let inner = morph::start_inner(el, shown(views[from as usize]));
        let radius = |s: Slot| layer(views[s as usize]).cornerRadius();
        let corner = match el {
            Element::Art => Some((radius(from), radius(cfg))),
            Element::Title => None,
        };
        let fly = Fly { from: morph::anchor(el, a), size: refs[from as usize], corner: corner.map(|(f, _)| f), to: b, radius: corner.map(|(_, t)| t) };
        // From rest: the outgoing picture shows, the incoming title doesn't
        // yet (the incoming artwork shows under the outgoing one).
        let mut start = [0.0_f32; 2];
        start[from as usize] = 1.0;
        start[cfg as usize] = if el == Element::Art { 1.0 } else { 0.0 };
        self.ghost_fly(el, cfg, fly, morph::lag(false), spring, Some(start), inner)
    }

    /// A flying ghost changes course (a reversal, or its target moved): from
    /// where it is now, with the velocity it has, to `cfg`'s view.
    fn ghost_retarget(&self, el: Element, cfg: Slot, spring: Spring) -> f64 {
        let g = &self.ghosts[el as usize];
        let Some((old, refs)) = g.state.get() else { return 0.0 };
        let p = unsafe { g.wrap.presentationLayer() }.unwrap_or_else(|| g.wrap.clone());
        let k = p.transform().m11;
        let at = p.position();
        let size = k * refs[old as usize];
        let s_old = morph::slot_scales(refs, old);
        let tile = &g.tiles[old as usize];
        let corner_now = unsafe { tile.presentationLayer() }.map_or(tile.cornerRadius(), |t| t.cornerRadius());
        let views = self.morph_views(el);
        let to = self.host_rect(views[cfg as usize]);
        g.state.set(Some((cfg, refs)));
        let corner = (el == Element::Art).then(|| k * s_old[old as usize] * corner_now);
        let radius = (el == Element::Art).then(|| layer(views[cfg as usize]).cornerRadius());
        let fly = Fly { from: (at.x, at.y), size, corner, to, radius };
        let inner = g.tiles.each_ref().map(|t| unsafe { t.presentationLayer() }.map_or(t.transform().m11, |p| p.transform().m11));
        self.ghost_fly(el, cfg, fly, morph::lag(true), spring, None, inner)
    }

    /// Spring `el`'s ghost towards `cfg` (see [`Fly`]) after `lag` seconds;
    /// the slots' opacities start at `start` (a new ghost) or where they are
    /// on screen (`None`); the tiles' inner scales start at `inner` and
    /// spring to their real views' (model) scales. Returns seconds until it
    /// is at rest (fades included).
    #[allow(clippy::too_many_arguments)]
    fn ghost_fly(&self, el: Element, cfg: Slot, f: Fly, lag: f64, spring: Spring, start: Option<[f32; 2]>, inner: [f64; 2]) -> f64 {
        let g = &self.ghosts[el as usize];
        let Some((_, refs)) = g.state.get() else { return 0.0 };
        let s = morph::slot_scales(refs, cfg);
        let to = morph::anchor(el, f.to);
        let k0 = morph::rebase(f.size, refs[cfg as usize]);
        let corners_to = f.radius.map(|r| morph::slot_corners(r, s));
        let views = self.morph_views(el);
        let inner_to = views.map(|v| layer(v).transform().m11);
        motion::no_actions(|| {
            g.wrap.setPosition(CGPoint::new(to.0, to.1));
            g.wrap.setTransform(objc2_quartz_core::CATransform3D::new_scale(1.0, 1.0, 1.0));
            for i in 0..2 {
                let slot = if i == 0 { Slot::Compact } else { Slot::Expanded };
                g.slots[i].setTransform(objc2_quartz_core::CATransform3D::new_scale(s[i], s[i], 1.0));
                g.slots[i].setZPosition(morph::z(slot, cfg));
                if let Some(c) = corners_to {
                    g.tiles[i].setCornerRadius(c[i]);
                }
                g.tiles[i].setTransform(objc2_quartz_core::CATransform3D::new_scale(inner_to[i], inner_to[i], 1.0));
            }
        });
        let velocity = motion::carry(&g.wrap, spring, lag, &[("x", f.from.0, to.0), ("y", f.from.1, to.1), ("size", f.size, refs[cfg as usize])]);
        motion::spring_key(&g.wrap, spring, velocity, lag, "position.x", "morphX", f.from.0, to.0);
        motion::spring_key(&g.wrap, spring, velocity, lag, "position.y", "morphY", f.from.1, to.1);
        motion::spring_key(&g.wrap, spring, velocity, lag, "transform.scale", "morphScale", k0, 1.0);
        if let (Some(c), Some(corners_to)) = (f.corner, corners_to) {
            // The on-screen corner (wrap × slot × own) eases from where it is.
            let from = morph::slot_corners(c / k0, s);
            for i in 0..2 {
                motion::spring_key(&g.tiles[i], spring, velocity, lag, "cornerRadius", "morphCorner", from[i], corners_to[i]);
            }
        }
        for i in 0..2 {
            motion::spring_key(&g.tiles[i], spring, velocity, lag, "transform.scale", INNER_KEY, inner[i], inner_to[i]);
        }
        let mut fades = 0.0_f64;
        for i in 0..2 {
            let slot = if i == 0 { Slot::Compact } else { Slot::Expanded };
            let step = morph::slot_fade(el, slot, cfg, lag);
            let l = &g.slots[i];
            if step.duration <= 0.0 {
                motion::no_actions(|| {
                    l.removeAnimationForKey(&NSString::from_str("fade"));
                    l.setOpacity(step.to);
                });
                continue;
            }
            match start {
                Some(from) => motion::fade_from(l, from[i], step.to, step.duration, step.delay),
                None => motion::fade(l, step.to, step.duration, step.delay),
            }
            fades = fades.max(step.delay + step.duration);
        }
        let settle = motion::secs(lag) + motion::settle_secs(spring, velocity);
        settle.max(motion::secs(fades)).max(motion::secs(content_settle(&timing::CONTENT)))
    }

    /// Put `el`'s real views back and park its ghost (at rest, the
    /// snapshot of the incoming view lies exactly where the view is).
    fn ghost_end(&self, el: Element) {
        let g = &self.ghosts[el as usize];
        if !g.holding.replace(false) {
            return;
        }
        g.state.set(None);
        motion::no_actions(|| {
            for l in g.layers() {
                l.removeAllAnimations();
            }
            g.wrap.setHidden(true);
            g.wrap.setOpacity(1.0);
            for t in &g.tiles {
                unsafe {
                    t.setContents(None);
                    t.setMask(None);
                }
            }
            for v in self.morph_views(el) {
                layer(v).setOpacity(1.0);
            }
        });
    }

    /// What a ghost's snapshots depend on: the views' content and the
    /// paint (play / pause recolours the title, rescales the artwork).
    fn ghost_key(&self, el: Element) -> String {
        let d = self.display.borrow();
        match el {
            Element::Art => {
                let img = |v: &NSImageView| v.image().map_or(0, |i| Retained::as_ptr(&i) as usize);
                format!("{:x}/{:x}/{}/{}", img(&self.compact.art), img(&self.expanded.art), d.playing, d.has_media)
            }
            Element::Title => format!(
                "{}\u{1f}{}\u{1f}{}\u{1f}{:?}",
                self.compact.text.stringValue(),
                self.expanded.marquee.label.stringValue(),
                d.playing,
                d.accent
            ),
        }
    }

    /// Content changed while a ghost flies (track, artwork, play / pause):
    /// re-take its snapshots so nothing pops when the real views come back.
    /// Event-driven (called by `render_content` / `set_artwork`), a no-op
    /// unless a ghost is flying and what it shows changed.
    fn refresh_ghosts(&self) {
        for el in Element::ALL {
            let g = &self.ghosts[el as usize];
            if g.state.get().is_none() {
                continue;
            }
            let key = self.ghost_key(el);
            if *g.key.borrow() == key {
                continue;
            }
            *g.key.borrow_mut() = key;
            let views = self.morph_views(el);
            let drawn: [&NSView; 2] = match el {
                Element::Art => views,
                Element::Title => [views[0], &self.expanded.marquee.label],
            };
            motion::no_actions(|| {
                for i in 0..2 {
                    let tile = &g.tiles[i];
                    if let Some((img, s)) = snapshot(drawn[i]) {
                        tile.setContentsScale(s);
                        unsafe { tile.setContents(Some(&img)) };
                    }
                    if el == Element::Title {
                        crate::marquee::copy_fade(&layer(views[i]), tile);
                    }
                }
            });
            if el == Element::Art {
                // The paused / playing artwork scale: follow the real view's
                // new model scale from what the tile shows.
                for i in 0..2 {
                    let tile = &g.tiles[i];
                    let to = layer(views[i]).transform().m11;
                    let from = unsafe { tile.presentationLayer() }.map_or(tile.transform().m11, |p| p.transform().m11);
                    if (from - to).abs() > 1e-4 {
                        motion::no_actions(|| tile.setTransform(objc2_quartz_core::CATransform3D::new_scale(to, to, 1.0)));
                        motion::spring_key(tile, motion::springs().expand, 0.0, 0.0, "transform.scale", INNER_KEY, from, to);
                    }
                }
            }
        }
    }
}

/// Animation key of a ghost tile's inner (paused artwork) scale.
const INNER_KEY: &str = "morphInner";

/// Shared views before an `apply`: host rect per element and slot, and
/// whether each mode's content (`[compact, expanded]`) is on screen.
struct MorphBefore {
    rects: [[morph::Rect; 2]; 2],
    visible: [bool; 2],
}

/// One ghost flight: from anchor `from` at on-screen size `size` (and
/// on-screen artwork corner `corner`) to the view at `to` (corner `radius`).
struct Fly {
    from: (f64, f64),
    size: f64,
    corner: Option<f64>,
    to: morph::Rect,
    radius: Option<f64>,
}

/// A shared element's ghost: a wrap (the FLIP: anchor position + scale)
/// holding a slot per view (slot scale about the anchor) holding its
/// snapshot (inner scale about its centre for the paused artwork, corner).
struct Ghost {
    wrap: Retained<CALayer>,
    slots: [Retained<CALayer>; 2],
    tiles: [Retained<CALayer>; 2],
    /// Flying towards a slot, with the native size of each view (artwork
    /// side / font size).
    state: Cell<Option<(Slot, [f64; 2])>>,
    /// The real views are hidden for it until `ghost_end`.
    holding: Cell<bool>,
    /// What its snapshots show (see `Island::ghost_key`): a change mid-flight
    /// re-takes them.
    key: RefCell<String>,
}

impl Ghost {
    fn new(el: Element) -> Ghost {
        let wrap = CALayer::new();
        wrap.setAnchorPoint(CGPoint::ZERO);
        wrap.setHidden(true);
        let (ux, uy) = morph::unit_anchor(el);
        let mk = || {
            let slot = CALayer::new();
            slot.setAnchorPoint(CGPoint::new(ux, uy));
            let tile = CALayer::new();
            tile.setCornerCurve(unsafe { kCACornerCurveContinuous });
            tile.setMasksToBounds(el == Element::Art);
            slot.addSublayer(&tile);
            wrap.addSublayer(&slot);
            (slot, tile)
        };
        let (s0, t0) = mk();
        let (s1, t1) = mk();
        Ghost { wrap, slots: [s0, s1], tiles: [t0, t1], state: Cell::new(None), holding: Cell::new(false), key: RefCell::new(String::new()) }
    }

    fn layers(&self) -> [&CALayer; 5] {
        [&self.wrap, &self.slots[0], &self.slots[1], &self.tiles[0], &self.tiles[1]]
    }
}

/// A content root is on screen: shown and (nearly) faded in.
fn on_screen(v: &NSView) -> bool {
    let l = layer(v);
    let opacity = unsafe { l.presentationLayer() }.map_or(l.opacity(), |p| p.opacity());
    !v.isHidden() && opacity > 0.9
}

/// Reference sizes of the compact and the expanded title: the width of the
/// same text in each (12 pt Medium vs 15 pt Semibold don't scale exactly by
/// the point sizes, so this lines up both ends of the run mid cross-fade),
/// or the point sizes when a label is empty.
fn title_refs(compact: &NSTextField, expanded: &NSTextField) -> [f64; 2] {
    let pt = |t: &NSTextField| t.font().map_or(0.0, |f| f.pointSize());
    morph::title_refs([label_width(compact), label_width(expanded)], [pt(compact), pt(expanded)])
}

/// `v` drawn now, at its window's backing scale, as layer contents (and
/// their contents scale) — a picture of the view for a morph ghost.
fn snapshot(v: &NSView) -> Option<(Retained<AnyObject>, CGFloat)> {
    let bounds = v.bounds();
    if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
        return None;
    }
    let rep = v.bitmapImageRepForCachingDisplayInRect(bounds)?;
    // A scrolling marquee hides its label (the strip shows it): draw it
    // anyway, synchronously, without the change ever reaching the screen.
    // A real view hidden for a flying ghost (opacity 0) draws blank too.
    let hidden = v.isHidden();
    let l = v.layer();
    let opacity = l.as_ref().map_or(1.0, |l| l.opacity());
    motion::no_actions(|| {
        if hidden {
            v.setHidden(false);
        }
        if let Some(l) = &l {
            l.setOpacity(1.0);
        }
        v.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
        if let Some(l) = &l {
            l.setOpacity(opacity);
        }
        if hidden {
            v.setHidden(true);
        }
    });
    let image = rep.CGImage()?;
    let s = (rep.pixelsWide() as CGFloat / bounds.size.width).max(1.0);
    // SAFETY: CGImage is a CF type, toll-free bridged to an Objective-C object.
    let obj: Retained<AnyObject> = unsafe { Retained::cast_unchecked(image) };
    Some((obj, s))
}

/// Compact artwork tile side (the floating pill's; the notch wings use the same).
const COMPACT_ART_TILE: f32 = 22.0;
/// Artwork tile inside the minimal bubble.
const BUBBLE_ART_TILE: f32 = 20.0;
/// Symbol size inside the minimal bubble (timer, activity icon), shared.
const BUBBLE_GLYPH_PT: CGFloat = dyn_style::layout::BUBBLE_GLYPH_PT as CGFloat;

/// The no-artwork placeholder: `music.note` at about 44 % of a `tile`-sized
/// tile, never below `layout::MIN_GLYPH_PT` (the 20 pt bubble tile would give 9).
fn placeholder(tile: f32) -> Option<Retained<NSImage>> {
    symbol("music.note", CGFloat::from(tok_layout::placeholder_glyph(tile)))
}

/// Show `image` in an artwork view (scaled to fill), or the placeholder glyph
/// at its own size (never scaled up to the tile edge).
fn set_art(v: &NSImageView, image: Option<&NSImage>, tile: f32) {
    match image {
        Some(img) => {
            v.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            v.setImage(Some(img));
        }
        None => {
            v.setImageScaling(NSImageScaling::ScaleNone);
            v.setImage(placeholder(tile).as_deref());
        }
    }
}

/// The shared layout's mode for an island mode.
fn tok_mode(mode: Mode) -> tok_layout::Mode {
    match mode {
        Mode::Idle => tok_layout::Mode::Idle,
        Mode::Compact => tok_layout::Mode::Compact,
        Mode::Expanded => tok_layout::Mode::Expanded,
        Mode::Activity => tok_layout::Mode::Activity,
    }
}

/// The shared layout's page for an island page.
fn tok_page(page: Page) -> tok_layout::Page {
    match page {
        Page::Media => tok_layout::Page::Media,
        Page::Shelf => tok_layout::Page::Shelf,
        Page::Timer => tok_layout::Page::Timer,
        Page::System => tok_layout::Page::System,
        Page::Dev => tok_layout::Page::Dev,
    }
}

/// All four corners round (the floating island; the notch island squares its top).
const ALL_CORNERS: CACornerMask = CACornerMask(0b1111);

/// `NSGlassEffectView.cornerRadius`: the shape's radius once the glass is
/// trimmed to the shape at rest; square while it is oversized in flight (the
/// body clips it) and when only some corners are round (its radius applies
/// to all four; the body clips those too).
fn glass_corner_radius(at_rest: bool, radius: CGFloat, all_corners: bool) -> CGFloat {
    if at_rest && all_corners { radius } else { 0.0 }
}

/// The island glass at rest while the bubble is out: normally it reaches
/// past the island's right end under the bubble, square (the split mask
/// trims and rounds it). With `--glass-merge` nothing masks it, so it must
/// keep the island's own shape and corners — a square reach drew a grey
/// rectangle behind the island and the bubble (macOS 27 hand pass).
fn settled_split_glass(merge: bool, island: NSSize, radius: CGFloat, all_corners: bool) -> (NSSize, CGFloat) {
    if merge {
        (island, glass_corner_radius(true, radius, all_corners))
    } else {
        (NSSize::new(island.width + split::REACH, island.height), 0.0)
    }
}

/// Opacity of the black layer: 1 in the notch-black state; otherwise the
/// glass dim (at least `HC.dim` under Increase Contrast — more opaque glass
/// behind fine text), or nothing over the solid (Reduce Transparency) fill.
fn black_opacity(black: bool, solid: bool, dim: f32, high_contrast: bool) -> f32 {
    match (black, solid) {
        (true, _) => 1.0,
        (false, true) => 0.0,
        (false, false) if high_contrast => dyn_style::look::HC.glass_dim(f64::from(dim)) as f32,
        (false, false) => dim,
    }
}

/// The compact island shows the focus timer: it is attached (the arbiter), or
/// it is all there is.
fn compact_shows_timer(d: &Display) -> bool {
    // Paired, the timer is a side (`pair_slots`), never the compact tile.
    d.pair.is_none() && d.timer.is_some() && (d.timer_attached || !d.has_media)
}

/// A pushed activity arrives in the bubble: the unspent arrival, not shown
/// there before.
fn bubble_arrives(old: Option<&Bubble>, new: Option<&Bubble>) -> bool {
    match (old, new) {
        (Some(Bubble::Activity { id: o, .. }), Some(Bubble::Activity { id: n, arrival: true, .. })) => o != n,
        (_, Some(Bubble::Activity { arrival: true, .. })) => true,
        _ => false,
    }
}

/// The same activity, `arrival` aside (a spent arrival is no change to show).
fn same_activity(a: Option<&Activity>, b: Option<&Activity>) -> bool {
    // A live activity's update (a running command's output) is the same
    // activity while its pill keeps its shape: no bounce every reading.
    if let (Some(x), Some(y)) = (a, b) {
        let same_live = live_key(a).is_some() && live_key(a) == live_key(b);
        if same_live && x.text == y.text && x.icon == y.icon && x.ring.is_some() == y.ring.is_some() {
            return true;
        }
    }
    let plain = |x: Option<&Activity>| x.map(|x| Activity { arrival: false, ..x.clone() });
    plain(a) == plain(b)
}

/// The live key of an activity's command card (`CommandLook::live`).
fn live_key(a: Option<&Activity>) -> Option<u64> {
    a.and_then(|a| a.command.as_ref()?.live)
}

/// The compact island shows media (not the timer holding it; Windows
/// `timer_compact()` parity).
fn compact_media(d: &Display) -> bool {
    // Paired, the compact art / title are media's only on the leading side.
    d.has_media && !compact_shows_timer(d) && d.pair.as_ref().is_none_or(|p| p.leading.is_media())
}

/// Colour of the black layer: black, except while the split mask is
/// attached under Reduce Transparency, where it carries the solid fill over
/// island and bubble (the body's background covers the island only).
fn fill_color(black: bool, solid: bool, split: bool) -> Retained<NSColor> {
    if split && solid && !black {
        let (r, g, b) = dyn_style::look::SOLID_FALLBACK;
        color(f64::from(r), f64::from(g), f64::from(b), 1.0)
    } else {
        color(0.0, 0.0, 0.0, 1.0)
    }
}

/// Opacity of the black layer (see [`fill_color`] and [`black_opacity`]).
fn fill_opacity(black: bool, solid: bool, dim: f32, high_contrast: bool, split: bool) -> f32 {
    if split && solid && !black {
        1.0
    } else {
        black_opacity(black, solid, dim, high_contrast)
    }
}

/// One `apply`'s split-island state (see [`Island::layout_split`]).
struct SplitMove {
    /// A bubble is out at the target.
    out: bool,
    /// Travel target (0 docked, 1 split).
    to_t: f64,
    /// `CACurrentMediaTime` of the change.
    now: f64,
    /// Travel on screen now.
    travel_now: f64,
    /// The bubble moves in this change.
    travels: bool,
    /// The split mask shapes the body for this change.
    attach: bool,
    /// It already did before it.
    was_split: bool,
    /// The body's geometry springs in this change.
    body_moves: bool,
    /// The body on screen before the change, and its corner radius.
    shown: NSSize,
    shown_radius: CGFloat,
}

/// The glint sweeps when the island `opens` (expands, or a new activity
/// arrives) with the rim and glint `enabled` and visible — never when the
/// island must hold `still` (Reduce Motion, Increase Contrast).
fn glint_fires(opens: bool, enabled: bool, still: bool) -> bool {
    opens && enabled && !still
}

/// Tint alpha of a secondary control (gear, unselected tab, shelf pill):
/// `REVEAL.idle` at rest, `REVEAL.shown` while the pointer is in its band;
/// always shown under Increase Contrast (no hover dimming), on that ramp.
fn reveal_alpha(revealed: bool, high_contrast: bool) -> f64 {
    let r = timing::REVEAL;
    if revealed || high_contrast { r.shown } else { r.idle }.alpha_for(high_contrast)
}

/// A white label-ramp colour token (`look::progress_fill`, `look::eq_tint`)
/// on the ramp for the contrast setting; accents pass through.
fn contrast_rgba(c: (f64, f64, f64, f64), high: bool) -> (f64, f64, f64, f64) {
    let (r, g, b, a) = c;
    let white = r >= 0.999 && g >= 0.999 && b >= 0.999;
    match Label::ALL.into_iter().find(|l| white && (l.alpha() - a).abs() < 1e-3) {
        Some(l) => (r, g, b, l.alpha_for(high)),
        None => c,
    }
}

/// Smallest rect holding both.
fn union(a: NSRect, b: NSRect) -> NSRect {
    let x0 = a.origin.x.min(b.origin.x);
    let y0 = a.origin.y.min(b.origin.y);
    let x1 = (a.origin.x + a.size.width).max(b.origin.x + b.size.width);
    let y1 = (a.origin.y + a.size.height).max(b.origin.y + b.size.height);
    NSRect::new(NSPoint::new(x0, y0), NSSize::new(x1 - x0, y1 - y0))
}

/// An installed app's icon by bundle id (`None`: not installed here).
fn app_icon(bundle_id: &str) -> Option<Retained<NSImage>> {
    let ws = objc2_app_kit::NSWorkspace::sharedWorkspace();
    let path = ws.URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle_id))?.path()?;
    Some(ws.iconForFile(&path))
}

/// The symbol an activity draws and its variable value: the speaker and
/// brightness families are one variable symbol filled to the level, so a
/// level tick changes the fill, not the glyph (and is not a new kind).
fn activity_symbol(icon: &str, level: Option<f32>) -> (&str, Option<f64>) {
    match icon {
        "speaker.wave.1.fill" | "speaker.wave.2.fill" | "speaker.wave.3.fill" => {
            ("speaker.wave.3.fill", level.map(|l| f64::from(l.clamp(0.0, 1.0))))
        }
        "sun.max.fill" | "light.max" => (icon, level.map(|l| f64::from(l.clamp(0.0, 1.0)))),
        _ => (icon, None),
    }
}

/// The activity icon bounces (`timing::ATTENTION`) once per arrival — the
/// arbiter's `arrival` (`dyn_core::activity::Push`: a new activity or another
/// kind, never a level tick, mute or battery step), and only as it first
/// shows: an activity back from under a HUD or from the bubble has arrived
/// already (the controller spends the flag, see `controller::consume`).
fn attention_fires(old: Option<&Activity>, new: Option<&Activity>) -> bool {
    new.is_some_and(|n| n.arrival && old.is_none_or(|o| o.id != n.id))
}

/// Quiet time after the last level tick before its value is announced.
const ANNOUNCE_SETTLE: f64 = 0.5;

/// What VoiceOver hears for an activity event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Announcement {
    /// Nothing new (same event, or the activity ended).
    None,
    /// Speak now: an arrival, a kind change, or a new text-only event.
    Now,
    /// A level tick: speak the value once it has settled (latest only).
    Settled,
}

fn announcement(old: Option<&Activity>, new: Option<&Activity>) -> Announcement {
    let Some(n) = new else { return Announcement::None };
    match old {
        Some(o) if o.id == n.id => Announcement::None,
        _ if attention_fires(old, new) => Announcement::Now,
        // A new event of the shown kind: a level settles, a text speaks now.
        Some(o) if speech::kind(&o.icon) == speech::kind(&n.icon) => {
            if n.level.is_some() {
                Announcement::Settled
            } else {
                Announcement::Now
            }
        }
        // Back from under a HUD / from the bubble: announced on its arrival.
        _ => Announcement::None,
    }
}

/// Which way a level value rolls from `old` to `new` text: `Some(true)` up
/// (rising), `Some(false)` down; `None` when either is not a number or they
/// are equal (nothing to roll).
fn roll_direction(old: &str, new: &str) -> Option<bool> {
    let (o, n) = (old.trim().parse::<i64>().ok()?, new.trim().parse::<i64>().ok()?);
    (o != n).then_some(n > o)
}

/// The island shows media (so the rim takes the accent): the compact
/// now-playing pill or the expanded media page. Clock, timer and HUD → white.
fn rim_shows_media(mode: Mode, page: Page, has_media: bool) -> bool {
    has_media && match mode {
        Mode::Compact => true,
        Mode::Expanded => page == Page::Media,
        Mode::Idle | Mode::Activity => false,
    }
}

/// Glass size for a move from `shown` to `target`, given the glass size now
/// (`current`). While animating it never shrinks: a spring retargeted
/// mid-flight keeps its velocity and may still travel past `shown` towards the
/// old target, which the current (earlier) cover already contains. Only the
/// settle trim shrinks the glass.
fn glass_size(shown: NSSize, target: NSSize, current: NSSize, animate: bool) -> NSSize {
    if !animate {
        return target;
    }
    let cover = glass_cover(shown, target);
    NSSize::new(cover.width.max(current.width), cover.height.max(current.height))
}

/// Glass size that covers a shape springing from `shown` to `target` (body
/// coordinates, anchored bottom-left like the body's bounds), with room for
/// the spring's overshoot.
fn glass_cover(shown: NSSize, target: NSSize) -> NSSize {
    let pad = |a: CGFloat, b: CGFloat| a.max(b) + 0.15 * (a - b).abs() + 2.0;
    NSSize::new(pad(shown.width, target.width).ceil(), pad(shown.height, target.height).ceil())
}

/// `rect`, laid out in a shape of size `from`, moved so it keeps its place
/// relative to the top centre of a shape of size `to` (y-up coordinates).
fn pin_top_centre(rect: NSRect, from: NSSize, to: NSSize) -> NSRect {
    NSRect::new(
        NSPoint::new(rect.origin.x + (to.width - from.width) / 2.0, rect.origin.y + to.height - from.height),
        rect.size,
    )
}

/// Where a VoiceOver slider step of `delta` seconds lands: clamped to the
/// track; `None` without media or a known duration.
fn seek_step(has_media: bool, position: f64, duration: f64, delta: f64) -> Option<f64> {
    (has_media && duration > 0.0).then(|| (position + delta).clamp(0.0, duration))
}

/// What VoiceOver says for the bubble (`None` without one), in the shared
/// wording (`dyn_style::speech`, as Windows).
fn bubble_label(d: &Display) -> Option<String> {
    Some(match d.bubble.as_ref()? {
        Bubble::Media => speech::media_name(&d.title, &d.artist, d.playing),
        Bubble::Timer => speech::timer_name(d.timer.as_deref()),
        Bubble::Activity { label, .. } => label.clone(),
    })
}

/// Seconds a released scrub is held against stale playback reports.
const SEEK_HOLD: f64 = 2.0;
/// An observed position this close to the held one means the seek landed.
const SEEK_LANDED: f64 = 1.0;

/// Position to show after a scrub released at `target` `elapsed` seconds ago
/// while the player reports `observed`: the target, run on at `rate` while
/// playing — or `None` once the player has caught up (or the hold expired).
fn held_position(observed: f64, target: f64, elapsed: f64, playing: bool, rate: f64) -> Option<f64> {
    let expected = target + if playing { elapsed.max(0.0) * rate } else { 0.0 };
    ((observed - expected).abs() > SEEK_LANDED && elapsed < SEEK_HOLD).then_some(expected)
}

/// Progress track frame in the expanded media page (bottom-left origin), at
/// rest or hovered: grows about its centre.
fn track_frame(hover: bool) -> NSRect {
    flip(tok_layout::track_rect(hover), crate::widgets::EXPANDED.height)
}

/// Track fraction under a pointer at `p` (track space) on a `size` track:
/// outside the click slop (8 pt vertical, 6 pt horizontal — the bar is thin)
/// it's no seek, unless a scrub is already running — then it clamps, so a
/// fast drag past an end or off the bar lands on that end.
fn scrub_fraction(p: NSPoint, size: NSSize, scrubbing: bool) -> Option<f64> {
    let outside = p.y < -8.0 || p.y > size.height + 8.0 || p.x < -6.0 || p.x > size.width + 6.0;
    if (outside && !scrubbing) || size.width <= 0.0 {
        return None;
    }
    Some((p.x / size.width).clamp(0.0, 1.0))
}

/// Position the island shows for a player report `observed`: the drag's
/// pending position while scrubbing, else a held release, else the report.
fn scrub_position(observed: f64, dragging: Option<f64>, held: Option<f64>) -> f64 {
    dragging.or(held).unwrap_or(observed)
}

/// Model width (fraction of the track) for the progress fill: where it is on
/// screen now. A running fill animates on from there; the model must not jump
/// ahead to the end, or a snapshot of the layer tree (the Reduce Motion
/// cross-fade) shows a full bar.
fn fill_model(plan: ProgressPlan) -> f32 {
    match plan {
        ProgressPlan::Still(f) | ProgressPlan::Run { from: f, .. } => f,
    }
}

/// Inactive mode content is hidden this long after an `apply` (it has faded).
const HIDE_AFTER: f64 = 0.15;

/// Seconds until a mode change's content is at rest: the outgoing content
/// faded and hidden, the incoming content faded in.
fn content_settle(t: &ContentTransition) -> f64 {
    t.out_duration.max(t.in_delay + t.in_duration).max(HIDE_AFTER)
}

/// Identity of the playing track for seek bookkeeping.
fn track_identity(d: &Display) -> String {
    format!("{}\u{1f}{}\u{1f}{}\u{1f}{}", d.source, d.artist, d.title, d.duration)
}

/// Cross-fade whatever `v` draws next (a tint change AppKit can't animate)
/// over `duration` seconds (slowed by `DYN_SLOW`).
pub(crate) fn cross_fade(v: &NSView, duration: f64) {
    let Some(l) = v.layer() else { return };
    let t = objc2_quartz_core::CATransition::new();
    unsafe {
        t.setType(objc2_quartz_core::kCATransitionFade);
        t.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseInEaseOut)));
    }
    t.setDuration(motion::secs(duration));
    l.addAnimation_forKey(&t, Some(&NSString::from_str("crossFade")));
}

/// Playback state the progress fill's running animation was armed from
/// (macOS twin of app-win's `Progress` anchor).
#[derive(Clone, Debug, PartialEq)]
struct ProgressAnchor {
    pos: f64,
    rate: f64,
    playing: bool,
    duration: f64,
    track: String,
    at: std::time::Instant,
}

#[derive(Default)]
struct Progress {
    anchor: RefCell<Option<ProgressAnchor>>,
    /// The fill animates (media page visible).
    armed: Cell<bool>,
}

impl Progress {
    /// New playback state from the display. Returns true when the animation
    /// has to be re-armed (seek, pause / play, rate or track change); the
    /// player's clock ticking along with the animation is not a change.
    fn observe(&self, d: &Display, now: std::time::Instant) -> bool {
        let rate = if d.rate.is_finite() && d.rate > 0.0 { d.rate } else { 1.0 };
        let track = track_identity(d);
        let rearm = match &*self.anchor.borrow() {
            None => true,
            Some(a) => {
                let expected = tok_layout::extrapolate(a.pos, a.rate, a.playing, (now - a.at).as_secs_f64(), a.duration);
                tok_layout::needs_rearm(expected, d.position, a.track == track, a.playing == d.playing, a.rate == rate, d.playing)
            }
        };
        if rearm {
            *self.anchor.borrow_mut() =
                Some(ProgressAnchor { pos: d.position, rate, playing: d.playing, duration: d.duration, track, at: now });
        }
        rearm
    }

    /// Forget the anchor: the next [`observe`](Self::observe) re-arms.
    fn reset(&self) {
        self.anchor.borrow_mut().take();
    }

    /// How the fill moves from `now` on.
    fn plan(&self, now: std::time::Instant) -> ProgressPlan {
        match &*self.anchor.borrow() {
            None => ProgressPlan::Still(0.0),
            Some(a) => {
                let pos = tok_layout::extrapolate(a.pos, a.rate, a.playing, (now - a.at).as_secs_f64(), a.duration);
                tok_layout::progress_plan(pos, a.duration, a.rate, a.playing)
            }
        }
    }
}

/// The notch island's second row (`compact.lyric`, under the notch) shows:
/// only under a notch, for the "Up Next" peek or a song with lyrics
/// (`lyrics`: lyrics on and the compact media has them). A floating pill
/// draws the peek / lyric in its own text line: the row there would draw the
/// same text a second time, 1–2 pt off (a doubled title on a track change).
fn notch_lyric_row(notch: bool, peek: bool, lyrics: bool) -> bool {
    notch && (peek || lyrics)
}

/// The compact title / lyric swap: as [`push_transition`], but a fade runs
/// out before in (`polish::TEXT_SWAP_KEYS`): the old text is gone before the
/// new one shows, so a title and a lyric (other alignments) never sit on top
/// of each other, both legible (UI/UX audit, track change).
fn swap_transition(v: &NSView) {
    use crate::settings::Transition;
    push_transition(v);
    let (kind, speed) = crate::settings::read(|c| (c.lyrics.transition, c.lyrics.transition_speed));
    if !matches!(kind, Transition::Fade | Transition::Karaoke) || motion::fades() {
        return;
    }
    let Some(l) = v.layer() else { return };
    let (times, values) = crate::polish::TEXT_SWAP_KEYS;
    let k = objc2_quartz_core::CAKeyframeAnimation::animationWithKeyPath(Some(&NSString::from_str("opacity")));
    let times: Vec<_> = times.iter().map(|&t| NSNumber::new_f64(t)).collect();
    // Relative to the label's own opacity (1 unless something dims it).
    let base = f64::from(l.opacity());
    let values: Vec<Retained<AnyObject>> =
        values.iter().map(|&o| Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_f64(o * base))))).collect();
    unsafe { k.setValues(Some(&NSArray::from_retained_slice(&values))) };
    k.setKeyTimes(Some(&NSArray::from_retained_slice(&times)));
    k.setDuration(motion::secs(timing::text_transition(speed)));
    l.addAnimation_forKey(&k, Some(&NSString::from_str("textSwap")));
}

/// Slide the next text in from below (lyrics / titles).
fn push_transition(v: &NSView) {
    use crate::settings::Transition;
    let (kind, speed) = crate::settings::read(|c| (c.lyrics.transition, c.lyrics.transition_speed));
    if kind == Transition::Instant {
        return;
    }
    v.setWantsLayer(true);
    let Some(l) = v.layer() else { return };
    // Keep the sliding lines inside the label: at rest the content clip has
    // no mask (a plain rectangular clip costs no offscreen pass).
    l.setMasksToBounds(true);
    let t = objc2_quartz_core::CATransition::new();
    unsafe {
        match kind {
            // Karaoke: the line fades in, then the accent fill runs (`KaraokeFill`).
            Transition::Fade | Transition::Karaoke => t.setType(objc2_quartz_core::kCATransitionFade),
            Transition::Slide => {
                t.setType(objc2_quartz_core::kCATransitionPush);
                t.setSubtype(Some(objc2_quartz_core::kCATransitionFromTop));
            }
            Transition::Wipe => {
                t.setType(objc2_quartz_core::kCATransitionMoveIn);
                t.setSubtype(Some(objc2_quartz_core::kCATransitionFromRight));
            }
            Transition::Instant => {}
        }
        t.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseInEaseOut)));
    }
    t.setDuration(motion::secs(timing::text_transition(speed)));
    l.addAnimation_forKey(&t, Some(&NSString::from_str("text")));
}

/// Idle pill text: clock (if enabled) and the status labels.
fn idle_text(d: &Display) -> String {
    let show_clock = crate::settings::read(|c| c.island.show_clock);
    let mut parts: Vec<&str> = Vec::new();
    if show_clock && !d.clock.is_empty() {
        parts.push(&d.clock);
    }
    if !d.status.is_empty() {
        parts.push(&d.status);
    }
    parts.join("  ")
}

fn fmt_time(s: f64) -> String {
    let s = s.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

// ---------------------------------------------------------------- equalizer

fn build_eq(mtm: MainThreadMarker) -> Retained<NSView> {
    let v = layer_view(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(20.0, 14.0)));
    let root = layer(&v);
    for i in 0..4 {
        let bar = CALayer::new();
        bar.setBackgroundColor(Some(&ramp(Label::Primary).CGColor()));
        bar.setCornerRadius(1.25);
        bar.setAnchorPoint(CGPoint::new(0.5, 0.0));
        bar.setFrame(CGRect::new(CGPoint::new(i as f64 * 5.5, 0.0), CGSize::new(2.5, 14.0)));
        bar.setTransform(objc2_quartz_core::CATransform3D::new_scale(1.0, eq_rest_scale(), 1.0));
        root.addSublayer(&bar);
    }
    v
}

/// Elapsed / remaining labels at their token rects, widened away from the
/// track when the text (measured like every other label: `label_width`)
/// doesn't fit — "100:00" or "-123:45" never truncate (`media::fit_time`,
/// as on Windows). Frames are only touched when they change.
fn layout_times(e: &ExpandedView) {
    use tok_layout::media as m;
    let h = crate::widgets::EXPANDED.height;
    for (label, rect, grow_left) in [(&e.elapsed, m::ELAPSED, true), (&e.remaining, m::REMAINING, false)] {
        let frame = flip(m::fit_time(rect, label_width(label) as f32, grow_left), h);
        if label.frame() != frame {
            label.setFrame(frame);
        }
    }
}

/// Where the expanded content sits, bottom-up as AppKit lays it out.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ExpandedFrames {
    /// The pages container, in the island.
    pages: NSRect,
    /// The tab row, in `pages`.
    tabbar: NSRect,
    /// Every page root (media, shelf, timer), in `pages`, and its bounds
    /// origin: pages are laid out in `EXPANDED`-high coordinates with their
    /// top under the tab row, so a taller page (lyric row) shows below
    /// `EXPANDED` and a shorter one stops early, the top staying put.
    page: NSRect,
    page_origin_y: CGFloat,
}

/// Lay the pages out, top-centred in an island of `size`, for a shown page
/// `page_h` high (`layout::page_height`).
fn expanded_frames(size: NSSize, page_h: CGFloat, top_pad: CGFloat) -> ExpandedFrames {
    let w = crate::widgets::EXPANDED.width;
    let h = page_h;
    ExpandedFrames {
        pages: NSRect::new(NSPoint::new((size.width - w) / 2.0, size.height - h - TAB_ROW - top_pad), NSSize::new(w, h + TAB_ROW)),
        tabbar: NSRect::new(NSPoint::new(0.0, h), NSSize::new(w, TAB_ROW)),
        page: NSRect::new(NSPoint::ZERO, NSSize::new(w, h)),
        page_origin_y: crate::widgets::EXPANDED.height - h,
    }
}

/// The page roots and the tab row are laid out from the bottom of `pages`,
/// and that bottom springs when the height changes: they spring with the
/// shape so they hold still under its top edge. Only while `pages` is on
/// screen — coming in from invisible it starts at its target size, so they
/// are simply in place.
fn pages_children_spring(mode: Mode, pages_on_screen: bool) -> bool {
    mode == Mode::Expanded && pages_on_screen
}

/// The tab row is showing (the pages container is neither hidden nor faded
/// out), so a tab change may animate the selection capsule.
fn tab_row_on_screen(hidden: bool, opacity: f32) -> bool {
    !hidden && opacity > 0.01
}

/// An sRGB + alpha token (`look::progress_fill`, `look::eq_tint`) as a colour.
fn rgba((r, g, b, a): (f64, f64, f64, f64)) -> Retained<NSColor> {
    color(r, g, b, a)
}

/// Bar scale (of its full height) at rest: `PAUSED.eq_rest_h` points.
fn eq_rest_scale() -> f64 {
    dyn_style::look::PAUSED.eq_rest_h / f64::from(tok_layout::eq_bar(0).h)
}

fn set_eq_look(v: &NSView, c: &NSColor) {
    let Some(bars) = (unsafe { layer(v).sublayers() }) else { return };
    let cg = c.CGColor();
    for bar in bars.iter() {
        motion::fade_background(&bar, &cg, timing::RIM_FADE);
    }
}

fn set_eq_running(v: &NSView, on: bool) {
    let Some(bars) = (unsafe { layer(v).sublayers() }) else { return };
    let durations = timing::EQ_PERIODS;
    for (i, bar) in bars.iter().enumerate() {
        let key = NSString::from_str("eq");
        if on {
            if unsafe { bar.animationForKey(&key) }.is_some() {
                continue;
            }
            let a = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("transform.scale.y")));
            unsafe {
                a.setFromValue(Some(&NSNumber::new_f64(0.25)));
                a.setToValue(Some(&NSNumber::new_f64(1.0)));
                a.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseInEaseOut)));
            }
            a.setDuration(durations[i % 4]);
            a.setAutoreverses(true);
            a.setRepeatCount(f32::INFINITY);
            bar.addAnimation_forKey(&a, Some(&key));
        } else if unsafe { bar.animationForKey(&key) }.is_some() {
            // Settle from wherever the bar is to its rest height (no jump).
            let from = unsafe { bar.presentationLayer() }.map_or(eq_rest_scale(), |p| p.transform().m22);
            bar.removeAnimationForKey(&key);
            let a = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("transform.scale.y")));
            unsafe {
                a.setFromValue(Some(&NSNumber::new_f64(from)));
                a.setToValue(Some(&NSNumber::new_f64(eq_rest_scale())));
                a.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseInEaseOut)));
            }
            a.setDuration(motion::secs(timing::RIM_FADE));
            bar.addAnimation_forKey(&a, Some(&NSString::from_str("eqRest")));
        }
    }
}

// ---------------------------------------------------------------- dispatch

/// Run `f` on the main queue after `secs`.
pub fn dispatch_after(secs: f64, f: impl FnOnce() + 'static) {
    // The main queue only runs closures on the main thread, so a non-Send
    // closure is sound here; wrap it to satisfy the `Send` bound.
    struct MainOnly<F>(F);
    unsafe impl<F> Send for MainOnly<F> {}
    let f = MainOnly(f);
    let when = dispatch2::DispatchTime::NOW.time((secs * 1e9) as i64);
    let _ = dispatch2::DispatchQueue::main().after(when, move || {
        let f = f;
        (f.0)()
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_style::SpringTrack;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }

    #[test]
    fn the_notch_lyric_row_never_shows_on_a_floating_pill() {
        // Floating: the pill's own text line draws the peek / lyric; a
        // second row with the same text drew it twice (doubled title on a
        // track change that widened the pill).
        for peek in [false, true] {
            for lyrics in [false, true] {
                assert!(!notch_lyric_row(false, peek, lyrics));
            }
        }
        // Notch: the peek always takes the row, a song with lyrics keeps it.
        assert!(notch_lyric_row(true, true, false));
        assert!(notch_lyric_row(true, false, true));
        assert!(!notch_lyric_row(true, false, false));
    }

    #[test]
    fn expanded_content_holds_under_the_top_while_the_height_springs() {
        // The island changes height with the page's content (lyric row,
        // "Not playing", empty shelf, timer); the shape, `pages` and its
        // children all spring together (one shared fraction `t`). Measured
        // from the island's top edge — which stays put on screen — the tab
        // row and every point of the page content must not move at any point
        // of the spring, floating and notch.
        use tok_layout::page_heights as ph;
        let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let heights = [ph::MEDIA, ph::MEDIA_LYRICS, ph::MEDIA_TRANSLATION, ph::NOT_PLAYING, ph::SHELF_EMPTY, ph::SHELF, ph::TIMER].map(CGFloat::from);
        for (pad, top_pad) in [(4.0, 4.0), (NOTCH_EXPANDED_PAD, NOTCH_TOP_PAD)] {
            for h0 in heights {
                for h1 in heights {
                    let (s0, s1) = (NSSize::new(420.0, h0 + TAB_ROW + pad), NSSize::new(420.0, h1 + TAB_ROW + pad));
                    let (a, b) = (expanded_frames(s0, h0, top_pad), expanded_frames(s1, h1, top_pad));
                    // A point `y` of the page coordinates, measured down from the island top.
                    let content = |pages_y: f64, page_y: f64, origin: f64, top: f64, y: f64| top - (pages_y + page_y + y - origin);
                    let at_rest = content(a.pages.origin.y, a.page.origin.y, a.page_origin_y, s0.height, 100.0);
                    for i in 0..=10 {
                        let t = f64::from(i) / 10.0;
                        let top = lerp(s0.height, s1.height, t);
                        let pages_y = lerp(a.pages.origin.y, b.pages.origin.y, t);
                        let tab_top = pages_y + lerp(a.tabbar.origin.y, b.tabbar.origin.y, t) + TAB_ROW;
                        assert!((top - tab_top - top_pad).abs() < 1e-9, "tab row moved at t={t} ({h0}→{h1})");
                        let page_y = lerp(a.page.origin.y, b.page.origin.y, t);
                        let origin = lerp(a.page_origin_y, b.page_origin_y, t);
                        let y = content(pages_y, page_y, origin, top, 100.0);
                        assert!((y - at_rest).abs() < 1e-9, "page content moved at t={t} ({h0}→{h1})");
                    }
                    // The page coordinates' top sits right under the tab row.
                    let page_top = content(b.pages.origin.y, b.page.origin.y, b.page_origin_y, s1.height, crate::widgets::EXPANDED.height);
                    assert!((page_top - top_pad - TAB_ROW).abs() < 1e-9);
                    // And the page shows exactly its height above the island bottom (+ the floating 4 pt hang).
                    assert!((b.page.size.height - h1).abs() < 1e-9);
                }
            }
        }
    }

    #[test]
    fn pages_children_spring_only_while_the_pages_are_on_screen() {
        assert!(pages_children_spring(Mode::Expanded, true));
        // Coming in from invisible: pages starts at its target size.
        assert!(!pages_children_spring(Mode::Expanded, false));
        assert!(!pages_children_spring(Mode::Compact, true));
    }

    #[test]
    fn missed_leave_only_when_believed_inside_but_pointer_gone() {
        // The bug: entered, then the pointer left during the area swap.
        assert!(missed_leave(true, false, false));
        // Pointer still there: the area reports its own exit later.
        assert!(!missed_leave(true, true, false));
        // Never entered (opened by click/flag/activity): nothing to undo.
        assert!(!missed_leave(false, false, false));
        assert!(!missed_leave(false, true, false));
        // A held button means a drag / scrub owns the pointer.
        assert!(!missed_leave(true, false, true));
    }

    #[test]
    fn flip_turns_top_left_rects_into_bottom_left_frames() {
        use tok_layout::Rect;
        // 10 from the top of a 100-high container, 20 high: bottom edge at 70.
        assert_eq!(flip(Rect::new(5.0, 10.0, 30.0, 20.0), 100.0), rect(5.0, 70.0, 30.0, 20.0));
        // Flush with the top / the bottom.
        assert_eq!(flip(Rect::new(0.0, 0.0, 8.0, 8.0), 28.0), rect(0.0, 20.0, 8.0, 8.0));
        assert_eq!(flip(Rect::new(0.0, 20.0, 8.0, 8.0), 28.0), rect(0.0, 0.0, 8.0, 8.0));
        // Below the container (the media lyric row): negative y.
        assert_eq!(flip(Rect::new(22.0, 180.0, 376.0, 20.0), 178.0), rect(22.0, -22.0, 376.0, 20.0));
        // Vertically centred rects stay centred.
        let c = flip(Rect::new(0.0, 6.0, 22.0, 22.0), 34.0);
        assert_eq!(c.origin.y, 6.0);
    }

    #[test]
    fn flip_keeps_a_top_band_at_the_top() {
        use tok_layout::Rect;
        // A rect laid out in a 32-high top band of a 54-high view lands 22 up.
        let band = tok_layout::compact_rects((200.0, 32.0), None);
        let f = flip(band.art, 54.0);
        assert_eq!(f.origin.y, 22.0 + f64::from(32.0 - band.art.bottom()));
        assert_eq!(flip(Rect::new(0.0, 0.0, 4.0, 32.0), 54.0).origin.y, 22.0);
    }

    #[test]
    fn clip_maps_body_relative_frames_to_the_body() {
        let body = rect(240.0, 60.0, 420.0, 204.0);
        let o = clip_bounds_origin(body);
        // A child at body-relative (22, 92) sits at bounds point (22, 92); the
        // clip's frame is at the origin, so in superview space it lands at
        // (22 - o.x, 92 - o.y) — where it would inside the body.
        assert_eq!((22.0 - o.x, 92.0 - o.y), (262.0, 152.0));
        assert_eq!(clip_bounds_origin(rect(0.0, 0.0, 10.0, 10.0)), NSPoint::new(0.0, 0.0));
    }

    #[test]
    fn clip_takes_clicks_inside_the_shape_only() {
        let shape = rect(100.0, 50.0, 200.0, 40.0);
        assert!(shape_hit(NSPoint::new(150.0, 70.0), shape));
        // Outside: the panel's empty rest and the shadow halo.
        assert!(!shape_hit(NSPoint::new(99.0, 70.0), shape));
        assert!(!shape_hit(NSPoint::new(150.0, 95.0), shape));
        assert!(!shape_hit(NSPoint::new(150.0, 10.0), shape));
        // NSMouseInRect (unflipped) edges: left and top in, right and bottom out.
        assert!(shape_hit(NSPoint::new(100.0, 90.0), shape));
        assert!(!shape_hit(NSPoint::new(300.0, 70.0), shape));
        assert!(!shape_hit(NSPoint::new(150.0, 50.0), shape));
        // Before the first `apply`: nothing.
        assert!(!shape_hit(NSPoint::new(0.0, 0.0), NSRect::ZERO));
    }

    #[test]
    fn scrub_clamps_off_the_bar_once_dragging() {
        let size = NSSize::new(280.0, 4.0);
        // A click: only inside the slop.
        assert_eq!(scrub_fraction(NSPoint::new(140.0, 2.0), size, false), Some(0.5));
        assert_eq!(scrub_fraction(NSPoint::new(140.0, 20.0), size, false), None);
        assert_eq!(scrub_fraction(NSPoint::new(300.0, 2.0), size, false), None);
        // Dragging: past the end → the end; vertical drift keeps following x.
        assert_eq!(scrub_fraction(NSPoint::new(400.0, 2.0), size, true), Some(1.0));
        assert_eq!(scrub_fraction(NSPoint::new(-50.0, 2.0), size, true), Some(0.0));
        assert_eq!(scrub_fraction(NSPoint::new(70.0, 60.0), size, true), Some(0.25));
    }

    #[test]
    fn player_reports_never_move_a_dragged_fill() {
        // Mid-drag: the pointer's position wins over a stale report and an old hold.
        assert_eq!(scrub_position(30.0, Some(120.0), Some(90.0)), 120.0);
        // Released: the hold, then the report.
        assert_eq!(scrub_position(30.0, None, Some(120.0)), 120.0);
        assert_eq!(scrub_position(121.0, None, None), 121.0);
    }

    #[test]
    fn released_scrub_holds_until_the_player_catches_up() {
        // Stale report (still at 30 s) right after releasing at 120 s: hold.
        assert_eq!(held_position(30.0, 120.0, 0.0, true, 1.0), Some(120.0));
        assert_eq!(held_position(30.5, 120.0, 0.5, true, 1.0), Some(120.5));
        assert_eq!(held_position(30.0, 120.0, 0.5, false, 1.0), Some(120.0));
        // The player reports the new position: release the hold.
        assert_eq!(held_position(120.6, 120.0, 0.5, true, 1.0), None);
        // Never held forever.
        assert_eq!(held_position(30.0, 120.0, SEEK_HOLD, true, 1.0), None);
    }

    #[test]
    fn hover_track_grows_about_its_centre_in_the_page() {
        let h = crate::widgets::EXPANDED.height;
        let rest = track_frame(false);
        let hover = track_frame(true);
        assert_eq!(rest, flip(tok_layout::media::TRACK, h));
        assert_eq!((rest.size.height, hover.size.height), (4.0, 7.0));
        assert_eq!(rest.origin.x, hover.origin.x);
        assert_eq!(rest.size.width, hover.size.width);
        let mid = |r: NSRect| r.origin.y + r.size.height / 2.0;
        assert_eq!(mid(rest), mid(hover));
        // Times hug the track by `TIME_GAP` on both sides.
        let gap = f64::from(tok_layout::media::TIME_GAP);
        let el = flip(tok_layout::media::ELAPSED, h);
        let rem = flip(tok_layout::media::REMAINING, h);
        assert_eq!(hover.origin.x - (el.origin.x + el.size.width), gap);
        assert_eq!(rem.origin.x - (hover.origin.x + hover.size.width), gap);
    }

    #[test]
    fn glass_corners_only_at_rest() {
        assert_eq!(glass_corner_radius(true, 36.0, true), 36.0);
        // Oversized in flight: square (the body clips it).
        assert_eq!(glass_corner_radius(false, 36.0, true), 0.0);
        // Notch island: top corners square, so the glass can't round all four.
        assert_eq!(glass_corner_radius(true, 32.0, false), 0.0);
    }

    #[test]
    fn merged_split_glass_keeps_the_island_shape() {
        let island = NSSize::new(220.0, 36.0);
        let (size, r) = settled_split_glass(true, island, 18.0, true);
        assert_eq!((size.width, size.height, r), (220.0, 36.0, 18.0));
        // Metaball path: reaches under the bubble, square (the mask rounds it).
        let (size, r) = settled_split_glass(false, island, 18.0, true);
        assert_eq!((size.width, size.height, r), (220.0 + split::REACH, 36.0, 0.0));
    }

    #[test]
    fn notch_black_stays_black() {
        for hc in [false, true] {
            assert_eq!(black_opacity(true, false, 0.4, hc), 1.0);
            assert_eq!(black_opacity(true, true, 0.4, hc), 1.0);
        }
    }

    #[test]
    fn solid_fill_drops_the_dim() {
        assert_eq!(black_opacity(false, true, 0.4, false), 0.0);
        assert_eq!(black_opacity(false, true, 0.4, true), 0.0);
        assert_eq!(black_opacity(false, false, 0.4, false), 0.4);
    }

    #[test]
    fn increase_contrast_thickens_the_glass_and_the_rim() {
        assert_eq!(black_opacity(false, false, 0.4, true), 0.75);
        assert_eq!(black_opacity(false, false, 0.9, true), 0.9);
        assert_eq!(rim_alpha(0.5, false), 0.5);
        assert_eq!(rim_alpha(0.5, true), 0.8);
        assert_eq!(rim_alpha(0.9, true), 1.0);
    }

    #[test]
    fn glint_never_while_still() {
        assert!(glint_fires(true, true, false));
        assert!(!glint_fires(true, true, true));
        assert!(!glint_fires(false, true, false));
        assert!(!glint_fires(true, false, false));
    }

    #[test]
    fn secondary_controls_rest_dim_and_reveal_unless_high_contrast() {
        assert_eq!(reveal_alpha(false, false), Label::Tertiary.alpha());
        assert_eq!(reveal_alpha(true, false), Label::Primary.alpha());
        assert_eq!(reveal_alpha(false, true), Label::Primary.high_contrast());
        assert_eq!(reveal_alpha(true, true), Label::Primary.high_contrast());
    }

    #[test]
    fn fill_and_eq_tokens_follow_the_contrast_ramp() {
        let paused = dyn_style::look::progress_fill(None, false);
        assert_eq!(contrast_rgba(paused, false), paused);
        assert_eq!(contrast_rgba(paused, true).3, Label::Secondary.high_contrast());
        let rest = dyn_style::look::eq_tint(None, false);
        assert_eq!(contrast_rgba(rest, true).3, Label::Tertiary.high_contrast());
        // An accent is not a ramp colour.
        let accent = dyn_style::look::eq_tint(Some((0.9, 0.2, 0.4)), true);
        assert_eq!(contrast_rgba(accent, true), accent);
        // The fill is neutral: on the ramp even with an accent.
        let playing = dyn_style::look::progress_fill(Some((0.9, 0.2, 0.4)), true);
        assert_eq!(contrast_rgba(playing, true).3, Label::Primary.high_contrast());
    }

    #[test]
    fn union_holds_both_rects() {
        let u = union(rect(0.0, 10.0, 20.0, 5.0), rect(5.0, 0.0, 30.0, 4.0));
        assert_eq!((u.origin.x, u.origin.y, u.size.width, u.size.height), (0.0, 0.0, 35.0, 15.0));
    }

    #[test]
    fn slider_steps_stay_on_the_track() {
        assert_eq!(seek_step(true, 30.0, 200.0, 10.0), Some(40.0));
        assert_eq!(seek_step(true, 5.0, 200.0, -10.0), Some(0.0));
        assert_eq!(seek_step(true, 195.0, 200.0, 10.0), Some(200.0));
        assert_eq!(seek_step(false, 30.0, 200.0, 10.0), None);
        assert_eq!(seek_step(true, 0.0, 0.0, 10.0), None);
    }

    #[test]
    fn bubble_reads_in_the_shared_wording() {
        let mut d = Display { title: "Midnight City".into(), artist: "M83".into(), playing: true, ..Default::default() };
        assert_eq!(bubble_label(&d), None);
        d.bubble = Some(Bubble::Media);
        assert_eq!(bubble_label(&d).as_deref(), Some("Midnight City, M83"));
        d.playing = false;
        assert_eq!(bubble_label(&d).as_deref(), Some("Midnight City, M83, paused"));
        d.bubble = Some(Bubble::Timer);
        d.timer = Some("24:59".into());
        assert_eq!(bubble_label(&d).as_deref(), Some("Focus timer 24:59"));
    }

    fn act(icon: &str, level: Option<f32>) -> Activity {
        Activity { icon: icon.into(), text: String::new(), level, tint: (1.0, 1.0, 1.0), ..Default::default() }
    }

    #[test]
    fn speaker_and_brightness_are_variable_symbols() {
        assert_eq!(activity_symbol("speaker.wave.1.fill", Some(0.2)), ("speaker.wave.3.fill", Some(0.2f32 as f64)));
        assert_eq!(activity_symbol("speaker.wave.3.fill", Some(1.4)), ("speaker.wave.3.fill", Some(1.0)));
        assert_eq!(activity_symbol("sun.max.fill", Some(0.5)), ("sun.max.fill", Some(0.5)));
        assert_eq!(activity_symbol("speaker.slash.fill", Some(0.0)), ("speaker.slash.fill", None));
        assert_eq!(activity_symbol("airpods", None), ("airpods", None));
    }

    #[test]
    fn bounce_once_per_arbiter_arrival() {
        let arrive = |id, icon, l| Activity { id, arrival: true, ..act(icon, l) };
        let tick = |id, icon, l| Activity { id, ..act(icon, l) };
        assert!(attention_fires(None, Some(&arrive(1, "speaker.wave.1.fill", Some(0.2)))));
        // The same arrival on a later refresh: no second bounce.
        assert!(!attention_fires(Some(&arrive(1, "speaker.wave.1.fill", Some(0.2))), Some(&arrive(1, "speaker.wave.1.fill", Some(0.2)))));
        // Level ticks and mute are no arrivals.
        assert!(!attention_fires(Some(&arrive(1, "speaker.wave.1.fill", Some(0.2))), Some(&tick(2, "speaker.slash.fill", Some(0.0)))));
        // Another kind in the HUD slot is.
        assert!(attention_fires(Some(&tick(2, "speaker.wave.1.fill", Some(0.2))), Some(&arrive(3, "sun.max.fill", Some(0.5)))));
        // Back from under a HUD: already arrived.
        assert!(!attention_fires(Some(&tick(3, "sun.max.fill", Some(0.5))), Some(&tick(1, "airpods", None))));
        assert!(!attention_fires(Some(&tick(2, "speaker.wave.1.fill", Some(0.2))), None));
        assert_eq!(speech::kind("speaker.wave.2.fill"), "speaker");
        assert_eq!(speech::kind("airpods"), "airpods");
    }

    #[test]
    fn a_bubble_arrival_is_announced_once() {
        let b = |id, arrival| Bubble::Activity { id, arrival, icon: "airpods".into(), tint: (1.0, 1.0, 1.0), label: "AirPods".into() };
        assert!(bubble_arrives(None, Some(&b(1, true))));
        assert!(bubble_arrives(Some(&Bubble::Media), Some(&b(1, true))));
        assert!(!bubble_arrives(Some(&b(1, true)), Some(&b(1, true))), "same arrival, later refresh");
        assert!(!bubble_arrives(None, Some(&b(1, false))), "spent");
        assert!(bubble_arrives(Some(&b(1, true)), Some(&b(2, true))));
        assert!(!bubble_arrives(Some(&b(1, true)), Some(&Bubble::Timer)));
    }

    #[test]
    fn a_spent_arrival_is_no_activity_change() {
        let a = Activity { id: 3, arrival: true, ..act("airpods", None) };
        let spent = Activity { arrival: false, ..a.clone() };
        assert!(same_activity(Some(&a), Some(&spent)));
        assert!(!same_activity(Some(&a), Some(&Activity { id: 4, ..spent })));
        assert!(!same_activity(Some(&a), None));
    }

    #[test]
    fn the_timer_holding_the_compact_island_is_no_media_there() {
        let d = Display { has_media: true, timer: Some("24:00".into()), timer_attached: true, has_lyrics: true, ..Default::default() };
        assert!(!compact_media(&d));
        assert!(compact_media(&Display { timer_attached: false, ..d.clone() }));
        assert!(!compact_media(&Display { has_media: false, timer: None, ..d }));
    }

    #[test]
    fn announce_arrivals_now_and_level_ticks_once_settled() {
        let tick = |id, l| Activity { id, ..act("speaker.wave.2.fill", Some(l)) };
        let first = Activity { arrival: true, ..tick(1, 0.5) };
        assert_eq!(announcement(None, Some(&first)), Announcement::Now);
        assert_eq!(announcement(Some(&first), Some(&tick(2, 0.56))), Announcement::Settled);
        assert_eq!(announcement(Some(&tick(2, 0.56)), Some(&tick(2, 0.56))), Announcement::None);
        assert_eq!(announcement(Some(&tick(2, 0.5)), None), Announcement::None);
        // Mute is a level change of the same family: settled.
        let mute = Activity { id: 3, ..act("speaker.slash.fill", Some(0.0)) };
        assert_eq!(announcement(Some(&tick(2, 0.5)), Some(&mute)), Announcement::Settled);
        // A kind change arrives: at once. A text update of the shown kind too.
        let sun = Activity { id: 4, arrival: true, ..act("sun.max.fill", Some(0.4)) };
        assert_eq!(announcement(Some(&tick(2, 0.5)), Some(&sun)), Announcement::Now);
        let bt = |id| Activity { id, ..act("airpods", None) };
        assert_eq!(announcement(Some(&bt(4)), Some(&bt(5))), Announcement::Now);
        // Back from under the HUD (or from the bubble): not again.
        assert_eq!(announcement(Some(&tick(2, 0.5)), Some(&bt(5))), Announcement::None);
        assert_eq!(announcement(None, Some(&bt(5))), Announcement::None);
    }

    #[test]
    fn value_rolls_in_the_direction_it_moves() {
        assert_eq!(roll_direction("62", "69"), Some(true));
        assert_eq!(roll_direction("69", "62"), Some(false));
        assert_eq!(roll_direction("62", "62"), None);
        assert_eq!(roll_direction("", "62"), None);
        assert_eq!(roll_direction("100", "94"), Some(false));
    }

    #[test]
    fn rim_tinted_only_while_media_shows() {
        assert!(rim_shows_media(Mode::Compact, Page::Shelf, true));
        assert!(rim_shows_media(Mode::Expanded, Page::Media, true));
        assert!(!rim_shows_media(Mode::Expanded, Page::Timer, true));
        assert!(!rim_shows_media(Mode::Idle, Page::Media, true));
        assert!(!rim_shows_media(Mode::Activity, Page::Media, true));
        assert!(!rim_shows_media(Mode::Compact, Page::Media, false));
    }

    #[test]
    fn rim_all_corners_is_the_floating_mask() {
        let all = CACornerMask::LayerMinXMinYCorner
            | CACornerMask::LayerMaxXMinYCorner
            | CACornerMask::LayerMinXMaxYCorner
            | CACornerMask::LayerMaxXMaxYCorner;
        assert_eq!(all, ALL_CORNERS);
    }

    /// Gradient value (0..1 along start → end) at point (x, y) of a `w` × `h` layer.
    fn glint_t(p: (CGPoint, CGPoint), w: f64, h: f64, x: f64, y: f64) -> f64 {
        let (s, e) = p;
        let (du, dv) = (e.x - s.x, e.y - s.y);
        ((x / w - s.x) * du + (y / h - s.y) * dv) / (du * du + dv * dv)
    }

    #[test]
    fn glint_upright_without_tilt() {
        let (s, e) = glint_points(100.0, 20.0, 100.0, 0.0);
        assert!((s.x - 0.0).abs() < 1e-9 && (e.x - 1.0).abs() < 1e-9);
        assert!((s.y - 0.5).abs() < 1e-9 && (e.y - 0.5).abs() < 1e-9);
    }

    #[test]
    fn glint_band_leans_by_tilt() {
        let (w, h, band, tilt) = (180.0, 40.0, 120.0, GLINT.tilt);
        let p = glint_points(w, h, band, tilt);
        // Centred: the peak line passes through the middle.
        assert!((glint_t(p, w, h, w / 2.0, h / 2.0) - 0.5).abs() < 1e-9);
        // Going up by dy, the same value sits dy·tan(tilt) to the right.
        let dy = 10.0;
        let t0 = glint_t(p, w, h, 50.0, 10.0);
        let t1 = glint_t(p, w, h, 50.0 + dy * tilt.tan(), 10.0 + dy);
        assert!((t0 - t1).abs() < 1e-9, "{t0} vs {t1}");
        // The gradient spans `band` points horizontally.
        let span = glint_t(p, w, h, 50.0 + band, 10.0) - t0;
        assert!((span - 1.0).abs() < 1e-9, "{span}");
    }

    #[test]
    fn glint_frame_stays_on_the_top_edge() {
        // Expanded: radius 36 on a ~200 pt tall island → only the top 36 pt.
        let (f, band) = glint_frame(CGSize::new(400.0, 200.0), 36.0);
        assert!((f.size.height - 36.0).abs() < 1e-9);
        assert!((f.origin.y - 164.0).abs() < 1e-9, "top edge, unflipped: {}", f.origin.y);
        assert!((f.origin.y + f.size.height - 200.0).abs() < 1e-9);
        assert!((f.origin.x + f.size.width).abs() < 1e-9, "parked left of the island");
        assert!((f.size.width - (band + 36.0 * GLINT.tilt.tan())).abs() < 1e-9);
        // Compact pill: radius ≥ h/2 → the top half, as before.
        let (f, _) = glint_frame(CGSize::new(200.0, 32.0), 100.0);
        assert!((f.size.height - 16.0).abs() < 1e-9 && (f.origin.y - 16.0).abs() < 1e-9);
    }

    /// Highest value a track reaches from `start` on (sampled every ms for 3 s).
    fn peak(track: &SpringTrack) -> f64 {
        (0..3000).map(|i| track.state(track.start + f64::from(i) / 1000.0).0).fold(f64::MIN, f64::max)
    }

    #[test]
    fn glass_never_shrinks_in_flight() {
        let big = NSSize::new(478.0, 300.0);
        let g = glass_size(NSSize::new(210.0, 40.0), NSSize::new(200.0, 34.0), big, true);
        assert!(g.width >= big.width && g.height >= big.height);
        // At rest (no animation) it is exactly the shape.
        let t = NSSize::new(200.0, 34.0);
        assert_eq!(glass_size(NSSize::new(440.0, 200.0), t, big, false), t);
    }

    #[test]
    fn glass_covers_early_reversal() {
        // Expand 200 → 440 with SNAPPY, reverse to 200 with SMOOTH 40 ms in,
        // keeping the velocity: the shape still grows past where it was.
        let expand = SpringTrack { spring: Spring::SNAPPY, start: 0.0, from: 200.0, to: 440.0, v0: 0.0 };
        let rest = NSSize::new(200.0, 34.0);
        let open = NSSize::new(440.0, 34.0);
        let g1 = glass_size(rest, open, rest, true);
        let back = expand.retarget(0.04, 200.0, Spring::SMOOTH);
        let top = peak(&back);
        assert!(top > back.from + 10.0, "reversal should overshoot: {top} vs {}", back.from);
        // The cover of this move alone would not do…
        assert!(glass_cover(NSSize::new(back.from, 34.0), rest).width < top);
        // …but the glass never shrinks in flight, so it covers the peak.
        let g2 = glass_size(NSSize::new(back.from, 34.0), rest, g1, true);
        assert!(g2.width >= top, "glass {} < peak {top}", g2.width);
    }

    fn playing(pos: f64) -> Display {
        Display { title: "T".into(), playing: true, has_media: true, position: pos, duration: 200.0, rate: 1.0, ..Default::default() }
    }

    #[test]
    fn progress_runs_to_the_end_and_ignores_the_clock_ticking() {
        let p = Progress::default();
        let t0 = std::time::Instant::now();
        assert!(p.observe(&playing(50.0), t0), "first state arms");
        assert_eq!(p.plan(t0), ProgressPlan::Run { from: 0.25, secs: 150.0 });
        // The 2 Hz tick: the player's clock moves with the animation → no re-arm.
        let t1 = t0 + std::time::Duration::from_millis(500);
        assert!(!p.observe(&playing(50.5), t1));
        assert!(!p.observe(&playing(51.2), t1), "drift within tolerance");
        // Seek → re-arm (the fill jumps to the new spot).
        assert!(p.observe(&playing(120.0), t1));
        assert_eq!(p.plan(t1), ProgressPlan::Run { from: 0.6, secs: 80.0 });
    }

    #[test]
    fn progress_holds_still_when_paused_and_rearms_on_track_change() {
        let p = Progress::default();
        let t0 = std::time::Instant::now();
        p.observe(&playing(50.0), t0);
        let paused = Display { playing: false, rate: 0.0, ..playing(50.0) };
        let t1 = t0 + std::time::Duration::from_secs(3);
        assert!(p.observe(&paused, t1), "pause re-arms");
        assert_eq!(p.plan(t1), ProgressPlan::Still(0.25));
        assert!(!p.observe(&paused, t1 + std::time::Duration::from_secs(5)), "still paused");
        let other = Display { title: "U".into(), ..playing(0.0) };
        assert!(p.observe(&other, t1), "track change re-arms");
        // Double speed halves the remaining time.
        let fast = Display { rate: 2.0, ..playing(0.0) };
        let other_fast = Display { title: "U".into(), ..fast };
        assert!(p.observe(&other_fast, t1), "rate change re-arms");
        assert_eq!(p.plan(t1), ProgressPlan::Run { from: 0.0, secs: 100.0 });
    }

    #[test]
    fn capsule_jumps_while_the_tab_row_is_away() {
        assert!(tab_row_on_screen(false, 1.0));
        assert!(!tab_row_on_screen(true, 1.0), "hidden after a collapse");
        assert!(!tab_row_on_screen(false, 0.0), "faded out, about to hide");
    }

    #[test]
    fn eq_rests_at_three_points() {
        assert!((eq_rest_scale() * 14.0 - 3.0).abs() < 1e-9);
    }

    #[test]
    fn symbols_are_built_once_per_name_size_and_weight() {
        let a = symbol("music.note", 12.0).expect("symbol");
        let b = symbol("music.note", 12.0).expect("symbol");
        assert!(std::ptr::eq(&*a, &*b), "served from the cache");
        let c = symbol("music.note", 26.0).expect("symbol");
        assert!(!std::ptr::eq(&*a, &*c), "size is part of the key");
        assert!(symbol("no.such.symbol.anywhere", 12.0).is_none());
    }

    #[test]
    fn progress_model_follows_the_fill_not_the_end() {
        let p = Progress::default();
        let t0 = std::time::Instant::now();
        p.observe(&playing(50.0), t0);
        assert_eq!(fill_model(p.plan(t0)), 0.25, "armed: model at the start, not at 1.0");
        // A tick 10 s later (no re-arm): the model moves with the playhead.
        let t1 = t0 + std::time::Duration::from_secs(10);
        assert!(!p.observe(&playing(60.0), t1));
        assert_eq!(fill_model(p.plan(t1)), 0.3);
        let paused = Display { playing: false, rate: 0.0, ..playing(60.0) };
        p.observe(&paused, t1);
        assert_eq!(fill_model(p.plan(t1)), 0.3, "paused: held");
    }

    #[test]
    fn content_settles_after_the_slower_side_and_the_hide() {
        assert!((content_settle(&timing::CONTENT) - 0.38).abs() < 1e-9, "in-delay + in");
        let quick = ContentTransition { out_duration: 0.05, in_duration: 0.05, in_delay: 0.0, ..timing::CONTENT };
        assert_eq!(content_settle(&quick), HIDE_AFTER, "never before inactive content is hidden");
        let slow_out = ContentTransition { out_duration: 0.5, ..timing::CONTENT };
        assert_eq!(content_settle(&slow_out), 0.5);
    }

    #[test]
    fn progress_reset_forces_a_rearm_for_small_drag_steps() {
        let p = Progress::default();
        let t0 = std::time::Instant::now();
        p.observe(&playing(50.0), t0);
        // A 0.5 s drag step is inside the seek tolerance…
        assert!(!p.observe(&playing(50.5), t0));
        // …but a drag resets the anchor, so the fill lands exactly on it.
        p.reset();
        assert!(p.observe(&playing(51.0), t0));
        assert_eq!(p.plan(t0), ProgressPlan::Run { from: 51.0 / 200.0, secs: 149.0 });
    }
}
