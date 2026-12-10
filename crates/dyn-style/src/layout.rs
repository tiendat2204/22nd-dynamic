//! Pure layout math for the island — the floating (no notch) case of
//! `app/src/island.rs`, in DIPs with a **top-left** origin (AppKit's frames
//! are bottom-left; every rect here is the macOS one flipped).
//!
//! No platform types: everything here is unit-tested.

use dyn_settings::PillWidth;

use crate::Spring;

/// Panel (window) size in DIPs — the macOS `PANEL`.
pub const PANEL: (f32, f32) = (640.0, 330.0);
/// Height of the tab row on top of the expanded island.
pub const TAB_ROW: f32 = 28.0;
/// Extra height of the expanded island when a lyric row is shown (the
/// legacy fixed-height layout, `SizeInput::page_state` = `None`).
pub const LYRIC_ROW: f32 = 28.0;
/// Extra height of the media page for its lyric area: the previous, current
/// and next lines (`media::LYRIC_PREV` / `LYRIC` / `LYRIC_NEXT`).
pub const LYRIC_AREA: f32 = 70.0;
/// Extra height under the lyric row for its translation line
/// (`lyrics.show_translation`, bilingual lyrics).
pub const TRANSLATION_ROW: f32 = 18.0;
/// Height (and round diameter) of the minimal bubble: the compact island's
/// height, as Apple's minimal presentation is the island's height.
pub const BUBBLE: f32 = 34.0;
/// The bubble widens into an oval for wide content (`12:04`) up to this
/// multiple of its height (Apple's minimal: 36.67–45 pt wide).
pub const BUBBLE_MAX_ASPECT: f32 = 1.23;
/// Side padding of wide bubble content.
pub const BUBBLE_PAD: f32 = 6.0;
/// Gap between the screen top and the floating island.
pub const FLOAT_GAP: f32 = 6.0;
/// Size of the expanded island's page content (macOS `widgets::EXPANDED`).
pub const EXPANDED: (f32, f32) = (420.0, 178.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Nothing to show: the small clock pill.
    Idle,
    /// Now playing (or a focus timer): art + text + equalizer.
    Compact,
    /// Hovered / opened: the full media page with a tab row.
    Expanded,
    /// A transient activity (volume, charging, Bluetooth…).
    Activity,
}

impl Mode {
    #[cfg(test)]
    pub const ALL: [Mode; 4] = [Mode::Idle, Mode::Compact, Mode::Expanded, Mode::Activity];

    /// Spring used to move *into* this mode (macOS `apply`) in the Snappy
    /// style; the style-aware one is `Springs::for_mode`.
    pub fn spring(self) -> Spring {
        crate::spring::Springs::SNAPPY.for_mode(self)
    }

    /// `--demo` order: Idle → Compact → Expanded → Activity → Idle …
    pub fn next_demo(self) -> Mode {
        match self {
            Mode::Idle => Mode::Compact,
            Mode::Compact => Mode::Expanded,
            Mode::Expanded => Mode::Activity,
            Mode::Activity => Mode::Idle,
        }
    }

    pub fn from_name(name: &str) -> Option<Mode> {
        Some(match name {
            "idle" => Mode::Idle,
            "compact" => Mode::Compact,
            "expanded" => Mode::Expanded,
            "activity" => Mode::Activity,
            _ => return None,
        })
    }
}

/// Pages of the expanded island (tab row at the top).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Media,
    Shelf,
    Timer,
    /// System Monitor: CPU, RAM and (when there is one) the battery.
    System,
    /// Developer: agents, Rex commands, dev server ports and recent
    /// commands (`crate::dev_page`); its tab shows only while enabled.
    Dev,
}

impl Page {
    /// The pages in tab order (the enum order).
    pub const ALL: [Page; 5] = [Page::Media, Page::Shelf, Page::Timer, Page::System, Page::Dev];

    /// The pages whose tabs show, in tab order: the Dev tab is last, so
    /// every other tab keeps its place whether it shows or not.
    pub fn tabs(dev: bool) -> &'static [Page] {
        if dev {
            &Page::ALL
        } else {
            &Page::ALL[..4]
        }
    }

    /// `--page=<name>` / the debug `page:<name>` action.
    pub fn from_name(name: &str) -> Option<Page> {
        Some(match name {
            "media" => Page::Media,
            "shelf" => Page::Shelf,
            "timer" => Page::Timer,
            "system" => Page::System,
            "dev" => Page::Dev,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

/// Round a DIP coordinate to whole device pixels (crisp text and art).
pub fn snap(v: f32, scale: f32) -> f32 {
    if scale <= 0.0 {
        return v;
    }
    (v * scale).round() / scale
}

/// The lyric pill (floating compact pill showing the current lyric line).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LyricPill {
    /// Measured width of the widest line, DIPs.
    pub text_w: f32,
    /// Lines shown (1–3).
    pub lines: u8,
    pub width: PillWidth,
    /// Artwork icon on the left.
    pub icon: bool,
}

/// What the mode sizes depend on besides the mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SizeInput {
    /// Measured width of the idle text (clock + status), DIPs.
    pub idle_text_w: f32,
    /// `Some` while the compact pill shows a lyric line.
    pub lyric_pill: Option<LyricPill>,
    /// The track has lyrics (the expanded media page gets a lyric row).
    pub has_lyrics: bool,
    pub page: Page,
    /// `Some`: the expanded height follows the page's content ([`page_height`]).
    /// `None`: the fixed legacy height (`EXPANDED.1` + lyric row from
    /// `has_lyrics`) every page had before content heights; kept until each
    /// app's pages are laid out top-down for the shorter states.
    pub page_state: Option<PageState>,
}

impl Default for SizeInput {
    fn default() -> Self {
        SizeInput { idle_text_w: 0.0, lyric_pill: None, has_lyrics: false, page: Page::Media, page_state: None }
    }
}

/// What the expanded pages' natural heights depend on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageState {
    /// Something is playing / paused (else the media page says "Not playing").
    pub has_media: bool,
    /// The track has lyrics (the media page gets its lyric row).
    pub lyrics: bool,
    /// Items on the shelf (0 = the empty drop zone).
    pub shelf_count: usize,
    /// The machine has a battery (the System page gets its row).
    pub battery: bool,
    /// The lyric row carries a translation line (the setting is on and the
    /// track's lyrics are bilingual): one more row under it.
    pub translation: bool,
    /// The output picker is open on this view with this many rows (output
    /// devices, or apps in the mixer's Apps view): the media page is as tall
    /// as the list ([`picker::content_height`]), at most
    /// [`picker::max_listed`] rows.
    pub picker: Option<(PickerView, usize)>,
    /// AI usage rows on the System page (`crate::quota::rows`, at most
    /// [`crate::quota::MAX_ROWS`]).
    pub quota_rows: usize,
    /// Rows per section of the Dev page (`dev_page::Board::counts`).
    pub dev_rows: [usize; 4],
}

/// Natural page heights, points, without the tab row (the macOS round-3
/// recon). Every one is above Apple's 160 pt expanded ceiling once the tab
/// row is added; the tab row is ours (ruling: a target, not forced).
pub mod page_heights {
    /// Media page: art + title block, progress row, transport (today's 178).
    pub const MEDIA: f32 = super::EXPANDED.1;
    /// Media page with the lyric area (previous / current / next line) under
    /// the transport.
    pub const MEDIA_LYRICS: f32 = MEDIA + super::LYRIC_AREA;
    /// Media page with the lyric row and its translation line.
    pub const MEDIA_TRANSLATION: f32 = MEDIA_LYRICS + super::TRANSLATION_ROW;
    /// "Not playing": placeholder art + one line, no progress or transport.
    pub const NOT_PLAYING: f32 = 120.0;
    /// Shelf header + the drop zone (glyph, hint and its second line, 10 pt
    /// clear of the dashed edge).
    pub const SHELF_EMPTY: f32 = 158.0;
    /// Shelf header + the 112 pt tile row (today's 178).
    pub const SHELF: f32 = super::EXPANDED.1;
    /// Timer: the 128 pt ring with 14 pt above and below (≈ the recon's 150).
    pub const TIMER: f32 = 156.0;
    /// System Monitor: the CPU and RAM rows ([`super::system::content_height`]).
    pub const SYSTEM: f32 = 120.0;
    /// System Monitor with the battery row.
    pub const SYSTEM_BATTERY: f32 = 162.0;
}

/// Natural height of an expanded `page` (without the tab row) in `state`.
pub fn page_height(page: Page, state: PageState) -> f32 {
    use page_heights::*;
    match page {
        Page::Media if !state.has_media => NOT_PLAYING,
        Page::Media => {
            let natural = if state.lyrics && state.translation {
                MEDIA_TRANSLATION
            } else if state.lyrics {
                MEDIA_LYRICS
            } else {
                MEDIA
            };
            // The picker's list replaces the page's content: fit it, taller
            // or shorter than the media page.
            state.picker.map_or(natural, |(view, rows)| picker::content_height(view, rows))
        }
        Page::Shelf if state.shelf_count == 0 => SHELF_EMPTY,
        Page::Shelf => SHELF,
        Page::Timer => TIMER,
        Page::System if state.quota_rows > 0 => {
            system::content_height(2 + usize::from(state.battery) + state.quota_rows.min(crate::quota::MAX_ROWS))
        }
        Page::System if state.battery => SYSTEM_BATTERY,
        Page::System => SYSTEM,
        Page::Dev => crate::dev_page::layout::content_height(&state.dev_rows),
    }
}

/// The activity pill (a level HUD, the widest pill presentation).
pub const ACTIVITY: (f32, f32) = (290.0, 36.0);

/// Narrowest text-only activity pill ([`activity_text_width`]).
pub const ACTIVITY_TEXT_MIN_W: f32 = 120.0;

/// A text-only activity pill ("Caps Lock on", no level, nothing paired):
/// as wide as its glyph slot, the label (`text_w`, measured) and the
/// trailing inset that [`activity_rects`] lays out — Apple sizes the compact
/// presentation to its content — never wider than the level HUD.
pub fn activity_text_width(text_w: f32) -> f32 {
    let r = activity_rects(ACTIVITY);
    let trail = ACTIVITY.0 - r.text.right();
    let w = r.text.x + text_w.max(0.0) + trail;
    if w.is_finite() {
        w.clamp(ACTIVITY_TEXT_MIN_W, ACTIVITY.0)
    } else {
        ACTIVITY.0
    }
}

/// Floating idle pill width: fits clock + battery + CPU/RAM text.
pub fn idle_width(text_w: f32) -> f32 {
    (text_w + 28.0).max(110.0)
}

/// Floating compact pill: 250×34 for a title; as a lyric pill it follows the
/// lyric settings (width Auto = stretch to the line, lines 1–3, icon).
pub fn compact_size(pill: Option<LyricPill>) -> (f32, f32) {
    let Some(p) = pill else { return (250.0, 34.0) };
    let h = 34.0 + 15.0 * f32::from(p.lines.max(1) - 1);
    let w = match p.width {
        PillWidth::Fixed(px) => px as f32,
        PillWidth::Auto => {
            let (lead, trail) = compact_text_insets(h, p.icon);
            lead + p.text_w + trail
        }
    };
    // Keep room for the shadow and privacy dots inside the panel.
    let max = (PillWidth::MAX as f32).min(PANEL.0 - 80.0);
    (w.clamp(PillWidth::MIN as f32, max), h)
}

/// Island size per mode (macOS `size_for`, floating case).
pub fn size_for(mode: Mode, input: &SizeInput) -> (f32, f32) {
    let page_h = match input.page_state {
        Some(state) => page_height(input.page, state),
        None => EXPANDED.1 + if input.has_lyrics && input.page == Page::Media { LYRIC_ROW } else { 0.0 },
    };
    match mode {
        Mode::Idle => (idle_width(input.idle_text_w), 30.0),
        Mode::Compact => compact_size(input.lyric_pill),
        Mode::Activity => ACTIVITY,
        Mode::Expanded => (EXPANDED.0, page_h + TAB_ROW),
    }
}

/// Corner radius of the expanded card (Apple's island: 44 at ≤ 160 tall).
pub const EXPANDED_RADIUS: f32 = 42.0;

/// Corner radius (macOS `radius_for`, floating case): a capsule, except the
/// expanded card.
pub fn radius_for(mode: Mode, size: (f32, f32)) -> f32 {
    match mode {
        Mode::Expanded => EXPANDED_RADIUS,
        // The ask card is a rounded card (its buttons sit in the corners).
        Mode::Activity if size.0 == crate::agent::WIDTH => crate::agent::RADIUS,
        _ => size.1 / 2.0,
    }
}

/// Smallest radius [`concentric`] gives (badges, Rex's 4 pt).
pub const CONCENTRIC_MIN: f32 = 4.0;

/// Radius of a shape nested `inset` inside a parent of radius `outer_r`, so
/// both corners share a centre: `outer_r − inset`, at least
/// [`CONCENTRIC_MIN`] (also for non-finite input).
pub fn concentric(outer_r: f32, inset: f32) -> f32 {
    let r = outer_r - inset;
    if r.is_finite() {
        r.max(CONCENTRIC_MIN)
    } else {
        CONCENTRIC_MIN
    }
}

/// Left edge from which a pill of radius `r` that keeps a margin `m` from a
/// card's top edge also keeps `m` from the card's corner arc (radius
/// `outer_r`): its cap centre must be at least `outer_r` in, so `outer_r − r`.
pub fn corner_clear_x(outer_r: f32, r: f32) -> f32 {
    (outer_r - r).max(0.0)
}

/// The minimal bubble's size for content `content_w` wide: a circle, widening
/// into an oval (padding [`BUBBLE_PAD`] a side) up to [`BUBBLE_MAX_ASPECT`].
pub fn bubble_size(content_w: f32) -> (f32, f32) {
    let w = content_w + 2.0 * BUBBLE_PAD;
    let w = if w.is_finite() { w.clamp(BUBBLE, BUBBLE * BUBBLE_MAX_ASPECT) } else { BUBBLE };
    (w, BUBBLE)
}

/// Island rect inside the panel: centred, `FLOAT_GAP` below the screen top
/// (at Size 1; the app places it with `crate::placement`).
#[cfg(test)]
pub fn island_rect(size: (f32, f32)) -> Rect {
    Rect::new((PANEL.0 - size.0) / 2.0, FLOAT_GAP, size.0, size.1)
}

// ------------------------------------------------------------ content rects
// All relative to the island's top-left.

/// Idle clock label: full width, 16 high, vertically centred.
pub fn idle_clock(size: (f32, f32)) -> Rect {
    Rect::new(0.0, (size.1 - 16.0) / 2.0, size.0, 16.0)
}

/// Gap between the compact text and the artwork / equalizer on either side.
pub const COMPACT_GAP: f32 = 8.0;
/// Compact artwork corner radius (continuous corners).
pub const COMPACT_ART_RADIUS: f32 = 7.0;
/// Notch Mac: the compact lyric row's distance from the island bottom.
pub const NOTCH_LYRIC_BOTTOM: f32 = 7.0;
/// Inset of the text when the compact pill shows no artwork.
const COMPACT_TEXT_INSET: f32 = 16.0;
/// Equalizer box (w, h) and its right inset.
const EQ_BOX: (f32, f32) = (20.0, 14.0);
const EQ_INSET: f32 = 10.0;

/// Compact artwork side for a pill `h` high.
fn compact_art(h: f32) -> f32 {
    (h - 12.0).min(22.0)
}

/// Room left / right of the compact text: art (concentric with the cap) +
/// gap, and gap + equalizer + its inset.
fn compact_text_insets(h: f32, show_art: bool) -> (f32, f32) {
    let art = compact_art(h);
    let lead = if show_art { (h - art) / 2.0 + art + COMPACT_GAP } else { COMPACT_TEXT_INSET };
    (lead, COMPACT_GAP + EQ_BOX.0 + EQ_INSET)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompactRects {
    pub art: Rect,
    /// Artwork visible (a lyric pill without icon hides it).
    pub show_art: bool,
    pub eq: Rect,
    /// Right-wing text (timer countdown).
    pub wing: Rect,
    pub text: Rect,
    /// Text lines (1 for a title, `pill_lines` for a lyric pill).
    pub lines: u8,
}

/// Compact pill content (macOS `layout_content`, `Mode::Compact`, floating).
pub fn compact_rects(size: (f32, f32), pill: Option<LyricPill>) -> CompactRects {
    let (w, h) = size;
    let art = compact_art(h);
    let show_art = !pill.is_some_and(|p| !p.icon);
    let lines = pill.map_or(1, |p| p.lines.max(1));
    let th = 16.0 * f32::from(lines);
    let (lead, trail) = compact_text_insets(h, show_art);
    // Art concentric with the cap: same inset on the side as top / bottom.
    let inset = (h - art) / 2.0;
    CompactRects {
        art: Rect::new(inset, inset, art, art),
        show_art,
        eq: Rect::new(w - EQ_INSET - EQ_BOX.0, (h - EQ_BOX.1) / 2.0, EQ_BOX.0, EQ_BOX.1),
        wing: Rect::new(w - EQ_INSET - 42.0, (h - 14.0) / 2.0, 42.0, 14.0),
        text: Rect::new(lead, (h - th) / 2.0, w - lead - trail, th),
        lines,
    }
}

/// Equalizer bar `i` (0..4) inside the 20×14 eq box; scaled from its bottom.
pub fn eq_bar(i: usize) -> Rect {
    Rect::new(i as f32 * 5.5, 0.0, 2.5, 14.0)
}

/// Loop period of each equalizer bar (macOS `set_eq_running`).
pub const EQ_DURATIONS: [f64; 4] = crate::timing::EQ_PERIODS;

/// The expanded island's pages container (tab row + page), inside the island.
pub fn pages_rect(size: (f32, f32), lyric_row: bool) -> Rect {
    let h = EXPANDED.1 + if lyric_row { LYRIC_ROW } else { 0.0 };
    Rect::new((size.0 - EXPANDED.0) / 2.0, 4.0, EXPANDED.0, h + TAB_ROW)
}

/// Left / right content inset of the expanded island (art edge, times, tabs).
pub const CONTENT_INSET: f32 = 22.0;
/// Tab / gear hit target side (the 28 pt minimum) and the tab pitch.
pub const TAB_TARGET: f32 = 28.0;
pub const TAB_PITCH: f32 = 32.0;
/// Neutral capsule behind the selected tab (white `look::TAB_CAPSULE_WHITE`).
pub const TAB_CAPSULE: (f32, f32) = (28.0, 24.0);
pub const TAB_CAPSULE_RADIUS: f32 = TAB_CAPSULE.1 / 2.0;

/// Tab button `n` (Media, Shelf, Timer, System) in the tab row: 28 × 28 targets on a
/// 32 pitch from the content inset, filling the row.
pub fn tab_rect(n: usize) -> Rect {
    Rect::new(CONTENT_INSET + n as f32 * TAB_PITCH, (TAB_ROW - TAB_TARGET) / 2.0, TAB_TARGET, TAB_TARGET)
}

/// Selection capsule of tab `n`, centred on its target.
pub fn tab_capsule_rect(n: usize) -> Rect {
    let t = tab_rect(n);
    let (w, h) = TAB_CAPSULE;
    Rect::new(t.x + (t.w - w) / 2.0, t.y + (t.h - h) / 2.0, w, h)
}

/// Rex tab track: the tabs sit in a recessed pill (window + a little white)
/// and the selected one is a raised capsule — lighter fill, a 1 px top
/// highlight and a soft short shadow — that springs between tabs on
/// `Springs::expand` (cross-fades on the fade path). Rects are in the tab
/// row's coordinates, like [`tab_rect`]. The track's cap is concentric with
/// the card: it starts where its cap clears [`EXPANDED_RADIUS`] with the same
/// margin the row keeps from the top edge.
pub mod tab_track {
    use super::{concentric, corner_clear_x, Rect, CONTENT_INSET, EXPANDED, EXPANDED_RADIUS, TAB_CAPSULE, TAB_PITCH, TAB_ROW};
    use crate::look::ShadowSpec;

    /// Capsule inset inside the track.
    pub const INSET: f32 = 2.0;
    /// Track height: the capsule plus its inset, the full tab row.
    pub const H: f32 = TAB_CAPSULE.1 + 2.0 * INSET;
    pub const RADIUS: f32 = H / 2.0;
    /// Track top in the row.
    pub const TOP: f32 = (TAB_ROW - H) / 2.0;
    /// Track fill: white at this alpha over the glass (Rex: window + 6–8 %).
    pub const FILL_WHITE: f64 = 0.07;
    /// Raised capsule fill (white alpha, = `look::TAB_CAPSULE_WHITE`).
    pub const CAPSULE_WHITE: f64 = crate::look::TAB_CAPSULE_WHITE;
    /// 1 px highlight along the capsule's top edge (white alpha).
    pub const CAPSULE_RIM_TOP: f64 = 0.20;
    /// The capsule's faint shadow onto the track.
    pub const CAPSULE_SHADOW: ShadowSpec = ShadowSpec { radius: 3.0, offset_y: 1.0, opacity: 0.25, fade: 0.2 };
    /// 1 px dividers between unselected tabs: this share of the track height, white alpha.
    pub const DIVIDER_H: f32 = 0.5;
    pub const DIVIDER_WHITE: f64 = 0.12;

    /// Selected capsule radius: concentric with the track.
    pub fn capsule_radius() -> f32 {
        concentric(RADIUS, INSET)
    }

    /// Track left edge.
    pub fn left() -> f32 {
        (CONTENT_INSET - INSET).max(corner_clear_x(EXPANDED_RADIUS, RADIUS))
    }

    /// The track around `n` tabs.
    pub fn rect(n: usize) -> Rect {
        let n = n.max(1) as f32;
        Rect::new(left(), TOP, (n - 1.0) * TAB_PITCH + TAB_CAPSULE.0 + 2.0 * INSET, H)
    }

    /// Right edge of the trailing track: mirrors [`left`] (its cap clears
    /// the card's corner the same way).
    pub fn right() -> f32 {
        EXPANDED.0 - left()
    }

    /// The trailing track around the `n` header buttons (pin, output,
    /// gear), packed from [`right`] on the tab pitch: the chrome sits in
    /// the same recessed pill as the tabs (Rex: one quiet style).
    pub fn trailing(n: usize) -> Rect {
        let n = n.max(1) as f32;
        let w = (n - 1.0) * TAB_PITCH + TAB_CAPSULE.0 + 2.0 * INSET;
        Rect::new(right() - w, TOP, w, H)
    }

    /// The raised capsule on tab `i` (where it springs to).
    pub fn capsule(i: usize) -> Rect {
        Rect::new(left() + INSET + i as f32 * TAB_PITCH, TOP + INSET, TAB_CAPSULE.0, TAB_CAPSULE.1)
    }

    /// Hit target of tab `i`: the row's full height, centred on its capsule.
    pub fn tab(i: usize) -> Rect {
        let c = capsule(i);
        Rect::new(c.x + (c.w - super::TAB_TARGET) / 2.0, 0.0, super::TAB_TARGET, TAB_ROW)
    }
}

/// Settings (gear) button at the right of the tab row: the last slot of the
/// trailing track ([`tab_track::trailing`]), mirroring the first tab.
pub fn gear_rect() -> Rect {
    let capsule_x = tab_track::right() - tab_track::INSET - TAB_CAPSULE.0;
    Rect::new(capsule_x + (TAB_CAPSULE.0 - TAB_TARGET) / 2.0, (TAB_ROW - TAB_TARGET) / 2.0, TAB_TARGET, TAB_TARGET)
}

/// The System Monitor page: one row per metric (label left, value right, a bar
/// under both), relative to the page's top-left (just below the tab row).
pub mod system {
    use super::{Rect, CONTENT_INSET, EXPANDED};

    /// Distance from the page top to the first row.
    pub const TOP: f32 = 22.0;
    /// Row pitch.
    pub const ROW_PITCH: f32 = 42.0;
    /// Text line height.
    pub const TEXT_H: f32 = 16.0;
    /// Bar thickness (the media track's 4 pt) and its distance under the text
    /// line's top (the 16 pt line + 8).
    pub const BAR_H: f32 = 4.0;
    const BAR_DY: f32 = 24.0;
    /// Width of the label column ("CPU", "RAM", "Battery").
    pub const LABEL_W: f32 = 100.0;
    /// Room under the last bar.
    const BOTTOM: f32 = 28.0;

    fn y(row: usize) -> f32 {
        TOP + row as f32 * ROW_PITCH
    }

    /// Metric name of row `row`, left aligned.
    pub fn label(row: usize) -> Rect {
        Rect::new(CONTENT_INSET, y(row), LABEL_W, TEXT_H)
    }

    /// Value text of row `row`, right aligned to the content inset.
    pub fn value(row: usize) -> Rect {
        let x = CONTENT_INSET + LABEL_W + 8.0;
        Rect::new(x, y(row), EXPANDED.0 - CONTENT_INSET - x, TEXT_H)
    }

    /// Bar track of row `row`; the fill is a fraction of its width.
    pub fn bar(row: usize) -> Rect {
        Rect::new(CONTENT_INSET, y(row) + BAR_DY, EXPANDED.0 - 2.0 * CONTENT_INSET, BAR_H)
    }

    /// Page height for `rows` rows.
    pub fn content_height(rows: usize) -> f32 {
        bar(rows.saturating_sub(1)).bottom() + BOTTOM
    }
}

/// Audio output button in the tab row, one tab pitch left of the gear: opens
/// the output picker (over the media page, which it switches to).
pub fn output_rect() -> Rect {
    let g = gear_rect();
    Rect::new(g.x - TAB_PITCH, g.y, TAB_TARGET, TAB_TARGET)
}

/// Keep-expanded (pin) button: the trailing buttons pack from the gear on one
/// tab pitch (the tabs' own), so they sit evenly spaced with no hole — left
/// of the output button while it `output` shows, else right beside the gear.
pub fn pin_rect(output: bool) -> Rect {
    let o = if output { output_rect() } else { gear_rect() };
    Rect::new(o.x - TAB_PITCH, o.y, TAB_TARGET, TAB_TARGET)
}

/// The neutral capsule behind the pin while pinned: the tab capsule's size,
/// centred on the pin's target.
pub fn pin_capsule_rect(output: bool) -> Rect {
    let t = pin_rect(output);
    let (w, h) = TAB_CAPSULE;
    Rect::new(t.x + (t.w - w) / 2.0, t.y + (t.h - h) / 2.0, w, h)
}

/// Output glyph point size (the gear's).
pub const OUTPUT_GLYPH_PT: f32 = GEAR_GLYPH_PT;

/// The output picker: a sheet over the media page, laid out like Control
/// Center's Sound module. A header band holds the Output / Apps segmented
/// control (mixer on) or the "Output" caption. The Outputs view then has the
/// system volume slider, one row per device (a round icon well, filled with
/// the accent on the current output; the name over a type line) and a
/// "Sound Settings…" row under a hairline; the Apps view has one row per app
/// (its icon in the same well, name, level slider, mute). Every row's content
/// starts on the content inset; the hover / hit rect reaches [`picker::ROW_PAD`]
/// past it. Rects are relative to the pages rect ([`pages_rect`]), like the
/// tab row.
pub mod picker {
    use super::{PickerView, Rect, CONTENT_INSET, EXPANDED, TAB_ROW, TRACK_HOVER, TRACK_REST};
    use std::ops::Range;

    /// Inset of the sheet from the page edges.
    pub const SHEET_INSET: f32 = 8.0;
    pub const SHEET_RADIUS: f32 = 16.0;
    /// Top of the header band (segments or caption), under the tab row.
    const HEADER_TOP: f32 = TAB_ROW + 4.0;
    /// The segmented control's height: a recessed track with the shown
    /// view's segment raised (drawn like the tab row), spanning the content
    /// width so it lines up with the list under it.
    pub const SEG_H: f32 = 24.0;
    /// The raised segment's inset inside the track.
    pub const SEG_INSET: f32 = 2.0;
    pub const SEG_RADIUS: f32 = SEG_H / 2.0;
    /// Segment label size, points.
    pub const SEG_LABEL_PT: f32 = 12.0;
    /// Room around a segment that still takes its click.
    const TAB_SLOP: f32 = 3.0;
    /// "Output" caption (mixer off), in the header band.
    pub const TITLE: Rect = Rect::new(CONTENT_INSET, HEADER_TOP + 4.0, EXPANDED.0 - 2.0 * CONTENT_INSET, 16.0);

    /// Room between a row's hover rect and its content (each side).
    pub const ROW_PAD: f32 = 8.0;
    const ROW_X: f32 = CONTENT_INSET - ROW_PAD;
    pub const ROW_H: f32 = 34.0;
    pub const ROW_PITCH: f32 = ROW_H;
    /// The hover highlight's corners (a soft rounded rect, not a capsule).
    pub const ROW_RADIUS: f32 = 10.0;
    /// The round icon well (device glyph, or the app's icon), points.
    pub const WELL: f32 = 26.0;
    /// Device glyph in the well, mute and volume glyphs, points.
    pub const GLYPH_PT: f32 = 13.0;
    /// Well to text.
    const TEXT_GAP: f32 = 10.0;
    /// Device name and type line sizes, points, and their line boxes.
    pub const NAME_PT: f32 = 13.0;
    pub const DETAIL_PT: f32 = 11.0;
    const NAME_H: f32 = 16.0;
    const DETAIL_H: f32 = 14.0;
    /// The trailing column: the volume readout, a mixer row's mute toggle.
    pub const TRAIL_W: f32 = 36.0;
    /// The Outputs view's volume slider row.
    pub const VOLUME_H: f32 = 26.0;
    /// Header band to the first row under it.
    const HEADER_GAP: f32 = 4.0;
    /// Volume row to the device list.
    const LIST_GAP: f32 = 4.0;
    /// The "Sound Settings…" row, under a hairline in the gap above it.
    pub const FOOTER_H: f32 = 26.0;
    const FOOTER_GAP: f32 = 6.0;
    /// Extra room under the footer, so its row stays out of the island's
    /// bottom corner curve.
    const FOOTER_LIFT: f32 = 6.0;
    /// Room under the last row, to the island's bottom edge (the rows' corner
    /// radius keeps them clear of its corners).
    pub const BOTTOM: f32 = 8.0;
    /// Rows the list grows the page for; more scroll.
    pub const MAX_OUTPUTS: usize = 5;
    pub const MAX_APPS: usize = 6;
    /// How far around a thin slider track a press still takes it.
    const GRAB: (f32, f32) = (6.0, 9.0);

    /// The segmented control's track, its edges on the content inset (as the
    /// tab track's capsule is).
    pub fn segments() -> Rect {
        let x = CONTENT_INSET - SEG_INSET;
        Rect::new(x, HEADER_TOP, EXPANDED.0 - 2.0 * x, SEG_H)
    }

    /// Raised segment radius: concentric with the track.
    pub fn segment_radius() -> f32 {
        super::concentric(SEG_RADIUS, SEG_INSET)
    }

    /// The segment of `view` (its label and the raised capsule while shown):
    /// two equal halves of the track.
    pub fn view_tab(view: PickerView) -> Rect {
        let i = match view {
            PickerView::Outputs => 0.0,
            PickerView::Apps => 1.0,
        };
        let t = segments();
        let w = (t.w - 2.0 * SEG_INSET) / 2.0;
        Rect::new(t.x + SEG_INSET + i * w, t.y + SEG_INSET, w, SEG_H - 2.0 * SEG_INSET)
    }

    /// Where a click picks `view`'s segment.
    pub fn view_tab_hit(view: PickerView) -> Rect {
        let r = view_tab(view);
        Rect::new(r.x - TAB_SLOP, r.y - TAB_SLOP, r.w + 2.0 * TAB_SLOP, r.h + 2.0 * TAB_SLOP)
    }

    /// The sheet behind the rows for a page `page_h` tall.
    pub fn sheet(page_h: f32) -> Rect {
        Rect::new(SHEET_INSET, TAB_ROW + 2.0, EXPANDED.0 - 2.0 * SHEET_INSET, page_h - 2.0 - SHEET_INSET / 2.0)
    }

    /// The Outputs view's volume slider row.
    pub fn volume_row() -> Rect {
        Rect::new(ROW_X, HEADER_TOP + SEG_H + HEADER_GAP, EXPANDED.0 - 2.0 * ROW_X, VOLUME_H)
    }

    fn list_top(view: PickerView) -> f32 {
        match view {
            PickerView::Outputs => volume_row().bottom() + LIST_GAP,
            PickerView::Apps => HEADER_TOP + SEG_H + HEADER_GAP,
        }
    }

    /// Room the view keeps under its rows before [`BOTTOM`]: the Outputs
    /// view's "Sound Settings…" row.
    fn footer_room(view: PickerView) -> f32 {
        match view {
            PickerView::Outputs => FOOTER_GAP + FOOTER_H + FOOTER_LIFT,
            PickerView::Apps => 0.0,
        }
    }

    /// Visible row slot `i` (0 = top) of `view`'s list: its hover / hit rect.
    pub fn row(view: PickerView, i: usize) -> Rect {
        Rect::new(ROW_X, list_top(view) + i as f32 * ROW_PITCH, EXPANDED.0 - 2.0 * ROW_X, ROW_H)
    }

    /// The icon well of a row rect `r`, on the content inset.
    pub fn well(r: Rect) -> Rect {
        Rect::new(r.x + ROW_PAD, r.y + (r.h - WELL) / 2.0, WELL, WELL)
    }

    /// Where a row's text starts (after the well).
    pub fn text_x(r: Rect) -> f32 {
        well(r).right() + TEXT_GAP
    }

    /// The trailing column of a row rect `r` (`h` tall, centred).
    pub fn trail(r: Rect, h: f32) -> Rect {
        Rect::new(r.right() - ROW_PAD - TRAIL_W, r.y + (r.h - h) / 2.0, TRAIL_W, h)
    }

    /// The parts of a device row.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct DeviceParts {
        pub well: Rect,
        pub name: Rect,
        /// The type line ("Bluetooth · 82%") under the name.
        pub detail: Rect,
    }

    /// The parts of the device row in `r`; without a type line (`detail`
    /// false) the name is centred on the well.
    pub fn device_parts(r: Rect, detail: bool) -> DeviceParts {
        let x = text_x(r);
        let w = r.right() - ROW_PAD - x;
        let block = if detail { NAME_H + DETAIL_H } else { NAME_H };
        let top = r.y + (r.h - block) / 2.0;
        let name = Rect::new(x, top, w, NAME_H);
        DeviceParts { well: well(r), name, detail: Rect::new(x, name.bottom(), w, DETAIL_H) }
    }

    /// The parts of the volume row.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct VolumeParts {
        /// The speaker glyph, centred on the well column.
        pub glyph: Rect,
        /// The slider track at rest ([`slider_track`] for the hovered height).
        pub track: Rect,
        /// The level readout ("62%"), right aligned in the trailing column.
        pub value: Rect,
    }

    pub fn volume_parts() -> VolumeParts {
        let r = volume_row();
        let w = well(r);
        let glyph = Rect::new(w.x, r.y + (r.h - 18.0) / 2.0, w.w, 18.0);
        let value = trail(r, 16.0);
        let x = text_x(r);
        let track = Rect::new(x, r.y + (r.h - TRACK_REST) / 2.0, value.x - TEXT_GAP - x, TRACK_REST);
        VolumeParts { glyph, track, value }
    }

    /// A slider track `t` (at rest), growing about its centre while hovered
    /// or dragged (as the progress bar does).
    pub fn slider_track(t: Rect, hover: bool) -> Rect {
        let h = if hover { TRACK_HOVER } else { TRACK_REST };
        Rect::new(t.x, t.y + (t.h - h) / 2.0, t.w, h)
    }

    /// Where a press takes the slider whose track is `t`.
    pub fn slider_grab(t: Rect) -> Rect {
        Rect::new(t.x - GRAB.0, t.y - GRAB.1, t.w + 2.0 * GRAB.0, t.h + 2.0 * GRAB.1)
    }

    /// The fraction of track `t` at `x` (same coordinates), clamped.
    pub fn slider_fraction(t: Rect, x: f32) -> f32 {
        ((x - t.x) / t.w).clamp(0.0, 1.0)
    }

    /// The "Sound Settings…" row under `shown` visible device rows (Outputs
    /// view only).
    pub fn footer(view: PickerView, shown: usize) -> Option<Rect> {
        (view == PickerView::Outputs).then(|| {
            let last = list_top(view) + shown.max(1) as f32 * ROW_PITCH;
            Rect::new(ROW_X, last + FOOTER_GAP, EXPANDED.0 - 2.0 * ROW_X, FOOTER_H)
        })
    }

    /// The hairline over the footer: the content width, 1 pt tall, in the
    /// middle of the gap.
    pub fn divider(view: PickerView, shown: usize) -> Option<Rect> {
        let f = footer(view, shown)?;
        Some(Rect::new(CONTENT_INSET, f.y - FOOTER_GAP / 2.0 - 0.5, EXPANDED.0 - 2.0 * CONTENT_INSET, 1.0))
    }

    /// The footer's label, on the device names' column (clear of the
    /// island's bottom-left corner curve, which the well column sits in).
    pub fn footer_label(f: Rect) -> Rect {
        let x = text_x(f);
        Rect::new(x, f.y + (f.h - NAME_H) / 2.0, f.right() - ROW_PAD - x, NAME_H)
    }

    /// Rows the list grows the page for.
    pub fn max_listed(view: PickerView) -> usize {
        match view {
            PickerView::Outputs => MAX_OUTPUTS,
            PickerView::Apps => MAX_APPS,
        }
    }

    /// Row slots of `view` that fit a page `page_h` tall.
    pub fn max_rows(view: PickerView, page_h: f32) -> usize {
        let avail = TAB_ROW + page_h - BOTTOM - footer_room(view) - list_top(view);
        ((avail / ROW_PITCH).floor().max(1.0)) as usize
    }

    /// Media page height (under the tab row) that shows `rows` rows of
    /// `view` (at least one: the "nothing playing" line; at most
    /// [`max_listed`]), never shorter than the shortest media page, so a
    /// short list keeps clear of the island's bottom corners.
    pub fn content_height(view: PickerView, rows: usize) -> f32 {
        let n = rows.clamp(1, max_listed(view)) as f32;
        let fit = list_top(view) - TAB_ROW + n * ROW_PITCH + footer_room(view) + BOTTOM;
        fit.max(super::page_heights::NOT_PLAYING)
    }

    /// First shown row for a wished-for `first`, with `rows` rows.
    pub fn clamp_first(view: PickerView, first: usize, rows: usize, page_h: f32) -> usize {
        first.min(rows.saturating_sub(max_rows(view, page_h)))
    }

    /// Rows shown (indices into the list), scrolled to `first`.
    pub fn visible(view: PickerView, rows: usize, first: usize, page_h: f32) -> Range<usize> {
        let first = clamp_first(view, first, rows, page_h);
        first..(first + max_rows(view, page_h)).min(rows)
    }

    /// What the pointer is over in the open sheet (it gets the hover look:
    /// a soft rounded rect behind a row or the footer, a grown slider track).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Hover {
        /// A device row (visible slot).
        Row(usize),
        /// A mixer row's slider (visible slot).
        Mix(usize),
        /// The Outputs view's volume slider.
        Volume,
        /// "Sound Settings…".
        Footer,
    }

    fn contains(r: Rect, (x, y): (f32, f32)) -> bool {
        x >= r.x && x < r.right() && y >= r.y && y < r.bottom()
    }

    /// The part of `view` under point `p` (pages-rect coordinates) with
    /// `shown` visible rows.
    pub fn hover_at(view: PickerView, shown: usize, p: (f32, f32)) -> Option<Hover> {
        match view {
            PickerView::Outputs => {
                if contains(slider_grab(volume_parts().track), p) {
                    return Some(Hover::Volume);
                }
                if footer(view, shown).is_some_and(|f| contains(f, p)) {
                    return Some(Hover::Footer);
                }
                (0..shown).find(|&slot| contains(row(view, slot), p)).map(Hover::Row)
            }
            PickerView::Apps => {
                (0..shown).find(|&slot| contains(super::mixer::grab(&super::mixer::row_parts(super::mixer::row(slot))), p)).map(Hover::Mix)
            }
        }
    }

    /// The rounded highlight behind a hovered row or the footer (the
    /// sliders grow instead).
    pub fn hover_rect(view: PickerView, shown: usize, hover: Hover) -> Option<Rect> {
        match hover {
            Hover::Row(slot) if view == PickerView::Outputs && slot < shown => Some(row(view, slot)),
            Hover::Footer => footer(view, shown),
            _ => None,
        }
    }
}

/// What the output picker sheet lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PickerView {
    /// The output devices.
    #[default]
    Outputs,
    /// The per-app mixer: one row per app (icon, name, level slider, mute).
    Apps,
}

/// The per-app mixer rows in the output picker's Apps view: the same row
/// slots and icon well as the device list ([`picker::row`], [`picker::well`]),
/// each with the app's icon, its name, a level slider (the progress bar's
/// track and fill) and a mute toggle in the trailing column.
pub mod mixer {
    use super::{picker, PickerView, Rect};

    /// The app icon: the device list's well, points.
    pub const ICON: f32 = picker::WELL;
    pub const NAME_W: f32 = 100.0;
    /// The mute toggle's height (its width is [`picker::TRAIL_W`]; speaker
    /// glyph at [`picker::GLYPH_PT`]).
    pub const MUTE_H: f32 = 24.0;
    /// Name to slider, slider to mute.
    const GAP: f32 = 10.0;

    /// The parts of one mixer row.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct RowParts {
        pub icon: Rect,
        pub name: Rect,
        /// The slider track at rest ([`track`] for the hovered height).
        pub track: Rect,
        pub mute: Rect,
    }

    /// The parts of the row in rect `r` ([`picker::row`]).
    pub fn row_parts(r: Rect) -> RowParts {
        let icon = picker::well(r);
        let x = picker::text_x(r);
        let name = Rect::new(x, r.y + (r.h - 16.0) / 2.0, NAME_W, 16.0);
        let mute = picker::trail(r, MUTE_H);
        let tx = name.right() + GAP;
        let track = Rect::new(tx, r.y + (r.h - super::TRACK_REST) / 2.0, mute.x - GAP - tx, super::TRACK_REST);
        RowParts { icon, name, track, mute }
    }

    /// The slider track of a row, growing about its centre while hovered or
    /// dragged.
    pub fn track(parts: &RowParts, hover: bool) -> Rect {
        picker::slider_track(parts.track, hover)
    }

    /// Where a press takes the slider.
    pub fn grab(parts: &RowParts) -> Rect {
        picker::slider_grab(parts.track)
    }

    /// The fraction of the track at `x` (same coordinates), clamped.
    pub fn fraction_at(parts: &RowParts, x: f32) -> f32 {
        picker::slider_fraction(parts.track, x)
    }

    /// Visible row slot `i` of the Apps view.
    pub fn row(i: usize) -> Rect {
        picker::row(PickerView::Apps, i)
    }
}

/// Placeholder (no artwork) symbol size as a share of its tile.
pub const PLACEHOLDER_GLYPH_RATIO: f32 = 0.44;

/// Nothing in the island is drawn smaller than this (text or glyph), points.
pub const MIN_GLYPH_PT: f32 = 10.0;

/// The compact pill's timer-only glyph (in the artwork tile's place), points:
/// SF Symbol `timer` at 12 on macOS, the Segoe glyph at 12 on Windows.
pub const TIMER_GLYPH_PT: f32 = 12.0;

/// The split bubble's symbol (timer, activity icon) in its 30 pt circle,
/// points, on both apps.
pub const BUBBLE_GLYPH_PT: f32 = 14.0;

/// Placeholder symbol point size for a `tile`-sized artwork tile, whole points
/// (64 → 28, 22 → 10), never below [`MIN_GLYPH_PT`] (the 20 pt bubble tile
/// would get 9).
pub fn placeholder_glyph(tile: f32) -> f32 {
    (tile * PLACEHOLDER_GLYPH_RATIO).round().max(MIN_GLYPH_PT)
}

/// Progress track height at rest and while hovered (spring between them).
pub const TRACK_REST: f32 = 4.0;
pub const TRACK_HOVER: f32 = 7.0;
/// Scrub knob diameter, shown only while dragging (centred on the fill's end).
pub const KNOB: f32 = 12.0;

/// Progress track rect, growing about its centre on hover.
pub fn track_rect(hover: bool) -> Rect {
    let t = media::TRACK;
    let h = if hover { TRACK_HOVER } else { TRACK_REST };
    Rect::new(t.x, t.y + (t.h - h) / 2.0, t.w, h)
}

/// Progress track corner radius: fully round caps.
pub fn track_radius(hover: bool) -> f32 {
    track_rect(hover).h / 2.0
}

/// The fixed media page layout (macOS frames in the 420 × 178 root, flipped),
/// relative to the page's top-left (just below the tab row).
pub mod media {
    use super::Rect;
    pub const ART: Rect = Rect::new(22.0, 22.0, 64.0, 64.0);
    pub const ART_RADIUS: f32 = 14.0;
    /// Title + artist block, centred on the art.
    pub const TITLE: Rect = Rect::new(100.0, 34.0, 290.0, 20.0);
    /// The equalizer trailing the title (the compact pill's trailing
    /// element carried into the expanded view), on the content inset.
    pub const EQ: Rect = Rect::new(378.0, 37.0, 20.0, 14.0);
    /// Gap between the title and the trailing equalizer.
    pub const EQ_GAP: f32 = 8.0;

    /// The title's rect when the equalizer trails it.
    pub fn title_with_eq() -> Rect {
        Rect::new(TITLE.x, TITLE.y, EQ.x - EQ_GAP - TITLE.x, TITLE.h)
    }
    pub const ARTIST: Rect = Rect::new(100.0, 56.0, 290.0, 18.0);
    /// Source line above the title: the player's name in sentence case
    /// (`TextRole::Source`), after its app icon when one is known
    /// ([`source_rect`]). It stops short of the lyric nudge on the same line.
    pub const SOURCE: Rect = Rect::new(100.0, 18.0, 222.0, 14.0);
    /// The player's app icon, leading the source line (as Control Center's
    /// Now Playing names its app).
    /// Its x is the title's glyph edge (the labels' 2 pt text inset).
    pub const SOURCE_ICON: Rect = Rect::new(102.0, 17.0, 16.0, 16.0);
    /// Gap between the source icon and its name's glyphs.
    pub const SOURCE_ICON_GAP: f32 = 4.0;

    /// The source name's rect: after the app icon when one shows.
    pub fn source_rect(icon: bool) -> Rect {
        if icon {
            let dx = SOURCE_ICON.right() + SOURCE_ICON_GAP - SOURCE.x - 2.0;
            Rect::new(SOURCE.x + dx, SOURCE.y, SOURCE.w - dx, SOURCE.h)
        } else {
            SOURCE
        }
    }
    /// Gap between each time label and the track.
    pub const TIME_GAP: f32 = 8.0;
    /// Elapsed time, right-aligned, ending `TIME_GAP` before the track.
    pub const ELAPSED: Rect = Rect::new(22.0, 102.0, 40.0, 14.0);
    /// At rest; see `track_rect` for the hover height.
    pub const TRACK: Rect = Rect::new(70.0, 107.0, 280.0, 4.0);
    /// Remaining time, left-aligned, starting `TIME_GAP` after the track.
    pub const REMAINING: Rect = Rect::new(358.0, 102.0, 40.0, 14.0);
    /// Transport on a 48 pt pitch (an 8 pt grid) about the page centre
    /// (210): previous, play / pause, next.
    pub const TRANSPORT_PITCH: f32 = 48.0;
    pub const PREV: Rect = Rect::new(144.0, 124.0, 36.0, 32.0);
    pub const TOGGLE: Rect = Rect::new(192.0, 120.0, 36.0, 40.0);
    pub const NEXT: Rect = Rect::new(240.0, 124.0, 36.0, 32.0);
    /// Shuffle / repeat, flanking the transport on the same pitch (shown only
    /// when the player supports them).
    pub const SHUFFLE: Rect = Rect::new(96.0, 124.0, 36.0, 32.0);
    pub const REPEAT: Rect = Rect::new(288.0, 124.0, 36.0, 32.0);
    /// Shuffle / repeat glyph point size.
    pub const MODE_GLYPH_PT: f32 = 14.0;
    /// The lyric area under the controls (only when the track has lyrics):
    /// the previous line (dimmed), the current line (emphasised; the karaoke
    /// fill runs on it) and the next line (dimmed). On a line change the
    /// lines scroll up one row ([`lyric_scroll_from`]).
    /// The area starts 10 pt under the transport and ends 16 pt above the
    /// page's bottom edge (`LYRIC_AREA`), so the next line clears the
    /// island's rounded corners.
    pub const LYRIC_PREV: Rect = Rect::new(22.0, 170.0, 376.0, 20.0);
    pub const LYRIC: Rect = Rect::new(22.0, 190.0, 376.0, 22.0);
    pub const LYRIC_NEXT: Rect = Rect::new(22.0, 212.0, 376.0, 20.0);
    /// The current line's translation, right under it (in the
    /// `TRANSLATION_ROW` the page grows by); the next line moves below it.
    pub const TRANSLATION: Rect = Rect::new(22.0, 212.0, 376.0, 16.0);

    /// The next line's rect, below the translation line when one shows.
    pub fn lyric_next(translation: bool) -> Rect {
        let dy = if translation { super::TRANSLATION_ROW } else { 0.0 };
        Rect::new(LYRIC_NEXT.x, LYRIC_NEXT.y + dy, LYRIC_NEXT.w, LYRIC_NEXT.h)
    }

    /// The lyric area's clip: the previous line's top to the page bottom
    /// (lines scroll in and out through its edges).
    pub fn lyric_area(translation: bool) -> Rect {
        let bottom = super::page_heights::MEDIA_LYRICS + if translation { super::TRANSLATION_ROW } else { 0.0 };
        Rect::new(LYRIC_PREV.x, LYRIC_PREV.y, LYRIC_PREV.w, bottom - LYRIC_PREV.y)
    }

    /// Rows of the lyric area: above (the line scrolling out), previous,
    /// current, next, below (where the next-but-one comes in from).
    pub fn lyric_rows(translation: bool) -> [Rect; 5] {
        let next = lyric_next(translation);
        let pitch = LYRIC.y - LYRIC_PREV.y;
        let above = Rect::new(LYRIC_PREV.x, LYRIC_PREV.y - pitch, LYRIC_PREV.w, LYRIC_PREV.h);
        // Fully under the area's bottom edge (out of sight at rest).
        let below_y = (next.y + pitch).max(lyric_area(translation).bottom());
        let below = Rect::new(next.x, below_y, next.w, next.h);
        [above, LYRIC_PREV, LYRIC, next, below]
    }

    /// Where each row (`lyric_rows` order) starts when the lines advance by
    /// one: every line moves up into the row above, so a row starts where
    /// its text was (the row below it).
    pub fn lyric_scroll_from(translation: bool) -> [f32; 5] {
        let r = lyric_rows(translation);
        let pitch = LYRIC.y - LYRIC_PREV.y;
        [r[1].y, r[2].y, r[3].y, r[4].y, r[4].y + pitch]
    }
    /// Per-track lyric offset nudge [− value +]: a compact stepper at the
    /// trailing end of the source line, out of the transport row (only when
    /// the track has lyrics): earlier, the readout (a press resets it),
    /// later. Hidden at rest; the pointer on the top band shows it (with the
    /// tab glyphs), and a set offset keeps its readout showing, muted.
    pub const NUDGE_EARLIER: Rect = Rect::new(326.0, 15.0, 18.0, 20.0);
    pub const NUDGE_VALUE: Rect = Rect::new(344.0, 15.0, 36.0, 20.0);
    pub const NUDGE_LATER: Rect = Rect::new(380.0, 15.0, 18.0, 20.0);
    /// The nudge's +/− glyph point size (the readout is `TextRole::Times`).
    pub const NUDGE_GLYPH_PT: f32 = 10.0;
    /// The whole stepper (its reveal hover zone).
    pub const NUDGE: Rect = Rect::new(326.0, 15.0, 72.0, 20.0);

    /// A time label rect (`ELAPSED` / `REMAINING`) widened to `needed_w`
    /// (the text's measured width, each app's measuring slack included) when
    /// the text doesn't fit, growing away from the track (elapsed to the
    /// left, remaining to the right) so the `TIME_GAP` stays put. Long times
    /// ("100:00", "-123:45": podcasts, audiobooks) never truncate.
    pub fn fit_time(r: Rect, needed_w: f32, grow_left: bool) -> Rect {
        let w = r.w.max(needed_w);
        let x = if grow_left { r.right() - w } else { r.x };
        Rect::new(x, r.y, w, r.h)
    }
}

/// A control of the expanded island under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    /// A tab of the tab row.
    Tab(Page),
    /// The gear at the right of the tab row: opens the Studio.
    Gear,
    /// The pin left of the gear: keep the island expanded / release it.
    Pin,
    Prev,
    Toggle,
    Next,
    /// The progress bar, at this fraction (0..=1) of the track.
    Seek(f32),
    Shuffle,
    Repeat,
    /// The audio output button (opens / closes the picker).
    Output,
    /// Row of the output picker: index into the picker's rows.
    Device(usize),
    /// The Outputs view's volume slider, at this fraction (0..=1).
    OutputVolume(f32),
    /// The Outputs view's "Sound Settings…" row.
    SoundSettings,
    /// A caption of the picker's title row (the mixer is on): show that view.
    PickerView(PickerView),
    /// A mixer row's slider (index into the apps), at this fraction (0..=1).
    MixerLevel(usize, f32),
    /// A mixer row's mute toggle (index into the apps).
    MixerMute(usize),
    /// The per-track lyric offset nudge: lyrics earlier (−), later (+), and
    /// its readout (back to 0). Callers hide them without lyrics.
    NudgeEarlier,
    NudgeReset,
    NudgeLater,
}

/// The media page's optional controls, for [`control_at_with`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MediaChrome {
    /// The shuffle / repeat buttons are shown.
    pub shuffle: bool,
    pub repeat: bool,
    /// The output button is shown.
    pub output: bool,
    /// The output picker is open.
    pub picker: Option<PickerState>,
    /// The Dev tab shows (`Page::tabs`).
    pub dev_tab: bool,
}

/// An open output picker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickerState {
    /// Devices (Outputs view) or apps (Apps view) listed.
    pub rows: usize,
    /// First row shown (scroll).
    pub first: usize,
    /// Height of the media page under the tab row.
    pub page_h: f32,
    /// What the sheet lists.
    pub view: PickerView,
    /// The mixer is on: the title row has the Output / Apps captions.
    pub apps: bool,
}

/// How far around the thin progress track a press still seeks (DIPs).
const SEEK_SLOP: (f32, f32) = (4.0, 8.0);

fn inside(r: Rect, p: (f32, f32)) -> bool {
    p.0 >= r.x && p.0 < r.right() && p.1 >= r.y && p.1 < r.bottom()
}

/// The control at `p` (island DIPs) of an expanded island whose tab row + pages
/// sit at `pages` ([`pages_rect`]), showing `page`. Shelf and Timer controls are
/// [`crate::pages`]' own.
pub fn control_at(p: (f32, f32), pages: Rect, page: Page) -> Option<Control> {
    control_at_with(p, pages, page, &MediaChrome::default())
}

/// [`control_at`] with the media page's optional controls: shuffle / repeat,
/// the output button and, while it is open, the output picker (which covers
/// the page: its rows are the only controls under it).
pub fn control_at_with(p: (f32, f32), pages: Rect, page: Page, chrome: &MediaChrome) -> Option<Control> {
    let local = (p.0 - pages.x, p.1 - pages.y);
    if chrome.output && inside(output_rect(), local) {
        return Some(Control::Output);
    }
    for (n, &tab) in Page::tabs(chrome.dev_tab).iter().enumerate() {
        if inside(tab_rect(n), local) {
            return Some(Control::Tab(tab));
        }
    }
    if inside(gear_rect(), local) {
        return Some(Control::Gear);
    }
    if inside(pin_rect(chrome.output), local) {
        return Some(Control::Pin);
    }
    if page != Page::Media {
        return None;
    }
    if let Some(pk) = chrome.picker {
        if pk.apps {
            for view in [PickerView::Outputs, PickerView::Apps] {
                if inside(picker::view_tab_hit(view), local) {
                    return Some(Control::PickerView(view));
                }
            }
        }
        let shown = picker::visible(pk.view, pk.rows, pk.first, pk.page_h);
        if pk.view == PickerView::Outputs {
            let v = picker::volume_parts();
            if inside(picker::slider_grab(v.track), local) {
                return Some(Control::OutputVolume(picker::slider_fraction(v.track, local.0)));
            }
            if picker::footer(pk.view, shown.len()).is_some_and(|f| inside(f, local)) {
                return Some(Control::SoundSettings);
            }
        }
        let (slot, i) = shown.clone().enumerate().find(|&(slot, _)| inside(picker::row(pk.view, slot), local))?;
        if pk.view == PickerView::Outputs {
            return Some(Control::Device(i));
        }
        let parts = mixer::row_parts(mixer::row(slot));
        if inside(parts.mute, local) {
            return Some(Control::MixerMute(i));
        }
        return inside(mixer::grab(&parts), local).then(|| Control::MixerLevel(i, mixer::fraction_at(&parts, local.0)));
    }
    let m = (local.0, local.1 - TAB_ROW);
    let buttons = [
        (media::PREV, Control::Prev, true),
        (media::TOGGLE, Control::Toggle, true),
        (media::NEXT, Control::Next, true),
        (media::SHUFFLE, Control::Shuffle, chrome.shuffle),
        (media::REPEAT, Control::Repeat, chrome.repeat),
        (media::NUDGE_EARLIER, Control::NudgeEarlier, true),
        (media::NUDGE_VALUE, Control::NudgeReset, true),
        (media::NUDGE_LATER, Control::NudgeLater, true),
    ];
    for (r, c, on) in buttons {
        if on && inside(r, m) {
            return Some(c);
        }
    }
    let t = media::TRACK;
    let grab = Rect::new(t.x - SEEK_SLOP.0, t.y - SEEK_SLOP.1, t.w + 2.0 * SEEK_SLOP.0, t.h + 2.0 * SEEK_SLOP.1);
    inside(grab, m).then(|| Control::Seek(seek_fraction(m.0)))
}

/// Track fraction for a pointer at `x` (media-page DIPs), clamped.
pub fn seek_fraction(x: f32) -> f32 {
    ((x - media::TRACK.x) / media::TRACK.w).clamp(0.0, 1.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActivityRects {
    pub icon: Rect,
    pub text: Rect,
    /// Level bar track (shown instead of the text when there is a level).
    pub track: Rect,
    /// Mono level value ("62", Secondary) right of the bar, right-aligned.
    pub value: Rect,
}

/// Width of the activity level value: three 12 pt mono digits ("100", about
/// 27–28 pt with the label insets) plus slack.
pub const ACTIVITY_VALUE_W: f32 = 30.0;

/// Gap between the activity icon and a leading label.
pub const ACTIVITY_TEXT_GAP: f32 = 10.0;

/// Activity content (macOS `layout_content`, `Mode::Activity`, floating).
pub fn activity_rects(size: (f32, f32)) -> ActivityRects {
    let (w, h) = size;
    // The same leading / trailing slots as the compact media pill: the glyph
    // centred in the artwork's square (concentric with the cap), the text's
    // glyphs ending where the equalizer ends (the label's 2 pt inset).
    let art = compact_art(h);
    let icon = Rect::new((h - art) / 2.0, (h - 18.0) / 2.0, art, 18.0);
    let end = w - EQ_INSET + 2.0;
    // A text-only pill ("Caps Lock on") leads its label right after the
    // icon (Apple), no gap; it ends where the trailing slot ends.
    let text_x = icon.right() + ACTIVITY_TEXT_GAP;
    // The bar runs from just after the icon to the value label, which ends
    // on the text's right edge and fits "100".
    let value_x = end - ACTIVITY_VALUE_W;
    let track_x = icon.right() + 12.0;
    let track_end = value_x - 8.0;
    ActivityRects {
        icon,
        text: Rect::new(text_x, (h - 16.0) / 2.0, end - text_x, 16.0),
        track: Rect::new(track_x, (h - 5.0) / 2.0, track_end - track_x, 5.0),
        value: Rect::new(value_x, (h - 16.0) / 2.0, ACTIVITY_VALUE_W, 16.0),
    }
}

/// Minimal bubble beside the island (panel coordinates): `out` while a
/// transient activity owns the island and media plays, else docked (hidden)
/// under the island's right end.
pub fn bubble_rect(island: Rect, out: bool) -> Rect {
    // One source of truth for the gap and centring: the split travel's ends.
    crate::split::bubble_rect(island, if out { 1.0 } else { 0.0 })
}

/// Privacy dots right of the island (after the bubble when it is out).
pub fn dots_rect(island: Rect, bubble: bool, both: bool) -> Rect {
    let x = island.right() + 6.0 + if bubble { BUBBLE + 10.0 } else { 0.0 };
    let band = island.h.min(32.0);
    let y = island.y + band / 2.0 - 3.0;
    Rect::new(x, y, if both { 16.0 } else { 6.0 }, 6.0)
}

// ------------------------------------------------------------ text helpers

/// Idle pill text: clock (if enabled) and the status labels.
pub fn idle_text(clock: &str, status: &str, show_clock: bool) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if show_clock && !clock.is_empty() {
        parts.push(clock);
    }
    if !status.is_empty() {
        parts.push(status);
    }
    parts.join("  ")
}

/// `m:ss`.
pub fn fmt_time(s: f64) -> String {
    let s = if s.is_finite() { s.max(0.0) as u64 } else { 0 };
    format!("{}:{:02}", s / 60, s % 60)
}

// ------------------------------------------------------------ progress

/// Played fraction of the track, 0..=1 (0 for unknown duration).
pub fn progress_fraction(position: f64, duration: f64) -> f32 {
    if duration > 0.0 && position.is_finite() {
        (position / duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

/// How the progress fill should move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProgressPlan {
    /// Paused, unknown duration, or at the end: hold `Scale.X` at the fraction.
    Still(f32),
    /// Playing: linear `Scale.X` from `from` to 1.0 over `secs` seconds.
    Run { from: f32, secs: f64 },
}

/// Longest linear progress animation armed at once (Composition caps an
/// animation's duration at 24 days; a day is plenty and re-arms on change).
pub const MAX_RUN_SECS: f64 = 86_400.0;

pub fn progress_plan(position: f64, duration: f64, rate: f64, playing: bool) -> ProgressPlan {
    let from = progress_fraction(position, duration);
    let rate = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
    if !playing || duration <= 0.0 || from >= 1.0 {
        return ProgressPlan::Still(from);
    }
    let secs = ((duration - position.max(0.0)) / rate).clamp(0.0, MAX_RUN_SECS);
    if secs <= 0.0 {
        return ProgressPlan::Still(from);
    }
    ProgressPlan::Run { from, secs }
}

/// Where a running progress animation is now: started at `pos` with `rate`
/// (`playing`), `elapsed` seconds ago.
pub fn extrapolate(pos: f64, rate: f64, playing: bool, elapsed: f64, duration: f64) -> f64 {
    let rate = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
    let p = if playing { pos + elapsed.max(0.0) * rate } else { pos };
    if duration > 0.0 {
        p.min(duration)
    } else {
        p
    }
}

/// A position update further than this from where the running animation is
/// counts as a seek (re-arm); closer ones are just the player's clock ticking.
pub const SEEK_TOLERANCE_S: f64 = 1.5;

/// While paused nothing runs, so any position change beyond float noise is
/// a seek of the still bar.
pub const PAUSED_TOLERANCE_S: f64 = 0.01;

/// The progress animation must be re-armed: seek, pause/play, rate or track
/// change. `playing` is the new state.
pub fn needs_rearm(
    expected_pos: f64,
    new_pos: f64,
    same_track: bool,
    same_playing: bool,
    same_rate: bool,
    playing: bool,
) -> bool {
    let tolerance = if playing { SEEK_TOLERANCE_S } else { PAUSED_TOLERANCE_S };
    !same_track || !same_playing || !same_rate || (expected_pos - new_pos).abs() > tolerance
}

/// Tab glyph point sizes so the glyphs read optically equal: Media, Shelf, Timer, System (audit #10).
pub const TAB_GLYPH_PT: [f32; 5] = [14.0, 13.0, 13.0, 13.0, 13.0];
/// Gear glyph point size.
pub const GEAR_GLYPH_PT: f32 = 13.0;
/// Pin glyph point size.
pub const PIN_GLYPH_PT: f32 = 13.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expanded_controls_hit_test() {
        let size = size_for(Mode::Expanded, &SizeInput::default());
        let pages = pages_rect(size, false);
        let at = |x: f32, y: f32, page| control_at((pages.x + x, pages.y + y), pages, page);
        // Tab row: the three tabs and the gear.
        let tab = |n: usize| (tab_rect(n).x + 5.0, tab_rect(n).y + 5.0);
        assert_eq!(at(tab(0).0, tab(0).1, Page::Media), Some(Control::Tab(Page::Media)));
        assert_eq!(at(tab(1).0, tab(1).1, Page::Media), Some(Control::Tab(Page::Shelf)));
        assert_eq!(at(tab(2).0, tab(2).1, Page::Timer), Some(Control::Tab(Page::Timer)));
        assert_eq!(at(tab(3).0, tab(3).1, Page::Media), Some(Control::Tab(Page::System)));
        assert_eq!(at(gear_rect().x + 3.0, gear_rect().y + 3.0, Page::Shelf), Some(Control::Gear));
        assert_eq!(at(pin_rect(false).x + 3.0, pin_rect(false).y + 3.0, Page::Shelf), Some(Control::Pin));
        assert_eq!(at(pin_rect(false).x + 3.0, pin_rect(false).y + 3.0, Page::Media), Some(Control::Pin));
        // Media buttons, below the tab row.
        let mid = |r: Rect| (r.x + r.w / 2.0, TAB_ROW + r.y + r.h / 2.0);
        let (x, y) = mid(media::TOGGLE);
        assert_eq!(at(x, y, Page::Media), Some(Control::Toggle));
        let (x, y) = mid(media::PREV);
        assert_eq!(at(x, y, Page::Media), Some(Control::Prev));
        let (x, y) = mid(media::NEXT);
        assert_eq!(at(x, y, Page::Media), Some(Control::Next));
        // Only on the media page.
        assert_eq!(at(x, y, Page::Timer), None);
        // The progress bar takes a press a little above / below its 4 DIP track.
        let t = media::TRACK;
        assert_eq!(at(t.x + t.w / 2.0, TAB_ROW + t.y - 6.0, Page::Media), Some(Control::Seek(0.5)));
        assert_eq!(at(t.x - 3.0, TAB_ROW + t.y + 2.0, Page::Media), Some(Control::Seek(0.0)));
        assert_eq!(at(t.x + t.w / 2.0, TAB_ROW + t.y + 12.0, Page::Media), None);
        // The artwork / title area is no control.
        assert_eq!(at(media::ART.x + 5.0, TAB_ROW + media::ART.y + 5.0, Page::Media), None);
        assert_eq!(seek_fraction(media::TRACK.right() + 50.0), 1.0);
    }

    #[test]
    fn shuffle_repeat_flank_the_transport_and_hide_when_unsupported() {
        assert!(media::SHUFFLE.right() <= media::PREV.x && media::REPEAT.x >= media::NEXT.right());
        assert_eq!(media::SHUFFLE.y, media::PREV.y);
        // Symmetric about the play button.
        let mid = media::TOGGLE.x + media::TOGGLE.w / 2.0;
        assert!(((mid - media::SHUFFLE.x) - (media::REPEAT.right() - mid)).abs() < 0.01);
        let pages = Rect::new(10.0, 4.0, EXPANDED.0, 300.0);
        let centre = |r: Rect| (pages.x + r.x + r.w / 2.0, pages.y + TAB_ROW + r.y + r.h / 2.0);
        let on = MediaChrome { shuffle: true, repeat: true, ..Default::default() };
        assert_eq!(control_at_with(centre(media::SHUFFLE), pages, Page::Media, &on), Some(Control::Shuffle));
        assert_eq!(control_at_with(centre(media::REPEAT), pages, Page::Media, &on), Some(Control::Repeat));
        let off = MediaChrome::default();
        assert_eq!(control_at_with(centre(media::SHUFFLE), pages, Page::Media, &off), None);
        assert_eq!(control_at_with(centre(media::REPEAT), pages, Page::Media, &off), None);
        assert_eq!(control_at_with(centre(media::SHUFFLE), pages, Page::Shelf, &on), None);
    }

    #[test]
    fn output_button_sits_left_of_the_gear_on_every_page() {
        let o = output_rect();
        assert!(o.right() <= gear_rect().x && o.x >= tab_rect(2).right());
        assert_eq!(o.y, gear_rect().y);
        let pages = Rect::new(0.0, 0.0, EXPANDED.0, 300.0);
        let p = (o.x + o.w / 2.0, o.y + o.h / 2.0);
        let chrome = MediaChrome { output: true, ..Default::default() };
        assert_eq!(control_at_with(p, pages, Page::Media, &chrome), Some(Control::Output));
        assert_eq!(control_at_with(p, pages, Page::Shelf, &chrome), Some(Control::Output));
        // No output button: the pin has its place (the trailing buttons pack).
        assert_eq!(control_at_with(p, pages, Page::Media, &MediaChrome::default()), Some(Control::Pin));
    }

    #[test]
    fn picker_rows_fit_the_page_and_take_the_media_controls_place() {
        use PickerView::{Apps, Outputs};
        assert_eq!(picker::max_rows(Outputs, picker::content_height(Outputs, 5)), 5);
        assert_eq!(picker::max_rows(Apps, EXPANDED.1), 4);
        let h = picker::content_height(Outputs, 3);
        let last = picker::row(Outputs, picker::max_rows(Outputs, h) - 1);
        assert!(last.bottom() <= TAB_ROW + h, "{last:?}");
        assert!(picker::volume_row().y >= picker::segments().bottom());
        assert!(picker::row(Outputs, 0).y >= picker::volume_row().bottom());
        assert!(picker::row(Apps, 0).y >= picker::segments().bottom());
        let pages = Rect::new(0.0, 0.0, EXPANDED.0, TAB_ROW + 400.0);
        let open = |rows, first| MediaChrome {
            output: true,
            shuffle: true,
            picker: Some(PickerState { rows, first, page_h: picker::content_height(Outputs, rows), view: Outputs, apps: false }),
            ..Default::default()
        };
        let centre = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
        assert_eq!(control_at_with(centre(picker::row(Outputs, 1)), pages, Page::Media, &open(3, 0)), Some(Control::Device(1)));
        // Scrolled by two: the second visible row is device 3.
        assert_eq!(control_at_with(centre(picker::row(Outputs, 1)), pages, Page::Media, &open(9, 2)), Some(Control::Device(3)));
        // Under the last row: the footer, then nothing.
        let footer = picker::footer(Outputs, 3).unwrap();
        assert!(footer.y >= picker::row(Outputs, 2).bottom());
        assert_eq!(control_at_with(centre(footer), pages, Page::Media, &open(3, 0)), Some(Control::SoundSettings));
        assert_eq!(control_at_with(centre(picker::row(Outputs, 4)), pages, Page::Media, &open(3, 0)), None);
        // The volume slider.
        let t = picker::volume_parts().track;
        assert_eq!(control_at_with((t.x + t.w / 2.0, t.y + 5.0), pages, Page::Media, &open(3, 0)), Some(Control::OutputVolume(0.5)));
        // The media buttons under the sheet are blocked; the tab row still works.
        let toggle = (media::TOGGLE.x + 5.0, TAB_ROW + media::TOGGLE.y + 5.0);
        assert_ne!(control_at_with(toggle, pages, Page::Media, &open(1, 0)), Some(Control::Toggle));
        let o = output_rect();
        assert_eq!(control_at_with(centre(o), pages, Page::Media, &open(3, 0)), Some(Control::Output));
    }

    #[test]
    fn mixer_rows_hit_slider_mute_and_view_captions() {
        let pages = Rect::new(0.0, 0.0, EXPANDED.0, TAB_ROW + EXPANDED.1);
        let apps = |view| MediaChrome {
            output: true,
            picker: Some(PickerState { rows: 9, first: 1, page_h: EXPANDED.1, view, apps: true }),
            ..Default::default()
        };
        let centre = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let parts = mixer::row_parts(mixer::row(0));
        // Scrolled by one: slot 0 is app 1.
        assert_eq!(control_at_with(centre(parts.mute), pages, Page::Media, &apps(PickerView::Apps)), Some(Control::MixerMute(1)));
        let t = parts.track;
        assert_eq!(control_at_with((t.x + t.w / 4.0, t.y + 6.0), pages, Page::Media, &apps(PickerView::Apps)), Some(Control::MixerLevel(1, 0.25)));
        assert_eq!(control_at_with((t.x - 5.0, t.y), pages, Page::Media, &apps(PickerView::Apps)), Some(Control::MixerLevel(1, 0.0)));
        // The name is no control; a device row's name is its device.
        assert_eq!(control_at_with(centre(parts.name), pages, Page::Media, &apps(PickerView::Apps)), None);
        let dev = picker::device_parts(picker::row(PickerView::Outputs, 0), true);
        assert_eq!(control_at_with(centre(dev.name), pages, Page::Media, &apps(PickerView::Outputs)), Some(Control::Device(1)));
        for view in [PickerView::Outputs, PickerView::Apps] {
            let tab = centre(picker::view_tab(view));
            assert_eq!(control_at_with(tab, pages, Page::Media, &apps(PickerView::Apps)), Some(Control::PickerView(view)));
        }
        // Mixer off: no captions to click.
        let off = MediaChrome { picker: Some(PickerState { apps: false, ..apps(PickerView::Outputs).picker.unwrap() }), ..apps(PickerView::Outputs) };
        assert_eq!(control_at_with(centre(picker::view_tab(PickerView::Apps)), pages, Page::Media, &off), None);
    }

    #[test]
    fn picker_rows_share_one_grid() {
        use PickerView::{Apps, Outputs};
        let (out, app) = (picker::row(Outputs, 0), mixer::row(0));
        // Wells on the content inset, the same size in both views; text in one column.
        let d = picker::device_parts(out, true);
        let m = mixer::row_parts(app);
        assert_eq!((d.well.x, d.well.w, d.well.h), (CONTENT_INSET, picker::WELL, picker::WELL));
        assert_eq!((m.icon.x, m.icon.w), (d.well.x, d.well.w));
        assert_eq!(d.name.x, m.name.x);
        assert_eq!(picker::volume_parts().track.x, d.name.x);
        assert!((26.0..=28.0).contains(&picker::WELL));
        // The trailing columns line up: volume readout and mute.
        assert_eq!(picker::volume_parts().value.right(), m.mute.right());
        assert_eq!(m.mute.right(), EXPANDED.0 - CONTENT_INSET);
        // The segmented control spans the content width, its segments equal.
        let seg = picker::segments();
        assert_eq!(picker::view_tab(Outputs).x, CONTENT_INSET);
        assert_eq!(picker::view_tab(Apps).right(), EXPANDED.0 - CONTENT_INSET);
        assert_eq!(picker::view_tab(Outputs).w, picker::view_tab(Apps).w);
        for v in [Outputs, Apps] {
            let t = picker::view_tab(v);
            assert!(t.x >= seg.x && t.right() <= seg.right() && t.y >= seg.y && t.bottom() <= seg.bottom());
            // A segment's hit never reaches the row under the band.
            assert!(picker::view_tab_hit(v).bottom() <= picker::volume_row().y.min(picker::row(Apps, 0).y));
        }
        // Name and type line inside the row, on one block centred on the well.
        assert!(d.name.y >= out.y && d.detail.bottom() <= out.bottom());
        let block = (d.name.y + d.detail.bottom()) / 2.0;
        assert_eq!(block, d.well.y + d.well.h / 2.0);
        let single = picker::device_parts(out, false);
        assert_eq!(single.name.y + single.name.h / 2.0, d.well.y + d.well.h / 2.0);
        assert!(m.name.right() < m.track.x && m.track.right() < m.mute.x);
        assert!(m.track.w >= 120.0, "{:?}", m.track);
        const { assert!(picker::SEG_LABEL_PT >= MIN_GLYPH_PT && picker::DETAIL_PT >= MIN_GLYPH_PT) };
        let hover = mixer::track(&m, true);
        assert_eq!((hover.h, hover.y + hover.h / 2.0), (TRACK_HOVER, m.track.y + m.track.h / 2.0));
        // 8-pt grid insets: row pad and bottom.
        assert_eq!((picker::ROW_PAD, picker::BOTTOM), (8.0, 8.0));
    }

    #[test]
    fn mixer_list_fits_the_media_page() {
        let st = PageState { has_media: true, ..PageState::default() };
        for view in [PickerView::Outputs, PickerView::Apps] {
            for n in 0..=picker::max_listed(view) + 2 {
                let h = page_height(Page::Media, PageState { picker: Some((view, n)), ..st });
                // Every row up to the cap, and no empty slot under the last one
                // once the list is taller than the shortest page.
                let shown = n.clamp(1, picker::max_listed(view));
                assert!(picker::max_rows(view, h) >= shown, "{view:?}: {n} rows in {h}");
                if h > page_heights::NOT_PLAYING {
                    assert_eq!(picker::max_rows(view, h), shown, "{view:?}: {n} rows in {h}");
                }
                assert!(h >= page_heights::NOT_PLAYING);
                assert_eq!(h, picker::content_height(view, n));
                let last = picker::row(view, shown - 1);
                assert!(last.bottom() <= picker::sheet(h).bottom(), "{n}");
                let bottom = picker::footer(view, shown).map_or(last.bottom(), |f| f.bottom());
                assert!(TAB_ROW + h - bottom >= picker::BOTTOM, "{view:?} {n}");
            }
        }
        // The tallest picker stays within the lyric page's reach (+ one row).
        assert!(picker::content_height(PickerView::Outputs, 9) <= page_heights::MEDIA_TRANSLATION + picker::ROW_PITCH);
        assert!(picker::content_height(PickerView::Apps, 9) <= page_heights::MEDIA_TRANSLATION);
        // Fewer rows than the media page is tall: the page shrinks to them.
        let two = PageState { picker: Some((PickerView::Apps, 2)), ..st };
        assert_eq!(page_height(Page::Media, two), picker::content_height(PickerView::Apps, 2));
        assert!(picker::content_height(PickerView::Apps, 3) < page_heights::MEDIA);
        // Not playing: no picker, no growth.
        let idle = PageState { picker: Some((PickerView::Apps, 6)), has_media: false, ..st };
        assert_eq!(page_height(Page::Media, idle), page_heights::NOT_PLAYING);
        assert_eq!(mixer::fraction_at(&mixer::row_parts(mixer::row(0)), -50.0), 0.0);
    }

    #[test]
    fn picker_hover_hits_rows_sliders_and_footer() {
        use picker::{hover_at, hover_rect, Hover};
        let mid = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let outputs = PickerView::Outputs;
        assert_eq!(hover_at(outputs, 3, mid(picker::volume_parts().track)), Some(Hover::Volume));
        assert_eq!(hover_at(outputs, 3, mid(picker::row(outputs, 1))), Some(Hover::Row(1)));
        // A slot past the shown rows is not a row.
        assert_eq!(hover_at(outputs, 1, mid(picker::row(outputs, 2))), None);
        let footer = picker::footer(outputs, 3).unwrap();
        assert_eq!(hover_at(outputs, 3, mid(footer)), Some(Hover::Footer));
        assert_eq!(hover_rect(outputs, 3, Hover::Footer), Some(footer));
        assert_eq!(hover_rect(outputs, 3, Hover::Row(2)), Some(picker::row(outputs, 2)));
        assert_eq!(hover_rect(outputs, 2, Hover::Row(2)), None);
        assert_eq!(hover_rect(outputs, 3, Hover::Volume), None);
        let track = mixer::row_parts(mixer::row(1)).track;
        assert_eq!(hover_at(PickerView::Apps, 2, mid(track)), Some(Hover::Mix(1)));
        assert_eq!(hover_rect(PickerView::Apps, 2, Hover::Mix(1)), None);
        assert_eq!(hover_at(outputs, 3, (-5.0, -5.0)), None);
        // The track grows about its centre while hovered.
        let rest = picker::volume_parts().track;
        let grown = picker::slider_track(rest, true);
        assert!(grown.h > rest.h);
        assert!((grown.y + grown.h / 2.0 - (rest.y + rest.h / 2.0)).abs() < 1e-4);
    }

    #[test]
    fn picker_scroll_is_clamped() {
        use PickerView::Apps;
        assert_eq!(picker::clamp_first(Apps, 0, 3, EXPANDED.1), 0);
        assert_eq!(picker::clamp_first(Apps, 4, 3, EXPANDED.1), 0);
        assert_eq!(picker::clamp_first(Apps, 9, 8, EXPANDED.1), 4);
        assert_eq!(picker::clamp_first(Apps, 1, 8, EXPANDED.1), 1);
        assert_eq!(picker::visible(Apps, 8, 4, EXPANDED.1), 4..8);
        assert_eq!(picker::visible(Apps, 2, 0, EXPANDED.1), 0..2);
    }

    fn input() -> SizeInput {
        SizeInput::default()
    }

    #[test]
    fn sizes_match_macos_floating() {
        assert_eq!(size_for(Mode::Idle, &input()), (110.0, 30.0));
        assert_eq!(size_for(Mode::Compact, &input()), (250.0, 34.0));
        assert_eq!(size_for(Mode::Activity, &input()), (290.0, 36.0));
        assert_eq!(size_for(Mode::Expanded, &input()), (420.0, 206.0));
        let lyrics = SizeInput { has_lyrics: true, ..input() };
        assert_eq!(size_for(Mode::Expanded, &lyrics), (420.0, 234.0));
        // The lyric row belongs to the media page only.
        let shelf = SizeInput { has_lyrics: true, page: Page::Shelf, ..input() };
        assert_eq!(size_for(Mode::Expanded, &shelf), (420.0, 206.0));
    }

    #[test]
    fn page_heights_follow_content() {
        let st = |has_media, lyrics, shelf_count| PageState { has_media, lyrics, shelf_count, translation: false, battery: false, picker: None, quota_rows: 0, dev_rows: [0; 4] };
        // Media unchanged: 178, + the three-line lyric area.
        assert_eq!(page_height(Page::Media, st(true, false, 0)), 178.0);
        assert_eq!(page_height(Page::Media, st(true, true, 0)), 178.0 + LYRIC_AREA);
        // Within 8 pt of the recon's natural sizes.
        let near = |v: f32, want: f32| (v - want).abs() <= 8.0;
        assert!(near(page_height(Page::Media, st(false, false, 0)), 120.0));
        assert!(near(page_height(Page::Media, st(false, true, 0)), 120.0), "no lyric row without media");
        assert!(near(page_height(Page::Shelf, st(true, true, 0)), 150.0));
        assert_eq!(page_height(Page::Shelf, st(false, false, 3)), 178.0);
        assert!(near(page_height(Page::Timer, st(true, true, 2)), 150.0));
        // The lyric row only belongs to the media page.
        assert_eq!(page_height(Page::Shelf, st(true, true, 1)), page_height(Page::Shelf, st(true, false, 1)));
        assert_eq!(page_height(Page::Timer, st(true, true, 0)), page_height(Page::Timer, st(false, false, 0)));
        // Nothing under the "Not playing" state, nothing over media + lyrics.
        for page in Page::ALL {
            for s in [st(false, false, 0), st(true, true, 5), st(true, false, 1)] {
                let h = page_height(page, s);
                assert!((page_heights::NOT_PLAYING..=page_heights::MEDIA_LYRICS).contains(&h), "{page:?} {s:?}");
            }
        }
    }

    #[test]
    fn size_for_uses_the_page_height_when_given() {
        let with = |page, s| SizeInput { page, page_state: Some(s), ..input() };
        let playing = PageState { has_media: true, lyrics: false, shelf_count: 0, translation: false, battery: false, picker: None, quota_rows: 0, dev_rows: [0; 4] };
        let lyrics = PageState { lyrics: true, ..playing };
        // Media heights are today's.
        assert_eq!(size_for(Mode::Expanded, &with(Page::Media, playing)), (420.0, 206.0));
        assert_eq!(size_for(Mode::Expanded, &with(Page::Media, lyrics)), (420.0, 178.0 + LYRIC_AREA + TAB_ROW));
        assert_eq!(size_for(Mode::Expanded, &with(Page::Media, PageState::default())), (420.0, 120.0 + TAB_ROW));
        assert_eq!(size_for(Mode::Expanded, &with(Page::Shelf, lyrics)), (420.0, page_heights::SHELF_EMPTY + TAB_ROW));
        assert_eq!(size_for(Mode::Expanded, &with(Page::Timer, lyrics)), (420.0, page_heights::TIMER + TAB_ROW));
        // The page state wins over the legacy `has_lyrics`.
        let stale = SizeInput { has_lyrics: true, ..with(Page::Media, playing) };
        assert_eq!(size_for(Mode::Expanded, &stale), (420.0, 206.0));
        // Other modes ignore it.
        for m in [Mode::Idle, Mode::Compact, Mode::Activity] {
            assert_eq!(size_for(m, &with(Page::Shelf, PageState::default())), size_for(m, &input()));
        }
    }

    #[test]
    fn radii_match_macos_floating() {
        for m in Mode::ALL {
            let s = size_for(m, &input());
            let want = if m == Mode::Expanded { 42.0 } else { s.1 / 2.0 };
            assert_eq!(radius_for(m, s), want);
        }
        assert_eq!(radius_for(Mode::Idle, (110.0, 30.0)), 15.0);
        assert_eq!(EXPANDED_RADIUS, 42.0);
        // Every expanded page is tall enough to keep the radius (no pinched capsule).
        for h in [page_heights::NOT_PLAYING, page_heights::SYSTEM, page_heights::TIMER] {
            assert!(EXPANDED_RADIUS <= (h + TAB_ROW) / 2.0, "{h}");
        }
    }

    #[test]
    fn concentric_radii() {
        // r = parent r − inset (WWDC25 356), floored.
        assert_eq!(concentric(42.0, 6.0), 36.0);
        assert_eq!(concentric(17.0, 6.0), 11.0);
        assert_eq!(concentric(14.0, 2.0), 12.0);
        assert_eq!(concentric(10.0, 9.0), CONCENTRIC_MIN);
        assert_eq!(concentric(f32::NAN, 2.0), CONCENTRIC_MIN);
        assert_eq!(concentric(20.0, f32::NAN), CONCENTRIC_MIN);
        // The compact art tile in a 34 pill sits 6 in: concentric would be 11.
        assert_eq!(concentric(17.0, compact_rects((250.0, 34.0), None).art.x), 11.0);
    }

    #[test]
    fn corner_clearance_for_pills_under_a_corner() {
        // A pill of radius r touching the top margin keeps that margin to the
        // corner arc only when its cap centre is at least R in from the side.
        assert_eq!(corner_clear_x(42.0, 14.0), 28.0);
        assert_eq!(corner_clear_x(10.0, 14.0), 0.0);
        let (big_r, r, margin) = (42.0_f32, 14.0_f32, 4.0_f32);
        let x = corner_clear_x(big_r, r);
        let (cx, cy) = (x + r, margin + r);
        let gap = big_r - r - ((big_r - cx).powi(2) + (big_r - cy).powi(2)).sqrt();
        assert!((gap - margin).abs() < 1e-4, "{gap}");
    }

    #[test]
    fn bubble_is_the_compact_height_and_ovals_for_wide_content() {
        assert_eq!(BUBBLE, 34.0);
        assert_eq!(BUBBLE, compact_size(None).1, "Apple's minimal = the island height");
        assert_eq!(bubble_size(0.0), (BUBBLE, BUBBLE));
        assert_eq!(bubble_size(BUBBLE_GLYPH_PT), (BUBBLE, BUBBLE));
        // "12:04" at the bubble's text size grows it into an oval…
        let (w, h) = bubble_size(26.0);
        assert_eq!((w, h), (26.0 + 2.0 * BUBBLE_PAD, BUBBLE));
        // …up to 1.23× (Apple 36.67–45).
        assert_eq!(bubble_size(500.0), (BUBBLE * BUBBLE_MAX_ASPECT, BUBBLE));
        assert_eq!(BUBBLE_MAX_ASPECT, 1.23);
        assert_eq!(bubble_size(f32::NAN), (BUBBLE, BUBBLE));
    }

    #[test]
    fn idle_grows_with_its_text() {
        assert_eq!(idle_width(30.0), 110.0);
        assert_eq!(idle_width(120.0), 148.0);
        let wide = SizeInput { idle_text_w: 120.0, ..input() };
        assert_eq!(size_for(Mode::Idle, &wide), (148.0, 30.0));
    }

    #[test]
    fn lyric_pill_size() {
        let pill = |text_w, lines, width, icon| Some(LyricPill { text_w, lines, width, icon });
        // Auto: art inset 6 + art 22 + gap 8, text, gap 8 + eq 20 + 10.
        assert_eq!(compact_size(pill(200.0, 1, PillWidth::Auto, true)), (36.0 + 200.0 + 38.0, 34.0));
        // No icon: text starts 16 in.
        assert_eq!(compact_size(pill(200.0, 1, PillWidth::Auto, false)), (16.0 + 200.0 + 38.0, 34.0));
        // Clamped to 160..520 and taller per extra line.
        assert_eq!(compact_size(pill(10.0, 2, PillWidth::Auto, true)), (160.0, 49.0));
        assert_eq!(compact_size(pill(900.0, 3, PillWidth::Auto, true)), (520.0, 64.0));
        assert_eq!(compact_size(pill(10.0, 1, PillWidth::Fixed(300.0), true)), (300.0, 34.0));
    }

    #[test]
    fn island_is_centred_below_the_top() {
        let r = island_rect((250.0, 34.0));
        assert_eq!(r, Rect::new(195.0, 6.0, 250.0, 34.0));
    }

    #[test]
    fn largest_state_fits_panel_at_max_scale() {
        let lyrics = SizeInput { has_lyrics: true, ..input() };
        let (w, h) = size_for(Mode::Expanded, &lyrics);
        assert!(w * 1.25 <= PANEL.0 + 0.1);
        assert!((h + FLOAT_GAP) * 1.25 <= PANEL.1);
        // Widest lyric pill + bubble room.
        let (pw, _) = compact_size(Some(LyricPill { text_w: 2000.0, lines: 1, width: PillWidth::Auto, icon: true }));
        assert!(pw <= PANEL.0 - 80.0);
    }

    #[test]
    fn compact_rects_title() {
        let c = compact_rects((250.0, 34.0), None);
        // Art concentric with the 17-radius cap: inset (34 − 22) / 2.
        assert_eq!(c.art, Rect::new(6.0, 6.0, 22.0, 22.0));
        assert!(c.show_art);
        assert_eq!(c.eq, Rect::new(220.0, 10.0, 20.0, 14.0));
        assert_eq!(c.wing, Rect::new(198.0, 10.0, 42.0, 14.0));
        // 8 pt gaps on both sides: art.right + 8 → eq.x − 8.
        assert_eq!(c.text, Rect::new(36.0, 9.0, 176.0, 16.0));
        assert_eq!(c.text.x - c.art.right(), COMPACT_GAP);
        assert_eq!(c.eq.x - c.text.right(), COMPACT_GAP);
        assert_eq!(c.lines, 1);
        assert_eq!(COMPACT_ART_RADIUS, 7.0);
    }

    #[test]
    fn compact_art_is_concentric_with_the_cap() {
        for h in [34.0, 49.0, 64.0] {
            let c = compact_rects((300.0, h), None);
            let cap = h / 2.0;
            // Art centre sits on the cap centre.
            assert_eq!(c.art.x + c.art.w / 2.0, cap, "h={h}");
            assert_eq!(c.art.y + c.art.h / 2.0, cap, "h={h}");
        }
    }

    #[test]
    fn compact_rects_lyric_pill_without_icon() {
        let pill = LyricPill { text_w: 100.0, lines: 2, width: PillWidth::Auto, icon: false };
        let c = compact_rects((300.0, 49.0), Some(pill));
        assert!(!c.show_art);
        assert_eq!(c.lines, 2);
        assert_eq!(c.text, Rect::new(16.0, (49.0 - 32.0) / 2.0, 300.0 - 16.0 - 38.0, 32.0));
    }

    #[test]
    fn auto_lyric_pill_fits_its_text_exactly() {
        for (lines, icon) in [(1, true), (1, false), (2, true), (3, true), (3, false)] {
            let p = LyricPill { text_w: 220.0, lines, width: PillWidth::Auto, icon };
            let size = compact_size(Some(p));
            assert_eq!(compact_rects(size, Some(p)).text.w, 220.0, "lines={lines} icon={icon}");
        }
    }

    #[test]
    fn translation_row_adds_height_under_the_lyric() {
        let st = PageState { has_media: true, lyrics: true, shelf_count: 0, translation: true, battery: false, picker: None, quota_rows: 0, dev_rows: [0; 4] };
        assert_eq!(page_height(Page::Media, st), page_heights::MEDIA_LYRICS + TRANSLATION_ROW);
        assert_eq!(page_heights::MEDIA_TRANSLATION, page_heights::MEDIA_LYRICS + TRANSLATION_ROW);
        // Only with the lyric row, only on the media page.
        assert_eq!(page_height(Page::Media, PageState { lyrics: false, ..st }), page_heights::MEDIA);
        assert_eq!(page_height(Page::Shelf, st), page_height(Page::Shelf, PageState { translation: false, ..st }));
        // The line sits right under the current lyric; the next line moves
        // below it and still fits the page.
        let t = media::TRANSLATION;
        assert_eq!((t.x, t.w), (media::LYRIC.x, media::LYRIC.w));
        assert_eq!(t.y, media::LYRIC.bottom());
        assert!(media::lyric_next(true).y >= t.bottom());
        assert!(media::lyric_next(true).bottom() <= page_heights::MEDIA_TRANSLATION);
        assert_eq!(media::lyric_next(false), media::LYRIC_NEXT);
    }

    #[test]
    fn nudge_sits_at_the_end_of_the_source_line() {
        let (e, v, l) = (media::NUDGE_EARLIER, media::NUDGE_VALUE, media::NUDGE_LATER);
        // One row: [−][value][+], ending at the content inset.
        assert_eq!(e.right(), v.x);
        assert_eq!(v.right(), l.x);
        assert_eq!(l.right(), EXPANDED.0 - CONTENT_INSET);
        assert_eq!(media::NUDGE, Rect::new(e.x, e.y, l.right() - e.x, e.h));
        for r in [e, v, l] {
            // Centred on the source line, after its text, out of the transport row.
            assert_eq!(r.y + r.h / 2.0, media::SOURCE.y + media::SOURCE.h / 2.0);
            assert!(r.x >= media::SOURCE.right());
            assert!(r.bottom() <= media::TRACK.y);
            assert!(r.h >= 20.0);
        }
        assert!(media::REPEAT.right() <= EXPANDED.0 - CONTENT_INSET);
        let mid = |r: Rect| (r.x + r.w / 2.0, TAB_ROW + r.y + r.h / 2.0);
        let pages = Rect::new(0.0, 0.0, 420.0, 260.0);
        let at = |p| control_at(p, pages, Page::Media);
        assert_eq!(at(mid(e)), Some(Control::NudgeEarlier));
        assert_eq!(at(mid(v)), Some(Control::NudgeReset));
        assert_eq!(at(mid(l)), Some(Control::NudgeLater));
        assert_eq!(control_at(mid(l), pages, Page::Timer), None);
    }

    #[test]
    fn notch_lyric_row_sits_7_above_the_bottom() {
        assert_eq!(NOTCH_LYRIC_BOTTOM, 7.0);
    }

    #[test]
    fn expanded_rects() {
        let p = pages_rect((420.0, 206.0), false);
        assert_eq!(p, Rect::new(0.0, 4.0, 420.0, 206.0));
        let p = pages_rect((420.0, 234.0), true);
        assert_eq!(p.h, 234.0);
        assert_eq!(tab_rect(2), Rect::new(86.0, 0.0, 28.0, 28.0));
        assert_eq!(gear_rect().right(), 390.0);
        // Flipped macOS frames: art (22, 92, 64, 64) in a 178-high root.
        assert_eq!(media::ART.y, 178.0 - 92.0 - 64.0);
        assert_eq!(media::TRACK.y, 178.0 - 67.0 - 4.0);
        assert_eq!(media::TOGGLE.y, 178.0 - 18.0 - 40.0);
        // The lyric area: three lines under the transport, inside the extra height.
        assert!(media::LYRIC_PREV.y >= media::TOGGLE.bottom());
        assert_eq!(media::LYRIC_PREV.bottom(), media::LYRIC.y);
        assert_eq!(media::LYRIC.bottom(), media::LYRIC_NEXT.y);
        // 10 pt under the transport; 16 pt clear of the page bottom (the corners).
        const { assert!(media::LYRIC_PREV.y >= media::TOGGLE.y + media::TOGGLE.h + 8.0) };
        assert!(page_heights::MEDIA_LYRICS - media::LYRIC_NEXT.bottom() >= 16.0);
        assert!(media::LYRIC_NEXT.bottom() <= page_heights::MEDIA_LYRICS);
        const { assert!(media::LYRIC.h > media::LYRIC_PREV.h, "the current line is emphasised") };
    }

    #[test]
    fn lyric_area_scrolls_one_row_up() {
        for tr in [false, true] {
            let rows = media::lyric_rows(tr);
            let from = media::lyric_scroll_from(tr);
            // Each line starts where it was: one row lower.
            for i in 0..4 {
                assert_eq!(from[i], rows[i + 1].y, "row {i} translation={tr}");
            }
            assert!(from[4] > rows[4].y);
            // The area clips the rows that scroll in / out.
            let area = media::lyric_area(tr);
            assert!(rows[0].bottom() <= area.y && rows[4].y >= area.bottom());
            assert_eq!((area.y, area.bottom()), (rows[1].y, page_height(Page::Media, PageState { has_media: true, lyrics: true, translation: tr, ..PageState::default() })));
        }
    }

    #[test]
    fn text_activity_fits_its_label() {
        // "Num Lock on" (≈ 75 pt): glyph slot + gap + label + trailing inset.
        let w = activity_text_width(75.0);
        let r = activity_rects((w, ACTIVITY.1));
        assert!((r.text.w - 75.0).abs() < 1e-3, "label box {}", r.text.w);
        assert!(w < ACTIVITY.0 * 0.6, "{w}");
        // Never narrower than the floor, never wider than the level HUD.
        assert_eq!(activity_text_width(0.0), ACTIVITY_TEXT_MIN_W);
        assert_eq!(activity_text_width(900.0), ACTIVITY.0);
        assert_eq!(activity_text_width(f32::NAN), ACTIVITY_TEXT_MIN_W);
    }

    #[test]
    fn activity_rects_floating() {
        let a = activity_rects((290.0, 36.0));
        // The compact pill's slots: the icon centred on the artwork tile,
        // the text ending on the equalizer's edge.
        let c = compact_rects((290.0, 36.0), None);
        assert_eq!(a.icon, Rect::new(7.0, 9.0, 22.0, 18.0));
        assert_eq!(a.icon.x + a.icon.w / 2.0, c.art.x + c.art.w / 2.0);
        assert_eq!(a.text.right() - 2.0, c.eq.right());
        // Level bar: icon.right + 12 → 8 before the value.
        assert_eq!(a.track, Rect::new(41.0, 15.5, 203.0, 5.0));
        assert_eq!(a.track.x, a.icon.right() + 12.0);
        assert_eq!(a.text.right(), 290.0 - 8.0);
        // Mono value ("62") right of the bar, ending with the text.
        assert_eq!(a.value, Rect::new(252.0, 10.0, 30.0, 16.0));
        // Room for "100": three 12 pt monospaced digits (~9.5 pt each with insets).
        assert!(a.value.w >= 3.0 * 9.5);
        assert_eq!(a.value.x - a.track.right(), 8.0);
        assert_eq!(a.value.right(), a.text.right());
        // A text-only pill leads its label after the icon.
        assert_eq!(a.text.x, a.icon.right() + ACTIVITY_TEXT_GAP);
    }

    #[test]
    fn system_page_height_follows_its_rows() {
        let st = |battery| PageState { has_media: true, lyrics: true, shelf_count: 3, translation: true, battery, picker: None, quota_rows: 0, dev_rows: [0; 4] };
        assert_eq!(page_height(Page::System, st(false)), page_heights::SYSTEM);
        assert_eq!(page_height(Page::System, st(true)), page_heights::SYSTEM_BATTERY);
        const { assert!(page_heights::SYSTEM_BATTERY > page_heights::SYSTEM) };
        // Media, lyrics and shelf do not move it.
        assert_eq!(page_height(Page::System, PageState::default()), page_heights::SYSTEM);
        // AI usage rows add one row pitch each, at most four.
        let q = |battery, quota_rows| page_height(Page::System, PageState { battery, quota_rows, ..PageState::default() });
        assert_eq!(q(false, 1), page_heights::SYSTEM_BATTERY);
        assert_eq!(q(true, 2), system::content_height(5));
        assert_eq!(q(true, 9), q(true, crate::quota::MAX_ROWS));
        let input = |battery| SizeInput { page: Page::System, page_state: Some(st(battery)), ..input() };
        assert_eq!(size_for(Mode::Expanded, &input(false)), (420.0, page_heights::SYSTEM + TAB_ROW));
        assert_eq!(size_for(Mode::Expanded, &input(true)), (420.0, page_heights::SYSTEM_BATTERY + TAB_ROW));
        // The page height is exactly what its rows need.
        assert_eq!(system::content_height(2), page_heights::SYSTEM);
        assert_eq!(system::content_height(3), page_heights::SYSTEM_BATTERY);
        for n in [2, 3] {
            assert!(system::bar(n - 1).bottom() < system::content_height(n));
        }
    }

    #[test]
    fn system_rows_are_stacked_inside_the_page() {
        let w = EXPANDED.0;
        for i in 0..3 {
            let (l, v, b) = (system::label(i), system::value(i), system::bar(i));
            assert_eq!(l.x, CONTENT_INSET);
            assert_eq!(b.x, CONTENT_INSET);
            assert_eq!(b.right(), w - CONTENT_INSET);
            assert_eq!(v.right(), w - CONTENT_INSET);
            assert!(l.right() <= v.x, "label and value do not overlap");
            assert!(l.bottom() <= b.y, "the bar sits under its text");
            if i > 0 {
                assert_eq!(l.y - system::label(i - 1).y, system::ROW_PITCH);
                assert!(system::bar(i - 1).bottom() < l.y);
            }
        }
    }

    #[test]
    fn pages_are_named_for_the_flags() {
        assert_eq!(Page::from_name("media"), Some(Page::Media));
        assert_eq!(Page::from_name("shelf"), Some(Page::Shelf));
        assert_eq!(Page::from_name("timer"), Some(Page::Timer));
        assert_eq!(Page::from_name("system"), Some(Page::System));
        assert_eq!(Page::from_name("nope"), None);
        for (n, p) in Page::ALL.into_iter().enumerate() {
            assert_eq!(p as usize, n, "tab order is the enum order");
        }
    }

    #[test]
    fn trailing_buttons_pack_from_the_gear_on_the_tab_pitch() {
        let pin = pin_rect(true);
        assert_eq!((pin.w, pin.h), (28.0, 28.0));
        assert_eq!(pin.right() + (TAB_PITCH - TAB_TARGET), output_rect().x);
        assert_eq!(output_rect().right() + (TAB_PITCH - TAB_TARGET), gear_rect().x);
        // No output button: no hole, the pin moves up beside the gear.
        assert_eq!(pin_rect(false).right() + (TAB_PITCH - TAB_TARGET), gear_rect().x);
        assert_eq!(pin_rect(false), output_rect());
        for output in [false, true] {
            let pin = pin_rect(output);
            assert!(pin.x >= tab_rect(Page::ALL.len() - 1).right() + 4.0);
            assert!(pin.bottom() <= TAB_ROW);
            // The pinned capsule is the tab capsule's size, centred on the pin.
            let c = pin_capsule_rect(output);
            assert_eq!((c.w, c.h), TAB_CAPSULE);
            assert_eq!((c.x + c.w / 2.0, c.y + c.h / 2.0), (pin.x + pin.w / 2.0, pin.y + pin.h / 2.0));
        }
    }

    #[test]
    fn tab_row_targets() {
        for n in 0..4 {
            let t = tab_rect(n);
            assert_eq!((t.w, t.h), (28.0, 28.0));
            assert_eq!(t.x, 22.0 + 32.0 * n as f32);
            assert!(t.bottom() <= TAB_ROW);
        }
        // Gear in the trailing track's last slot (mirroring the first tab), 28 × 28.
        assert_eq!(gear_rect(), Rect::new(362.0, 0.0, 28.0, 28.0));
        // Capsule 28 × 24, centred on its tab.
        for n in 0..4 {
            let (t, c) = (tab_rect(n), tab_capsule_rect(n));
            assert_eq!((c.w, c.h), (28.0, 24.0));
            assert_eq!(c.x + c.w / 2.0, t.x + t.w / 2.0);
            assert_eq!(c.y + c.h / 2.0, t.y + t.h / 2.0);
        }
        assert_eq!(tab_capsule_rect(1), Rect::new(54.0, 2.0, 28.0, 24.0));
        assert_eq!(TAB_CAPSULE_RADIUS, 12.0);
    }

    #[test]
    fn tab_track_is_recessed_concentric_and_clear_of_the_buttons() {
        use tab_track as tt;
        assert_eq!((tt::INSET, tt::H, tt::RADIUS, tt::TOP), (2.0, 28.0, 14.0, 0.0));
        assert_eq!(tt::capsule_radius(), TAB_CAPSULE_RADIUS);
        // Rex layering: the raised capsule is lighter than the recessed track.
        const { assert!(tt::CAPSULE_WHITE > tt::FILL_WHITE && tt::FILL_WHITE >= 0.06 && tt::FILL_WHITE <= 0.08) };
        // The track's cap clears the 42 corner with the row's top margin (the
        // pages container sits 4 below the card's top).
        assert_eq!(tt::left(), 28.0);
        let margin = pages_rect((420.0, 206.0), false).y + tt::TOP;
        let (cx, cy) = (tt::left() + tt::RADIUS, margin + tt::RADIUS);
        let gap = EXPANDED_RADIUS - tt::RADIUS - ((EXPANDED_RADIUS - cx).powi(2) + (EXPANDED_RADIUS - cy).powi(2)).sqrt();
        assert!(gap >= margin - 1e-4, "gap {gap} margin {margin}");
        // Four tabs: capsules on the pitch, inside the track, the track clear of the pin.
        let track = tt::rect(4);
        assert_eq!(track, Rect::new(28.0, 0.0, 128.0, 28.0));
        for i in 0..4 {
            let c = tt::capsule(i);
            assert_eq!((c.w, c.h), TAB_CAPSULE);
            assert_eq!(c.x - track.x, tt::INSET + i as f32 * TAB_PITCH);
            assert!(c.right() <= track.right() && c.bottom() <= track.bottom());
            let t = tt::tab(i);
            assert_eq!(t.x + t.w / 2.0, c.x + c.w / 2.0);
            assert_eq!((t.y, t.h), (0.0, TAB_ROW));
        }
        assert_eq!(tt::capsule(3).right() + tt::INSET, track.right());
        assert!(track.right() < pin_rect(true).x);
        assert_eq!(tt::rect(0), tt::rect(1));
        // The trailing track mirrors the tabs' and holds pin, output, gear.
        assert_eq!(tt::right(), EXPANDED.0 - tt::left());
        for n in [2, 3] {
            let t = tt::trailing(n);
            assert_eq!(t.right(), tt::right());
            assert_eq!((t.y, t.h), (tt::TOP, tt::H));
            let first = if n == 3 { pin_rect(true) } else { pin_rect(false) };
            for b in [first, gear_rect()] {
                assert!(b.x >= t.x + tt::INSET - 1e-4 && b.right() <= t.right() - tt::INSET + 1e-4, "{n}: {b:?} in {t:?}");
            }
            assert!(t.x > track.right() + 4.0);
        }
        assert_eq!(gear_rect().right() + tt::INSET, tt::right());
    }

    #[test]
    fn expanded_equalizer_trails_the_title() {
        let t = media::title_with_eq();
        assert_eq!(t.right() + media::EQ_GAP, media::EQ.x);
        assert_eq!(media::EQ.right(), EXPANDED.0 - CONTENT_INSET);
        // Centred on the title line.
        assert_eq!(media::EQ.y + media::EQ.h / 2.0, media::TITLE.y + media::TITLE.h / 2.0);
        assert_eq!((media::EQ.w, media::EQ.h), EQ_BOX);
    }

    #[test]
    fn media_block_centred_on_art() {
        let art_mid = media::ART.y + media::ART.h / 2.0;
        assert_eq!(media::TITLE, Rect::new(100.0, 34.0, 290.0, 20.0));
        assert_eq!(media::ARTIST, Rect::new(100.0, 56.0, 290.0, 18.0));
        assert_eq!((media::TITLE.y + media::ARTIST.bottom()) / 2.0, art_mid);
        // Source is a line above the title, on the title's left edge; its
        // name follows the app icon when one shows.
        assert_eq!(media::SOURCE, Rect::new(100.0, 18.0, 222.0, 14.0));
        assert!(media::SOURCE.bottom() <= media::TITLE.y);
        assert_eq!(media::source_rect(false), media::SOURCE);
        let named = media::source_rect(true);
        // Glyphs (2 pt in from the label's edge) start the gap after the icon,
        // which sits on the title's glyph edge.
        assert_eq!(named.x + 2.0, media::SOURCE_ICON.right() + media::SOURCE_ICON_GAP);
        assert_eq!(media::SOURCE_ICON.x, media::TITLE.x + 2.0);
        assert_eq!(named.right(), media::SOURCE.right());
        let icon_mid = media::SOURCE_ICON.y + media::SOURCE_ICON.h / 2.0;
        assert_eq!(icon_mid, media::SOURCE.y + media::SOURCE.h / 2.0);
    }

    #[test]
    fn progress_row_gaps() {
        // Elapsed (right-aligned) ends 8 before the track; remaining
        // (left-aligned) starts 8 after it.
        assert_eq!(media::ELAPSED, Rect::new(22.0, 102.0, 40.0, 14.0));
        assert_eq!(media::REMAINING, Rect::new(358.0, 102.0, 40.0, 14.0));
        assert_eq!(media::TRACK.x - media::ELAPSED.right(), media::TIME_GAP);
        assert_eq!(media::REMAINING.x - media::TRACK.right(), media::TIME_GAP);
        assert_eq!(media::TIME_GAP, 8.0);
        // Both times on the 22 / 398 content inset.
        assert_eq!(media::ELAPSED.x, 22.0);
        assert_eq!(media::REMAINING.right(), 398.0);
    }

    #[test]
    fn time_labels_grow_away_from_the_track() {
        // Fits: the token rect as is.
        assert_eq!(media::fit_time(media::ELAPSED, 30.0, true), media::ELAPSED);
        assert_eq!(media::fit_time(media::REMAINING, 30.0, false), media::REMAINING);
        // Too wide ("-123:45"): elapsed keeps its right edge, remaining its left.
        let e = media::fit_time(media::ELAPSED, 50.0, true);
        assert_eq!(e.right(), media::ELAPSED.right());
        assert_eq!(e.w, 50.0);
        let r = media::fit_time(media::REMAINING, 50.0, false);
        assert_eq!(r.x, media::REMAINING.x);
        assert_eq!(r.w, 50.0);
        // Never narrower than the token, never off the gap.
        assert_eq!(media::fit_time(media::ELAPSED, 0.0, true), media::ELAPSED);
        assert_eq!(media::TRACK.x - e.right(), media::TIME_GAP);
        assert_eq!(r.x - media::TRACK.right(), media::TIME_GAP);
    }

    #[test]
    fn progress_track_grows_on_hover_about_its_centre() {
        assert_eq!((TRACK_REST, TRACK_HOVER), (4.0, 7.0));
        assert_eq!(track_rect(false), media::TRACK);
        let h = track_rect(true);
        assert_eq!(h, Rect::new(70.0, 105.5, 280.0, 7.0));
        let mid = |r: Rect| r.y + r.h / 2.0;
        assert_eq!(mid(h), mid(media::TRACK));
        // Caps = h / 2.
        assert_eq!(track_radius(false), 2.0);
        assert_eq!(track_radius(true), 3.5);
        // The knob (12) stands proud of the hovered track (7).
        assert_eq!(KNOB, 12.0);
    }

    #[test]
    fn placeholder_glyph_is_44_percent() {
        assert_eq!(PLACEHOLDER_GLYPH_RATIO, 0.44);
        assert_eq!(placeholder_glyph(64.0), 28.0);
        assert_eq!(placeholder_glyph(22.0), 10.0);
        // Floored: the bubble's 20 pt tile and degenerate tiles.
        assert_eq!(placeholder_glyph(20.0), MIN_GLYPH_PT);
        assert_eq!(placeholder_glyph(0.0), MIN_GLYPH_PT);
        // The timer-only glyph is fixed, above the floor.
        assert_eq!(TIMER_GLYPH_PT, 12.0);
        const { assert!(TIMER_GLYPH_PT >= MIN_GLYPH_PT) };
        assert_eq!(BUBBLE_GLYPH_PT, 14.0);
        const { assert!(BUBBLE_GLYPH_PT >= MIN_GLYPH_PT && BUBBLE_GLYPH_PT < BUBBLE) };
    }

    #[test]
    fn bubble_and_dots() {
        let island = island_rect((290.0, 36.0));
        let out = bubble_rect(island, true);
        assert_eq!(out.x, island.right() + 8.0);
        // Centred on the 36 activity pill.
        assert_eq!(out.y, island.y + 1.0);
        let docked = bubble_rect(island, false);
        assert_eq!(docked.right(), island.right());
        let d = dots_rect(island, true, true);
        assert_eq!(d.x, island.right() + 6.0 + 44.0);
        assert_eq!(d.w, 16.0);
        assert_eq!(dots_rect(island, false, false).w, 6.0);
    }

    #[test]
    fn idle_text_parts() {
        assert_eq!(idle_text("09:41", "", true), "09:41");
        assert_eq!(idle_text("09:41", "85%", true), "09:41  85%");
        assert_eq!(idle_text("09:41", "85%", false), "85%");
        assert_eq!(idle_text("", "", true), "");
    }

    #[test]
    fn time_format() {
        assert_eq!(fmt_time(84.0), "1:24");
        assert_eq!(fmt_time(243.0 - 84.0), "2:39");
        assert_eq!(fmt_time(-3.0), "0:00");
        assert_eq!(fmt_time(f64::NAN), "0:00");
    }

    #[test]
    fn progress() {
        assert!((progress_fraction(84.0, 243.0) - 0.345_679).abs() < 1e-5);
        assert_eq!(progress_fraction(10.0, 0.0), 0.0);
        assert_eq!(progress_fraction(300.0, 243.0), 1.0);
        // Playing: run to the end over the remaining time / rate.
        match progress_plan(84.0, 243.0, 1.0, true) {
            ProgressPlan::Run { from, secs } => {
                assert!((from - 0.345_679).abs() < 1e-5);
                assert_eq!(secs, 159.0);
            }
            p => panic!("{p:?}"),
        }
        assert_eq!(progress_plan(84.0, 243.0, 2.0, true), ProgressPlan::Run { from: progress_fraction(84.0, 243.0), secs: 79.5 });
        // A zero / bad rate counts as normal speed.
        assert_eq!(progress_plan(84.0, 243.0, 0.0, true), progress_plan(84.0, 243.0, 1.0, true));
        // Paused / live / finished: still.
        assert_eq!(progress_plan(84.0, 243.0, 1.0, false), ProgressPlan::Still(progress_fraction(84.0, 243.0)));
        assert_eq!(progress_plan(84.0, 0.0, 1.0, true), ProgressPlan::Still(0.0));
        assert_eq!(progress_plan(243.0, 243.0, 1.0, true), ProgressPlan::Still(1.0));
    }

    #[test]
    fn progress_rearm() {
        // 3 s after arming at 84 s, playing at 1×: the player says 87.4 → keep.
        let expected = extrapolate(84.0, 1.0, true, 3.0, 243.0);
        assert_eq!(expected, 87.0);
        assert!(!needs_rearm(expected, 87.4, true, true, true, true));
        // Seek.
        assert!(needs_rearm(expected, 120.0, true, true, true, true));
        // Pause, rate change, new track.
        assert!(needs_rearm(expected, 87.0, true, false, true, false));
        assert!(needs_rearm(expected, 87.0, true, true, false, true));
        assert!(needs_rearm(expected, 87.0, false, true, true, true));
        // Paused: even a small seek moves the still bar; the same position doesn't.
        assert!(needs_rearm(84.0, 85.0, true, true, true, false));
        assert!(!needs_rearm(84.0, 84.0, true, true, true, false));
        // Paused clocks don't advance; the end clamps.
        assert_eq!(extrapolate(84.0, 1.0, false, 30.0, 243.0), 84.0);
        assert_eq!(extrapolate(240.0, 1.0, true, 30.0, 243.0), 243.0);
    }

    #[test]
    fn snapping() {
        assert_eq!(snap(10.3, 1.0), 10.0);
        assert_eq!(snap(265.0, 1.25), 264.8); // 331 px
        assert_eq!(snap(1.0, 1.5), 2.0 / 1.5); // 1.5 px → 2 px
    }

    #[test]
    fn springs_match_macos() {
        assert_eq!(Mode::Expanded.spring(), Spring::SNAPPY);
        assert_eq!(Mode::Activity.spring(), Spring::BOUNCY);
        assert_eq!(Mode::Idle.spring(), Spring::SMOOTH);
        assert_eq!(Mode::Compact.spring(), Spring::SMOOTH);
    }

    #[test]
    fn demo_cycle() {
        let mut m = Mode::Idle;
        let mut seen = vec![];
        for _ in 0..4 {
            m = m.next_demo();
            seen.push(m);
        }
        assert_eq!(seen, [Mode::Compact, Mode::Expanded, Mode::Activity, Mode::Idle]);
        assert_eq!(Mode::from_name("expanded"), Some(Mode::Expanded));
        assert_eq!(Mode::from_name("nope"), None);
    }
}
