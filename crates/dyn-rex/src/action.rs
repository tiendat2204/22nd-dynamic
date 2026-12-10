//! The click actions of developer cards and Dev page rows, as the strings
//! an app routes (`rex-focus:<session> <block>`, `rex-port-open:5173`, …).
//!
//! The same vocabulary as the macOS app's `dev.rs`; the Windows app encodes
//! and parses through here, so every id and number is checked on the way
//! back in: a Rex id must pass [`valid_id`] (never a flag, never JSON-breaking),
//! a port must be a `u16` above 0 ([`rex_ports::parse_port`]), a file is a
//! token (the path never travels in an action).

use dyn_core::rex_ports;

use crate::valid_id;

/// Focus a Rex block (`rex focus -s <session> <block>`).
pub const FOCUS_PREFIX: &str = "rex-focus:";
/// A port card's Open / ×, and the Dev page's Open (no card to dismiss).
pub const PORT_OPEN_PREFIX: &str = "rex-port-open:";
pub const PORT_DISMISS_PREFIX: &str = "rex-port-dismiss:";
pub const PORT_VISIT_PREFIX: &str = "rex-port-visit:";
/// Open the file a first error named, by its token.
pub const OPEN_PREFIX: &str = "dev-open:";
/// A Rex card's Later (`client.tab.unread`) and Mute (`client.tab.mute`).
pub const LATER_PREFIX: &str = "rex-later:";
pub const MUTE_PREFIX: &str = "rex-mute:";

/// A developer click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DevAction {
    Focus { session: String, block: String },
    PortOpen(u16),
    PortDismiss(u16),
    PortVisit(u16),
    OpenFile(u64),
    /// Dismiss a Rex card and leave its pane unread in Rex.
    Later { session: String, block: String },
    /// Mute the card's Rex tab (in Rex and on the island).
    Mute { session: String, window: String },
}

impl DevAction {
    /// A focus action, or `None` for an invalid id.
    /// `session` may be empty for a block known only by its id (an agent's
    /// pane, `$REX_BLOCK`).
    pub fn focus(session: &str, block: &str) -> Option<DevAction> {
        let ok = if session.is_empty() { valid_id(block) && block.starts_with("block:") } else { valid_id(session) && valid_id(block) };
        ok.then(|| DevAction::Focus { session: session.into(), block: block.into() })
    }

    pub fn encode(&self) -> String {
        match self {
            DevAction::Focus { session, block } => format!("{FOCUS_PREFIX}{session} {block}"),
            DevAction::PortOpen(p) => format!("{PORT_OPEN_PREFIX}{p}"),
            DevAction::PortDismiss(p) => format!("{PORT_DISMISS_PREFIX}{p}"),
            DevAction::PortVisit(p) => format!("{PORT_VISIT_PREFIX}{p}"),
            DevAction::OpenFile(t) => format!("{OPEN_PREFIX}{t}"),
            DevAction::Later { session, block } => format!("{LATER_PREFIX}{session} {block}"),
            DevAction::Mute { session, window } => format!("{MUTE_PREFIX}{session} {window}"),
        }
    }

    /// Later for a Rex card's block, or `None` for an invalid id.
    pub fn later(session: &str, block: &str) -> Option<DevAction> {
        (valid_id(session) && valid_id(block) && block.starts_with("block:"))
            .then(|| DevAction::Later { session: session.into(), block: block.into() })
    }

    /// Mute for a Rex card's tab, or `None` for an invalid id.
    pub fn mute(session: &str, window: &str) -> Option<DevAction> {
        (valid_id(session) && crate::valid_window(window)).then(|| DevAction::Mute { session: session.into(), window: window.into() })
    }

    /// The action `s` names, checked; `None` for anything else.
    pub fn parse(s: &str) -> Option<DevAction> {
        if let Some(rest) = s.strip_prefix(FOCUS_PREFIX) {
            let (session, block) = rest.split_once(' ')?;
            return DevAction::focus(session, block);
        }
        if let Some(p) = s.strip_prefix(PORT_OPEN_PREFIX) {
            return rex_ports::parse_port(p).map(DevAction::PortOpen);
        }
        if let Some(p) = s.strip_prefix(PORT_DISMISS_PREFIX) {
            return rex_ports::parse_port(p).map(DevAction::PortDismiss);
        }
        if let Some(p) = s.strip_prefix(PORT_VISIT_PREFIX) {
            return rex_ports::parse_port(p).map(DevAction::PortVisit);
        }
        if let Some(rest) = s.strip_prefix(LATER_PREFIX) {
            let (session, block) = rest.split_once(' ')?;
            return DevAction::later(session, block);
        }
        if let Some(rest) = s.strip_prefix(MUTE_PREFIX) {
            let (session, window) = rest.split_once(' ')?;
            return DevAction::mute(session, window);
        }
        if let Some(t) = s.strip_prefix(OPEN_PREFIX) {
            return t.parse().ok().filter(|_| t.bytes().all(|b| b.is_ascii_digit())).map(DevAction::OpenFile);
        }
        None
    }

    /// A click that brings Rex forward (the card's jump hint).
    pub fn is_focus(&self) -> bool {
        matches!(self, DevAction::Focus { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: &str = "session:01a258cc-12de-768b-b4ed-000000000000";
    const B: &str = "block:01a258a1-2192-7d0b-a07c-000000000000";

    #[test]
    fn actions_round_trip() {
        let all = [
            DevAction::focus(S, B).unwrap(),
            DevAction::PortOpen(5173),
            DevAction::PortDismiss(3000),
            DevAction::PortVisit(8000),
            DevAction::OpenFile(7),
            DevAction::later(S, B).unwrap(),
            DevAction::mute(S, "window:01a258a1-2192-7d0b-a07c-0000000000aa").unwrap(),
        ];
        for a in all {
            assert_eq!(DevAction::parse(&a.encode()), Some(a.clone()), "{a:?}");
        }
        assert_eq!(DevAction::focus(S, B).unwrap().encode(), format!("rex-focus:{S} {B}"));
    }

    #[test]
    fn bad_input_is_refused() {
        for bad in [
            "rex-focus:--all block:x",
            "rex-focus:session:a\"b block:x",
            &format!("rex-focus:{S}"),
            &format!("rex-focus:{S} {B} extra"),
            "rex-port-open:0",
            "rex-port-open:65536",
            "rex-port-open:80/evil",
            "rex-port-visit:-1",
            "rex-port-dismiss:",
            "dev-open:+1",
            "dev-open:C:\\x",
            "dev-open:",
            "app-activate:x",
            &format!("rex-later:{S} {S}"),
            &format!("rex-mute:{S} {B}"),
            &format!("rex-mute:{S} window:a;b"),
            "",
        ] {
            assert_eq!(DevAction::parse(bad), None, "{bad}");
        }
        assert!(DevAction::focus("x", B).is_none());
    }
}
