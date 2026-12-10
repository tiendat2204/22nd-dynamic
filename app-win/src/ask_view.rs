//! An AI agent's permission request in the activity presentation: the ask
//! card (`dyn_style::agent`) — the tool's mark (or glyph) on a tile, "Claude ·
//! Bash — proj" over the command / file in a code block, the Always Allow
//! footnote, and [Always Allow] … [Deny] [Allow] (Allow on the system
//! accent). No button is the default; Esc (with the island's keyboard)
//! passes to the terminal.
//!
//! A child of [`crate::island`], like the banner view.

use super::*;
use crate::island::AgentAskView;
use crate::render::Weight;
use dyn_style::agent::{self as tok, AskButton};

const TITLE_TEXT: TextStyle = TextStyle::text(13.0, Weight::Semibold, Label::Primary.alpha() as f32);
/// The command: monospaced, one row per line (pre-wrapped by `dyn_style::agent::rows`).
const COMMAND_TEXT: TextStyle = {
    let mut s = TextStyle::text(tok::COMMAND_PT, Weight::Regular, Label::Secondary.alpha() as f32);
    s.face = crate::render::Face::Mono;
    s.lines = tok::MAX_ROWS as u8;
    s
};
/// The footnote: smaller, tertiary, up to two lines (the rule is never cut).
const CAPTION_TEXT: TextStyle = {
    let mut s = TextStyle::text(tok::FOOTNOTE_PT, Weight::Regular, Label::Tertiary.alpha() as f32);
    s.lines = 2;
    s
};
/// Button labels by `dyn_style::agent::ButtonStyle`: white semibold on the
/// accent (Allow), primary (Deny), secondary at the leading edge (Always Allow).
const ALLOW_TEXT: TextStyle = TextStyle::text(tok::BUTTON_PT, Weight::Semibold, 1.0).align(HAlign::Center);
const DENY_TEXT: TextStyle = TextStyle::text(tok::BUTTON_PT, Weight::Medium, Label::Primary.alpha() as f32).align(HAlign::Center);
const ALWAYS_TEXT: TextStyle = TextStyle::text(tok::BUTTON_PT, Weight::Medium, Label::Secondary.alpha() as f32);
/// Deny's fill: white at the quaternary alpha; Always Allow has none.
const BUTTON_FILL: f32 = Label::Quaternary.alpha() as f32;
/// Tile fill: the attention blue at this alpha.
const TILE_ALPHA: f32 = 0.18;

struct Button {
    pill: SpriteVisual,
    clip: CompositionRoundedRectangleGeometry,
    label: TextSurface,
}

pub(super) struct AskView {
    root: ContainerVisual,
    tile: SpriteVisual,
    tile_clip: CompositionRoundedRectangleGeometry,
    glyph: TextSurface,
    title: TextSurface,
    code: SpriteVisual,
    code_clip: CompositionRoundedRectangleGeometry,
    detail: TextSurface,
    caption_icon: TextSurface,
    caption: TextSurface,
    /// Allow's fill: the system accent, re-read on every render.
    allow_brush: CompositionColorBrush,
    allow: Button,
    deny: Button,
    always: Button,
}

impl AskView {
    /// Built hidden inside the activity root.
    pub(super) fn build(r: &Renderer, parent: &ContainerVisual) -> Result<AskView> {
        let c = r.compositor();
        let root = container(c, parent)?;
        root.SetIsVisible(false)?;
        let (rb, gb, bb) = dyn_style::status::ATTENTION_BLUE;
        let (tile, _) = solid(c, &root, (rb as f32, gb as f32, bb as f32, TILE_ALPHA))?;
        let tile_clip = round_clip(c, &tile, (tok::TILE, tok::TILE), tok::TILE / 2.0)?;
        let text = |style: TextStyle| -> Result<TextSurface> {
            let t = TextSurface::new(r, style)?;
            add(&root, t.visual())?;
            Ok(t)
        };
        let glyph = text(TextStyle::icon(tok::GLYPH_PT, label(Label::Primary)))?;
        let title = text(TITLE_TEXT)?;
        // The command block: a subtle inset fill behind the rows.
        let (code, _) = solid(c, &root, (1.0, 1.0, 1.0, tok::CODE_FILL as f32))?;
        let code_clip = round_clip(c, &code, (tok::WIDTH, tok::ROW_H), tok::CODE_RADIUS)?;
        let detail = text(COMMAND_TEXT)?;
        let caption_icon = text(TextStyle::icon(tok::FOOTNOTE_SYMBOL_PT, label(Label::Tertiary)))?;
        let caption = text(CAPTION_TEXT)?;
        let button = |fill: Rgba, style: TextStyle| -> Result<(Button, CompositionColorBrush)> {
            let (pill, brush) = solid(c, &root, fill)?;
            let clip = round_clip(c, &pill, (tok::BUTTON_W, tok::BUTTON_H), tok::BUTTON_H / 2.0)?;
            let label = text(style)?;
            Ok((Button { pill, clip, label }, brush))
        };
        let (allow, allow_brush) = button(accent_fill(), ALLOW_TEXT)?;
        let (deny, _) = button((1.0, 1.0, 1.0, BUTTON_FILL), DENY_TEXT)?;
        let (always, _) = button((0.0, 0.0, 0.0, 0.0), ALWAYS_TEXT)?;
        Ok(AskView { root, tile, tile_clip, glyph, title, code, code_clip, detail, caption_icon, caption, allow_brush, allow, deny, always })
    }

    pub(super) fn set_visible(&self, on: bool) -> Result<()> {
        self.root.SetIsVisible(on)
    }

    /// Place the parts and draw `q` in `lang`. Returns whether every row fits
    /// its width as drawn (else Allow / Always are hidden: not every
    /// character would show).
    pub(super) fn render(&self, rd: &Renderer, q: &AgentAskView, lang: dyn_settings::Language) -> Result<bool> {
        let r = q.rects(lang);
        let mut fits = true;
        for row in &q.rows {
            fits &= rd.measure(row, &COMMAND_TEXT)? <= r.detail.w + 0.5;
        }
        self.tile.SetOffset(Vector3 { X: r.tile.x, Y: r.tile.y, Z: 0.0 })?;
        self.tile.SetSize(Vector2 { X: r.tile.w, Y: r.tile.h })?;
        set_round(&self.tile_clip, (r.tile.w, r.tile.h), r.tile_radius.min(r.tile.w / 2.0))?;
        self.glyph.set_frame(r.tile)?;
        self.glyph.set_text(&glyph_str(&q.icon))?;
        self.title.set_frame(r.title)?;
        self.title.set_text(&q.title)?;
        // The whole command, row by row (never one cut line), on its block.
        self.code.SetOffset(Vector3 { X: r.code.x, Y: r.code.y, Z: 0.0 })?;
        self.code.SetSize(Vector2 { X: r.code.w, Y: r.code.h })?;
        set_round(&self.code_clip, (r.code.w, r.code.h), tok::CODE_RADIUS)?;
        self.detail.set_frame(r.detail)?;
        self.detail.set_text(&q.rows.join("\n"))?;
        // What "Always Allow" saves, spelled out.
        match (r.caption.filter(|_| fits), r.caption_icon, q.always_rule.as_deref()) {
            (Some(c), Some(i), Some(rule)) => {
                self.caption.set_frame(c)?;
                self.caption.set_text(&tok::footnote(lang, rule))?;
                // The symbol sits on the first line.
                self.caption_icon.set_frame(Rect::new(i.x, i.y, i.w, tok::FOOTNOTE_H))?;
                self.caption_icon.set_text(&glyph_str(tok::FOOTNOTE_SYMBOL))?;
            }
            _ => {
                self.caption.set_text("")?;
                self.caption_icon.set_text("")?;
            }
        }
        self.allow_brush.SetColor(color(accent_fill()))?;
        let place = |b: &Button, rect: Option<Rect>, key: &'static str| -> Result<()> {
            let on = rect.is_some();
            b.pill.SetIsVisible(on)?;
            b.label.visual().SetIsVisible(on)?;
            if let Some(rect) = rect {
                b.pill.SetOffset(Vector3 { X: rect.x, Y: rect.y, Z: 0.0 })?;
                b.pill.SetSize(Vector2 { X: rect.w, Y: rect.h })?;
                set_round(&b.clip, (rect.w, rect.h), rect.h / 2.0)?;
                b.label.set_frame(rect)?;
                b.label.set_text(dyn_settings::i18n::t_in(lang, key))?;
            }
            Ok(())
        };
        place(&self.allow, r.allow.filter(|_| fits), AskButton::Allow.key())?;
        place(&self.deny, Some(r.deny), AskButton::Deny.key())?;
        place(&self.always, r.always.filter(|_| fits), AskButton::Always.key())?;
        Ok(fits)
    }

    /// What Narrator says: the request and the hint.
    pub(super) fn spoken(q: &AgentAskView, lang: dyn_settings::Language) -> String {
        let rule = q.always_rule.as_deref().map(|r| format!(" {}.", tok::footnote(lang, r))).unwrap_or_default();
        format!("{}, {}.{rule} {}", q.title, q.rows.join(" "), dyn_settings::i18n::t_in(lang, tok::HINT_KEY))
    }
}

/// Allow's fill: the system accent (`UISettings`), darkened if needed so
/// white text reads (`dyn_style::agent::on_accent`).
pub(super) fn accent_fill() -> Rgba {
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    let accent = UISettings::new()
        .and_then(|s| s.GetColorValue(UIColorType::Accent))
        .map(|c| (f64::from(c.R) / 255.0, f64::from(c.G) / 255.0, f64::from(c.B) / 255.0))
        .unwrap_or(tok::DEFAULT_ACCENT);
    let (r, g, b) = tok::on_accent(accent);
    (r as f32, g as f32, b as f32, 1.0)
}
