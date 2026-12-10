//! Strict SemVer 2.0 versions: parse and compare.
//!
//! A version string from the network is used in file names and paths (the
//! asset name, the cache folder), so it is accepted only in the strict form
//! `MAJOR.MINOR.PATCH[-PRE]`: ASCII digits without leading zeros, an optional
//! pre-release of dot-separated `[0-9A-Za-z-]` identifiers, at most
//! [`MAX_LEN`] characters. Build metadata (`+…`) is refused: it adds nothing
//! to ordering and only widens what a path may contain.

use std::cmp::Ordering;
use std::fmt;

/// Longest version string accepted.
pub const MAX_LEN: usize = 64;

/// A parsed version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// Pre-release identifiers (`rc.1` → `["rc", "1"]`); empty for a release.
    pub pre: Vec<String>,
}

impl Version {
    /// Parse `s` strictly (no `v` prefix, no spaces, no build metadata).
    pub fn parse(s: &str) -> Option<Version> {
        if s.is_empty() || s.len() > MAX_LEN || !s.is_ascii() {
            return None;
        }
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (s, None),
        };
        let mut nums = core.split('.');
        let major = numeric(nums.next()?)?;
        let minor = numeric(nums.next()?)?;
        let patch = numeric(nums.next()?)?;
        if nums.next().is_some() {
            return None;
        }
        let pre = match pre {
            None => Vec::new(),
            Some(p) => {
                let ids: Vec<String> = p.split('.').map(str::to_string).collect();
                for id in &ids {
                    let ok = !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
                    // A numeric identifier has no leading zero.
                    let numeric_bad = id.bytes().all(|b| b.is_ascii_digit()) && id.len() > 1 && id.starts_with('0');
                    if !ok || numeric_bad {
                        return None;
                    }
                }
                ids
            }
        };
        Some(Version { major, minor, patch, pre })
    }

    /// A release tag (`v0.3.0` or `0.3.0`) as a version.
    pub fn from_tag(tag: &str) -> Option<Version> {
        Version::parse(tag.strip_prefix('v').unwrap_or(tag))
    }

    /// A pre-release (`0.3.0-rc.1`).
    pub fn is_pre(&self) -> bool {
        !self.pre.is_empty()
    }
}

fn numeric(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) || (s.len() > 1 && s.starts_with('0')) {
        return None;
    }
    s.parse().ok()
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.pre.is_empty() {
            write!(f, "-{}", self.pre.join("."))?;
        }
        Ok(())
    }
}

impl Ord for Version {
    /// SemVer precedence: numbers, then a release beats its pre-releases,
    /// then pre-release identifiers left to right (numeric < alphanumeric,
    /// numbers by value, text in ASCII order, fewer identifiers first).
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (a, b) in self.pre.iter().zip(&other.pre) {
                        let o = match (a.parse::<u64>(), b.parse::<u64>()) {
                            (Ok(x), Ok(y)) => x.cmp(&y),
                            (Ok(_), Err(_)) => Ordering::Less,
                            (Err(_), Ok(_)) => Ordering::Greater,
                            (Err(_), Err(_)) => a.cmp(b),
                        };
                        if o != Ordering::Equal {
                            return o;
                        }
                    }
                    self.pre.len().cmp(&other.pre.len())
                }
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Whether `candidate` is newer than `current` (both strict versions; an
/// unparsable one is never newer).
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (Version::parse(candidate), Version::parse(current)) {
        (Some(c), Some(cur)) => c > cur,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap_or_else(|| panic!("{s} should parse"))
    }

    #[test]
    fn parses_strictly() {
        assert_eq!(v("0.3.0"), Version { major: 0, minor: 3, patch: 0, pre: vec![] });
        assert_eq!(v("1.2.3-rc.1").pre, ["rc", "1"]);
        for bad in [
            "", "1", "1.2", "1.2.3.4", "01.2.3", "1.02.3", "1.2.03", "v1.2.3", " 1.2.3", "1.2.3 ", "1.2.3+build", "1.2.3-",
            "1.2.3-rc..1", "1.2.3-rc.01", "1.2.3-r/c", "1.2.3-../x", "1.2.-3", "a.b.c", "1.2.3-ü", "1.2.99999999999999999999",
        ] {
            assert!(Version::parse(bad).is_none(), "{bad:?} must be refused");
        }
        assert!(Version::parse(&format!("1.2.3-{}", "a".repeat(70))).is_none(), "too long");
    }

    #[test]
    fn tags() {
        assert_eq!(Version::from_tag("v0.3.0"), Some(v("0.3.0")));
        assert_eq!(Version::from_tag("0.3.0"), Some(v("0.3.0")));
        assert_eq!(Version::from_tag("vv0.3.0"), None);
        assert_eq!(Version::from_tag("release-0.3.0"), None);
    }

    #[test]
    fn orders_by_semver_precedence() {
        // The spec's own example chain.
        let chain = [
            "1.0.0-alpha", "1.0.0-alpha.1", "1.0.0-alpha.beta", "1.0.0-beta", "1.0.0-beta.2", "1.0.0-beta.11", "1.0.0-rc.1", "1.0.0",
        ];
        for w in chain.windows(2) {
            assert!(v(w[0]) < v(w[1]), "{} < {}", w[0], w[1]);
        }
        assert!(v("0.10.0") > v("0.9.9"));
        assert!(v("0.2.10") > v("0.2.9"));
        assert!(v("1.0.0") > v("0.99.99"));
        assert_eq!(v("0.3.0").cmp(&v("0.3.0")), Ordering::Equal);
    }

    #[test]
    fn newer() {
        assert!(is_newer("0.3.0", "0.2.0"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
        assert!(is_newer("0.3.0", "0.3.0-rc.1"));
        assert!(!is_newer("garbage", "0.2.0"));
        assert!(!is_newer("0.3.0", "garbage"));
    }

    #[test]
    fn displays_round_trip() {
        for s in ["0.3.0", "1.2.3-rc.1", "10.0.0-beta-2.x"] {
            assert_eq!(v(s).to_string(), s);
        }
    }
}
