//! An AI agent's permission request in the activity presentation: the ask
//! card (`dyn_style::agent`) — the tool's mark (or glyph) on a tile, "Claude ·
//! Bash" over the command / file, and Always Allow / Deny / Allow. No button
//! is the default; Esc (with the island's keyboard) passes to the terminal.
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
const CAPTION_TEXT: TextStyle = TextStyle::text(11.0, Weight::Medium, Label::Tertiary.alpha() as f32);
const BUTTON_TEXT: TextStyle = TextStyle::text(tok::BUTTON_PT, Weight::Semibold, Label::Primary.alpha() as f32).align(HAlign::Center);
/// Button fills: white at this alpha; Allow in attention blue.
const BUTTON_FILL: f32 = 0.14;
const ALLOW_FILL: f32 = 0.32;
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
    detail: TextSurface,
    caption: TextSurface,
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
        let detail = text(COMMAND_TEXT)?;
        let caption = text(CAPTION_TEXT)?;
        let button = |fill: Rgba| -> Result<Button> {
            let (pill, _) = solid(c, &root, fill)?;
            let clip = round_clip(c, &pill, (tok::BUTTON_W, tok::BUTTON_H), tok::BUTTON_H / 2.0)?;
            let label = text(BUTTON_TEXT)?;
            Ok(Button { pill, clip, label })
        };
        let allow = button((rb as f32, gb as f32, bb as f32, ALLOW_FILL))?;
        let deny = button((1.0, 1.0, 1.0, BUTTON_FILL))?;
        let always = button((1.0, 1.0, 1.0, BUTTON_FILL))?;
        Ok(AskView { root, tile, tile_clip, glyph, title, detail, caption, allow, deny, always })
    }

    pub(super) fn set_visible(&self, on: bool) -> Result<()> {
        self.root.SetIsVisible(on)
    }

    /// Place the parts and draw `q` in `lang`. Returns whether every row fits
    /// its width as drawn (else Allow / Always are hidden: not every
    /// character would show).
    pub(super) fn render(&self, rd: &Renderer, q: &AgentAskView, lang: dyn_settings::Language) -> Result<bool> {
        let r = q.rects();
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
        // The whole command, row by row (never one cut line).
        self.detail.set_frame(r.detail)?;
        self.detail.set_text(&q.rows.join("\n"))?;
        // What "Always Allow" saves, spelled out.
        match (r.caption.filter(|_| fits), q.always_rule.as_deref()) {
            (Some(c), Some(rule)) => {
                self.caption.set_frame(c)?;
                self.caption.set_text(&dyn_settings::i18n::t_in(lang, tok::ALWAYS_RULE_KEY).replace("{n}", rule))?;
            }
            _ => self.caption.set_text("")?,
        }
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
        let rule = q.always_rule.as_deref().map(|r| format!(" {}.", dyn_settings::i18n::t_in(lang, tok::ALWAYS_RULE_KEY).replace("{n}", r))).unwrap_or_default();
        format!("{}, {}.{rule} {}", q.title, q.rows.join(" "), dyn_settings::i18n::t_in(lang, tok::HINT_KEY))
    }
}
