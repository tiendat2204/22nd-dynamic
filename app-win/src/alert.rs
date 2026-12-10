//! The alert card (`dyn_style::alert`): a round tile with the glyph (it
//! carries the symbol effects), a title over a subtitle, and the trailing
//! slot — a level ("80%", "65 W"), the time a developer / agent card came,
//! or, on a Rex status card once Rex takes client actions, Later over Mute.
//!
//! A child of [`crate::island`], like the banner view: it builds from the
//! island's visual helpers, and the island hooks it in at its build, layout
//! and activity render points ([`Island::alert_action_at`] for the buttons).

use super::*;
use dyn_rex::action::DevAction;
use dyn_style::alert as tok;

/// Title / subtitle of the alert card (`dyn_style::alert`).
const ALERT_TITLE: TextStyle = token(TextRole::Title).align(HAlign::Left);
const ALERT_SUBTITLE: TextStyle = token(TextRole::Artist).align(HAlign::Left);
/// The trailing value: tabular digits, right-aligned, secondary.
const ALERT_TRAILING: TextStyle = TextStyle::mono(15.0, Label::Secondary.alpha() as f32).align(HAlign::Right);
/// Later / Mute labels.
const ALERT_BUTTON: TextStyle = TextStyle::text(11.5, crate::render::Weight::Semibold, Label::Primary.alpha() as f32).align(HAlign::Center);
/// Tile fill: the glyph's tint at this alpha.
const ALERT_TILE_ALPHA: f32 = 0.18;
/// The buttons' capsule: white at this alpha over the glass (the banner's ×).
const BUTTON_FILL: f32 = 0.14;

/// The alert card's parts.
pub(super) struct AlertView {
    pub(super) root: ContainerVisual,
    tile_brush: CompositionColorBrush,
    /// Holds the glyph; Scale / rotation / opacity effects about its centre.
    glyph_root: ContainerVisual,
    glyph: TextSurface,
    title: TextSurface,
    subtitle: TextSurface,
    trailing: TextSurface,
    buttons: [(SpriteVisual, TextSurface); 2],
    /// The pulse (Working) is running.
    pulsing: Cell<bool>,
    /// The trailing slot's width now (0: none).
    slot_w: Cell<f32>,
    /// Later / Mute on the card now (the Rex card's actions).
    actions: RefCell<Option<(DevAction, Option<DevAction>)>>,
}

impl AlertView {
    pub(super) fn build(r: &Renderer, parent: &ContainerVisual) -> Result<AlertView> {
        let c = r.compositor();
        let root = container(c, parent)?;
        root.SetIsVisible(false)?;
        let rr = tok::rects();
        let (tile, tile_brush) = solid(c, &root, (1.0, 1.0, 1.0, ALERT_TILE_ALPHA))?;
        tile.SetOffset(Vector3 { X: rr.tile.x, Y: rr.tile.y, Z: 0.0 })?;
        tile.SetSize(Vector2 { X: rr.tile.w, Y: rr.tile.h })?;
        round_clip(c, &tile, (rr.tile.w, rr.tile.h), rr.tile_radius)?;
        let glyph_root = container(c, &root)?;
        glyph_root.SetCenterPoint(Vector3 { X: rr.tile.x + rr.tile.w / 2.0, Y: rr.tile.y + rr.tile.h / 2.0, Z: 0.0 })?;
        for p in ["Scale.X", "Scale.Y"] {
            motion::rest(&glyph_root, p, 1.0)?;
        }
        let glyph = TextSurface::new(r, TextStyle::icon(tok::GLYPH_PT, label(Label::Primary)))?;
        add(&glyph_root, glyph.visual())?;
        let text = |style: TextStyle| -> Result<TextSurface> {
            let t = TextSurface::new(r, style)?;
            add(&root, t.visual())?;
            Ok(t)
        };
        let title = text(ALERT_TITLE)?;
        let subtitle = text(ALERT_SUBTITLE)?;
        let trailing = text(ALERT_TRAILING)?;
        let button = |b: Rect| -> Result<(SpriteVisual, TextSurface)> {
            let (pill, _) = solid(c, &root, (1.0, 1.0, 1.0, BUTTON_FILL))?;
            pill.SetOffset(Vector3 { X: b.x, Y: b.y, Z: 0.0 })?;
            pill.SetSize(Vector2 { X: b.w, Y: b.h })?;
            round_clip(c, &pill, (b.w, b.h), b.h / 2.0)?;
            let l = text(ALERT_BUTTON)?;
            l.set_frame(Rect::new(b.x, b.y + (b.h - 15.0) / 2.0, b.w, 15.0))?;
            pill.SetIsVisible(false)?;
            l.visual().SetIsVisible(false)?;
            Ok((pill, l))
        };
        let [r0, r1] = tok::buttons();
        let (b0, b1) = (button(r0)?, button(r1)?);
        Ok(AlertView {
            root,
            tile_brush,
            glyph_root,
            glyph,
            title,
            subtitle,
            trailing,
            buttons: [b0, b1],
            pulsing: Cell::new(false),
            slot_w: Cell::new(0.0),
            actions: RefCell::new(None),
        })
    }

    /// Place the parts (the card's frame is the island's).
    pub(super) fn layout(&self) -> Result<()> {
        let rr = tok::rects_with(self.slot_w.get());
        self.glyph.set_frame(rr.tile)?;
        // One line: centred on the card; two: title over subtitle.
        let one = self.subtitle.text().is_empty();
        let title = if one { Rect::new(rr.title.x, (tok::SIZE.1 - rr.title.h) / 2.0, rr.title.w, rr.title.h) } else { rr.title };
        self.title.set_frame(title)?;
        self.subtitle.set_frame(rr.subtitle)?;
        let s = tok::slot(self.slot_w.get());
        self.trailing.set_frame(Rect::new(s.x - 8.0, s.y + (s.h - 20.0) / 2.0, s.w + 8.0, 20.0))
    }

    /// Draw `al` for the activity `id` (`icon` its glyph, `tint` its colour).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn show(
        &self,
        r: &Renderer,
        al: &polish::AlertContent,
        icon: &str,
        tint: Rgba,
        springs: &Springs,
        id: u64,
        lang: dyn_settings::Language,
    ) -> Result<()> {
        self.glyph.set_text(&glyph_str(icon))?;
        self.glyph.set_color(tint)?;
        self.tile_brush.SetColor(color((tint.0, tint.1, tint.2, ALERT_TILE_ALPHA)))?;
        self.title.set_text(&al.title)?;
        // The trailing slot: Later / Mute on a Rex card that can take them,
        // else a level, else the time a developer / agent card came.
        let actions = crate::dev::card_actions(id);
        let trailing = match (&actions, al.trailing.is_empty(), al.timed) {
            (Some(_), _, _) => String::new(),
            (None, false, _) => al.trailing.clone(),
            (None, true, true) => local_hm(),
            (None, true, false) => String::new(),
        };
        let slot = if actions.is_some() {
            tok::BUTTON_W
        } else if trailing.is_empty() {
            0.0
        } else {
            fit_width(r.measure(&trailing, &ALERT_TRAILING).unwrap_or(40.0))
        };
        let t = |k: &'static str| dyn_settings::i18n::t_in(lang, k);
        for (i, (pill, l)) in self.buttons.iter().enumerate() {
            let shown = actions.as_ref().is_some_and(|(_, mute)| i == 0 || mute.is_some());
            pill.SetIsVisible(shown)?;
            l.visual().SetIsVisible(shown)?;
            if shown {
                l.set_text(t(if i == 0 { "dev.rex.later" } else { "dev.rex.mute" }))?;
            }
        }
        *self.actions.borrow_mut() = actions;
        self.trailing.set_text(&trailing)?;
        let relayout = self.subtitle.text().is_empty() != al.subtitle.is_empty() || self.slot_w.get() != slot;
        self.slot_w.set(slot);
        self.subtitle.set_text(&al.subtitle)?;
        if relayout {
            self.layout()?;
        }
        // Working pulses while shown (a decorative loop: not under the
        // fade path or low power).
        let pulse = al.effect == SymbolEffect::Pulse && SymbolEffect::Pulse.allowed(springs);
        if pulse != self.pulsing.get() {
            if pulse {
                self.pulse()?;
            } else {
                self.stop_loops()?;
            }
        }
        Ok(())
    }

    /// Later / Mute under `p` (card DIPs), while they show.
    fn action_at(&self, p: (f32, f32)) -> Option<DevAction> {
        let (later, mute) = self.actions.borrow().clone()?;
        let [a, b] = tok::buttons();
        let inside = |r: Rect| p.0 >= r.x - 4.0 && p.0 <= r.right() + 4.0 && p.1 >= r.y - 2.0 && p.1 <= r.bottom() + 2.0;
        if inside(a) {
            Some(later)
        } else if inside(b) {
            mute
        } else {
            None
        }
    }

    /// Opacity breathing forever (`SymbolEffect::Pulse`): one key-frame
    /// animation started once, run by DWM.
    fn pulse(&self) -> Result<()> {
        let t = SymbolEffect::Pulse.timing();
        let c = self.root.Compositor()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        for (p, v) in polish::pulse_keys(&t) {
            a.InsertKeyFrame(p, v)?;
        }
        a.SetDuration(motion::secs(t.duration))?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        self.glyph_root.StartAnimation(&HSTRING::from("Opacity"), &a)?;
        self.pulsing.set(true);
        Ok(())
    }

    pub(super) fn stop_loops(&self) -> Result<()> {
        if self.pulsing.replace(false) {
            self.glyph_root.StopAnimation(&HSTRING::from("Opacity"))?;
            self.glyph_root.SetOpacity(1.0)?;
        }
        Ok(())
    }

    /// The arrival effect on the glyph: bounce (`springs.pop`) or wiggle
    /// (rotation key frames). After the content's in-delay unless the card
    /// is `on_screen` already. Nothing the budget does not allow.
    pub(super) fn effect(&self, c: &Compositor, effect: SymbolEffect, springs: &Springs, on_screen: bool) -> Result<()> {
        if !effect.allowed(springs) {
            return Ok(());
        }
        let delay = if on_screen { 0.0 } else { timing::CONTENT.in_delay };
        let t = effect.timing();
        match effect {
            SymbolEffect::Bounce => {
                for p in ["Scale.X", "Scale.Y"] {
                    motion::spring_from(c, &self.glyph_root, p, t.scale as f32, 0.0, 1.0, springs.pop, delay)?;
                }
                Ok(())
            }
            SymbolEffect::Wiggle => {
                let a = c.CreateScalarKeyFrameAnimation()?;
                for (p, v) in polish::wiggle_keys(&t) {
                    a.InsertKeyFrame(p, v)?;
                }
                a.SetDuration(motion::secs(t.duration))?;
                a.SetDelayTime(motion::secs(delay))?;
                self.glyph_root.StartAnimation(&HSTRING::from("RotationAngleInDegrees"), &a)
            }
            // Pulse runs while shown (`show`); replace is the toggle's.
            SymbolEffect::Pulse | SymbolEffect::Replace => Ok(()),
        }
    }
}

/// Now as local "HH:MM" (the time a card came).
fn local_hm() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{}:{:02}", t.wHour, t.wMinute)
}

impl Island {
    /// Draw the alert card up again (its trailing slot changed: Rex's
    /// Remote Control answer came), keeping the activity, its id and dwell.
    pub fn redraw_alert(&self) {
        if self.alert_on().is_some() {
            if let Err(e) = self.render_activity(false) {
                eprintln!("22nd Dynamic: alert redraw: {e}");
            }
        }
    }

    /// A Rex card's Later / Mute under `p` (island DIPs), while the card is
    /// on screen and shows them (the controller runs it on release, as a
    /// Dev page row's click).
    pub(super) fn alert_action_at(&self, p: (f32, f32)) -> Option<DevAction> {
        if self.mode() != Mode::Activity || self.alert_on().is_none() {
            return None;
        }
        self.views.activity.alert.action_at(p)
    }
}
