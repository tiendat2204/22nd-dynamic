//! The island's Dev page on macOS: agents, Rex commands running, dev server
//! ports and recent commands in one list (`dyn_style::dev_page` holds the
//! model, the wording and the layout; this file feeds the model from the
//! developer modules and draws it).
//!
//! Nothing here polls: `crate::dev` and `crate::agents` call the `on_…`
//! hooks from the events they already receive. While the page is on screen
//! and something shows a clock (elapsed, "4m ago"), the text is re-read
//! once a second; off screen, nothing runs.

use std::cell::{Cell, RefCell};

use dyn_core::agent::AgentMsg;
use dyn_core::dev::CommandEvent;
use dyn_core::peek::Progress;
use dyn_core::rex::RunningBlock;
use dyn_core::rex_ports::PortCard;
use dyn_style::dev_page::{self as tok, layout as lay, Board, Click, Section, Well};
use dyn_style::layout::{picker, Rect as TokRect};
use dyn_style::look::Label;
use objc2::rc::Retained;
use objc2::{sel, Message};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSButton, NSColor, NSFont, NSFontWeightMedium, NSFontWeightRegular, NSFontWeightSemibold, NSImageScaling,
    NSImageView, NSTextAlignment, NSTextField, NSView,
};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{MainThreadMarker, NSArray, NSNumber, NSPoint, NSRect, NSString};
use objc2_quartz_core::{kCACornerCurveContinuous, CAGradientLayer};

use crate::island::{self, HostView};
use crate::widgets::timer::set_tracked;
use crate::widgets::{color, label, label_white, layer, layer_view, mono_label, styled, EXPANDED};

// ---------------------------------------------------------------- model

thread_local! {
    static BOARD: RefCell<Board> = RefCell::new(Board::default());
    /// `--demo-dev`: the fake board stays (live events are ignored).
    static DEMO: Cell<bool> = const { Cell::new(false) };
    /// A one-second text refresh is queued.
    static TICKING: Cell<bool> = const { Cell::new(false) };
}

fn now() -> f64 {
    thread_local! { static EPOCH: std::time::Instant = std::time::Instant::now(); }
    EPOCH.with(|e| e.elapsed().as_secs_f64())
}

/// Apply `f` to the board; when it changed, the island redraws the page
/// (and refits it, and the tab's badge).
fn update(f: impl FnOnce(&mut Board, f64) -> bool) {
    if DEMO.with(Cell::get) {
        return;
    }
    let changed = BOARD.with(|b| f(&mut b.borrow_mut(), now()));
    if changed {
        island::with(|i| i.dev_page_changed());
    }
}

/// An agent message (`agents.enabled`).
pub fn on_agent(msg: &AgentMsg) {
    let msg = msg.clone().sanitized();
    update(|b, now| b.on_agent(&msg, now));
}

/// Session `key`'s last waiting request was answered on the island.
pub fn on_answered(key: u64) {
    update(|b, now| b.answered(key, now));
}

/// Agents turned off.
pub fn clear_agents() {
    update(|b, _| b.clear_agents());
}

/// The Rex blocks running now (ignored commands left out).
pub fn on_running(blocks: &[&RunningBlock]) {
    let blocks: Vec<RunningBlock> = blocks.iter().map(|b| (*b).clone()).collect();
    update(|b, now| b.set_running(&blocks, now));
}

/// The output peek read a block's progress.
pub fn on_progress(block: &str, progress: Option<Progress>) {
    update(|b, _| b.set_progress(block, progress));
}

pub fn on_port_opened(card: &PortCard) {
    let card = card.clone();
    update(|b, _| b.port_opened(card));
}

pub fn on_port_closed(block: &str, port: u16) {
    update(|b, _| b.port_closed(block, port));
}

pub fn clear_ports() {
    update(|b, _| b.clear_ports());
}

pub fn clear_rex() {
    update(|b, _| b.clear_rex());
}

/// A finished command (admitted, merged); `click` as on its card. Its row
/// id, to add the first error later.
pub fn on_command_done(ev: &CommandEvent, click: Option<String>) -> Option<u64> {
    if DEMO.with(Cell::get) {
        return None;
    }
    let id = BOARD.with(|b| b.borrow_mut().command_done(ev, click, now()));
    if id.is_some() {
        island::with(|i| i.dev_page_changed());
    }
    id
}

/// A failed command's first error (and the click opening its file).
pub fn on_first_error(id: u64, line: &str, click: Option<String>) {
    update(|b, _| b.set_error(id, line, click));
}

/// `--demo-dev` runs (the tab shows whatever the settings say).
pub fn demo_on() -> bool {
    DEMO.with(Cell::get)
}

/// Rows per section (`PageState::dev_rows`).
pub fn counts() -> [usize; 4] {
    BOARD.with(|b| b.borrow().counts())
}

/// An agent waits for the user: the tab's dot.
pub fn waiting() -> bool {
    BOARD.with(|b| b.borrow().waiting())
}

fn sections() -> Vec<Section> {
    let logos = crate::settings::read(|c| c.agents.brand_logos);
    BOARD.with(|b| tok::sections(&b.borrow(), now(), logos, crate::settings::t))
}

/// The page shows: re-read the clocks in a second (once queued, it keeps
/// going while the page shows and something has a clock).
pub fn kick() {
    if TICKING.with(Cell::get) || !BOARD.with(|b| b.borrow().ticking()) {
        return;
    }
    TICKING.with(|t| t.set(true));
    island::dispatch_after(1.0, || {
        TICKING.with(|t| t.set(false));
        if island::with(|i| i.dev_page_visible()).unwrap_or(false) {
            island::with(|i| i.dev_page_tick());
            kick();
        }
    });
}

/// `--demo-dev[=empty]`: fake agents, running commands, ports and recent
/// commands (no Rex, no listener); live events leave it alone.
pub fn demo(kind: &str) {
    use dyn_core::agent::{Phase, Source};
    use dyn_core::dev::CommandSource;
    DEMO.with(|d| d.set(true));
    let t0 = now();
    let mut b = Board::default();
    if kind != "empty" {
        let agent = |source, session: &str, phase, project: &str| AgentMsg { source, session: session.into(), phase, project: project.into(), ..Default::default() };
        b.on_agent(&agent(Source::Claude, "a", Phase::Working, "22nd-dynamic"), t0 - 754.0);
        b.on_agent(&agent(Source::Codex, "b", Phase::Ask, "website"), t0 - 41.0);
        b.on_agent(&agent(Source::Claude, "c", Phase::Done, "api-server"), t0 - 380.0);
        let block = |s: &str, l: &str, c: &str| RunningBlock { session_id: format!("session:{s}"), block_id: format!("block:{s}"), label: l.into(), command: c.into(), ..Default::default() };
        b.set_running(&[block("1", "api", "cargo"), block("2", "web", "pnpm")], t0 - 96.0);
        b.set_progress("block:1", Some(Progress { fraction: 0.66, label: "287/432".into() }));
        b.port_opened(PortCard { session_id: "session:2".into(), block_id: "block:2".into(), port: 5173, program: "vite".into(), label: "web".into(), host: None });
        b.port_opened(PortCard { session_id: "session:3".into(), block_id: "block:3".into(), port: 3000, program: "node".into(), label: "api".into(), host: Some("studio-win".into()) });
        let rex = |l: &str| CommandSource::Rex { session_id: "session:1".into(), block_id: "block:1".into(), label: l.into() };
        let done = |name: &str, exit, ms, l: &str| CommandEvent { name: name.into(), exit, duration_ms: Some(ms), source: rex(l) };
        b.command_done(&done("npm test", Some(0), 38_000, "web"), None, t0 - 2_400.0);
        let id = b.command_done(&done("cargo build", Some(101), 48_000, "api"), Some("rex-focus:demo".into()), t0 - 260.0);
        if let Some(id) = id {
            b.set_error(id, "error[E0308]: mismatched types", None);
        }
        b.command_done(&done("cargo test", Some(0), 83_000, "api"), None, t0 - 20.0);
    }
    BOARD.with(|x| *x.borrow_mut() = b);
    island::with(|i| i.dev_page_changed());
    // `=end`: scrolled to the last row; `=hover`: the first running row hovered.
    match kind {
        "end" => island::dispatch_after(1.4, || {
            island::with(|i| i.scroll_dev_page(100));
        }),
        "hover" => island::dispatch_after(1.4, || {
            island::with(|i| i.demo_dev_hover(3));
        }),
        _ => {}
    }
}

/// A row's click as an island action.
fn action_of(click: &Click) -> Option<String> {
    match click {
        Click::Focus { session_id, block_id } => crate::dev::focus_action(session_id, block_id),
        Click::Action(a) => Some(a.clone()),
    }
}

// ---------------------------------------------------------------- view

/// One row slot: hover background, the tile (a status badge on its
/// corner), two lines (the message capsule after the second), the trailing
/// value or Open, a thin bar, and a whole-row button on top.
struct RowView {
    root: Retained<NSView>,
    well: Retained<NSView>,
    icon: Retained<NSImageView>,
    /// The status on the tile's corner (Rex's tab badge): a disc of the
    /// card surface and the status glyph in its tint.
    badge: Retained<NSView>,
    badge_icon: Retained<NSImageView>,
    /// The program's latest message, in a capsule after the detail line.
    capsule: Retained<NSView>,
    capsule_text: Retained<NSTextField>,
    title: Retained<NSTextField>,
    detail: Retained<NSTextField>,
    trail: Retained<NSTextField>,
    open: Retained<NSButton>,
    track: Retained<NSView>,
    fill: Retained<NSView>,
    hit: Retained<NSButton>,
}

/// What the page drew last (redraws only on change).
#[derive(Default, PartialEq)]
struct Shown {
    sections: Vec<Section>,
    offset: f32,
    page_h: f32,
    hover: Option<usize>,
    /// The keyboard selection (`tok::nav`), a flat row index.
    selected: Option<usize>,
    high: bool,
    lang: Option<dyn_settings::Language>,
}

pub struct DevPageView {
    /// The page view (the expanded island's 420 × 178 page coordinates).
    pub root: Retained<NSView>,
    /// The visible page (masks the scrolled rows).
    clip: Retained<NSView>,
    captions: Vec<Retained<NSTextField>>,
    rows: RefCell<Vec<RowView>>,
    empty: Retained<NSTextField>,
    hint: Retained<NSTextField>,
    /// Scroll (points down from the top).
    offset: Cell<f32>,
    hover: Cell<Option<usize>>,
    /// The keyboard selection (↑ / ↓, ⌃P / ⌃N, ⌃K / ⌃J; Return opens it).
    selected: Cell<Option<usize>>,
    /// Visible slot -> (section, row) of the last render.
    slots: RefCell<Vec<(usize, usize)>>,
    shown: RefCell<Shown>,
    host: Retained<HostView>,
    mtm: MainThreadMarker,
}

/// Glyph point size in the well (a logo fills more of it).
const GLYPH_PT: CGFloat = picker::GLYPH_PT as CGFloat;
const LOGO_PT: CGFloat = 15.0;
/// The scroll fade at the page's edges, points (`layout::FADE_H`).
const FADE: CGFloat = lay::FADE_H as CGFloat;
/// The tile's corner, × its side (Rex's tab tile; the command card's).
const TILE_RADIUS: f32 = 0.3;
/// The status badge on the tile's corner, and its glyph.
const BADGE: f32 = 13.0;
const BADGE_PT: CGFloat = 8.0;
/// The waiting row's soft accent wash; the keyboard selection's.
const HIGHLIGHT_ALPHA: f64 = 0.18;
const SELECT_ALPHA: f64 = 0.10;
/// A stale row's opacity (Apple's stale Live Activity, Rex's "Waiting").
const STALE_OPACITY: f32 = 0.6;
/// The message capsule: its fill (white over the glass) and text size.
const CAPSULE_FILL: f64 = 0.12;
const CAPSULE_PT: CGFloat = 10.5;
/// Section captions: Rex's sentence case, 12 pt semibold, secondary.
const CAPTION_PT: CGFloat = 12.0;

fn cg(r: TokRect, container_h: f32) -> CGRect {
    CGRect::new(CGPoint::new(CGFloat::from(r.x), CGFloat::from(container_h - r.y - r.h)), CGSize::new(CGFloat::from(r.w), CGFloat::from(r.h)))
}

/// `r` inside `outer` (both top-left rects), in `outer`'s view coordinates.
fn inside(r: TokRect, outer: TokRect) -> CGRect {
    cg(TokRect::new(r.x - outer.x, r.y - outer.y, r.w, r.h), outer.h)
}

fn rounded(mtm: MainThreadMarker, radius: f32) -> Retained<NSView> {
    let v = layer_view(mtm, NSRect::ZERO);
    let l = layer(&v);
    l.setCornerRadius(CGFloat::from(radius));
    l.setCornerCurve(unsafe { kCACornerCurveContinuous });
    v
}

fn no_actions(f: impl FnOnce()) {
    objc2_quartz_core::CATransaction::begin();
    objc2_quartz_core::CATransaction::setDisableActions(true);
    f();
    objc2_quartz_core::CATransaction::commit();
}

impl DevPageView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect, host: &HostView) -> DevPageView {
        let root = layer_view(mtm, frame);
        let clip = layer_view(mtm, NSRect::ZERO);
        layer(&clip).setMasksToBounds(true);
        root.addSubview(&clip);
        let captions = (0..4)
            .map(|_| {
                let c = label(mtm, CAPTION_PT, unsafe { NSFontWeightSemibold }, Label::Secondary.alpha());
                crate::accessibility::set_decorative(&c);
                c.setHidden(true);
                clip.addSubview(&c);
                c
            })
            .collect();
        let empty = label(mtm, picker::NAME_PT as CGFloat, unsafe { NSFontWeightMedium }, Label::Primary.alpha());
        let hint = label(mtm, picker::DETAIL_PT as CGFloat, unsafe { NSFontWeightRegular }, Label::Secondary.alpha());
        for t in [&empty, &hint] {
            t.setAlignment(NSTextAlignment::Center);
            t.setHidden(true);
            clip.addSubview(t);
        }
        DevPageView {
            root,
            clip,
            captions,
            rows: RefCell::new(Vec::new()),
            empty,
            hint,
            offset: Cell::new(0.0),
            hover: Cell::new(None),
            selected: Cell::new(None),
            slots: RefCell::new(Vec::new()),
            shown: RefCell::new(Shown::default()),
            host: host.retain(),
            mtm,
        }
    }

    fn build_row(&self, slot: usize) -> RowView {
        let mtm = self.mtm;
        let root = rounded(mtm, picker::ROW_RADIUS);
        // One tile shape for every row (Rex's squircle), the glyph or logo on it.
        let well = rounded(mtm, picker::WELL * TILE_RADIUS);
        let icon = NSImageView::new(mtm);
        icon.setImageScaling(NSImageScaling::ScaleNone);
        well.addSubview(&icon);
        let badge = rounded(mtm, BADGE / 2.0);
        let badge_icon = NSImageView::new(mtm);
        badge_icon.setImageScaling(NSImageScaling::ScaleNone);
        badge.addSubview(&badge_icon);
        let capsule = rounded(mtm, lay::CAPSULE_H / 2.0);
        let capsule_text = label(mtm, CAPSULE_PT, unsafe { NSFontWeightMedium }, Label::Primary.alpha() * 0.9);
        capsule_text.setAlignment(NSTextAlignment::Center);
        capsule.addSubview(&capsule_text);
        let title = label(mtm, picker::NAME_PT as CGFloat, unsafe { NSFontWeightRegular }, Label::Primary.alpha());
        let detail = label(mtm, picker::DETAIL_PT as CGFloat, unsafe { NSFontWeightRegular }, Label::Secondary.alpha());
        // Rex's touch: values in monospaced digits, muted.
        let trail = mono_label(mtm, picker::DETAIL_PT as CGFloat, unsafe { NSFontWeightMedium }, Label::Secondary.alpha());
        trail.setAlignment(NSTextAlignment::Right);
        let track = rounded(mtm, lay::BAR_H / 2.0);
        let fill = rounded(mtm, lay::BAR_H / 2.0);
        for v in [&*well as &NSView, &badge, &title, &detail, &capsule, &trail, &track, &fill] {
            crate::accessibility::set_decorative(v);
            root.addSubview(v);
        }
        // SAFETY: `host` lives as long as the panel and implements the actions.
        let hit = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(""), Some(&self.host), Some(sel!(actionDevRow:)), mtm) };
        hit.setBordered(false);
        hit.setTransparent(true);
        hit.setTag(slot as isize);
        hit.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        root.addSubview(&hit);
        // Open: a quiet capsule over the row's button (its own click).
        let open = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(""), Some(&self.host), Some(sel!(actionDevOpen:)), mtm) };
        open.setBordered(false);
        open.setTag(slot as isize);
        open.setWantsLayer(true);
        let l = layer(&open);
        l.setCornerRadius(CGFloat::from(lay::OPEN_H / 2.0));
        l.setCornerCurve(unsafe { kCACornerCurveContinuous });
        root.addSubview(&open);
        root.setHidden(true);
        self.clip.addSubview(&root);
        RowView { root, well, icon, badge, badge_icon, capsule, capsule_text, title, detail, trail, open, track, fill, hit }
    }

    /// Lay the clip over the visible rows (`view` under the tab row: the
    /// page, less the bottom margin while it scrolls, `layout::viewport`).
    pub fn layout(&self, view: f32) {
        self.clip.setFrame(crate::widgets::top_rect(0.0, 0.0, EXPANDED.width, CGFloat::from(view)));
    }

    /// Draw the board's sections (only what changed since the last call).
    pub fn render(&self, page_h: f32, force: bool) {
        let sections = sections();
        let counts: Vec<usize> = sections.iter().map(|s| s.rows.len()).collect();
        let offset = self.offset.get().min(lay::max_scroll(&counts)).max(0.0);
        self.offset.set(offset);
        let total: usize = counts.iter().sum();
        let selected = self.selected.get().filter(|s| *s < total);
        self.selected.set(selected);
        let next = Shown {
            sections,
            offset,
            page_h,
            hover: self.hover.get(),
            selected,
            high: crate::accessibility::increase_contrast(),
            lang: Some(crate::settings::language()),
        };
        if !force && *self.shown.borrow() == next {
            return;
        }
        // Rows stop above the bottom corner while the page scrolls.
        self.layout(lay::viewport(&counts).min(page_h));
        self.paint(&next, &counts);
        self.fade_edges(next.offset > 0.5, lay::fades(&counts, next.offset));
        *self.shown.borrow_mut() = next;
    }

    fn paint(&self, s: &Shown, counts: &[usize]) {
        let tones = dyn_style::look::picker_tones(s.high);
        let ramp = |l: Label| label_white(l);
        // Frames flip in the clip (the visible rows' height).
        let h = self.clip.frame().size.height as f32;
        // Empty: one friendly line and a hint.
        let empty = s.sections.is_empty();
        self.empty.setHidden(!empty);
        self.hint.setHidden(!empty);
        if empty {
            let (a, b) = lay::empty(s.page_h);
            self.empty.setFrame(cg(a, h));
            self.hint.setFrame(cg(b, h));
            self.empty.setStringValue(&NSString::from_str(crate::settings::t(tok::EMPTY_KEY)));
            self.hint.setStringValue(&NSString::from_str(crate::settings::t(tok::HINT_KEY)));
            self.empty.setTextColor(Some(&ramp(Label::Primary)));
            self.hint.setTextColor(Some(&ramp(Label::Secondary)));
        }
        let place = |r: TokRect| TokRect::new(r.x, r.y - s.offset, r.w, r.h);
        let mut used_captions = 0;
        let mut slot = 0;
        let mut slots = Vec::new();
        let accent = crate::island::accent_color();
        for item in lay::items(counts) {
            match item {
                lay::Item::Caption { s: si, rect } => {
                    let c = &self.captions[used_captions];
                    used_captions += 1;
                    c.setHidden(false);
                    c.setFrame(cg(place(rect), h));
                    c.setTextColor(Some(&ramp(Label::Secondary)));
                    // Sentence case (Rex), no tracking.
                    set_tracked(c, crate::settings::t(s.sections[si].key), 0.0, None);
                }
                lay::Item::Row { s: si, r: ri, rect } => {
                    let row = &s.sections[si].rows[ri];
                    if self.rows.borrow().len() <= slot {
                        let v = self.build_row(slot);
                        self.rows.borrow_mut().push(v);
                    }
                    let rows = self.rows.borrow();
                    let v = &rows[slot];
                    let r = place(rect);
                    v.root.setHidden(false);
                    v.root.setFrame(cg(r, h));
                    // A stale row (its host stopped answering) dims as one.
                    no_actions(|| layer(&v.root).setOpacity(if row.stale { STALE_OPACITY } else { 1.0 }));
                    let parts = lay::row_parts(r, !row.trail.is_empty() || row.open.is_some());
                    // Background: waiting = a soft accent wash; the keyboard
                    // selection = a white one (stronger on a waiting row);
                    // hover = the picker's.
                    let selected = s.selected == Some(slot);
                    let bg = if row.highlight {
                        let a = if s.high { 0.30 } else { HIGHLIGHT_ALPHA } + if selected { 0.08 } else { 0.0 };
                        accent.colorWithAlphaComponent(a)
                    } else if selected {
                        color(1.0, 1.0, 1.0, SELECT_ALPHA)
                    } else if s.hover == Some(slot) && row.click.is_some() {
                        color(1.0, 1.0, 1.0, tones.hover)
                    } else {
                        NSColor::clearColor()
                    };
                    no_actions(|| layer(&v.root).setBackgroundColor(Some(&bg.CGColor())));
                    // The well: accent (waiting, white glyph), grey (glyph
                    // Primary, or a status tint), or the logo's own colour.
                    v.well.setFrame(inside(parts.well, r));
                    let (well_bg, glyph_tint) = match row.well {
                        Well::Accent => (accent.clone(), color(1.0, 1.0, 1.0, 1.0)),
                        Well::Status(st) => {
                            let (cr, cg_, cb, _) = st.tint();
                            (color(1.0, 1.0, 1.0, tones.well), color(cr, cg_, cb, 1.0))
                        }
                        Well::Plain | Well::Logo => (color(1.0, 1.0, 1.0, tones.well), ramp(Label::Primary)),
                    };
                    no_actions(|| {
                        let l = layer(&v.well);
                        l.setBackgroundColor(Some(&well_bg.CGColor()));
                        l.setCornerRadius(CGFloat::from(parts.well.w * TILE_RADIUS));
                    });
                    // The status as a badge on the tile's corner (Rex's tab badge).
                    v.badge.setHidden(row.badge.is_none());
                    if let Some(st) = row.badge {
                        let b = TokRect::new(parts.well.right() - BADGE + 4.0, parts.well.bottom() - BADGE + 4.0, BADGE, BADGE);
                        v.badge.setFrame(inside(b, r));
                        let (sr, sg, sb) = dyn_style::logo::SURFACE;
                        no_actions(|| layer(&v.badge).setBackgroundColor(Some(&color(sr, sg, sb, 1.0).CGColor())));
                        let (tr, tg, tb, _) = st.tint();
                        v.badge_icon.setImage(crate::island::symbol(st.symbol(), BADGE_PT).as_deref());
                        v.badge_icon.setContentTintColor(Some(&color(tr, tg, tb, 1.0)));
                        v.badge_icon.setFrame(CGRect::new(CGPoint::ZERO, CGSize::new(CGFloat::from(BADGE), CGFloat::from(BADGE))));
                    }
                    let pt = if row.well == Well::Logo { LOGO_PT } else { GLYPH_PT };
                    v.icon.setImage(crate::island::symbol(&row.glyph, pt).as_deref());
                    v.icon.setContentTintColor(Some(&glyph_tint));
                    v.icon.setFrame(CGRect::new(CGPoint::ZERO, CGSize::new(CGFloat::from(parts.well.w), CGFloat::from(parts.well.h))));
                    // Text: commands and output in the monospaced face.
                    let font = |mono: bool, pt: f32, weight: CGFloat| -> Retained<NSFont> {
                        if mono {
                            NSFont::monospacedSystemFontOfSize_weight(CGFloat::from(pt) - 1.0, weight)
                        } else {
                            NSFont::systemFontOfSize_weight(CGFloat::from(pt), weight)
                        }
                    };
                    v.title.setFont(Some(&font(row.title_mono, picker::NAME_PT, unsafe { NSFontWeightRegular })));
                    v.title.setFrame(inside(parts.title, r));
                    v.title.setStringValue(&NSString::from_str(&row.title));
                    v.title.setTextColor(Some(&ramp(Label::Primary)));
                    v.detail.setFont(Some(&font(row.detail_mono, picker::DETAIL_PT, unsafe { NSFontWeightRegular })));
                    v.detail.setStringValue(&NSString::from_str(&row.detail));
                    v.detail.setTextColor(Some(&ramp(Label::Secondary)));
                    // The program's latest message: a capsule after the line,
                    // taking what it needs (up to 60 % of it); the line gets the rest.
                    let capsule = !row.capsule.is_empty();
                    v.capsule.setHidden(!capsule);
                    if capsule {
                        v.capsule_text.setStringValue(&NSString::from_str(&row.capsule));
                        v.capsule_text.setTextColor(Some(&ramp(Label::Primary)));
                        let d = parts.detail;
                        let cap_w = (crate::island::label_width(&v.capsule_text) as f32 + 2.0 * lay::CAPSULE_PAD).min(d.w * 0.6);
                        let line_w = if row.detail.is_empty() { 0.0 } else { (crate::island::label_width(&v.detail) as f32).min(d.w - cap_w - lay::CAPSULE_GAP).max(0.0) };
                        v.detail.setFrame(inside(TokRect::new(d.x, d.y, line_w, d.h), r));
                        let x = if row.detail.is_empty() { d.x } else { d.x + line_w + lay::CAPSULE_GAP };
                        let c = TokRect::new(x, d.y + (d.h - lay::CAPSULE_H) / 2.0, cap_w, lay::CAPSULE_H);
                        v.capsule.setFrame(inside(c, r));
                        no_actions(|| layer(&v.capsule).setBackgroundColor(Some(&color(1.0, 1.0, 1.0, CAPSULE_FILL).CGColor())));
                        v.capsule_text.setFrame(CGRect::new(
                            CGPoint::new(CGFloat::from(lay::CAPSULE_PAD / 2.0), 0.0),
                            CGSize::new(CGFloat::from(cap_w - lay::CAPSULE_PAD), CGFloat::from(lay::CAPSULE_H)),
                        ));
                    } else {
                        v.detail.setFrame(inside(parts.detail, r));
                    }
                    v.trail.setHidden(row.trail.is_empty() || row.open.is_some());
                    v.trail.setFrame(inside(if row.progress.is_some() { parts.trail_top } else { parts.trail }, r));
                    v.trail.setStringValue(&NSString::from_str(&row.trail));
                    v.trail.setTextColor(Some(&ramp(Label::Secondary)));
                    // Open (a port on this Mac).
                    v.open.setHidden(row.open.is_none());
                    if let Some(port) = row.open {
                        v.open.setFrame(inside(parts.open, r));
                        let f = NSFont::systemFontOfSize_weight(11.0, unsafe { NSFontWeightSemibold });
                        v.open.setAttributedTitle(&styled(crate::settings::t(tok::OPEN_KEY), &f, &ramp(Label::Primary)));
                        no_actions(|| layer(&v.open).setBackgroundColor(Some(&color(1.0, 1.0, 1.0, dyn_style::look::TAB_CAPSULE_WHITE).CGColor())));
                        let spoken = crate::settings::t("dev.page.open").replace("{n}", &row.title);
                        crate::accessibility::set_label(&v.open, &spoken);
                        let _ = port;
                    }
                    // Progress: a thin neutral bar under the text.
                    v.track.setHidden(row.progress.is_none());
                    v.fill.setHidden(row.progress.is_none());
                    if let Some(p) = row.progress {
                        let bar = inside(parts.bar, r);
                        v.track.setFrame(bar);
                        let mut f = bar;
                        f.size.width *= CGFloat::from(p.clamp(0.0, 1.0));
                        no_actions(|| {
                            v.fill.setFrame(f);
                            layer(&v.track).setBackgroundColor(Some(&color(1.0, 1.0, 1.0, tones.well).CGColor()));
                            layer(&v.fill).setBackgroundColor(Some(&ramp(Label::Secondary).CGColor()));
                        });
                    }
                    // VoiceOver: the whole row is one button with the row's words.
                    let mut spoken = row.speech.clone();
                    if row.highlight {
                        spoken = format!("{spoken}, {}", crate::settings::t(tok::WAITING_BADGE_KEY));
                    }
                    crate::accessibility::set_label(&v.hit, &spoken);
                    v.hit.setEnabled(row.click.is_some());
                    slots.push((si, ri));
                    slot += 1;
                }
            }
        }
        for c in &self.captions[used_captions..] {
            c.setHidden(true);
        }
        for v in &self.rows.borrow()[slot..] {
            v.root.setHidden(true);
        }
        *self.slots.borrow_mut() = slots;
    }

    /// More rows above / below the visible rows (`layout::fades`): that
    /// edge fades (the scroll cue; the rows stop above the bottom corner).
    fn fade_edges(&self, top: bool, bottom: bool) {
        let l = layer(&self.clip);
        no_actions(|| {
            if !top && !bottom {
                unsafe { l.setMask(None) };
                return;
            }
            let h = l.bounds().size.height.max(1.0);
            let share = (FADE / h).min(0.4);
            let c = |a: f64| unsafe { Retained::cast_unchecked::<objc2::runtime::AnyObject>(color(0.0, 0.0, 0.0, a).CGColor()) };
            let m = CAGradientLayer::new();
            m.setFrame(l.bounds());
            // Bottom (y 0) to top (y 1) in the layer's unit space.
            m.setStartPoint(CGPoint::new(0.5, 0.0));
            m.setEndPoint(CGPoint::new(0.5, 1.0));
            unsafe { m.setColors(Some(&NSArray::from_retained_slice(&[c(if bottom { 0.0 } else { 1.0 }), c(1.0), c(1.0), c(if top { 0.0 } else { 1.0 })]))) };
            let n = |v: f64| NSNumber::new_f64(v);
            m.setLocations(Some(&NSArray::from_retained_slice(&[n(0.0), n(share), n(1.0 - share), n(1.0)])));
            unsafe { l.setMask(Some(&m)) };
        });
    }

    /// Increase Contrast / language changed: draw again.
    pub fn restyle(&self, page_h: f32) {
        self.render(page_h, true);
    }

    /// The row at visible slot `slot`: its click (`open`: the Open capsule).
    pub fn click(&self, slot: usize, open: bool) -> Option<String> {
        let (s, r) = *self.slots.borrow().get(slot)?;
        let shown = self.shown.borrow();
        let row = shown.sections.get(s)?.rows.get(r)?;
        if open {
            return row.open.map(crate::dev::open_port_action);
        }
        row.click.as_ref().and_then(action_of)
    }

    /// The wheel: scroll a row per step (+ = down). Whether it moved.
    pub fn scroll(&self, steps: i32, page_h: f32) -> bool {
        let counts: Vec<usize> = self.shown.borrow().sections.iter().map(|s| s.rows.len()).collect();
        let next = lay::scrolled(self.offset.get(), steps, &counts);
        self.hover.set(None);
        let moved = (self.offset.replace(next) - next).abs() > 0.1;
        if moved {
            self.render(page_h, false);
        }
        moved || lay::max_scroll(&counts) > 0.0
    }

    /// The pointer at `window_point` (`None`: gone): the row under it gets
    /// the hover look. Whether that changed.
    pub fn hover_at(&self, window_point: Option<NSPoint>, page_h: f32) -> bool {
        let next = window_point.and_then(|wp| {
            let p = self.clip.convertPoint_fromView(wp, None);
            let h = self.clip.frame().size.height;
            let counts: Vec<usize> = self.shown.borrow().sections.iter().map(|s| s.rows.len()).collect();
            let (s, r) = lay::hit(&counts, self.offset.get(), page_h, (p.x as f32, (h - p.y) as f32))?;
            self.slots.borrow().iter().position(|&x| x == (s, r))
        });
        let changed = self.hover.replace(next) != next;
        if changed {
            self.render(page_h, false);
        }
        changed
    }

    /// `--demo-dev=hover`: slot `slot` as under the pointer.
    pub fn demo_hover(&self, slot: usize, page_h: f32) {
        self.hover.set(Some(slot));
        self.render(page_h, false);
    }

    /// Back to the top (the page was left).
    pub fn reset_scroll(&self) {
        self.offset.set(0.0);
        self.hover.set(None);
        self.selected.set(None);
    }

    /// The keyboard moves the selection a row (`tok::nav`), scrolling it
    /// into view.
    pub fn select(&self, step: tok::nav::Step, page_h: f32) {
        let counts: Vec<usize> = self.shown.borrow().sections.iter().map(|s| s.rows.len()).collect();
        let total = counts.iter().sum();
        let next = tok::nav::step(total, self.selected.get(), step);
        self.selected.set(next);
        if let Some((s, r)) = next.and_then(|f| tok::nav::locate(&counts, f)) {
            self.offset.set(lay::reveal(&counts, self.offset.get(), s, r));
        }
        self.render(page_h, false);
    }

    /// Return: the selected row's click.
    pub fn open_selected(&self) -> Option<String> {
        self.click(self.selected.get()?, false)
    }
}
