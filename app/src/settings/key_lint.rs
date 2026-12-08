//! Lint: every i18n key literal used in the app's sources exists in the string table.
//!
//! This file is not itself scanned (its own `include_str!` paths look like keys).

use dyn_settings::i18n::{has_key, key_literals};

/// Every `t("…")` / `.key()` string used in the app code is defined in `dyn-settings`.
#[test]
fn every_used_key_exists() {
    let sources = [
        include_str!("studio.rs"),
        include_str!("mod.rs"),
        include_str!("../main.rs"),
        include_str!("../app.rs"), // menu.settings / menu.quit
    ];
    let mut checked = 0;
    for src in sources {
        for lit in key_literals(src) {
            assert!(has_key(lit), "i18n key {lit:?} used but not defined");
            checked += 1;
        }
    }
    assert!(checked > 50, "scanner found too few keys ({checked})");
}
