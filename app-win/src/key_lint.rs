//! Lint: every i18n key literal in the Windows app's sources exists in the
//! `dyn-settings` string table (the macOS app has the same lint in
//! `app/src/settings/key_lint.rs`).
//!
//! This file is not itself scanned (its own `include_str!` paths look like keys).

use dyn_settings::i18n::{has_key, key_literals};

#[test]
fn every_used_key_exists() {
    let sources = [
        include_str!("controller.rs"),
        include_str!("island.rs"),
        include_str!("banner.rs"),
        include_str!("tray.rs"),
        include_str!("pages/mod.rs"),
        include_str!("pages/strings.rs"),
        include_str!("pages/shelf.rs"),
        include_str!("pages/timer.rs"),
    ];
    let mut checked = 0;
    for src in sources {
        // File names ("shelf.json") share a prefix with the `shelf.*` keys, and the
        // debug actions' fake window hint and app id (`controller::dev_action`) with the `dev.*` ones.
        let not_keys = ["dev.otp", "dev.fake"];
        for lit in key_literals(src).into_iter().filter(|l| !l.ends_with(".json") && !not_keys.contains(l)) {
            assert!(has_key(lit), "i18n key {lit:?} used but not defined");
            checked += 1;
        }
    }
    assert!(checked >= 15, "scanner found too few keys ({checked})");
}
