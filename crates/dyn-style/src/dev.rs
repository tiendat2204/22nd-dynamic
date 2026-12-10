//! What developer activities say, the same on both platforms (Rex's status
//! vocabulary, [`crate::status`]):
//!
//! - Rex blocks running something: a terminal glyph and the count, neutral
//!   (working never takes a colour).
//! - A Rex block waits for you / finished / failed: the status card, the
//!   block's name over the status and what the program said.
//! - A long command finished: the status card, the shortened command over
//!   "Finished · 1m 23s" (tick) or "Failed · exit 101 · 1m 23s" (cross); a
//!   Rex block's command without an exit code reads "Finished" with the
//!   terminal glyph.

use dyn_core::dev::{format_duration, CommandEvent, Units};
use dyn_core::rex::{RexState, StatusChange};

use crate::look::{white, Label};
use crate::status::Status;

/// The running pill's glyph (SF Symbol; Windows maps it in `icons.rs`).
pub const RUNNING_ICON: &str = "terminal.fill";
/// The finished card's glyph when the exit code is unknown.
pub const FINISHED_ICON: &str = "terminal";

/// The running pill's tint: neutral, as Rex draws working.
pub fn running_tint() -> (f64, f64, f64) {
    let (r, g, b, _) = white(Label::Primary);
    (r, g, b)
}

/// i18n keys.
pub const RUNNING_KEY: &str = "dev.running";
pub const WAITING_KEY: &str = "dev.waiting";
pub const FINISHED_KEY: &str = "dev.finished";
pub const FAILED_KEY: &str = "dev.failed";
/// The card's title when the command has no showable name.
pub const COMMAND_KEY: &str = "dev.command";
pub const UNIT_KEYS: [&str; 3] = ["dev.unit.h", "dev.unit.m", "dev.unit.s"];

/// A Rex state's card status (`Idle` / `Working`: no card).
pub fn status_of(state: RexState) -> Option<Status> {
    match state {
        RexState::Blocked => Some(Status::Blocked),
        RexState::Done => Some(Status::Done),
        RexState::Error => Some(Status::Error),
        RexState::Idle | RexState::Working => None,
    }
}

/// A card: glyph, its status (tint, effect) and two lines.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub status: Status,
    pub icon: &'static str,
    pub title: String,
    pub subtitle: String,
}

fn units<'a>(t: &impl Fn(&'static str) -> &'a str) -> Units<'a> {
    let m = t(UNIT_KEYS[1]);
    // Latin units read "1m 23s"; CJK ones run together ("1分23秒").
    let sep = if m.is_ascii() { " " } else { "" };
    Units { h: t(UNIT_KEYS[0]), m, s: t(UNIT_KEYS[2]), sep }
}

const DOT: &str = " \u{00B7} ";

/// The running pill's text: the count (`"2"`), or the single block's
/// command (`"cargo"`) when one runs.
pub fn running_text(commands: &[String], t: impl Fn(&'static str) -> String) -> String {
    match commands {
        [one] if !one.is_empty() => dyn_core::dev::ellipsize(one, 16),
        _ => t(RUNNING_KEY).replace("{n}", &commands.len().to_string()),
    }
}

/// The long-command card.
pub fn command_card<'a>(ev: &CommandEvent, t: impl Fn(&'static str) -> &'a str) -> Card {
    let (status, icon, mut parts) = match ev.exit {
        Some(0) => (Status::Done, Status::Done.symbol(), vec![t(FINISHED_KEY).to_string()]),
        Some(code) => (Status::Error, Status::Error.symbol(), vec![t(FAILED_KEY).replace("{n}", &code.to_string())]),
        None => (Status::Done, FINISHED_ICON, vec![t(FINISHED_KEY).to_string()]),
    };
    if let Some(ms) = ev.duration_ms {
        parts.push(format_duration(ms, units(&t)));
    }
    if let dyn_core::dev::CommandSource::Rex { label, .. } = &ev.source {
        if !label.is_empty() {
            parts.push(label.clone());
        }
    }
    let title = match ev.short_name() {
        n if n.is_empty() => t(COMMAND_KEY).to_string(),
        n => n,
    };
    Card { status, icon, title, subtitle: parts.join(DOT) }
}

/// A Rex block's status card (`None` for a change that ends the card).
pub fn rex_card<'a>(ch: &StatusChange, t: impl Fn(&'static str) -> &'a str) -> Option<Card> {
    let status = status_of(ch.state)?;
    let name = match status {
        Status::Blocked => t(WAITING_KEY),
        s => t(s.key()),
    };
    // Blocked: the program's message is the point (Rex: it replaces the title).
    let said = if !ch.msg.is_empty() { &ch.msg } else if !ch.title.is_empty() { &ch.title } else { &ch.app };
    let title = if ch.label.is_empty() { ch.app.clone() } else { ch.label.clone() };
    let mut sub = vec![name.to_string()];
    if !said.is_empty() && *said != title {
        sub.push(said.clone());
    }
    Some(Card { status, icon: status.symbol(), title, subtitle: sub.join(DOT) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_core::dev::CommandSource;
    use dyn_settings::i18n::{t_in, Language};

    fn en(k: &'static str) -> &'static str {
        t_in(Language::En, k)
    }

    fn ev(name: &str, exit: Option<i32>, ms: Option<u64>, rex: bool) -> CommandEvent {
        let source = if rex {
            CommandSource::Rex { session_id: "s".into(), block_id: "b".into(), label: "api".into() }
        } else {
            CommandSource::Shell { term: String::new(), bundle: String::new(), rex_block: String::new() }
        };
        CommandEvent { name: name.into(), exit, duration_ms: ms, source }
    }

    #[test]
    fn command_cards() {
        let c = command_card(&ev("cargo build --release", Some(0), Some(83_000), false), en);
        assert_eq!((c.status, c.icon, c.title.as_str(), c.subtitle.as_str()), (Status::Done, "checkmark.circle.fill", "cargo build", "Finished · 1m 23s"));
        let c = command_card(&ev("cargo test", Some(101), Some(42_000), false), en);
        assert_eq!((c.status, c.subtitle.as_str()), (Status::Error, "Failed · exit 101 · 42s"));
        let c = command_card(&ev("make", None, Some(20_000), true), en);
        assert_eq!((c.status, c.icon, c.subtitle.as_str()), (Status::Done, FINISHED_ICON, "Finished · 20s · api"));
        assert_eq!(command_card(&ev("'x'", Some(0), Some(20_000), false), en).title, "Command");
        let zh = |k| t_in(Language::Zh, k);
        assert_eq!(command_card(&ev("make", Some(0), Some(83_000), false), zh).subtitle, "已完成 · 1分23秒");
    }

    #[test]
    fn rex_cards() {
        let ch = |state, msg: &str| StatusChange {
            session_id: "s".into(),
            block_id: "b".into(),
            label: "api".into(),
            state,
            app: "claude-code".into(),
            title: String::new(),
            msg: msg.into(),
        };
        let c = rex_card(&ch(RexState::Blocked, "Allow edit?"), en).unwrap();
        assert_eq!((c.status, c.title.as_str(), c.subtitle.as_str()), (Status::Blocked, "api", "Waiting for you · Allow edit?"));
        let c = rex_card(&ch(RexState::Done, ""), en).unwrap();
        assert_eq!(c.subtitle, "Done · claude-code");
        assert_eq!(rex_card(&ch(RexState::Error, ""), en).unwrap().status, Status::Error);
        assert_eq!(rex_card(&ch(RexState::Idle, ""), en), None);
        assert_eq!(rex_card(&ch(RexState::Working, ""), en), None);
    }

    #[test]
    fn running_pill_text() {
        let t = |k: &'static str| en(k).to_string();
        assert_eq!(running_text(&["cargo".into()], t), "cargo");
        assert_eq!(running_text(&["cargo".into(), "claude".into()], t), "2 running");
        assert_eq!(running_text(&[String::new()], t), "1 running");
    }

    #[test]
    fn every_key_has_a_string() {
        for k in [RUNNING_KEY, WAITING_KEY, FINISHED_KEY, FAILED_KEY, COMMAND_KEY].into_iter().chain(UNIT_KEYS) {
            assert!(dyn_settings::i18n::has_key(k), "{k}");
        }
    }
}
