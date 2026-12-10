//! How AI-agent sessions and script messages look, the same on both
//! platforms (Rex's status vocabulary, [`crate::status`]):
//!
//! - working is [`Status::Working`]: the agent's glyph and its project /
//!   running tool on the activity pill (the bubble beside media);
//! - a permission request is [`Status::Blocked`]: the **ask card** — the
//!   agent and tool over a one-line summary of the command or file, and
//!   Allow / Deny (+ "Always allow" when the agent offers a rule). No button
//!   is the default (Return does nothing); Esc dismisses the card and the
//!   agent asks in its terminal;
//! - waiting for the user (idle prompt, a question) is Blocked without buttons
//!   (the alert card);
//! - done / error are [`Status::Done`] / [`Status::Error`]: the brief
//!   completion card / bubble.
//!
//! Geometry is relative to the card's top-left, in DIPs.

use dyn_core::agent::{AgentMsg, Phase, Source};

use crate::layout::{concentric, Rect};
use crate::status::Status;

/// The status a phase reads as.
pub const fn status(phase: Phase) -> Status {
    match phase {
        Phase::Waiting | Phase::Ask => Status::Blocked,
        Phase::Done | Phase::Info => Status::Done,
        Phase::Error => Status::Error,
        Phase::Started | Phase::Working | Phase::Ended | Phase::Withdrawn => Status::Working,
    }
}

/// The agent's glyph (SF Symbol; Windows maps it in `icons.rs`).
pub const fn icon(source: Source) -> &'static str {
    match source {
        Source::Claude => "sparkle",
        Source::Codex => "chevron.left.forwardslash.chevron.right",
        Source::Script => "bell.fill",
    }
}

/// The glyph a message shows: a script's own icon, else the agent's; a
/// finished / failed / waiting session shows its status glyph.
pub fn glyph(msg: &AgentMsg) -> &str {
    if msg.source == Source::Script && !msg.icon.is_empty() {
        return &msg.icon;
    }
    match msg.phase {
        Phase::Working | Phase::Started | Phase::Ended | Phase::Withdrawn | Phase::Ask => icon(msg.source),
        Phase::Info => icon(Source::Script),
        p => status(p).symbol(),
    }
}

/// The card / pill title: "Claude · proj", "Codex", a script's title.
pub fn title(msg: &AgentMsg) -> String {
    match (msg.source, msg.project.is_empty()) {
        (Source::Script, _) => msg.title.clone(),
        (s, true) => s.name().to_string(),
        (s, false) => format!("{} · {}", s.name(), msg.project),
    }
}

/// The ask card's title: "Claude · Bash" (the tool asked for).
pub fn ask_title(msg: &AgentMsg) -> String {
    if msg.tool.is_empty() {
        title(msg)
    } else {
        format!("{} · {}", msg.source.name(), msg.tool)
    }
}

/// The subtitle: the summary (command, file, message), else the status's
/// word (i18n key, [`Status::key`]) — `Err(key)` asks the caller to translate.
pub fn subtitle(msg: &AgentMsg) -> Result<String, &'static str> {
    if !msg.detail.is_empty() {
        return Ok(msg.detail.clone());
    }
    Err(match msg.phase {
        Phase::Waiting | Phase::Ask => WAITING_KEY,
        p => status(p).key(),
    })
}

/// i18n key: "Waiting for you".
pub const WAITING_KEY: &str = "agent.waiting";
/// i18n keys of the buttons.
pub const ALLOW_KEY: &str = "agent.allow";
pub const DENY_KEY: &str = "agent.deny";
pub const ALWAYS_KEY: &str = "agent.always";
/// i18n key of the card's spoken hint (VoiceOver / Narrator).
pub const HINT_KEY: &str = "agent.hint";

/// Ask card size: wider and taller than the alert card for the button row.
pub const SIZE: (f32, f32) = (400.0, 124.0);
/// Corner radius (a rounded card, not a capsule: the buttons sit in the corners).
pub const RADIUS: f32 = 30.0;
/// Margin of the tile and the button row from the card's edge.
pub const INSET: f32 = 16.0;
/// Leading glyph tile.
pub const TILE: f32 = 40.0;
/// Glyph size inside the tile.
pub const GLYPH_PT: f32 = 20.0;
/// Gap between the tile and the text, and between buttons.
pub const GAP: f32 = 12.0;
pub const BUTTON_GAP: f32 = 8.0;
/// Button height (a capsule) and widths.
pub const BUTTON_H: f32 = 30.0;
pub const BUTTON_W: f32 = 84.0;
pub const ALWAYS_W: f32 = 120.0;
/// Button label size (pt).
pub const BUTTON_PT: f32 = 13.0;

/// Where the ask card's parts sit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AskRects {
    pub tile: Rect,
    pub tile_radius: f32,
    pub title: Rect,
    pub subtitle: Rect,
    /// Trailing: [Always allow] [Deny] [Allow].
    pub allow: Rect,
    pub deny: Rect,
    pub always: Option<Rect>,
}

/// A button of the ask card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskButton {
    Allow,
    Deny,
    Always,
}

impl AskButton {
    /// i18n key of its label.
    pub const fn key(self) -> &'static str {
        match self {
            AskButton::Allow => ALLOW_KEY,
            AskButton::Deny => DENY_KEY,
            AskButton::Always => ALWAYS_KEY,
        }
    }

    /// The decision it sends.
    pub const fn decision(self) -> dyn_core::agent::Decision {
        match self {
            AskButton::Allow => dyn_core::agent::Decision::Allow,
            AskButton::Deny => dyn_core::agent::Decision::Deny,
            AskButton::Always => dyn_core::agent::Decision::AllowAlways,
        }
    }

    /// The action name the island fires for it.
    pub const fn action(self) -> &'static str {
        match self {
            AskButton::Allow => "agent-allow",
            AskButton::Deny => "agent-deny",
            AskButton::Always => "agent-always",
        }
    }

    /// Parse an action name back.
    pub fn from_action(a: &str) -> Option<AskButton> {
        [AskButton::Allow, AskButton::Deny, AskButton::Always].into_iter().find(|b| b.action() == a)
    }
}

/// Action fired by Esc over the ask card: no decision, the terminal asks.
pub const DISMISS_ACTION: &str = "agent-dismiss";

/// The ask card's parts for [`SIZE`]; `always`: the agent offers a rule.
pub fn rects(always: bool) -> AskRects {
    let (w, h) = SIZE;
    let x = INSET + TILE + GAP;
    let tw = w - x - INSET - 8.0;
    let by = h - INSET - BUTTON_H;
    let allow = Rect::new(w - INSET - BUTTON_W, by, BUTTON_W, BUTTON_H);
    let deny = Rect::new(allow.x - BUTTON_GAP - BUTTON_W, by, BUTTON_W, BUTTON_H);
    let always = always.then(|| Rect::new(deny.x - BUTTON_GAP - ALWAYS_W, by, ALWAYS_W, BUTTON_H));
    AskRects {
        tile: Rect::new(INSET, INSET, TILE, TILE),
        tile_radius: concentric(RADIUS, INSET),
        title: Rect::new(x, INSET, tw, 20.0),
        subtitle: Rect::new(x, INSET + 22.0, tw, 18.0),
        allow,
        deny,
        always,
    }
}

/// The button under `p` (card-relative DIPs).
pub fn hit(r: &AskRects, p: (f32, f32)) -> Option<AskButton> {
    let inside = |q: &Rect| p.0 >= q.x && p.0 < q.right() && p.1 >= q.y && p.1 < q.bottom();
    if inside(&r.allow) {
        Some(AskButton::Allow)
    } else if inside(&r.deny) {
        Some(AskButton::Deny)
    } else if r.always.as_ref().is_some_and(inside) {
        Some(AskButton::Always)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(source: Source, phase: Phase) -> AgentMsg {
        AgentMsg { source, phase, session: "s".into(), ..Default::default() }
    }

    #[test]
    fn phases_read_in_rex_vocabulary() {
        assert_eq!(status(Phase::Working), Status::Working);
        assert_eq!(status(Phase::Ask), Status::Blocked);
        assert_eq!(status(Phase::Waiting), Status::Blocked);
        assert_eq!(status(Phase::Done), Status::Done);
        assert_eq!(status(Phase::Info), Status::Done);
        assert_eq!(status(Phase::Error), Status::Error);
    }

    #[test]
    fn titles_glyphs_and_subtitles() {
        let mut m = msg(Source::Claude, Phase::Working);
        assert_eq!(title(&m), "Claude");
        m.project = "proj".into();
        assert_eq!(title(&m), "Claude · proj");
        assert_eq!(glyph(&m), "sparkle");
        assert_eq!(subtitle(&m), Err("status.working"));
        m.tool = "Bash".into();
        m.detail = "ls".into();
        assert_eq!(ask_title(&m), "Claude · Bash");
        assert_eq!(subtitle(&m), Ok("ls".into()));
        m.phase = Phase::Done;
        assert_eq!(glyph(&m), Status::Done.symbol());
        let w = msg(Source::Codex, Phase::Waiting);
        assert_eq!(subtitle(&w), Err(WAITING_KEY));
        assert_eq!(glyph(&w), Status::Blocked.symbol());
        let s = AgentMsg { title: "Build".into(), icon: "hammer.fill".into(), ..msg(Source::Script, Phase::Info) };
        assert_eq!((title(&s), glyph(&s)), ("Build".to_string(), "hammer.fill"));
        let s = AgentMsg { title: "Build".into(), ..msg(Source::Script, Phase::Info) };
        assert_eq!(glyph(&s), "bell.fill");
    }

    #[test]
    fn buttons_sit_trailing_in_one_row_inside_the_card() {
        for always in [false, true] {
            let r = rects(always);
            let bs: Vec<Rect> = [Some(r.allow), Some(r.deny), r.always].into_iter().flatten().collect();
            for b in &bs {
                assert!(b.x >= INSET && b.right() <= SIZE.0 - INSET + 0.01 && b.bottom() <= SIZE.1 - INSET + 0.01, "{b:?}");
                assert_eq!(b.y, r.allow.y);
            }
            assert!(r.deny.right() < r.allow.x && r.subtitle.bottom() < r.allow.y);
            assert!(r.title.right() <= SIZE.0 - INSET);
            assert_eq!(r.always.is_some(), always);
            // Hits.
            let c = |q: Rect| (q.x + q.w / 2.0, q.y + q.h / 2.0);
            assert_eq!(hit(&r, c(r.allow)), Some(AskButton::Allow));
            assert_eq!(hit(&r, c(r.deny)), Some(AskButton::Deny));
            assert_eq!(hit(&r, c(r.tile)), None);
            if let Some(a) = r.always {
                assert_eq!(hit(&r, c(a)), Some(AskButton::Always));
            }
        }
        // Nothing smaller than 10 pt.
        assert!(BUTTON_PT >= 10.0 && GLYPH_PT >= 10.0);
    }

    #[test]
    fn button_actions_round_trip() {
        for b in [AskButton::Allow, AskButton::Deny, AskButton::Always] {
            assert_eq!(AskButton::from_action(b.action()), Some(b));
            assert!(dyn_settings::i18n::has_key(b.key()));
        }
        assert_eq!(AskButton::from_action(DISMISS_ACTION), None);
        assert_eq!(AskButton::Always.decision(), dyn_core::agent::Decision::AllowAlways);
        for k in [WAITING_KEY, HINT_KEY] {
            assert!(dyn_settings::i18n::has_key(k), "{k}");
        }
    }
}
