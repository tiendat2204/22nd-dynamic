//! What a launch shows, and what it remembers.
//!
//! - The setup: on the first run (no `config.json` yet), and again on later
//!   launches until it was finished or skipped (`welcome.onboarded`). A
//!   config from before this feature (no `last_seen_version`) belongs to an
//!   existing user: no setup, they count as onboarded.
//! - What's New: once, on the first launch of a newer version than the one
//!   that ran last, while "Show What's New after updates" is on. Never on the
//!   first run, never together with the setup, never for the same or an
//!   older version (a downgrade), never for a stored value that is not a
//!   version. A config from before this feature counts as an update.

use dyn_settings::config::Welcome;
use dyn_settings::Config;
use dyn_update::Version;

/// What this launch shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// No config file existed before this launch.
    pub first_run: bool,
    /// Open the setup.
    pub onboarding: bool,
    /// Show the What's New card.
    pub whats_new: bool,
}

/// Decide from the remembered state, before [`record`] changes it.
pub fn plan(first_run: bool, w: &Welcome, current: &Version) -> Plan {
    let pre_feature = w.last_seen_version.is_empty();
    let onboarding = first_run || (!w.onboarded && !pre_feature);
    let newer = pre_feature || Version::parse(&w.last_seen_version).is_some_and(|last| *current > last);
    let whats_new = !first_run && !onboarding && w.whats_new && newer;
    Plan { first_run, onboarding, whats_new }
}

/// Remember this launch: the version that ran; an existing user (not the
/// first run, from before this feature) counts as onboarded.
pub fn record(c: &mut Config, plan: &Plan, current: &Version) {
    if !plan.first_run && c.welcome.last_seen_version.is_empty() {
        c.welcome.onboarded = true;
    }
    c.welcome.last_seen_version = current.to_string();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    fn welcome(last: &str, onboarded: bool) -> Welcome {
        Welcome { last_seen_version: last.into(), onboarded, ..Welcome::default() }
    }

    #[test]
    fn first_run_sets_up_and_never_shows_whats_new() {
        let p = plan(true, &Welcome::default(), &v("0.3.3"));
        assert_eq!(p, Plan { first_run: true, onboarding: true, whats_new: false });
        let mut c = Config::default();
        record(&mut c, &p, &v("0.3.3"));
        assert_eq!(c.welcome.last_seen_version, "0.3.3");
        assert!(!c.welcome.onboarded, "only finishing or skipping the setup sets it");
    }

    #[test]
    fn unfinished_setup_comes_back_until_done() {
        let p = plan(false, &welcome("0.3.3", false), &v("0.3.3"));
        assert!(p.onboarding && !p.whats_new);
        // Even across an update: the setup, not What's New.
        let p = plan(false, &welcome("0.3.3", false), &v("0.3.4"));
        assert!(p.onboarding && !p.whats_new);
        let p = plan(false, &welcome("0.3.3", true), &v("0.3.3"));
        assert_eq!(p, Plan::default());
    }

    #[test]
    fn whats_new_once_after_an_update() {
        let p = plan(false, &welcome("0.3.2", true), &v("0.3.3"));
        assert_eq!(p, Plan { first_run: false, onboarding: false, whats_new: true });
        let mut c = Config { welcome: welcome("0.3.2", true), ..Config::default() };
        record(&mut c, &p, &v("0.3.3"));
        // The next launch of the same version: nothing.
        assert_eq!(plan(false, &c.welcome, &v("0.3.3")), Plan::default());
    }

    #[test]
    fn same_older_or_garbage_versions_stay_quiet() {
        for last in ["0.3.3", "0.4.0", "1.0.0", "nonsense", "0.3"] {
            assert!(!plan(false, &welcome(last, true), &v("0.3.3")).whats_new, "{last}");
        }
        // A pre-release then the release: newer.
        assert!(plan(false, &welcome("0.3.3-rc.1", true), &v("0.3.3")).whats_new);
    }

    #[test]
    fn switched_off_stays_quiet() {
        let w = Welcome { whats_new: false, ..welcome("0.3.2", true) };
        assert!(!plan(false, &w, &v("0.3.3")).whats_new);
    }

    #[test]
    fn config_from_before_the_feature_is_an_existing_user() {
        let c0 = Config::from_json(r#"{"version": 2, "updates": {"announced": "0.3.2"}}"#);
        let p = plan(false, &c0.welcome, &v("0.3.3"));
        assert!(!p.onboarding && p.whats_new);
        let mut c = c0.clone();
        record(&mut c, &p, &v("0.3.3"));
        assert!(c.welcome.onboarded);
        assert_eq!(plan(false, &c.welcome, &v("0.3.3")), Plan::default());
    }
}
