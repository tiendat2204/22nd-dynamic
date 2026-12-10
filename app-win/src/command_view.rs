//! The compact command card in the activity presentation (the macOS alert
//! card's command look, `dyn_style::dev::command_rects`):
//!
//! ```text
//! (✓)  cargo build                 3m 34s
//!      Finished · api                   ↗
//! ```
//!
//! The leading status glyph (or the tool's logo with the status as a badge
//! on its corner), the command in the monospaced face, the duration in
//! tabular digits, the state and place below (or the program's output in
//! mono), the jump hint, and the running card's thin progress bar.
//!
//! A child of [`crate::island`], like the ask view.

use super::*;
use crate::island::CommandLook;
use crate::render::{Face, Weight};
use dyn_style::dev::layout as tok;
use dyn_style::dev::CommandRects;

/// The program's name: the UI font, semibold (Rex: mono only for output).
const TITLE_TEXT: TextStyle = TextStyle::text(tok::TITLE_PT, Weight::Semibold, Label::Primary.alpha() as f32);
/// The tile's corner, × its side: one squircle-ish tile for every state
/// and every Dev row (Rex's tab tile), the status as a badge on its corner.
const TILE_RADIUS: f32 = 0.3;
/// The duration: tabular figures, right-aligned.
const TRAILING_TEXT: TextStyle = TextStyle::mono(tok::TRAILING_PT, Label::Secondary.alpha() as f32).align(HAlign::Right);
/// The state line (the alert card's subtitle) ...
const LINE_TEXT: TextStyle = token(TextRole::Artist).align(HAlign::Left);
/// ... or program output (monospaced, a little smaller).
const MONO_LINE_TEXT: TextStyle = {
    let mut s = TextStyle::text(tok::MONO_LINE_PT, Weight::Regular, Label::Secondary.alpha() as f32);
    s.face = Face::Mono;
    s
};

pub(super) struct CommandView {
    pub(super) root: ContainerVisual,
    disc: SpriteVisual,
    disc_brush: CompositionColorBrush,
    disc_clip: CompositionRoundedRectangleGeometry,
    /// Holds the glyph; the arrival bounce scales it about its centre.
    glyph_root: ContainerVisual,
    glyph: TextSurface,
    badge: SpriteVisual,
    badge_clip: CompositionRoundedRectangleGeometry,
    badge_glyph: TextSurface,
    title: TextSurface,
    trailing: TextSurface,
    line: TextSurface,
    mono_line: TextSurface,
    hint: TextSurface,
    bar: SpriteVisual,
    bar_clip: CompositionRoundedRectangleGeometry,
    fill: SpriteVisual,
    fill_clip: CompositionRoundedRectangleGeometry,
}

impl CommandView {
    /// Built hidden inside the activity root.
    pub(super) fn build(r: &Renderer, parent: &ContainerVisual) -> Result<CommandView> {
        let c = r.compositor();
        let root = container(c, parent)?;
        root.SetIsVisible(false)?;
        let (disc, disc_brush) = solid(c, &root, (1.0, 1.0, 1.0, 0.0))?;
        let disc_clip = round_clip(c, &disc, (tok::DISC, tok::DISC), tok::DISC / 2.0)?;
        let glyph_root = container(c, &root)?;
        for p in ["Scale.X", "Scale.Y"] {
            motion::rest(&glyph_root, p, 1.0)?;
        }
        let glyph = TextSurface::new(r, TextStyle::icon(tok::GLYPH_PT, label(Label::Primary)))?;
        add(&glyph_root, glyph.visual())?;
        let (sr, sg, sb) = dyn_style::logo::SURFACE;
        let (badge, _) = solid(c, &root, (sr as f32, sg as f32, sb as f32, 1.0))?;
        let b = dyn_style::logo::BADGE;
        let badge_clip = round_clip(c, &badge, (b, b), b / 2.0)?;
        let text = |style: TextStyle| -> Result<TextSurface> {
            let t = TextSurface::new(r, style)?;
            add(&root, t.visual())?;
            Ok(t)
        };
        let badge_glyph = text(TextStyle::icon(dyn_style::logo::BADGE_PT, label(Label::Primary)))?;
        let title = text(TITLE_TEXT)?;
        let trailing = text(TRAILING_TEXT)?;
        let line = text(LINE_TEXT)?;
        let mono_line = text(MONO_LINE_TEXT)?;
        let hint = text(TextStyle::icon(tok::HINT_PT, label(Label::Tertiary)))?;
        let (bar, _) = solid(c, &root, (1.0, 1.0, 1.0, tok::BAR_TRACK_ALPHA as f32))?;
        let bar_clip = round_clip(c, &bar, (1.0, tok::BAR_H), tok::BAR_H / 2.0)?;
        let (fill, _) = solid(c, &root, (1.0, 1.0, 1.0, tok::BAR_FILL_ALPHA as f32))?;
        let fill_clip = round_clip(c, &fill, (1.0, tok::BAR_H), tok::BAR_H / 2.0)?;
        Ok(CommandView {
            root,
            disc,
            disc_brush,
            disc_clip,
            glyph_root,
            glyph,
            badge,
            badge_clip,
            badge_glyph,
            title,
            trailing,
            line,
            mono_line,
            hint,
            bar,
            bar_clip,
            fill,
            fill_clip,
        })
    }

    /// The card's layout for its texts, measured in the card's own fonts.
    pub(super) fn measure(r: &Renderer, title: &str, look: &CommandLook) -> Result<CommandRects> {
        let width = |s: &str, style: &TextStyle| -> Result<f32> { if s.is_empty() { Ok(0.0) } else { Ok(fit_width(r.measure(s, style)?)) } };
        let title_w = width(title, &TITLE_TEXT)?;
        let trailing_w = width(&look.trailing, &TRAILING_TEXT)?;
        if look.live {
            return Ok(dyn_style::dev::live_rects(title_w, trailing_w, look.hint, look.progress.is_some()));
        }
        let line_w = width(&look.line, if look.mono_line { &MONO_LINE_TEXT } else { &LINE_TEXT })?;
        Ok(dyn_style::dev::command_rects(title_w, trailing_w, line_w, look.hint))
    }

    /// Fill the card: `icon` the status glyph, `tint` its colour, `title` the command.
    pub(super) fn show(&self, r: &CommandRects, icon: &str, tint: Rgba, title: &str, look: &CommandLook) -> Result<()> {
        let logo = look.logo.as_deref().filter(|l| dyn_style::logo::Logo::from_token(l).is_some());
        // One tile in every state: the neutral tile with the tool's logo (or
        // the terminal glyph), the status as a badge on its corner.
        let status = dyn_style::status::Status::ALL.into_iter().find(|s| s.symbol() == icon).filter(|s| *s != dyn_style::status::Status::Working);
        self.disc_brush.SetColor(color(label(Label::Quaternary)))?;
        frame_rect(&self.disc, r.disc)?;
        set_round(&self.disc_clip, (r.disc.w, r.disc.h), r.disc.w * TILE_RADIUS)?;
        let pt = if logo.is_some() { dyn_style::logo::LOGO_PT } else { tok::GLYPH_PT };
        if self.glyph.style().size != pt {
            self.glyph.set_style(TextStyle::icon(pt, label(Label::Primary)))?;
        }
        // Without a logo the tile shows the program's glyph; a status-only
        // glyph (no program known) keeps its own tint in the tile.
        let program = if status.is_some() { dyn_style::dev::FINISHED_ICON } else { icon };
        self.glyph.set_text(&glyph_str(logo.unwrap_or(program)))?;
        self.glyph.set_color(if status.is_some() || logo.is_some() { label(Label::Primary) } else { tint })?;
        self.glyph.set_frame(r.disc)?;
        self.glyph_root.SetCenterPoint(Vector3 { X: r.disc.x + r.disc.w / 2.0, Y: r.disc.y + r.disc.h / 2.0, Z: 0.0 })?;
        // The status as a badge on the tile's corner.
        let badged = status.is_some();
        self.badge.SetIsVisible(badged)?;
        self.badge_glyph.visual().SetIsVisible(badged)?;
        if badged {
            let b = dyn_style::logo::badge_rect(r.disc);
            frame_rect(&self.badge, b)?;
            set_round(&self.badge_clip, (b.w, b.h), b.w / 2.0)?;
            self.badge_glyph.set_text(&glyph_str(icon))?;
            self.badge_glyph.set_color(tint)?;
            self.badge_glyph.set_frame(b)?;
        }
        self.title.set_text(title)?;
        self.title.set_frame(r.title)?;
        self.trailing.set_text(&look.trailing)?;
        self.trailing.set_frame(r.trailing)?;
        // Program output replaces the state line.
        let (shown, hidden) = if look.mono_line { (&self.mono_line, &self.line) } else { (&self.line, &self.mono_line) };
        shown.set_text(&look.line)?;
        shown.set_frame(r.line)?;
        shown.visual().SetIsVisible(true)?;
        hidden.visual().SetIsVisible(false)?;
        self.hint.visual().SetIsVisible(r.hint.is_some())?;
        if let Some(h) = r.hint {
            let icon = if look.open_hint { dyn_style::dev::OPEN_HINT_ICON } else { dyn_style::dev::FOCUS_HINT_ICON };
            self.hint.set_text(&glyph_str(icon))?;
            self.hint.set_frame(h)?;
        }
        let bar = r.bar.zip(look.progress);
        self.bar.SetIsVisible(bar.is_some())?;
        self.fill.SetIsVisible(bar.is_some())?;
        if let Some((b, p)) = bar {
            frame_rect(&self.bar, b)?;
            set_round(&self.bar_clip, (b.w, b.h), b.h / 2.0)?;
            let w = (b.w * p.clamp(0.0, 1.0)).max(b.h);
            frame_rect(&self.fill, Rect::new(b.x, b.y, w, b.h))?;
            set_round(&self.fill_clip, (w, b.h), b.h / 2.0)?;
        }
        Ok(())
    }

    /// The arrival effect on the glyph (`springs.pop` bounce), after the
    /// content's in-delay unless the card is on screen already.
    pub(super) fn bounce(&self, c: &Compositor, springs: &Springs, on_screen: bool) -> Result<()> {
        if !SymbolEffect::Bounce.allowed(springs) {
            return Ok(());
        }
        let delay = if on_screen { 0.0 } else { timing::CONTENT.in_delay };
        let t = SymbolEffect::Bounce.timing();
        for p in ["Scale.X", "Scale.Y"] {
            motion::spring_from(c, &self.glyph_root, p, t.scale as f32, 0.0, 1.0, springs.pop, delay)?;
        }
        Ok(())
    }

    /// What Narrator reads for the card.
    pub(super) fn spoken(title: &str, look: &CommandLook) -> String {
        [title, look.line.as_str(), look.trailing.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(", ")
    }
}

/// Place a sprite at `r` (card coordinates, top-left).
fn frame_rect(v: &SpriteVisual, r: Rect) -> Result<()> {
    v.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0.0 })?;
    v.SetSize(Vector2 { X: r.w, Y: r.h })
}
