//! About › Settings file: export the settings to a file, import them back
//! (`dyn_settings::portable`). The window runs both itself (file dialogs,
//! the confirm step); the rows only name the actions and show the outcome.

use std::cell::RefCell;

use dyn_settings::config::Language;

use super::{group, tr, Control, Desc, Group, Row};

/// The Export… button's action (handled by the window, not the host).
pub const EXPORT_ACTION: &str = "settings-export";
/// The Import… button's action (handled by the window, not the host).
pub const IMPORT_ACTION: &str = "settings-import";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortOp {
    Export,
    Import,
}

thread_local! {
    /// The last export's / import's outcome, shown under its row until the window closes.
    static STATUS: RefCell<[Option<String>; 2]> = const { RefCell::new([None, None]) };
}

/// Show `line` under the export or import row (`None`: its description again).
pub fn set_port_status(op: PortOp, line: Option<String>) {
    STATUS.with(|s| s.borrow_mut()[op as usize] = line);
}

fn status(op: PortOp) -> Option<String> {
    STATUS.with(|s| s.borrow()[op as usize].clone())
}

pub(super) fn port_group(lang: Language) -> Group {
    let t = |key: &'static str| tr(lang, key);
    group(
        Some(t("port.group")),
        vec![
            Row::new(
                t("port.export"),
                Desc::Live(|_, lang| status(PortOp::Export).unwrap_or_else(|| tr(lang, "port.export.desc").to_string())),
                Control::Action { label: t("port.export.button"), action: EXPORT_ACTION },
            ),
            Row::new(
                t("port.import"),
                Desc::Live(|_, lang| status(PortOp::Import).unwrap_or_else(|| tr(lang, "port.import.desc").to_string())),
                Control::Action { label: t("port.import.button"), action: IMPORT_ACTION },
            ),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rows_show_their_outcome_then_their_description_again() {
        let g = port_group(Language::En);
        assert_eq!(g.heading, Some("Settings file"));
        let line = |i: usize| match &g.rows[i].desc {
            Desc::Live(f) => f(&dyn_settings::Config::default(), Language::En),
            _ => panic!("live line"),
        };
        assert_eq!(line(0), tr(Language::En, "port.export.desc"));
        set_port_status(PortOp::Export, Some("Exported to x.json".into()));
        assert_eq!(line(0), "Exported to x.json");
        assert_eq!(line(1), tr(Language::En, "port.import.desc"));
        set_port_status(PortOp::Export, None);
        assert_eq!(line(0), tr(Language::En, "port.export.desc"));
        assert!(matches!(g.rows[0].control, Control::Action { action: EXPORT_ACTION, .. }));
        assert!(matches!(g.rows[1].control, Control::Action { action: IMPORT_ACTION, .. }));
    }
}
