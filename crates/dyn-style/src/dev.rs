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
//!   terminal glyph. Where it ran (the Rex session / block name, else the
//!   terminal's name) ends the line.
//!
//! The long-command card is laid out as a Live Activity ([`command_rects`]):
//! a small leading status glyph, the command in the monospaced face, the
//! duration as a trailing tabular value, the state and where it ran
//! ("Failed · exit 101 · Terminal") below, and the card only as wide as that.

use dyn_core::dev::{format_duration, CommandEvent, CommandSource, Units};
use dyn_core::rex::{RexState, StatusChange};

use crate::look::{white, Label};
use crate::status::Status;

/// The running pill's glyph (SF Symbol; Windows maps it in `icons.rs`).
pub const RUNNING_ICON: &str = "terminal.fill";
/// The finished card's glyph when the exit code is unknown.
pub const FINISHED_ICON: &str = "terminal";
/// The glyph hinting that a click jumps to the command's Rex block.
pub const FOCUS_HINT_ICON: &str = "arrow.up.forward";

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
    /// Everything under the title in one line ("Failed · exit 101 · 42s ·
    /// Terminal"): the plain card's subtitle and what VoiceOver reads.
    pub subtitle: String,
    /// The compact card's second line: the state and where it ran, without
    /// the duration ("Failed · exit 101 · Terminal").
    pub line: String,
    /// The compact card's trailing value: the duration ("1m 23s"); empty
    /// when unknown.
    pub trailing: String,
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

/// A terminal's display name from the shell's `$TERM_PROGRAM` (Windows: the
/// host's exe name) or the terminal app's bundle id. `None`: nothing known,
/// or not a plain short name (never shows arbitrary text).
pub fn terminal_name(term: &str, bundle: &str) -> Option<String> {
    const KNOWN: [(&str, &str, &str); 15] = [
        ("Apple_Terminal", "com.apple.Terminal", "Terminal"),
        ("iTerm.app", "com.googlecode.iterm2", "iTerm"),
        ("vscode", "com.microsoft.VSCode", "VS Code"),
        ("ghostty", "com.mitchellh.ghostty", "Ghostty"),
        ("WarpTerminal", "dev.warp.Warp-Stable", "Warp"),
        ("WezTerm", "com.github.wez.wezterm", "WezTerm"),
        ("kitty", "net.kovidgoyal.kitty", "kitty"),
        ("Alacritty", "org.alacritty", "Alacritty"),
        ("Hyper", "co.zeit.hyper", "Hyper"),
        ("zed", "dev.zed.Zed", "Zed"),
        ("tabby", "org.tabby", "Tabby"),
        ("rex", dyn_core::dev::REX_BUNDLE, "Rex"),
        ("tmux", "", "tmux"),
        ("WindowsTerminal", "", "Windows Terminal"),
        ("Code", "", "VS Code"),
    ];
    let term = term.trim();
    let bare = term.strip_suffix(".exe").or_else(|| term.strip_suffix(".EXE")).unwrap_or(term);
    let known = KNOWN
        .iter()
        .find(|(t, b, _)| (!bare.is_empty() && (t.eq_ignore_ascii_case(bare) || t.eq_ignore_ascii_case(term))) || (!bundle.is_empty() && *b == bundle));
    if let Some((_, _, name)) = known {
        return Some((*name).to_string());
    }
    // Another terminal: its own word, when it is a plain short name.
    let name = bare.strip_suffix(".app").unwrap_or(bare);
    let plain = !name.is_empty() && name.len() <= 20 && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    plain.then(|| name.to_string())
}

/// Where a command ran, for the card: the Rex session / block name, else the
/// terminal's name.
pub fn context_of(ev: &CommandEvent) -> Option<String> {
    match &ev.source {
        CommandSource::Rex { label, .. } if !label.is_empty() => Some(label.clone()),
        CommandSource::Rex { .. } => Some("Rex".to_string()),
        CommandSource::Shell { term, bundle, .. } => terminal_name(term, bundle),
    }
}

/// The long-command card.
pub fn command_card<'a>(ev: &CommandEvent, t: impl Fn(&'static str) -> &'a str) -> Card {
    let (status, icon, state) = match ev.exit {
        Some(0) => (Status::Done, Status::Done.symbol(), t(FINISHED_KEY).to_string()),
        Some(code) => (Status::Error, Status::Error.symbol(), t(FAILED_KEY).replace("{n}", &code.to_string())),
        None => (Status::Done, FINISHED_ICON, t(FINISHED_KEY).to_string()),
    };
    let trailing = ev.duration_ms.map(|ms| format_duration(ms, units(&t))).unwrap_or_default();
    let context = context_of(ev);
    let duration = Some(trailing.as_str()).filter(|d| !d.is_empty());
    let full: Vec<&str> = [Some(state.as_str()), duration, context.as_deref()].into_iter().flatten().collect();
    let line: Vec<&str> = [Some(state.as_str()), context.as_deref()].into_iter().flatten().collect();
    let title = match ev.short_name() {
        n if n.is_empty() => t(COMMAND_KEY).to_string(),
        n => n,
    };
    Card { status, icon, title, subtitle: full.join(DOT), line: line.join(DOT), trailing }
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
    let subtitle = sub.join(DOT);
    Some(Card { status, icon: status.symbol(), title, line: subtitle.clone(), subtitle, trailing: String::new() })
}

/// The compact long-command card: a Live Activity's leading and trailing
/// regions over two rows,
///
/// ```text
/// (✓)  cargo build                 3m 34s
///      Finished · api                   ↗
/// ```
///
/// Geometry relative to the card's top-left, in points.
pub mod layout {
    use crate::layout::Rect;

    /// Card height: a capsule, shorter than the alert card.
    pub const H: f32 = 60.0;
    /// Narrowest / widest card (the widest is the alert card's width).
    pub const MIN_W: f32 = 220.0;
    pub const MAX_W: f32 = crate::alert::SIZE.0;
    /// The leading glyph's box, centred on the leading cap. The filled status
    /// glyph is its own disc: nothing heavy behind it.
    pub const DISC: f32 = 34.0;
    pub const GLYPH_PT: f32 = 22.0;
    /// The fill behind the glyph: the status tint at this alpha (none).
    pub const DISC_ALPHA: f64 = 0.0;
    /// Glyph box to text (the glyph sits inset in its box).
    pub const GAP: f32 = 6.0;
    /// Text to the trailing end (inside the cap's curve).
    pub const TRAIL: f32 = 22.0;
    /// Title / line to the trailing column.
    pub const COL_GAP: f32 = 12.0;
    /// The command (monospaced, semibold) and the duration (tabular figures).
    pub const TITLE_PT: f32 = 14.0;
    pub const TRAILING_PT: f32 = 13.0;
    /// The "jump to the Rex block" hint glyph and its box.
    pub const HINT_PT: f32 = 10.0;
    pub const HINT: f32 = 12.0;
    /// Rows: (top, height).
    const TITLE: (f32, f32) = (11.0, 20.0);
    const LINE: (f32, f32) = (32.0, 17.0);

    /// Where the compact card's parts sit.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct CommandRects {
        pub size: (f32, f32),
        pub disc: Rect,
        pub title: Rect,
        /// The duration, right-aligned on the title's row (zero wide: none).
        pub trailing: Rect,
        pub line: Rect,
        /// The jump hint at the end of the second row.
        pub hint: Option<Rect>,
    }

    /// Lay the card out for the measured widths of its texts: as wide as the
    /// longer row needs, within [`MIN_W`]..=[`MAX_W`]; a title too long for
    /// [`MAX_W`] gets what is left (its label truncates it).
    pub fn command_rects(title_w: f32, trailing_w: f32, line_w: f32, hint: bool) -> CommandRects {
        let inset = (H - DISC) / 2.0;
        let x = inset + DISC + GAP;
        let trailing_w = trailing_w.max(0.0).ceil();
        let gap = |w: f32| if w > 0.0 { COL_GAP } else { 0.0 };
        let hint_w = if hint { HINT } else { 0.0 };
        let row1 = title_w.max(0.0).ceil() + gap(trailing_w) + trailing_w;
        let row2 = line_w.max(0.0).ceil() + gap(hint_w) + hint_w;
        let w = (x + row1.max(row2) + TRAIL).clamp(MIN_W, MAX_W).round();
        let right = w - TRAIL;
        CommandRects {
            size: (w, H),
            disc: Rect::new(inset, inset, DISC, DISC),
            title: Rect::new(x, TITLE.0, (right - x - trailing_w - gap(trailing_w)).max(0.0), TITLE.1),
            // One point lower: its smaller face sits on the command's baseline.
            trailing: Rect::new(right - trailing_w, TITLE.0 + 1.0, trailing_w, TITLE.1),
            line: Rect::new(x, LINE.0, (right - x - hint_w - gap(hint_w)).max(0.0), LINE.1),
            hint: hint.then(|| Rect::new(right - HINT, LINE.0 + (LINE.1 - HINT) / 2.0, HINT, HINT)),
        }
    }
}

pub use layout::{command_rects, CommandRects};

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_settings::i18n::{t_in, Language};

    fn en(k: &'static str) -> &'static str {
        t_in(Language::En, k)
    }

    fn shell(term: &str) -> CommandSource {
        CommandSource::Shell { term: term.into(), bundle: String::new(), rex_block: String::new() }
    }

    fn ev(name: &str, exit: Option<i32>, ms: Option<u64>, rex: bool) -> CommandEvent {
        let source = if rex { CommandSource::Rex { session_id: "s".into(), block_id: "b".into(), label: "api".into() } } else { shell("") };
        CommandEvent { name: name.into(), exit, duration_ms: ms, source }
    }

    #[test]
    fn command_cards() {
        let c = command_card(&ev("cargo build --release", Some(0), Some(83_000), false), en);
        assert_eq!((c.status, c.icon, c.title.as_str(), c.subtitle.as_str()), (Status::Done, "checkmark.circle.fill", "cargo build", "Finished · 1m 23s"));
        assert_eq!((c.line.as_str(), c.trailing.as_str()), ("Finished", "1m 23s"));
        let c = command_card(&ev("cargo test", Some(101), Some(42_000), false), en);
        assert_eq!((c.status, c.subtitle.as_str()), (Status::Error, "Failed · exit 101 · 42s"));
        assert_eq!((c.icon, c.line.as_str(), c.trailing.as_str()), (Status::Error.symbol(), "Failed · exit 101", "42s"));
        let c = command_card(&ev("make", None, Some(20_000), true), en);
        assert_eq!((c.status, c.icon, c.subtitle.as_str()), (Status::Done, FINISHED_ICON, "Finished · 20s · api"));
        assert_eq!((c.line.as_str(), c.trailing.as_str()), ("Finished · api", "20s"));
        assert_eq!(command_card(&ev("'x'", Some(0), Some(20_000), false), en).title, "Command");
        let zh = |k| t_in(Language::Zh, k);
        assert_eq!(command_card(&ev("make", Some(0), Some(83_000), false), zh).subtitle, "已完成 · 1分23秒");
        // Duration unknown: no trailing value, nothing dangling.
        let c = command_card(&ev("make", Some(2), None, false), en);
        assert_eq!((c.subtitle.as_str(), c.line.as_str(), c.trailing.as_str()), ("Failed · exit 2", "Failed · exit 2", ""));
    }

    #[test]
    fn failure_reads_in_every_language() {
        let e = CommandEvent { source: shell("Apple_Terminal"), ..ev("cargo test", Some(101), Some(130_000), false) };
        let card = |l| command_card(&e, |k| t_in(l, k));
        assert_eq!(card(Language::En).subtitle, "Failed · exit 101 · 2m 10s · Terminal");
        assert_eq!(card(Language::En).line, "Failed · exit 101 · Terminal");
        assert_eq!(card(Language::Vi).subtitle, "Lỗi · mã 101 · 2ph 10s · Terminal");
        assert_eq!(card(Language::Zh).subtitle, "失败 · 退出码 101 · 2分10秒 · Terminal");
        // Success keeps the exit code implicit.
        let ok = CommandEvent { exit: Some(0), ..e.clone() };
        assert_eq!(command_card(&ok, en).subtitle, "Finished · 2m 10s · Terminal");
    }

    #[test]
    fn where_it_ran() {
        assert_eq!(terminal_name("Apple_Terminal", ""), Some("Terminal".into()));
        assert_eq!(terminal_name("", "com.googlecode.iterm2"), Some("iTerm".into()));
        assert_eq!(terminal_name("iTerm.app", "com.googlecode.iterm2"), Some("iTerm".into()));
        assert_eq!(terminal_name("rex", ""), Some("Rex".into()));
        assert_eq!(terminal_name("WindowsTerminal.exe", ""), Some("Windows Terminal".into()));
        assert_eq!(terminal_name("MyTerm.app", ""), Some("MyTerm".into()));
        assert_eq!(terminal_name("pwsh.exe", ""), Some("pwsh".into()));
        // Not a plain short name: nothing rather than arbitrary text.
        assert_eq!(terminal_name("my term; rm -rf", ""), None);
        assert_eq!(terminal_name("averyveryverylongterminalname", ""), None);
        assert_eq!(terminal_name("", ""), None);
        assert_eq!(terminal_name("", "com.unknown.app"), None);
        let rex = |label: &str| CommandEvent { source: CommandSource::Rex { session_id: "s".into(), block_id: "b".into(), label: label.into() }, ..ev("x", None, None, true) };
        assert_eq!(context_of(&rex("api")), Some("api".into()));
        assert_eq!(context_of(&rex("")), Some("Rex".into()));
        assert_eq!(context_of(&ev("x", None, None, false)), None);
    }

    #[test]
    fn compact_card_fits_its_content() {
        use layout::*;
        // "cargo build" (11 mono cells) and "3m 34s": far narrower than the alert card.
        let r = command_rects(94.0, 44.0, 52.0, false);
        let x = (H - DISC) / 2.0 + DISC + GAP;
        assert_eq!(r.size, (x + 94.0 + COL_GAP + 44.0 + TRAIL, H));
        assert!(r.size.0 < crate::alert::SIZE.0);
        assert_eq!(r.title.x, x);
        assert_eq!(r.title.w, 94.0);
        assert_eq!(r.trailing.right(), r.size.0 - TRAIL);
        assert!(r.title.right() + COL_GAP <= r.trailing.x);
        assert!(r.line.y >= r.title.bottom() && r.line.bottom() <= H);
        assert_eq!(r.hint, None);
        // The disc is centred on the leading cap.
        assert_eq!((r.disc.x + DISC / 2.0, r.disc.y + DISC / 2.0), (H / 2.0, H / 2.0));
        // Tiny content: the minimum width; huge: the maximum, the title truncates.
        assert_eq!(command_rects(10.0, 10.0, 10.0, false).size.0, MIN_W);
        let wide = command_rects(900.0, 44.0, 50.0, true);
        assert_eq!(wide.size.0, MAX_W);
        assert_eq!(wide.title.right() + COL_GAP, wide.trailing.x);
        assert_eq!(wide.trailing.right(), MAX_W - TRAIL);
        // A long second row widens the card; the hint ends it.
        let r = command_rects(94.0, 44.0, 200.0, true);
        let hint = r.hint.unwrap();
        assert_eq!(hint.right(), r.size.0 - TRAIL);
        assert_eq!(r.line.right() + COL_GAP, hint.x);
        assert_eq!(r.line.w, 200.0);
        // No duration: the title takes the row.
        let r = command_rects(94.0, 0.0, 52.0, false);
        assert_eq!(r.title.right(), r.size.0 - TRAIL);
        // Text corners stay inside the trailing cap.
        let rad = H / 2.0;
        for r in [command_rects(94.0, 44.0, 52.0, true), wide] {
            let (cx, cy) = (r.size.0 - rad, rad);
            for (x, y) in [(r.trailing.right(), r.trailing.y), (r.line.right(), r.line.bottom()), (r.hint.unwrap().right(), r.hint.unwrap().bottom())] {
                assert!(((x - cx).max(0.0).powi(2) + (y - cy).powi(2)).sqrt() < rad, "({x}, {y})");
            }
        }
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
        assert_eq!((c.line.as_str(), c.trailing.as_str()), ("Waiting for you · Allow edit?", ""));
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
