//! The updater's state machine, the same on both apps (they own the threads
//! and the UI; this decides what may happen next and what to show).
//!
//! ```text
//! Idle / UpToDate / Available / Failed ──begin_check──▶ Checking
//! Checking ──checked(newer)──▶ Available     ──checked(none)──▶ UpToDate
//!          ──failed──▶ Failed
//! Available ──begin_install──▶ Downloading ──progress──▶ Downloading
//! Downloading ──installing──▶ Installing ──(app quits)
//! Downloading / Installing ──failed──▶ Failed (the release kept: retry)
//! ```
//!
//! Never more than one check or install in flight: `begin_*` refuse while
//! [`Updater::busy`].

use crate::release::Release;
use crate::version::Version;

/// What the updater is doing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    /// Bytes received and the expected total (0: unknown).
    Downloading { release: Release, got: u64, total: u64 },
    /// Verified; the bundle is being swapped / the app relaunched.
    Installing(Release),
    /// The last step failed: why (an i18n key) and the release, if one was found.
    Failed { key: &'static str, release: Option<Release> },
}

/// Why a check was started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// Launch or the 24-hour timer: a newer version shows the island card.
    Auto,
    /// Studio's "Check Now": the answer shows in Studio only.
    Manual,
}

/// The state and what has been announced.
#[derive(Clone, Debug, Default)]
pub struct Updater {
    phase: Phase,
    trigger: Option<Trigger>,
}

/// What a finished check asks the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing to show beyond the state (Studio re-reads it).
    Quiet,
    /// Show the island card for this release (once per version).
    Announce(Release),
}

impl Updater {
    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    /// A check or an install is in flight.
    pub fn busy(&self) -> bool {
        matches!(self.phase, Phase::Checking | Phase::Downloading { .. } | Phase::Installing(_))
    }

    /// Start a check; `false` while one (or an install) is in flight.
    pub fn begin_check(&mut self, trigger: Trigger) -> bool {
        if self.busy() {
            return false;
        }
        self.phase = Phase::Checking;
        self.trigger = Some(trigger);
        true
    }

    /// The check answered: the latest published release (`None`: none
    /// published, or a draft / pre-release). `announced` and `skipped` are
    /// the versions the user has seen the card for / chose to skip.
    pub fn checked(&mut self, latest: Option<Release>, current: &Version, announced: &str, skipped: &str) -> Outcome {
        let trigger = self.trigger.take();
        match latest.filter(|r| r.version > *current) {
            Some(r) => {
                let v = r.version.to_string();
                let announce = trigger == Some(Trigger::Auto) && v != announced && v != skipped;
                self.phase = Phase::Available(r.clone());
                if announce {
                    Outcome::Announce(r)
                } else {
                    Outcome::Quiet
                }
            }
            None => {
                self.phase = Phase::UpToDate;
                Outcome::Quiet
            }
        }
    }

    /// A step failed (`key`: an i18n key saying why). A found release is
    /// kept so Studio can offer it again.
    pub fn failed(&mut self, key: &'static str) {
        self.trigger = None;
        let release = self.release().cloned();
        self.phase = Phase::Failed { key, release };
    }

    /// The release found by the last check (available, downloading, …).
    pub fn release(&self) -> Option<&Release> {
        match &self.phase {
            Phase::Available(r) | Phase::Installing(r) => Some(r),
            Phase::Downloading { release, .. } => Some(release),
            Phase::Failed { release, .. } => release.as_ref(),
            _ => None,
        }
    }

    /// Start installing the found release; `None` when there is none or
    /// something is in flight.
    pub fn begin_install(&mut self) -> Option<Release> {
        if self.busy() {
            return None;
        }
        let r = self.release()?.clone();
        self.phase = Phase::Downloading { release: r.clone(), got: 0, total: 0 };
        Some(r)
    }

    /// Download progress (ignored unless downloading).
    pub fn progress(&mut self, got: u64, total: u64) {
        if let Phase::Downloading { got: g, total: t, .. } = &mut self.phase {
            *g = got;
            *t = total;
        }
    }

    /// The download's fraction 0..=1, if known.
    pub fn fraction(&self) -> Option<f32> {
        match &self.phase {
            Phase::Downloading { got, total, .. } if *total > 0 => Some((*got as f64 / *total as f64).clamp(0.0, 1.0) as f32),
            _ => None,
        }
    }

    /// Verified and handed to the installer.
    pub fn installing(&mut self) {
        if let Phase::Downloading { release, .. } = &self.phase {
            self.phase = Phase::Installing(release.clone());
        }
    }

    /// The download / install stopped without an error to show (the
    /// fallback opened the DMG): back to "available".
    pub fn settle(&mut self) {
        if let Some(r) = self.release().cloned() {
            self.phase = Phase::Available(r);
        }
    }

    /// Put a demo release in place (`--demo-update`; no network).
    pub fn demo(&mut self, r: Release) {
        self.phase = Phase::Available(r);
        self.trigger = None;
    }
}

// ---------------------------------------------------------------- schedule

/// How often the automatic check runs.
pub const INTERVAL_SECS: f64 = 24.0 * 3600.0;
/// Spread of the jitter around [`INTERVAL_SECS`] (±).
pub const JITTER_SECS: f64 = 3600.0;
/// The first check after launch waits this long, plus up to [`LAUNCH_JITTER_SECS`]
/// (the network may still be coming up at login).
pub const LAUNCH_DELAY_SECS: f64 = 20.0;
pub const LAUNCH_JITTER_SECS: f64 = 40.0;

/// A cheap, well-spread 0..1 from a seed (no RNG crate): SplitMix64.
pub fn unit(seed: u64) -> f64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64
}

/// Seconds until the next automatic check (24 h ± 1 h).
pub fn next_delay(seed: u64) -> f64 {
    INTERVAL_SECS + (unit(seed) * 2.0 - 1.0) * JITTER_SECS
}

/// Seconds after launch before the first automatic check.
pub fn launch_delay(seed: u64) -> f64 {
    LAUNCH_DELAY_SECS + unit(seed) * LAUNCH_JITTER_SECS
}

/// A seed from the clock and the process id.
pub fn seed() -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    t ^ (u64::from(std::process::id()) << 32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(v: &str) -> Release {
        let json = include_str!("../testdata/release-v0.2.0.json").replace("0.2.0", v);
        crate::release::parse(&json).unwrap().unwrap()
    }

    fn cur() -> Version {
        Version::parse("0.2.0").unwrap()
    }

    #[test]
    fn auto_check_announces_a_newer_version_once() {
        let mut u = Updater::default();
        assert!(u.begin_check(Trigger::Auto));
        assert!(!u.begin_check(Trigger::Auto), "one in flight");
        assert!(!u.begin_check(Trigger::Manual), "one in flight");
        let out = u.checked(Some(release("0.3.0")), &cur(), "", "");
        assert_eq!(out, Outcome::Announce(release("0.3.0")));
        assert_eq!(u.phase(), &Phase::Available(release("0.3.0")));
        // Already announced: quiet.
        assert!(u.begin_check(Trigger::Auto));
        assert_eq!(u.checked(Some(release("0.3.0")), &cur(), "0.3.0", ""), Outcome::Quiet);
        // A newer one again: announced.
        assert!(u.begin_check(Trigger::Auto));
        assert!(matches!(u.checked(Some(release("0.3.1")), &cur(), "0.3.0", ""), Outcome::Announce(_)));
    }

    #[test]
    fn skipped_and_manual_checks_stay_quiet() {
        let mut u = Updater::default();
        u.begin_check(Trigger::Auto);
        assert_eq!(u.checked(Some(release("0.3.0")), &cur(), "", "0.3.0"), Outcome::Quiet);
        assert!(matches!(u.phase(), Phase::Available(_)), "Studio still offers it");
        u.begin_check(Trigger::Manual);
        assert_eq!(u.checked(Some(release("0.4.0")), &cur(), "", ""), Outcome::Quiet);
    }

    #[test]
    fn same_or_older_is_up_to_date() {
        let mut u = Updater::default();
        for v in ["0.2.0", "0.1.0"] {
            u.begin_check(Trigger::Auto);
            assert_eq!(u.checked(Some(release(v)), &cur(), "", ""), Outcome::Quiet);
            assert_eq!(u.phase(), &Phase::UpToDate);
        }
        u.begin_check(Trigger::Manual);
        u.checked(None, &cur(), "", "");
        assert_eq!(u.phase(), &Phase::UpToDate);
    }

    #[test]
    fn install_flow() {
        let mut u = Updater::default();
        assert_eq!(u.begin_install(), None, "nothing found yet");
        u.begin_check(Trigger::Manual);
        u.checked(Some(release("0.3.0")), &cur(), "", "");
        let r = u.begin_install().expect("install");
        assert_eq!(r.version.to_string(), "0.3.0");
        assert!(u.busy());
        assert_eq!(u.begin_install(), None, "one install at a time");
        assert!(!u.begin_check(Trigger::Auto), "no check during an install");
        assert_eq!(u.fraction(), None);
        u.progress(50, 200);
        assert_eq!(u.fraction(), Some(0.25));
        u.installing();
        assert!(matches!(u.phase(), Phase::Installing(_)));
        u.failed("update.error.install");
        assert_eq!(u.phase(), &Phase::Failed { key: "update.error.install", release: Some(release("0.3.0")) });
        assert!(!u.busy());
        // Retry from the failure.
        assert!(u.begin_install().is_some());
        u.settle();
        assert_eq!(u.phase(), &Phase::Available(release("0.3.0")));
    }

    #[test]
    fn failed_check_has_no_release() {
        let mut u = Updater::default();
        u.begin_check(Trigger::Auto);
        u.failed("update.error.network");
        assert_eq!(u.phase(), &Phase::Failed { key: "update.error.network", release: None });
        assert_eq!(u.begin_install(), None);
        assert!(u.begin_check(Trigger::Manual));
    }

    #[test]
    fn schedule_is_jittered_within_bounds() {
        let mut seen = std::collections::HashSet::new();
        for s in 0..1000u64 {
            let d = next_delay(s);
            assert!((INTERVAL_SECS - JITTER_SECS..=INTERVAL_SECS + JITTER_SECS).contains(&d));
            let l = launch_delay(s);
            assert!((LAUNCH_DELAY_SECS..=LAUNCH_DELAY_SECS + LAUNCH_JITTER_SECS).contains(&l));
            seen.insert((d / 60.0) as u64);
        }
        assert!(seen.len() > 60, "spread out, not constant");
    }
}
