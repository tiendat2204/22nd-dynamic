//! The scrolling right-hand pane: builds one native control per model element,
//! lays them out in DIPs × DPI, paints cards, and carries values both ways.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemServices::{SS_CENTER, SS_ENDELLIPSIS, SS_LEFT, SS_NOPREFIX, SS_OWNERDRAW, SS_RIGHT};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, IsWindowEnabled, SetFocus};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::controls;
use super::edit;
use super::gfx::Gfx;
use super::swatch;
use super::toggle;
use super::util::{argb, pal, scale, send, wide, RectI};
use super::Studio;
use crate::layout;
use crate::model::{self, Control, Desc, Page, GITHUB_URL};
use crate::switch::Geometry;

pub const CLASS: PCWSTR = w!("DynStudioPane");

const TOP: i32 = 20;
const PREVIEW_H: i32 = 150;
const TBM_GETPOS: u32 = 0x0400;

/// A search hit's row is ringed for a moment: held, then a short fade.
const FLASH_TIMER: usize = 0x464C; // "FL"
/// (ring opacity, how long it stays, ms) per step.
const FLASH_STEPS: [(u8, u32); 4] = [(255, 1100), (170, 90), (100, 90), (45, 90)];

// ------------------------------------------------------------------ state

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CtlKind {
    Header,
    Subtitle,
    Heading,
    Title,
    Desc,
    Value,
    HeroName,
    HeroLine,
    Toggle,
    Slider,
    Combo,
    Swatch,
    Button,
    /// A text field (`edit`).
    Edit,
    /// The shortcut field (`edit::Kind::Hotkey`).
    Hotkey,
    /// A row's glyph (the setup's feature list).
    Icon,
    /// The setup's step dots: an owner-drawn static named "Step 2 of 4" (what a
    /// screen reader says), painted by the pane.
    Dots,
}

impl CtlKind {
    fn on_card(self) -> bool {
        matches!(
            self,
            Self::Title
                | Self::Desc
                | Self::Value
                | Self::Toggle
                | Self::Slider
                | Self::Combo
                | Self::Swatch
                | Self::Button
                | Self::Edit
                | Self::Hotkey
                | Self::Icon
                | Self::Dots
        )
    }

    /// A text field: the keyboard hook leaves its keys alone (but Tab).
    pub fn is_field(self) -> bool {
        matches!(self, Self::Edit | Self::Hotkey)
    }
}

pub struct Ctl {
    pub hwnd: HWND,
    pub kind: CtlKind,
    /// Position in content coordinates (pixels, scroll not applied).
    pub rc: Cell<RectI>,
    /// Dimmed label (its row's `enable_when` is false).
    pub enabled: Cell<bool>,
}

/// One model row and the controls that realise it (indices into `PaneUi::ctls`).
pub struct RowUi {
    pub group: usize,
    pub row: usize,
    pub title: usize,
    pub desc: Option<usize>,
    pub value: Option<usize>,
    pub control: Option<usize>,
    /// Last text of a live description (to skip no-op updates).
    pub desc_text: RefCell<String>,
    /// The row's label area (content coordinates): a click there toggles a switch row.
    pub label: Cell<RectI>,
    /// The whole row across its card (content coordinates).
    pub rect: Cell<RectI>,
    /// The glyph before the title, if the row has one.
    pub icon: Option<usize>,
}

/// The setup's bottom bar: its buttons (indices into `PaneUi::ctls`).
pub struct FooterUi {
    pub next: usize,
    pub back: Option<usize>,
    pub skip: Option<usize>,
    pub dots: usize,
}

pub struct HeroUi {
    pub name: usize,
    pub version: usize,
    pub tagline: usize,
    pub button: usize,
}

#[derive(Default)]
pub struct PaneUi {
    pub page: Option<Rc<Page>>,
    pub ctls: Vec<Ctl>,
    pub rows: Vec<RowUi>,
    pub header: Option<(usize, usize)>,
    pub headings: Vec<Option<usize>>,
    pub hero: Option<HeroUi>,
    pub cards: Vec<RectI>,
    pub seps: Vec<RectI>,
    /// Text field boxes (content coordinates) and the field inside each.
    pub fields: Vec<(RectI, HWND)>,
    pub preview: Option<RectI>,
    pub hero_icon: Option<RectI>,
    pub scroll: i32,
    pub content_h: i32,
    /// The row a search hit rings (index into `rows`) and the ring's step in [`FLASH_STEPS`].
    pub flash: Option<(usize, usize)>,
    /// The setup's bottom bar.
    pub footer: Option<FooterUi>,
}

fn hinstance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default() }
}

fn p(s: &Studio, v: i32) -> i32 {
    scale(v, s.dpi.get())
}

// ------------------------------------------------------------------ build

fn ws(v: u32) -> WINDOW_STYLE {
    WINDOW_STYLE(v | WS_CHILD.0 | WS_VISIBLE.0)
}

fn make(parent: HWND, class: PCWSTR, text: &str, style: u32, font: HFONT) -> HWND {
    let t = wide(text);
    let h = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR(t.as_ptr()),
            ws(style),
            0,
            0,
            10,
            10,
            Some(parent),
            None,
            Some(hinstance()),
            None,
        )
        .unwrap_or_default()
    };
    if !h.0.is_null() {
        send(h, WM_SETFONT, font.0 as usize, 1);
    }
    h
}

fn dark(h: HWND, theme: PCWSTR) {
    unsafe {
        let _ = SetWindowTheme(h, theme, PCWSTR::null());
    }
}

/// A dark single-line text field holding `text` (screen readers name it from
/// the row title, the static created just before it).
fn make_edit(parent: HWND, text: &str, font: HFONT, kind: edit::Kind) -> HWND {
    // Borderless and one line tall: the pane draws the box around it (an
    // EDIT draws its text at the top, so the box centres it instead).
    let h = make(parent, w!("EDIT"), text, ES_AUTOHSCROLL as u32 | WS_TABSTOP.0, font);
    dark(h, w!("DarkMode_CFD"));
    send(h, EM_SETLIMITTEXT, 120, 0);
    edit::attach(h, kind);
    h
}

fn make_static(parent: HWND, text: &str, font: HFONT, align: u32) -> HWND {
    make(parent, w!("STATIC"), text, align | SS_NOPREFIX.0, font)
}

/// Destroy the old controls and create the ones for the current section / language.
pub fn build(s: &Studio) {
    let pane = s.pane.get();
    if pane.0.is_null() {
        return;
    }
    // New children must share the window's per-monitor-v2 awareness.
    let _dpi = super::util::pmv2_scope();
    let old: Vec<HWND> = {
        let mut ui = s.ui.borrow_mut();
        ui.rows.clear();
        ui.headings.clear();
        ui.header = None;
        ui.hero = None;
        ui.flash = None;
        ui.footer = None;
        ui.ctls.drain(..).map(|c| c.hwnd).collect()
    };
    send(pane, WM_SETREDRAW, 0, 0);
    for h in old {
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
    let page = Rc::new(model::page(s.section.get(), s.lang.get()));
    let fonts = s.fonts.borrow().clone();
    let cfg = s.cfg.borrow().clone();

    let mut ctls: Vec<Ctl> = Vec::new();
    let mut rows: Vec<RowUi> = Vec::new();
    let mut headings: Vec<Option<usize>> = Vec::new();
    let mut header = None;
    let mut hero = None;

    let mut add = |hwnd: HWND, kind: CtlKind| -> usize {
        ctls.push(Ctl { hwnd, kind, rc: Cell::new(RectI::default()), enabled: Cell::new(true) });
        ctls.len() - 1
    };

    if let Some(h) = &page.hero {
        let name = add(make_static(pane, h.name, fonts.hero, SS_CENTER.0), CtlKind::HeroName);
        let version = add(make_static(pane, &h.version, fonts.small, SS_CENTER.0), CtlKind::HeroLine);
        let tagline = add(make_static(pane, h.tagline, fonts.body, SS_CENTER.0), CtlKind::HeroLine);
        let b = make(pane, w!("BUTTON"), h.github_label, BS_PUSHBUTTON as u32 | WS_TABSTOP.0, fonts.body);
        dark(b, w!("DarkMode_Explorer"));
        controls::button(b);
        let button = add(b, CtlKind::Button);
        hero = Some(HeroUi { name, version, tagline, button });
    } else {
        let t = add(make_static(pane, page.title, fonts.header, SS_LEFT.0 | SS_ENDELLIPSIS.0), CtlKind::Header);
        let sub = add(make_static(pane, page.subtitle, fonts.body, SS_LEFT.0), CtlKind::Subtitle);
        header = Some((t, sub));
    }

    for (gi, group) in page.groups.iter().enumerate() {
        headings.push(group.heading.map(|h| add(make_static(pane, h, fonts.semibold, SS_LEFT.0 | SS_ENDELLIPSIS.0), CtlKind::Heading)));
        for (ri, row) in group.rows.iter().enumerate() {
            let icon = row.icon.map(|g| add(make_static(pane, &g.to_string(), fonts.icon, SS_CENTER.0), CtlKind::Icon));
            let title = add(make_static(pane, row.title, fonts.body, SS_LEFT.0 | SS_ENDELLIPSIS.0), CtlKind::Title);
            let mut desc_text = String::new();
            let desc = match &row.desc {
                Desc::None => None,
                Desc::Text(t) => {
                    desc_text = (*t).to_string();
                    Some(add(make_static(pane, t, fonts.small, SS_LEFT.0), CtlKind::Desc))
                }
                Desc::Live(f) => {
                    desc_text = f(&cfg, s.lang.get());
                    Some(add(make_static(pane, &desc_text, fonts.small, SS_LEFT.0), CtlKind::Desc))
                }
            };
            let tab = WS_TABSTOP.0;
            let (control, value) = match &row.control {
                Control::None => (None, None),
                Control::Toggle { .. } | Control::ActionToggle { .. } => {
                    // A native check box (so it keeps its check state, keyboard handling and
                    // accessibility) painted as a Windows 11 switch; the title doubles as its
                    // accessible name, the switch itself shows no text.
                    let h = make(pane, w!("BUTTON"), row.title, BS_AUTOCHECKBOX as u32 | tab, fonts.body);
                    toggle::attach(h);
                    (Some(add(h, CtlKind::Toggle)), None)
                }
                Control::Number { spec, .. } => {
                    let h = make(pane, w!("msctls_trackbar32"), row.title, TBS_HORZ | TBS_NOTICKS | tab, fonts.body);
                    send(h, TBM_SETRANGE, 1, super::util::make_lparam(0, spec.steps()).0);
                    send(h, TBM_SETPAGESIZE, 0, (spec.steps() / 10).max(1) as isize);
                    send(h, TBM_SETLINESIZE, 0, 1);
                    dark(h, w!("DarkMode_Explorer"));
                    controls::slider(h);
                    let v = add(make_static(pane, "", fonts.body, SS_RIGHT.0), CtlKind::Value);
                    (Some(add(h, CtlKind::Slider)), Some(v))
                }
                Control::Choice { items, .. } => {
                    let h = make(pane, w!("COMBOBOX"), "", CBS_DROPDOWNLIST as u32 | CBS_HASSTRINGS as u32 | WS_VSCROLL.0 | tab, fonts.body);
                    for item in items {
                        let t = wide(item);
                        send(h, CB_ADDSTRING, 0, t.as_ptr() as isize);
                    }
                    send(h, CB_SETMINVISIBLE, items.len().min(8), 0);
                    unsafe {
                        let _ = SetWindowTheme(h, w!("DarkMode_CFD"), w!("Combobox"));
                    }
                    // The drop-down list is a separate window.
                    let mut info = COMBOBOXINFO { cbSize: std::mem::size_of::<COMBOBOXINFO>() as u32, ..Default::default() };
                    unsafe {
                        if GetComboBoxInfo(h, &mut info).is_ok() && !info.hwndList.0.is_null() {
                            let _ = SetWindowTheme(info.hwndList, w!("DarkMode_Explorer"), PCWSTR::null());
                        }
                    }
                    controls::combo(h);
                    (Some(add(h, CtlKind::Combo)), None)
                }
                Control::Accent => {
                    let h = swatch::create(pane, row.title);
                    (Some(add(h, CtlKind::Swatch)), None)
                }
                Control::ClearOffsets { label } | Control::Reset { label, .. } | Control::Link { label, .. } | Control::Action { label, .. } => {
                    let h = make(pane, w!("BUTTON"), label, BS_PUSHBUTTON as u32 | tab, fonts.body);
                    dark(h, w!("DarkMode_Explorer"));
                    controls::button(h);
                    (Some(add(h, CtlKind::Button)), None)
                }
                Control::Text { get, button, .. } => {
                    let h = make_edit(pane, &get(&cfg), fonts.body, edit::Kind::Text);
                    let b = button.map(|(label, _)| {
                        let b = make(pane, w!("BUTTON"), label, BS_PUSHBUTTON as u32 | tab, fonts.body);
                        dark(b, w!("DarkMode_Explorer"));
                        controls::button(b);
                        add(b, CtlKind::Button)
                    });
                    (Some(add(h, CtlKind::Edit)), b)
                }
                Control::Hotkey { get, .. } => {
                    let h = make_edit(pane, &get(&cfg), fonts.body, edit::Kind::Hotkey);
                    (Some(add(h, CtlKind::Hotkey)), None)
                }
            };
            rows.push(RowUi {
                group: gi,
                row: ri,
                title,
                desc,
                value,
                control,
                desc_text: RefCell::new(desc_text),
                label: Cell::new(RectI::default()),
                rect: Cell::new(RectI::default()),
                icon,
            });
        }
    }
    // The setup's bar: Skip (text), Back, and Continue in the accent (the default button).
    let footer = page.footer.as_ref().map(|f| {
        let mut button = |label: &str, style: u32, paint: fn(HWND)| {
            let b = make(pane, w!("BUTTON"), label, style | WS_TABSTOP.0, fonts.body);
            dark(b, w!("DarkMode_Explorer"));
            paint(b);
            add(b, CtlKind::Button)
        };
        let skip = f.skip.map(|(label, _)| button(label, BS_PUSHBUTTON as u32, controls::subtle_button));
        let back = f.back.map(|(label, _)| button(label, BS_PUSHBUTTON as u32, controls::button));
        let next = button(f.next.0, BS_DEFPUSHBUTTON as u32, controls::primary_button);
        let dots = add(make(pane, w!("STATIC"), f.progress, SS_OWNERDRAW.0, fonts.small), CtlKind::Dots);
        FooterUi { next, back, skip, dots }
    });

    {
        let mut ui = s.ui.borrow_mut();
        ui.page = Some(page);
        ui.ctls = ctls;
        ui.rows = rows;
        ui.headings = headings;
        ui.header = header;
        ui.hero = hero;
        ui.footer = footer;
    }
    send(pane, WM_SETREDRAW, 1, 0);
}

// ------------------------------------------------------------------ layout

/// Compute every rectangle from the pane width, DPI and fonts; move the controls.
pub fn layout(s: &Studio) {
    let pane = s.pane.get();
    if pane.0.is_null() {
        return;
    }
    // Moving controls and the scroll bar can resize the pane again: run once more if so.
    if s.laying_out.replace(true) {
        s.layout_again.set(true);
        return;
    }
    loop {
        s.layout_again.set(false);
        layout_once(s);
        if !s.layout_again.get() {
            break;
        }
    }
    s.laying_out.set(false);
}

fn layout_once(s: &Studio) {
    let pane = s.pane.get();
    let dpi = s.dpi.get();
    let fonts = s.fonts.borrow().clone();
    let page = match s.ui.borrow().page.clone() {
        Some(p) => p,
        None => return,
    };
    let cfg = s.cfg.borrow().clone();
    // Lay out as if the scroll bar were always visible (window width minus its width),
    // so showing or hiding it never reflows the cards.
    let mut outer = RECT::default();
    unsafe {
        let _ = GetWindowRect(pane, &mut outer);
    }
    let sb_w = unsafe { GetSystemMetricsForDpi(SM_CXVSCROLL, dpi) };
    let layout_w = outer.right - outer.left - sb_w;

    let q = |v: i32| scale(v, dpi);
    // Cards are capped in width and centred in the pane.
    let (card_x, card_w) = layout::card_span(layout_w, dpi);
    let pad = q(layout::PAD);
    let gap_cards = q(20);
    let switch = Geometry::new(dpi);

    type RowIdx = (usize, usize, usize, Option<usize>, Option<usize>, Option<usize>);
    type FooterIdx = (usize, Option<usize>, Option<usize>, usize);
    let (icons, footer_ui): (Vec<Option<usize>>, Option<FooterIdx>) = {
        let ui = s.ui.borrow();
        (ui.rows.iter().map(|r| r.icon).collect(), ui.footer.as_ref().map(|f| (f.next, f.back, f.skip, f.dots)))
    };
    let (ui_rows, header, headings, hero, n_ctls): (Vec<RowIdx>, _, Vec<Option<usize>>, _, usize) = {
        let ui = s.ui.borrow();
        (
            ui.rows.iter().map(|r| (r.group, r.row, r.title, r.desc, r.value, r.control)).collect(),
            ui.header,
            ui.headings.clone(),
            ui.hero.as_ref().map(|h| (h.name, h.version, h.tagline, h.button)),
            ui.ctls.len(),
        )
    };
    let mut rcs: Vec<RectI> = vec![RectI::default(); n_ctls];
    let mut labels: Vec<RectI> = vec![RectI::default(); ui_rows.len()];
    let mut row_rects: Vec<RectI> = vec![RectI::default(); ui_rows.len()];
    let mut cards: Vec<RectI> = Vec::new();
    let mut seps: Vec<RectI> = Vec::new();
    let mut fields: Vec<(RectI, usize)> = Vec::new();
    let mut preview = None;
    let mut hero_icon = None;

    let lh_body = fonts.line_height(fonts.body);
    let lh_small = fonts.line_height(fonts.small);
    let lh_semibold = fonts.line_height(fonts.semibold);
    let hairline = q(1).max(1);

    let mut y = q(TOP);
    if let Some((t, sub)) = header {
        let h = fonts.line_height(fonts.header);
        rcs[t] = RectI::new(card_x, y, card_w, h);
        y += h + q(2);
        let (_, sh) = fonts.measure(fonts.body, page.subtitle, Some(card_w));
        rcs[sub] = RectI::new(card_x, y, card_w, sh);
        y += sh + q(22);
    }
    if let Some((name, version, tagline, button)) = hero {
        y = q(32);
        let icon = q(80);
        hero_icon = Some(RectI::new(card_x + (card_w - icon) / 2, y, icon, icon));
        y += icon + q(16);
        let nh = fonts.line_height(fonts.hero);
        rcs[name] = RectI::new(card_x, y, card_w, nh);
        y += nh + q(2);
        rcs[version] = RectI::new(card_x, y, card_w, lh_small);
        y += lh_small + q(6);
        let (_, th) = fonts.measure(fonts.body, page.hero.as_ref().map_or("", |h| h.tagline), Some(card_w));
        rcs[tagline] = RectI::new(card_x, y, card_w, th);
        y += th + q(14);
        let label = page.hero.as_ref().map_or("", |h| h.github_label);
        let (tw, _) = fonts.measure(fonts.body, label, None);
        let bw = (tw + q(40)).max(q(140));
        let bh = q(32);
        rcs[button] = RectI::new(card_x + (card_w - bw) / 2, y, bw, bh);
        y += bh + q(30);
    }
    if page.section == crate::spec::Section::Glass {
        preview = Some(RectI::new(card_x, y, card_w, q(PREVIEW_H)));
        y += q(PREVIEW_H) + q(22);
    }

    for (gi, group) in page.groups.iter().enumerate() {
        if let Some(Some(hd)) = headings.get(gi) {
            rcs[*hd] = RectI::new(card_x + q(4), y, card_w, lh_semibold);
            y += lh_semibold + q(8);
        }
        let card_top = y;
        let mut first = true;
        for (ui_i, &(_, r, title, desc, value, control)) in ui_rows.iter().enumerate().filter(|(_, r)| r.0 == gi) {
            let row = &group.rows[r];
            let desc_text = desc.map(|_| match &row.desc {
                Desc::Text(t) => (*t).to_string(),
                Desc::Live(f) => f(&cfg, s.lang.get()),
                Desc::None => String::new(),
            });
            // Room the text column must keep: a readable measure, or, for a row whose text
            // is short (the accent picker), just what the text needs.
            let text_need = match &row.control {
                Control::Accent => {
                    let t = fonts.measure(fonts.body, row.title, None).0;
                    let d = desc_text.as_deref().map_or(0, |d| fonts.measure(fonts.small, d, None).0);
                    t.max(d).clamp(q(120), layout::min_text_px(dpi))
                }
                _ => layout::min_text_px(dpi),
            };
            let budget = layout::cluster_budget(card_w, dpi, text_need);
            // Control cluster size. Only the slider is elastic; the other controls are
            // trimmed if they would starve the text.
            let (cw, ch, slider_w, value_w) = match &row.control {
                Control::None => (0, 0, 0, 0),
                Control::Toggle { .. } | Control::ActionToggle { .. } => (switch.track_width(), switch.control_size().1, 0, 0),
                Control::Text { button, .. } => {
                    // The field (as wide as fits, up to 220) and its button.
                    let bw = button.map_or(0, |(label, _)| (fonts.measure(fonts.body, label, None).0 + q(36)).max(q(84)));
                    let gap = if bw > 0 { q(8) } else { 0 };
                    let cw = layout::fit_cluster(q(220) + gap + bw, budget, dpi);
                    (cw, q(32), (cw - gap - bw).max(q(80)), bw)
                }
                Control::Hotkey { .. } => (layout::fit_cluster(q(180), budget, dpi), q(32), 0, 0),
                Control::Number { .. } => {
                    let (cw, sw, vw) = layout::slider_cluster(budget, dpi);
                    (cw, q(32), sw, vw)
                }
                Control::Choice { items, .. } => {
                    let widest = items.iter().map(|i| fonts.measure(fonts.body, i, None).0).max().unwrap_or(0);
                    (layout::fit_cluster((widest + q(52)).max(q(136)), budget, dpi), q(32), 0, 0)
                }
                Control::Accent => (layout::fit_cluster(swatch::width(dpi), budget, dpi), q(32), 0, 0),
                Control::ClearOffsets { label } | Control::Reset { label, .. } | Control::Link { label, .. } | Control::Action { label, .. } => {
                    (layout::fit_cluster((fonts.measure(fonts.body, label, None).0 + q(36)).max(q(84)), budget, dpi), q(32), 0, 0)
                }
            };
            // A glyph takes a column before the text.
            let icon_w = if icons[ui_i].is_some() { q(36) } else { 0 };
            let text_w = layout::text_width(card_w, dpi, cw) - icon_w;
            let title_h = lh_body;
            // As many wrapped lines as the text needs (What's New lists every item; a long
            // description is never cut).
            let desc_h = desc_text.as_deref().map_or(0, |t| fonts.measure(fonts.small, t, Some(text_w)).1.max(lh_small));
            let row_h = if desc.is_some() {
                (title_h + q(2) + desc_h + 2 * q(14)).max(q(64))
            } else {
                (title_h + 2 * q(16)).max(q(56))
            };
            let row_top = y;
            if !first {
                seps.push(RectI::new(card_x, row_top, card_w, hairline));
            }
            first = false;
            let block_h = title_h + if desc.is_some() { q(2) + desc_h } else { 0 };
            let ty = row_top + (row_h - block_h) / 2;
            labels[ui_i] = RectI::new(card_x, row_top, pad + text_w, row_h);
            row_rects[ui_i] = RectI::new(card_x, row_top, card_w, row_h);
            if let Some(i) = icons[ui_i] {
                let ih = fonts.line_height(fonts.icon);
                rcs[i] = RectI::new(card_x + pad, row_top + (row_h - ih) / 2, q(24), ih);
            }
            rcs[title] = RectI::new(card_x + pad + icon_w, ty, text_w, title_h);
            if let Some(d) = desc {
                rcs[d] = RectI::new(card_x + pad + icon_w, ty + title_h + q(2), text_w, desc_h);
            }
            let right = card_x + card_w - pad;
            if let Some(c) = control {
                rcs[c] = if matches!(row.control, Control::Toggle { .. } | Control::ActionToggle { .. }) {
                    // The switch's focus ring needs room around the track: align the track.
                    switch.place(right, row_top, row_h)
                } else {
                    RectI::new(right - cw, row_top + (row_h - ch) / 2, cw, ch)
                };
                if let (Some(v), Control::Text { .. }) = (value, &row.control) {
                    // The field, then its button at the right.
                    rcs[v] = RectI::new(right - value_w, row_top + (row_h - ch) / 2, value_w, ch);
                    rcs[c] = RectI::new(right - cw, row_top + (row_h - ch) / 2, slider_w, ch);
                } else if let Some(v) = value {
                    rcs[v] = RectI::new(right - value_w, row_top + (row_h - lh_body) / 2, value_w, lh_body);
                    rcs[c] = RectI::new(right - cw, row_top + (row_h - ch) / 2, slider_w, ch);
                }
                if matches!(row.control, Control::Text { .. } | Control::Hotkey { .. }) {
                    // The box is painted; the borderless field is one line in its middle.
                    let f = rcs[c];
                    fields.push((f, c));
                    rcs[c] = field_inner(f, lh_body, q(10));
                }
            }
            y += row_h;
        }
        cards.push(RectI::new(card_x, card_top, card_w, y - card_top));
        y += gap_cards;
    }
    // The setup's bar: Skip at the left, the step dots, Back and Continue at the right.
    if let (Some(f), Some((next, back, skip, dots))) = (page.footer.as_ref(), footer_ui) {
        let bar_h = q(64);
        cards.push(RectI::new(card_x, y, card_w, bar_h));
        let (bh, by) = (q(32), y + (bar_h - q(32)) / 2);
        let width = |label: &str, min: i32| (fonts.measure(fonts.body, label, None).0 + q(40)).max(min);
        let mut right = card_x + card_w - pad;
        let w = width(f.next.0, q(120));
        rcs[next] = RectI::new(right - w, by, w, bh);
        right -= w + q(8);
        if let (Some(b), Some((label, _))) = (back, f.back) {
            let w = width(label, q(88));
            rcs[b] = RectI::new(right - w, by, w, bh);
            right -= w + q(8);
        }
        let mut left = card_x + pad;
        if let (Some(k), Some((label, _))) = (skip, f.skip) {
            let w = fonts.measure(fonts.body, label, None).0 + q(24);
            rcs[k] = RectI::new(left - q(8), by, w, bh);
            left += w;
        }
        let (d, gap) = (q(8), q(10));
        let n = f.steps as i32;
        let total = n * d + (n - 1).max(0) * gap;
        let x = left + ((right - left) - total).max(0) / 2;
        rcs[dots] = RectI::new(x, y + (bar_h - d) / 2, total, d);
        y += bar_h + gap_cards;
    }
    let content_h = y + q(8);

    let old_scroll = {
        let mut ui = s.ui.borrow_mut();
        for (c, rc) in ui.ctls.iter().zip(&rcs) {
            c.rc.set(*rc);
        }
        for ((r, l), rr) in ui.rows.iter().zip(&labels).zip(&row_rects) {
            r.label.set(*l);
            r.rect.set(*rr);
        }
        ui.cards = cards;
        ui.seps = seps;
        ui.fields = fields.iter().map(|&(f, i)| (f, ui.ctls[i].hwnd)).collect();
        ui.preview = preview;
        ui.hero_icon = hero_icon;
        ui.content_h = content_h;
        ui.scroll
    };
    clamp_scroll(s, old_scroll);
    place_all(s);
    update_scrollbar(s);
    unsafe {
        let _ = InvalidateRect(Some(pane), None, true);
    }
}

/// The one-line field inside its painted box `f`: `pad` in from the sides,
/// `line` tall, centred.
fn field_inner(f: RectI, line: i32, pad: i32) -> RectI {
    RectI::new(f.x + pad, f.y + (f.h - line) / 2, (f.w - 2 * pad).max(1), line)
}

fn clamp_scroll(s: &Studio, want: i32) {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(s.pane.get(), &mut rc);
    }
    let mut ui = s.ui.borrow_mut();
    let max = (ui.content_h - rc.bottom).max(0);
    ui.scroll = want.clamp(0, max);
}

/// Put every control at its content position minus the scroll offset.
fn place_all(s: &Studio) {
    let pane = s.pane.get();
    let ui = s.ui.borrow();
    send(pane, WM_SETREDRAW, 0, 0);
    for c in &ui.ctls {
        let rc = c.rc.get();
        unsafe {
            let _ = SetWindowPos(c.hwnd, None, rc.x, rc.y - ui.scroll, rc.w.max(1), rc.h.max(1), SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
    send(pane, WM_SETREDRAW, 1, 0);
    unsafe {
        let _ = RedrawWindow(Some(pane), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_ERASE);
    }
}

fn update_scrollbar(s: &Studio) {
    let pane = s.pane.get();
    let (content_h, scroll) = {
        let ui = s.ui.borrow();
        (ui.content_h, ui.scroll)
    };
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(pane, &mut rc);
    }
    let si = SCROLLINFO {
        cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
        fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
        nMin: 0,
        nMax: content_h.max(1) - 1,
        nPage: rc.bottom.max(0) as u32,
        nPos: scroll,
        nTrackPos: 0,
    };
    unsafe {
        SetScrollInfo(pane, SB_VERT, &si, true);
    }
}

/// Scroll so the content offset is `to` (clamped).
pub fn scroll_to(s: &Studio, to: i32) {
    let pane = s.pane.get();
    let old = s.ui.borrow().scroll;
    clamp_scroll(s, to);
    let new = s.ui.borrow().scroll;
    if new == old {
        return;
    }
    update_scrollbar(s);
    unsafe {
        let _ = ScrollWindowEx(pane, 0, old - new, None, None, None, None, SW_SCROLLCHILDREN | SW_INVALIDATE | SW_ERASE);
        let _ = UpdateWindow(pane);
    }
}

pub fn scroll_by(s: &Studio, dy: i32) {
    let cur = s.ui.borrow().scroll;
    scroll_to(s, cur + dy);
}

/// Scroll the pane so `hwnd` (a child) is fully visible.
pub fn ensure_visible(s: &Studio, hwnd: HWND) {
    let (rc, scroll) = {
        let ui = s.ui.borrow();
        let Some(c) = ui.ctls.iter().find(|c| c.hwnd == hwnd) else { return };
        // Show the whole row when it is a row control.
        let rc = c.rc.get();
        (rc, ui.scroll)
    };
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(s.pane.get(), &mut client);
    }
    let margin = p(s, 24);
    let top = rc.y - scroll;
    let bottom = rc.bottom() - scroll;
    if top < margin {
        scroll_to(s, scroll + top - margin);
    } else if bottom > client.bottom - margin {
        scroll_to(s, scroll + bottom - (client.bottom - margin));
    }
}

// ------------------------------------------------------------------ sync

/// Push the current settings into every control.
pub fn sync(s: &Studio) {
    if s.syncing.replace(true) {
        return;
    }
    let cfg = s.cfg.borrow().clone();
    let lang = s.lang.get();
    // The app's accent stands in for a grey system accent (switches, sliders).
    let app_accent = cfg.accent.rgb().map(crate::switch::rgb_u32);
    if super::util::app_accent() != app_accent {
        super::util::set_app_accent(app_accent);
        unsafe {
            let _ = RedrawWindow(Some(s.pane.get()), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN);
        }
    }
    let (page, preview) = {
        let ui = s.ui.borrow();
        (ui.page.clone(), ui.preview)
    };
    // Where focus went if the control that had it just switched itself off.
    let mut refocus: Option<HWND> = None;
    let mut relayout = false;
    if let Some(page) = page {
        let ui = s.ui.borrow();
        for ru in &ui.rows {
            let row = &page.groups[ru.group].rows[ru.row];
            let enabled = row.enabled.is_none_or(|f| f(&cfg));
            let title = &ui.ctls[ru.title];
            if title.enabled.replace(enabled) != enabled {
                unsafe {
                    let _ = InvalidateRect(Some(title.hwnd), None, true);
                }
            }
            if let Some(c) = ru.control.map(|i| &ui.ctls[i]) {
                match &row.control {
                    Control::Toggle { get, .. } => {
                        send(c.hwnd, BM_SETCHECK, usize::from(get(&cfg)), 0);
                    }
                    Control::Number { spec, get, .. } => {
                        let v = get(&cfg);
                        let pos = spec.pos_of(v);
                        if send(c.hwnd, TBM_GETPOS, 0, 0).0 as i32 != pos {
                            send(c.hwnd, TBM_SETPOS, 1, pos as isize);
                        }
                        if let Some(vc) = ru.value.map(|i| &ui.ctls[i]) {
                            let text = wide(&spec.format_with_unit(v, lang));
                            unsafe {
                                let _ = SetWindowTextW(vc.hwnd, PCWSTR(text.as_ptr()));
                            }
                            if vc.enabled.replace(enabled) != enabled {
                                unsafe {
                                    let _ = InvalidateRect(Some(vc.hwnd), None, true);
                                }
                            }
                        }
                    }
                    Control::Choice { get, .. } => {
                        let i = get(&cfg);
                        if send(c.hwnd, CB_GETCURSEL, 0, 0).0 as usize != i {
                            send(c.hwnd, CB_SETCURSEL, i, 0);
                        }
                    }
                    Control::Accent => swatch::set_selected(c.hwnd, cfg.accent),
                    Control::ActionToggle { get, .. } => {
                        send(c.hwnd, BM_SETCHECK, usize::from(get()), 0);
                    }
                    Control::Text { get, .. } | Control::Hotkey { get, .. } => {
                        // Never under the user's typing.
                        let focused = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() } == c.hwnd;
                        let want = get(&cfg);
                        if !focused && edit::text(c.hwnd) != want {
                            edit::set_text(c.hwnd, &want);
                        }
                    }
                    Control::ClearOffsets { .. } | Control::Reset { .. } | Control::Link { .. } | Control::Action { .. } | Control::None => {}
                }
                // A field's button follows its row's rule too.
                if let (Some(b), Control::Text { .. }) = (ru.value.map(|i| &ui.ctls[i]), &row.control) {
                    if unsafe { IsWindowEnabled_(b.hwnd) } != enabled {
                        refocus = release_focus(s, &ui, b.hwnd).or(refocus);
                        unsafe {
                            let _ = EnableWindow(b.hwnd, enabled);
                        }
                    }
                }
                unsafe {
                    let now = IsWindowEnabled_(c.hwnd);
                    if now != enabled {
                        if !enabled {
                            // A disabled window cannot keep the focus (and keyboard users would
                            // be stranded): hand it on before switching the control off.
                            refocus = release_focus(s, &ui, c.hwnd).or(refocus);
                        }
                        let _ = EnableWindow(c.hwnd, enabled);
                    }
                }
            }
            if let (Some(di), Desc::Live(f)) = (ru.desc, &row.desc) {
                let text = f(&cfg, lang);
                if *ru.desc_text.borrow() != text {
                    let t = wide(&text);
                    unsafe {
                        let _ = SetWindowTextW(ui.ctls[di].hwnd, PCWSTR(t.as_ptr()));
                    }
                    // A line more or fewer: the rows below move (once, on the change).
                    let rc = ui.ctls[di].rc.get();
                    if rc.w > 0 {
                        let fonts = s.fonts.borrow();
                        let lh = fonts.line_height(fonts.small);
                        if fonts.measure(fonts.small, &text, Some(rc.w)).1.max(lh) != rc.h {
                            relayout = true;
                        }
                    }
                    *ru.desc_text.borrow_mut() = text;
                }
            }
        }
    }
    if relayout {
        layout(s);
    }
    if let Some(h) = refocus {
        ensure_visible(s, h);
    }
    if let Some(rc) = preview {
        let scroll = s.ui.borrow().scroll;
        let r = rc.offset(0, -scroll).to_rect();
        unsafe {
            let _ = InvalidateRect(Some(s.pane.get()), Some(&r), false);
        }
    }
    s.syncing.set(false);
}

/// If `cur` holds the keyboard focus, move it to the next tab stop (or the previous one
/// when the next wraps around to the top of the page; the navigation list when `cur` is the
/// only one). Returns where it went.
fn release_focus(s: &Studio, ui: &PaneUi, cur: HWND) -> Option<HWND> {
    if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() } != cur {
        return None;
    }
    let index = |h: HWND| ui.ctls.iter().position(|c| c.hwnd == h);
    let pane = s.pane.get();
    let step = |back: bool| unsafe { GetNextDlgTabItem(pane, Some(cur), back) }.ok().and_then(index);
    let target = match index(cur).and_then(|i| layout::pick_focus_target(i, step(false), step(true))) {
        Some(i) => ui.ctls[i].hwnd,
        None => s.nav.get(),
    };
    unsafe {
        let _ = SetFocus(Some(target));
    }
    Some(target)
}

#[allow(non_snake_case)]
unsafe fn IsWindowEnabled_(h: HWND) -> bool {
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(h).as_bool() }
}

// ------------------------------------------------------------------ input

/// A control reported a change. Write it through `host.update`, then re-read.
fn on_command(s: &Rc<Studio>, ctl: HWND, code: u32) {
    if s.syncing.get() {
        return;
    }
    // The setup's bar sends its actions to the host.
    let footer_action = {
        let ui = s.ui.borrow();
        let hit = |i: Option<usize>| i.is_some_and(|i| ui.ctls[i].hwnd == ctl);
        match (ui.footer.as_ref(), ui.page.as_ref().and_then(|p| p.footer.as_ref())) {
            (Some(fu), Some(f)) if hit(Some(fu.next)) => Some(f.next.1),
            (Some(fu), Some(f)) if hit(fu.back) => f.back.map(|a| a.1),
            (Some(fu), Some(f)) if hit(fu.skip) => f.skip.map(|a| a.1),
            _ => None,
        }
    };
    if let Some(action) = footer_action {
        if code == BN_CLICKED {
            let host = s.host.borrow().clone();
            (host.action)(action);
        }
        return;
    }
    let found = {
        let ui = s.ui.borrow();
        ui.rows.iter().find(|r| r.control.is_some_and(|i| ui.ctls[i].hwnd == ctl)).map(|r| (r.group, r.row)).zip(ui.page.clone())
    };
    let Some(((g, r), page)) = found.or_else(|| field_button(s, ctl)) else { return };
    let is_button = found_button(s, ctl);
    match &page.groups[g].rows[r].control {
        Control::Text { set, button: Some((_, action)), .. } if is_button && code == BN_CLICKED => {
            // "Look up": save what is typed, then ask for it.
            let field = row_control(s, (g, r));
            if let Some(h) = field {
                let text = edit::text(h);
                let set = *set;
                commit(s, move |c| set(c, &text));
            }
            let host = s.host.borrow().clone();
            (host.action)(action);
        }
        Control::Text { .. } | Control::Hotkey { .. } if code == EN_KILLFOCUS => commit_field(s, ctl),
        Control::ActionToggle { on, off, .. } if code == BN_CLICKED => {
            let checked = send(ctl, BM_GETCHECK, 0, 0).0 == 1;
            let host = s.host.borrow().clone();
            (host.action)(if checked { on } else { off });
        }
        Control::Action { action, .. } if code == BN_CLICKED && *action == model::EXPORT_ACTION => super::port::export(s),
        Control::Action { action, .. } if code == BN_CLICKED && *action == model::IMPORT_ACTION => super::port::import(s),
        Control::Action { action, .. } if code == BN_CLICKED => {
            let host = s.host.borrow().clone();
            (host.action)(action);
        }
        Control::Toggle { set, .. } if code == BN_CLICKED => {
            let on = send(ctl, BM_GETCHECK, 0, 0).0 == 1;
            let set = *set;
            commit(s, move |c| set(c, on));
        }
        Control::Choice { set, .. } if code == CBN_SELCHANGE => {
            let i = send(ctl, CB_GETCURSEL, 0, 0).0;
            if i >= 0 {
                let set = *set;
                commit(s, move |c| set(c, i as usize));
            }
        }
        Control::Accent if code == swatch::SWN_CHANGED => {
            let accent = swatch::selected(ctl);
            commit(s, move |c| c.accent = accent);
        }
        Control::ClearOffsets { .. } if code == BN_CLICKED => {
            commit(s, |c| c.lyrics.per_track_offsets.clear());
        }
        Control::Link { url, .. } if opens_link(code) => {
            let url = wide(url);
            unsafe {
                ShellExecuteW(None, w!("open"), PCWSTR(url.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
            }
        }
        Control::Reset { confirm, .. } if code == BN_CLICKED => {
            // The confirm step: a modal question owned by the Studio window.
            let text = wide(&format!("{}\n\n{}", confirm.question, confirm.detail));
            let caption = wide(dyn_settings::i18n::t_in(s.lang.get(), "system.reset"));
            let answer = unsafe {
                MessageBoxW(Some(s.hwnd.get()), PCWSTR(text.as_ptr()), PCWSTR(caption.as_ptr()), MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2)
            };
            if answer == IDOK {
                commit(s, model::reset);
            }
        }
        _ => {}
    }
}

/// The row whose field button `ctl` is (a `Control::Text`'s "Look up").
fn field_button(s: &Studio, ctl: HWND) -> Option<((usize, usize), Rc<Page>)> {
    let ui = s.ui.borrow();
    let page = ui.page.clone()?;
    ui.rows
        .iter()
        .find(|r| matches!(page.groups[r.group].rows[r.row].control, Control::Text { .. }) && r.value.is_some_and(|i| ui.ctls[i].hwnd == ctl))
        .map(|r| ((r.group, r.row), page.clone()))
}

fn found_button(s: &Studio, ctl: HWND) -> bool {
    field_button(s, ctl).is_some()
}

/// The control of row `key`.
fn row_control(s: &Studio, key: (usize, usize)) -> Option<HWND> {
    let ui = s.ui.borrow();
    ui.rows.iter().find(|r| (r.group, r.row) == key).and_then(|r| r.control).map(|i| ui.ctls[i].hwnd)
}

/// Save a text field's text (Enter, leaving it, a captured shortcut). The
/// shortcut is checked first: a bad one is not saved and its row says why.
pub fn commit_field(s: &Rc<Studio>, ctl: HWND) {
    if s.syncing.get() {
        return;
    }
    let found = {
        let ui = s.ui.borrow();
        ui.rows.iter().find(|r| r.control.is_some_and(|i| ui.ctls[i].hwnd == ctl)).map(|r| (r.group, r.row)).zip(ui.page.clone())
    };
    let Some(((g, r), page)) = found else { return };
    let text = edit::text(ctl);
    match &page.groups[g].rows[r].control {
        Control::Text { get, set, .. } => {
            if get(&s.cfg.borrow()) != text {
                let set = *set;
                commit(s, move |c| set(c, &text));
            }
        }
        Control::Hotkey { get, set } => match crate::field::check_hotkey(&text) {
            Ok(good) => {
                model::set_hotkey_error(None);
                if good.is_empty() {
                    // Empty: keep the shortcut that is set (the switch turns it off).
                    edit::set_text(ctl, &get(&s.cfg.borrow()));
                    super::window::sync(s);
                } else {
                    edit::set_text(ctl, &good);
                    let set = *set;
                    commit(s, move |c| set(c, &good));
                }
            }
            Err(key) => {
                model::set_hotkey_error(Some(key));
                super::window::sync(s);
            }
        },
        _ => {}
    }
}

fn on_slider(s: &Rc<Studio>, ctl: HWND) {
    if s.syncing.get() {
        return;
    }
    let found = {
        let ui = s.ui.borrow();
        ui.rows.iter().find(|r| r.control.is_some_and(|i| ui.ctls[i].hwnd == ctl)).map(|r| (r.group, r.row)).zip(ui.page.clone())
    };
    let Some(((g, r), page)) = found else { return };
    if let Control::Number { spec, get, set } = &page.groups[g].rows[r].control {
        let pos = send(ctl, TBM_GETPOS, 0, 0).0 as i32;
        if spec.pos_of(get(&s.cfg.borrow())) == pos {
            return;
        }
        let (spec, set) = (*spec, *set);
        commit(s, move |c| set(c, spec.value_at(pos)));
    }
}

/// A click at pane client point `(x, y)`: when it is on the label of an enabled switch
/// row, focus the switch and flip it (a native `BM_CLICK`, so `BN_CLICKED` follows).
fn label_click(s: &Studio, x: i32, y: i32) {
    let switch = {
        let Ok(ui) = s.ui.try_borrow() else { return };
        let (cx, cy) = (x, y + ui.scroll);
        let Some(page) = ui.page.as_ref() else { return };
        ui.rows
            .iter()
            .find(|r| {
                matches!(page.groups[r.group].rows[r.row].control, Control::Toggle { .. } | Control::ActionToggle { .. })
                    && r.label.get().contains(cx, cy)
            })
            .and_then(|r| r.control)
            .map(|i| ui.ctls[i].hwnd)
    };
    let Some(h) = switch else { return };
    if unsafe { IsWindowEnabled_(h) } {
        unsafe {
            let _ = SetFocus(Some(h));
        }
        send(h, BM_CLICK, 0, 0);
    }
}

/// Whether a button notification `code` opens the GitHub link: a click only. A button also
/// reports gaining / losing focus, repainting and highlighting to its parent; tabbing onto
/// the link must not launch a browser.
fn opens_link(code: u32) -> bool {
    code == BN_CLICKED
}

fn on_hero_button(s: &Rc<Studio>, ctl: HWND) {
    let is_github = s.ui.borrow().hero.as_ref().is_some_and(|h| s.ui.borrow().ctls[h.button].hwnd == ctl);
    if is_github {
        let url = wide(GITHUB_URL);
        unsafe {
            ShellExecuteW(None, w!("open"), PCWSTR(url.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
        }
    }
}

/// Apply `f` through the host immediately, then refresh every control.
fn commit(s: &Rc<Studio>, f: impl FnOnce(&mut dyn_settings::config::Config) + 'static) {
    let host = s.host.borrow().clone();
    (host.update)(Box::new(f));
    super::window::sync(s);
}

// ------------------------------------------------------------------ painting

fn paint_scene(s: &Studio, hdc: HDC, clip: &RECT) {
    unsafe {
        FillRect(hdc, clip, s.brushes.pane);
    }
    let Ok(ui) = s.ui.try_borrow() else { return };
    let dpi = s.dpi.get();
    let Some(g) = Gfx::new(hdc) else { return };
    let scroll = ui.scroll;
    let q = |v: i32| scale(v, dpi) as f32;
    let radius = q(8);
    let card_fill = argb(255, 0x2B, 0x2B, 0x2B);
    let border = argb(255, 0x3A, 0x3A, 0x3A);
    for card in &ui.cards {
        let r = card.offset(0, -scroll);
        if r.bottom() < clip.top || r.y > clip.bottom {
            continue;
        }
        g.fill_round_rect(r.x as f32, r.y as f32, r.w as f32, r.h as f32, radius, card_fill);
        g.stroke_round_rect(r.x as f32, r.y as f32, r.w as f32, r.h as f32, radius, 1.0, border);
    }
    for sep in &ui.seps {
        let r = sep.offset(0, -scroll);
        if r.bottom() < clip.top || r.y > clip.bottom {
            continue;
        }
        g.fill_rect((r.x + 1) as f32, r.y as f32, (r.w - 2) as f32, r.h as f32, border);
    }
    let visible = |r: RectI| r.bottom() > clip.top && r.y < clip.bottom && r.right() > clip.left && r.x < clip.right;

    // The search hit's ring, in the accent, just inside the row's edges (the row's
    // labels and controls sit further in).
    if let Some((i, step)) = ui.flash {
        if let (Some(row), Some(&(alpha, _))) = (ui.rows.get(i), FLASH_STEPS.get(step)) {
            let r = row.rect.get().offset(0, -scroll);
            if visible(r) {
                let a = super::util::accent();
                let color = (u32::from(alpha) << 24) | (a & 0x00FF_FFFF);
                let inset = q(2);
                g.stroke_round_rect(r.x as f32 + inset, r.y as f32 + inset, r.w as f32 - 2.0 * inset, r.h as f32 - 2.0 * inset, q(6), q(2), color);
            }
        }
    }
    // Text boxes (Windows 11 style): a hairline box, the bottom edge brighter;
    // the focused one gets the accent underline.
    let focus = unsafe { GetFocus() };
    for &(f, field) in &ui.fields {
        let r = f.offset(0, -scroll);
        if !visible(r) {
            continue;
        }
        let enabled = unsafe { IsWindowEnabled(field) }.as_bool();
        let (x, y, w, h) = (r.x as f32, r.y as f32, r.w as f32, r.h as f32);
        g.fill_round_rect(x, y, w, h, q(4), card_fill);
        g.stroke_round_rect(x + 0.5, y + 0.5, w - 1.0, h - 1.0, q(4), 1.0, if enabled { argb(255, 0x48, 0x48, 0x48) } else { border });
        if focus == field {
            g.fill_rect(x + q(1), y + h - q(2), w - 2.0 * q(1), q(2), argb(255, 0x60, 0xCD, 0xFF));
        } else if enabled {
            g.fill_rect(x + q(2), y + h - 1.0, w - 2.0 * q(2), 1.0, argb(255, 0x8A, 0x8A, 0x8A));
        }
    }
    if let Some(rc) = ui.preview.map(|r| r.offset(0, -scroll)).filter(|r| visible(*r)) {
        let cfg = s.cfg.borrow();
        super::preview::draw(&g, hdc, &s.fonts.borrow(), &cfg, rc, dpi);
    }
    if let Some(rc) = ui.hero_icon.map(|r| r.offset(0, -scroll)).filter(|r| visible(*r)) {
        super::preview::draw_icon(&g, rc, dpi);
    }
}

fn on_paint(s: &Studio, hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let rc = ps.rcPaint;
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        if w > 0 && h > 0 {
            let mem = CreateCompatibleDC(Some(hdc));
            let bmp = CreateCompatibleBitmap(hdc, w, h);
            let old = SelectObject(mem, bmp.into());
            let _ = SetViewportOrgEx(mem, -rc.left, -rc.top, None);
            paint_scene(s, mem, &rc);
            let _ = SetViewportOrgEx(mem, 0, 0, None);
            let _ = BitBlt(hdc, rc.left, rc.top, w, h, Some(mem), 0, 0, SRCCOPY);
            SelectObject(mem, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(mem);
        }
        let _ = EndPaint(hwnd, &ps);
    }
}

fn text_colors(s: &Studio, ctl: HWND) -> Option<(windows::Win32::Foundation::COLORREF, bool)> {
    let ui = s.ui.try_borrow().ok()?;
    let c = ui.ctls.iter().find(|c| c.hwnd == ctl)?;
    let enabled = c.enabled.get();
    let color = match c.kind {
        CtlKind::Header | CtlKind::HeroName | CtlKind::Heading => pal::TEXT,
        CtlKind::Subtitle | CtlKind::HeroLine | CtlKind::Desc => pal::TEXT_SECONDARY,
        CtlKind::Icon => {
            let a = crate::switch::accent_fill(super::util::accent());
            super::util::rgb((a >> 16) as u8, (a >> 8) as u8, a as u8)
        }
        CtlKind::Title => {
            if enabled {
                pal::TEXT
            } else {
                pal::TEXT_DISABLED
            }
        }
        CtlKind::Value => {
            if enabled {
                pal::TEXT_SECONDARY
            } else {
                pal::TEXT_DISABLED
            }
        }
        _ => pal::TEXT,
    };
    Some((color, c.kind.on_card()))
}

// ------------------------------------------------------------------ window procedure

pub unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let Some(s) = super::studio() else {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    match msg {
        WM_SIZE => {
            layout(&s);
            LRESULT(0)
        }
        WM_ERASEBKGND => {
            let hdc = HDC(wparam.0 as *mut c_void);
            // Our own erase: WM_PAINT repaints everything. A child asking for its
            // parent's background (themed controls) gets the scene.
            if unsafe { WindowFromDC(hdc) } == hwnd {
                return LRESULT(1);
            }
            let mut clip = RECT::default();
            unsafe {
                GetClipBox(hdc, &mut clip);
            }
            paint_scene(&s, hdc, &clip);
            LRESULT(1)
        }
        WM_PAINT => {
            on_paint(&s, hwnd);
            LRESULT(0)
        }
        WM_VSCROLL => {
            let mut si = SCROLLINFO { cbSize: std::mem::size_of::<SCROLLINFO>() as u32, fMask: SIF_ALL, ..Default::default() };
            unsafe {
                let _ = GetScrollInfo(hwnd, SB_VERT, &mut si);
            }
            let line = p(&s, 40);
            let page = si.nPage as i32 - line;
            let cur = s.ui.borrow().scroll;
            let target = match SCROLLBAR_COMMAND((wparam.0 & 0xFFFF) as i32) {
                SB_LINEUP => cur - line,
                SB_LINEDOWN => cur + line,
                SB_PAGEUP => cur - page,
                SB_PAGEDOWN => cur + page,
                SB_THUMBTRACK | SB_THUMBPOSITION => si.nTrackPos,
                SB_TOP => 0,
                SB_BOTTOM => i32::MAX / 2,
                _ => cur,
            };
            scroll_to(&s, target);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let step = p(&s, 64) * delta / 120;
            scroll_by(&s, -step);
            LRESULT(0)
        }
        WM_COMMAND => {
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let ctl = HWND(lparam.0 as *mut c_void);
            if ctl.0.is_null() {
                return LRESULT(0);
            }
            if opens_link(code) {
                on_hero_button(&s, ctl);
            }
            if code == EN_SETFOCUS || code == EN_KILLFOCUS {
                // The box's underline follows the focus.
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            on_command(&s, ctl, code);
            LRESULT(0)
        }
        WM_HSCROLL => {
            on_slider(&s, HWND(lparam.0 as *mut c_void));
            LRESULT(0)
        }
        WM_DRAWITEM => {
            let dis = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
            draw_dots(&s, dis);
            LRESULT(1)
        }
        WM_TIMER if wparam.0 == FLASH_TIMER => {
            flash_step(&s);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            unsafe {
                let _ = SetFocus(Some(hwnd));
            }
            let (x, y) = (lparam.0 as u16 as i16 as i32, (lparam.0 >> 16) as u16 as i16 as i32);
            // A click in a text box's padding focuses its field.
            let field = s.ui.try_borrow().ok().and_then(|ui| ui.fields.iter().find(|(f, _)| f.contains(x, y + ui.scroll)).map(|f| f.1));
            if let Some(f) = field {
                unsafe {
                    let _ = SetFocus(Some(f));
                }
                return LRESULT(0);
            }
            // Label statics are click-through, so a click on a switch row's label lands here.
            label_click(&s, x, y);
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLORLISTBOX | WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let ctl = HWND(lparam.0 as *mut c_void);
            let (color, on_card) = text_colors(&s, ctl).unwrap_or((pal::TEXT, true));
            unsafe {
                SetTextColor(hdc, color);
                SetBkColor(hdc, if on_card { pal::CARD } else { pal::PANE_BG });
                SetBkMode(hdc, OPAQUE);
            }
            LRESULT(if on_card { s.brushes.card.0 } else { s.brushes.pane.0 } as isize)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Bring row `(group, row)` into view and ring it for a moment (a search hit).
pub fn flash_row(s: &Studio, key: (usize, usize)) {
    let pane = s.pane.get();
    let Some((i, rect)) = ({
        let ui = s.ui.borrow();
        ui.rows.iter().position(|r| (r.group, r.row) == key).map(|i| (i, ui.rows[i].rect.get()))
    }) else {
        return;
    };
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(pane, &mut client);
    }
    let scroll = s.ui.borrow().scroll;
    let margin = p(s, 24);
    if rect.y - scroll < margin || rect.bottom() - scroll > client.bottom - margin {
        // A third of the way down: the row's card heading stays in sight.
        scroll_to(s, rect.y - client.bottom / 3);
    }
    let old = s.ui.borrow_mut().flash.replace((i, 0));
    invalidate_flash(s, old);
    invalidate_flash(s, Some((i, 0)));
    unsafe {
        SetTimer(Some(pane), FLASH_TIMER, FLASH_STEPS[0].1, None);
    }
}

/// The ring's next step (fainter), or gone after the last.
fn flash_step(s: &Studio) {
    let pane = s.pane.get();
    let cur = s.ui.borrow().flash;
    let next = cur.map(|(i, step)| (i, step + 1)).filter(|(_, step)| *step < FLASH_STEPS.len());
    s.ui.borrow_mut().flash = next;
    invalidate_flash(s, cur);
    unsafe {
        match next {
            Some((_, step)) => {
                SetTimer(Some(pane), FLASH_TIMER, FLASH_STEPS[step].1, None);
            }
            None => {
                let _ = KillTimer(Some(pane), FLASH_TIMER);
            }
        }
    }
}

/// Repaint the ring's row (its card background and edges; the row's controls stay).
fn invalidate_flash(s: &Studio, flash: Option<(usize, usize)>) {
    let Some((i, _)) = flash else { return };
    let ui = s.ui.borrow();
    let Some(row) = ui.rows.get(i) else { return };
    let r = row.rect.get().offset(0, -ui.scroll).to_rect();
    unsafe {
        let _ = InvalidateRect(Some(s.pane.get()), Some(&r), true);
    }
}

/// The setup's step dots (their static's `WM_DRAWITEM`): this step in the accent,
/// the others grey, on the card.
fn draw_dots(s: &Studio, dis: &DRAWITEMSTRUCT) {
    let Some((step, n)) = s.ui.try_borrow().ok().and_then(|ui| {
        let f = ui.footer.as_ref()?;
        let p = ui.page.as_ref()?.footer.as_ref()?;
        (ui.ctls[f.dots].hwnd == dis.hwndItem).then_some((p.step, p.steps))
    }) else {
        return;
    };
    let rc = dis.rcItem;
    unsafe {
        FillRect(dis.hDC, &rc, s.brushes.card);
    }
    let Some(g) = Gfx::new(dis.hDC) else { return };
    let (w, d) = ((rc.right - rc.left) as f32, (rc.bottom - rc.top) as f32);
    let gap = if n > 1 { (w - n as f32 * d) / (n - 1) as f32 } else { 0.0 };
    let accent = 0xFF00_0000 | crate::switch::accent_fill(super::util::accent());
    for i in 0..n {
        let x = rc.left as f32 + i as f32 * (d + gap);
        g.fill_ellipse(x, rc.top as f32, d, d, if i == step { accent } else { argb(255, 0x5A, 0x5A, 0x5A) });
    }
}

/// Put the keyboard on the setup's Continue (its primary button). `false`: no such page.
pub fn focus_primary(s: &Studio) -> bool {
    let next = {
        let ui = s.ui.borrow();
        ui.footer.as_ref().map(|f| ui.ctls[f.next].hwnd)
    };
    match next {
        Some(h) => {
            unsafe {
                let _ = SetFocus(Some(h));
            }
            true
        }
        None => false,
    }
}

/// Focus the control for `(group, row)`, if it exists.
pub fn focus_row(s: &Studio, key: (usize, usize)) {
    let target = {
        let ui = s.ui.borrow();
        ui.rows.iter().find(|r| (r.group, r.row) == key).and_then(|r| r.control).map(|i| ui.ctls[i].hwnd)
    };
    if let Some(h) = target {
        unsafe {
            let _ = SetFocus(Some(h));
        }
    }
}

/// `(group, row)` of the control holding focus.
pub fn focused_row(s: &Studio) -> Option<(usize, usize)> {
    let f = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() };
    let ui = s.ui.borrow();
    ui.rows.iter().find(|r| r.control.is_some_and(|i| ui.ctls[i].hwnd == f)).map(|r| (r.group, r.row))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_line_sits_in_the_middle_of_its_box() {
        let f = field_inner(RectI::new(100, 40, 220, 32), 20, 10);
        assert_eq!((f.x, f.y, f.w, f.h), (110, 46, 200, 20));
    }

    #[test]
    fn only_a_click_opens_the_link() {
        assert!(opens_link(BN_CLICKED));
        // What the button also tells its parent, e.g. when Tab lands on it.
        for code in [BN_PAINT, BN_HILITE, BN_UNHILITE, BN_DISABLE, BN_DOUBLECLICKED, BN_SETFOCUS, BN_KILLFOCUS] {
            assert!(!opens_link(code), "notification {code} must not open the browser");
        }
    }
}

