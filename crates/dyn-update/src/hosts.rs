//! Where downloads may come from: an `https` URL on one of GitHub's release
//! hosts, nothing else (redirects are followed only to these, see `net`).
//!
//! `github.com` serves `browser_download_url`; it redirects to
//! `release-assets.githubusercontent.com` today and to
//! `objects.githubusercontent.com` before 2025. The API itself is only ever
//! asked at [`crate::API_URL`] (`api.github.com`), with no redirects.

/// The asset hosts.
pub const ASSET_HOSTS: [&str; 3] = ["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];

/// Which URLs are allowed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Allow {
    /// `https` on [`ASSET_HOSTS`] (port 443).
    #[default]
    Release,
    /// Also `http://127.0.0.1:<port>` — the debug-only local fake release
    /// (`DYN_UPDATE_API`, see `crate::Endpoint::from_env`); never in a
    /// release build.
    LocalTest,
}

/// A URL split into the parts the allow-list looks at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parts<'a> {
    pub scheme: &'a str,
    pub host: &'a str,
    pub port: Option<u16>,
    /// From the first `/` (query and fragment removed); `/` when empty.
    pub path: &'a str,
}

/// Split an absolute `scheme://host[:port][/path][?query][#frag]` URL.
/// Refuses user info (`user@host`), IPv6 literals, empty hosts, spaces,
/// backslashes and non-ASCII (a host is compared byte for byte).
pub fn parts(url: &str) -> Option<Parts<'_>> {
    if !url.is_ascii() || url.bytes().any(|b| b <= b' ' || b == b'\\' || b == 0x7f) {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.is_empty() || authority.contains('@') || authority.contains('[') {
        return None;
    }
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p.parse::<u16>().ok()?)),
        None => (authority, None),
    };
    if host.is_empty() {
        return None;
    }
    let path = tail.split(['?', '#']).next().unwrap_or("");
    let path = if path.is_empty() { "/" } else { path };
    Some(Parts { scheme, host, port, path })
}

/// Whether a download may be fetched from (or redirected to) `url`.
pub fn allowed(url: &str, allow: Allow) -> bool {
    let Some(p) = parts(url) else { return false };
    let release = p.scheme == "https" && p.port.is_none_or(|port| port == 443) && ASSET_HOSTS.contains(&p.host);
    let local = allow == Allow::LocalTest && p.scheme == "http" && p.host == "127.0.0.1" && p.port.is_some();
    release || local
}

/// The URL's last path segment (the file name), if any.
pub fn file_name(url: &str) -> Option<&str> {
    let p = parts(url)?;
    p.path.rsplit('/').next().filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DMG: &str = "https://github.com/tiendat2204/22nd-dynamic/releases/download/v0.3.0/22nd-Dynamic-0.3.0.dmg";

    #[test]
    fn release_hosts_pass() {
        assert!(allowed(DMG, Allow::Release));
        assert!(allowed("https://objects.githubusercontent.com/github-production-release-asset-2e65be/1?X-Amz=1", Allow::Release));
        assert!(allowed("https://release-assets.githubusercontent.com/github-production-release-asset/1/2?sp=r&sig=x", Allow::Release));
        assert!(allowed("https://github.com:443/a/b", Allow::Release));
    }

    #[test]
    fn everything_else_is_refused() {
        for bad in [
            "http://github.com/a/b.dmg",
            "https://evil.com/github.com/a.dmg",
            "https://github.com.evil.com/a.dmg",
            "https://evilgithub.com/a.dmg",
            "https://api.github.com/repos/x",
            "https://raw.githubusercontent.com/x/y/z.dmg",
            "https://user@github.com/a.dmg",
            "https://github.com@evil.com/a.dmg",
            "https://github.com:8443/a.dmg",
            "https://GITHUB.com/a.dmg",
            "https://[::1]/a.dmg",
            "https:///a.dmg",
            "github.com/a.dmg",
            "file:///Applications/x.dmg",
            "https://github.com/a b.dmg",
            "https://github.com\\@evil.com/a.dmg",
            "https://gíthub.com/a.dmg",
            "ftp://github.com/a.dmg",
            "",
        ] {
            assert!(!allowed(bad, Allow::Release), "{bad:?} must be refused");
        }
    }

    #[test]
    fn local_test_only_when_asked() {
        let local = "http://127.0.0.1:8765/v0.3.0/22nd-Dynamic-0.3.0.dmg";
        assert!(!allowed(local, Allow::Release));
        assert!(allowed(local, Allow::LocalTest));
        assert!(!allowed("http://localhost:8765/x.dmg", Allow::LocalTest));
        assert!(!allowed("http://127.0.0.1/x.dmg", Allow::LocalTest), "needs an explicit port");
        assert!(!allowed("http://10.0.0.2:80/x.dmg", Allow::LocalTest));
        // The release hosts still pass in test mode.
        assert!(allowed(DMG, Allow::LocalTest));
    }

    #[test]
    fn file_names() {
        assert_eq!(file_name(DMG), Some("22nd-Dynamic-0.3.0.dmg"));
        assert_eq!(file_name("https://github.com/a/b.zip?x=1#y"), Some("b.zip"));
        assert_eq!(file_name("https://github.com/a/"), None);
        assert_eq!(file_name("https://github.com"), None);
    }
}
