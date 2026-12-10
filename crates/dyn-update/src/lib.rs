//! In-app updates for 22nd Dynamic, shared by the macOS and Windows apps.
//!
//! - [`version`]: strict SemVer parse / compare (the running version is
//!   `CARGO_PKG_VERSION`).
//! - [`release`]: the GitHub `releases/latest` JSON → the version, the page,
//!   the notes' first line, and this platform's asset + `.minisig` by fixed
//!   name only.
//! - [`hosts`]: the download host allow-list.
//! - [`verify`]: minisign signature check against [`PUBLIC_KEY`] (compiled
//!   in; the secret key lives outside the repository, see
//!   `packaging/sign-update.sh`). No signature, no install.
//! - [`state`]: the updater's state machine and the check schedule.
//! - [`net`] (feature `net`): the check (ETag, timeouts, size cap) and the
//!   streaming download (redirects only to allowed hosts).
//! - [`mac`] (macOS): the install steps (mount, check the bundle, copy,
//!   relaunch script).
//! - [`archive`]: the Windows zip's defensive reader and extractor.
//! - [`win`]: the Windows install plan (names, the package check, argument
//!   quoting, the `--apply-update` swap and its rollback), pure and tested
//!   everywhere; `app-win` supplies the Win32 calls.
//!
//! Nothing here runs anything taken from the release (notes, names, URLs):
//! names are rebuilt from a validated version, paths are passed to tools as
//! separate arguments.

pub mod archive;
pub mod hosts;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(feature = "net")]
pub mod net;
pub mod release;
pub mod state;
pub mod verify;
pub mod version;
pub mod win;

pub use release::{Platform, Release};
pub use state::{Outcome, Phase, Trigger, Updater};
pub use version::Version;

/// The repository releases come from.
pub const REPO: &str = "tiendat2204/22nd-dynamic";
/// The API asked for the latest release.
pub const API_URL: &str = "https://api.github.com/repos/tiendat2204/22nd-dynamic/releases/latest";
/// The app's bundle identifier (macOS), checked on the downloaded bundle.
pub const BUNDLE_ID: &str = "io.github.tiendat2204.22nd-dynamic";
/// The app bundle's name inside the DMG.
pub const APP_NAME: &str = "22nd Dynamic.app";

/// The release signing key (minisign, Ed25519), public half. Its file form
/// is `update-signing.pub` next to this crate's manifest.
pub const PUBLIC_KEY: &str = "RWQhkWljHVBTsghmAatYnaO0mWfHQiK6I7bIPRoUT1DUHAEe1Tr4DrT3";

/// The running version.
pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("the workspace version is strict SemVer")
}

/// `22nd-Dynamic/<version>`.
pub fn user_agent() -> String {
    format!("22nd-Dynamic/{}", env!("CARGO_PKG_VERSION"))
}

/// The releases page (the fallback for "Update" when the app cannot install).
pub fn releases_page() -> String {
    format!("https://github.com/{REPO}/releases")
}

/// Where the check goes and which download hosts are allowed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub api: String,
    pub allow: hosts::Allow,
}

impl Default for Endpoint {
    fn default() -> Self {
        Endpoint { api: API_URL.into(), allow: hosts::Allow::Release }
    }
}

impl Endpoint {
    /// The real API, or — in a build with debug assertions only — a local
    /// fake release named by `DYN_UPDATE_API=http://127.0.0.1:<port>/…`
    /// (end-to-end tests). A release build ignores the variable.
    pub fn from_env() -> Endpoint {
        if cfg!(debug_assertions) {
            if let Ok(api) = std::env::var("DYN_UPDATE_API") {
                let local = hosts::parts(&api).is_some_and(|p| p.scheme == "http" && p.host == "127.0.0.1" && p.port.is_some());
                if local {
                    return Endpoint { api, allow: hosts::Allow::LocalTest };
                }
            }
        }
        Endpoint::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_version_parses() {
        assert_eq!(current_version().to_string(), env!("CARGO_PKG_VERSION"));
        assert!(user_agent().starts_with("22nd-Dynamic/"));
    }

    #[test]
    fn public_key_file_matches_the_constant() {
        let file = include_str!("../update-signing.pub");
        let key = file.lines().nth(1).unwrap_or("").trim();
        assert_eq!(key, PUBLIC_KEY);
        assert!(file.starts_with("untrusted comment:"));
    }

    #[test]
    fn endpoint_defaults_to_github() {
        let e = Endpoint::default();
        assert_eq!(e.api, API_URL);
        assert_eq!(e.allow, hosts::Allow::Release);
        assert!(hosts::parts(API_URL).is_some_and(|p| p.host == "api.github.com" && p.scheme == "https"));
    }
}
