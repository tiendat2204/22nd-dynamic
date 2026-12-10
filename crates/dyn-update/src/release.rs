//! The GitHub "latest release" JSON: the version, the page, the notes' first
//! line and this platform's asset with its `.minisig`.
//!
//! Nothing from the JSON is ever executed or put in a path unchecked: the tag
//! must be a strict version ([`Version`]), an asset is picked only by its
//! fixed name ([`asset_name`]) and only from an allowed host
//! ([`hosts::allowed`]), and the notes are only shown (one cleaned line).

use serde::Deserialize;

use crate::hosts::{self, Allow};
use crate::version::Version;

/// Largest API response read (the v0.2.0 release is ~6 KB).
pub const MAX_JSON: u64 = 512 * 1024;
/// Characters of the notes' first line kept for the card.
pub const NOTE_MAX: usize = 90;

/// Which build an update is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    /// `22nd-Dynamic-<ver>.dmg` (universal).
    Mac,
    /// `22nd-Dynamic-windows-x64-<ver>.zip` (`release.yml`, `build-windows.ps1`).
    Windows,
}

impl Platform {
    /// The platform this is built for.
    pub const fn current() -> Platform {
        if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::Mac
        }
    }

    /// Largest download accepted.
    pub const fn max_bytes(self) -> u64 {
        match self {
            Platform::Mac => 200 * 1024 * 1024,
            Platform::Windows => 100 * 1024 * 1024,
        }
    }
}

/// The release asset's file name for `version` (fixed patterns only).
pub fn asset_name(platform: Platform, version: &Version) -> String {
    match platform {
        Platform::Mac => format!("22nd-Dynamic-{version}.dmg"),
        Platform::Windows => format!("22nd-Dynamic-windows-x64-{version}.zip"),
    }
}

/// The signature's file name for an asset.
pub fn sig_name(asset: &str) -> String {
    format!("{asset}.minisig")
}

/// A downloadable file of the release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

/// A published, non-prerelease release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// The release page (`https://github.com/<repo>/releases/tag/<tag>`).
    pub page: String,
    /// The notes' first meaningful line, cleaned ([`first_line`]); may be empty.
    pub note: String,
    assets: Vec<Asset>,
}

/// This platform's download and its signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    pub asset: Asset,
    pub sig: Asset,
}

/// Why a response was not a usable release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    Json,
    /// The tag is not a strict version.
    Tag,
}

#[derive(Deserialize)]
struct RawRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<RawAsset>,
}

#[derive(Deserialize)]
struct RawAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// Parse a `releases/latest` response. `Ok(None)`: a draft or a pre-release
/// (never offered), or a pre-release version tag.
pub fn parse(json: &str) -> Result<Option<Release>, ParseError> {
    let raw: RawRelease = serde_json::from_str(json).map_err(|_| ParseError::Json)?;
    let version = Version::from_tag(&raw.tag_name).ok_or(ParseError::Tag)?;
    if raw.draft || raw.prerelease || version.is_pre() {
        return Ok(None);
    }
    let page = if valid_page(&raw.html_url) { raw.html_url } else { crate::releases_page() };
    let assets = raw.assets.into_iter().map(|a| Asset { name: a.name, url: a.browser_download_url, size: a.size }).collect();
    Ok(Some(Release { version, page, note: first_line(raw.body.as_deref().unwrap_or("")), assets }))
}

/// Only this repository's release pages are opened.
fn valid_page(url: &str) -> bool {
    url.starts_with(&format!("{}/tag/", crate::releases_page())) && hosts::parts(url).is_some()
}

impl Release {
    /// A made-up release for `--demo-update` (no assets: never installable).
    pub fn demo(version: Version, note: &str) -> Release {
        let page = format!("{}/tag/v{version}", crate::releases_page());
        Release { version, page, note: first_line(note), assets: Vec::new() }
    }

    /// The asset named exactly `name`, from an allowed host and whose URL
    /// ends in that name.
    fn find(&self, name: &str, allow: Allow) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name == name && hosts::allowed(&a.url, allow) && hosts::file_name(&a.url) == Some(name))
    }

    /// The platform's asset and its `.minisig`, both required: a release
    /// without a signature is not installable.
    pub fn download(&self, platform: Platform, allow: Allow) -> Option<Download> {
        let name = asset_name(platform, &self.version);
        let asset = self.find(&name, allow)?.clone();
        let sig = self.find(&sig_name(&name), allow)?.clone();
        Some(Download { asset, sig })
    }
}

/// The notes' first line worth showing: headings, the version's own title,
/// badges and empty lines skipped; Markdown emphasis, code and links reduced
/// to their text; control characters dropped; at most [`NOTE_MAX`]
/// characters (an ellipsis when cut).
pub fn first_line(body: &str) -> String {
    for line in body.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') || l.starts_with("![") || l.starts_with("<") || l.starts_with("---") {
            continue;
        }
        let l = l.trim_start_matches(['-', '*', '>', ' ']);
        let text = plain(l);
        if text.is_empty() {
            continue;
        }
        return shorten(&text, NOTE_MAX);
    }
    String::new()
}

/// Markdown inline syntax off: `[text](url)` → text, `**`, `__`, `` ` `` gone.
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find("](").and_then(|close| after[close + 2..].find(')').map(|end| (close, close + 2 + end))) {
            Some((close, end)) => {
                out.push_str(&after[..close]);
                rest = &after[end + 1..];
            }
            None => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    let out = out.replace("**", "").replace("__", "").replace('`', "");
    let cleaned: String = out.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max - 1).collect::<String>().trim_end())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../testdata/release-v0.2.0.json");

    /// The real v0.2.0 response with its tag (and asset names) moved to `to`.
    fn bumped(to: &str) -> String {
        SAMPLE.replace("0.2.0", to)
    }

    fn with_sigs(json: &str, version: &str) -> String {
        // Add `.minisig` assets next to the real ones (v0.2.0 had none).
        let mut v: serde_json::Value = serde_json::from_str(json).unwrap();
        let assets = v["assets"].as_array_mut().unwrap();
        for name in [format!("22nd-Dynamic-{version}.dmg.minisig"), format!("22nd-Dynamic-windows-x64-{version}.zip"), format!("22nd-Dynamic-windows-x64-{version}.zip.minisig")] {
            assets.push(serde_json::json!({
                "name": name,
                "size": 300,
                "browser_download_url": format!("https://github.com/tiendat2204/22nd-dynamic/releases/download/v{version}/{name}"),
            }));
        }
        serde_json::to_string_pretty(&v).unwrap()
    }

    #[test]
    fn parses_the_real_v0_2_0_response() {
        let r = parse(SAMPLE).unwrap().expect("a release");
        assert_eq!(r.version.to_string(), "0.2.0");
        assert_eq!(r.page, "https://github.com/tiendat2204/22nd-dynamic/releases/tag/v0.2.0");
        assert_eq!(r.note, "A native Dynamic Island for macOS (and Windows, preview) — written in Rust.");
        // v0.2.0 published no signature: nothing installable.
        assert_eq!(r.download(Platform::Mac, Allow::Release), None);
        assert_eq!(r.assets.len(), 2);
    }

    #[test]
    fn picks_the_platform_asset_and_its_signature() {
        let r = parse(&with_sigs(&bumped("0.3.0"), "0.3.0")).unwrap().unwrap();
        let mac = r.download(Platform::Mac, Allow::Release).expect("mac");
        assert_eq!(mac.asset.name, "22nd-Dynamic-0.3.0.dmg");
        assert_eq!(mac.sig.name, "22nd-Dynamic-0.3.0.dmg.minisig");
        assert!(mac.asset.size > 1_000_000);
        let win = r.download(Platform::Windows, Allow::Release).expect("windows");
        assert_eq!(win.asset.name, "22nd-Dynamic-windows-x64-0.3.0.zip");
        assert_eq!(win.sig.name, "22nd-Dynamic-windows-x64-0.3.0.zip.minisig");
    }

    #[test]
    fn refuses_assets_from_elsewhere_or_misnamed() {
        let json = with_sigs(&bumped("0.3.0"), "0.3.0");
        // Same name, another host.
        let evil = json.replace(
            "https://github.com/tiendat2204/22nd-dynamic/releases/download/v0.3.0/22nd-Dynamic-0.3.0.dmg\"",
            "https://evil.example/22nd-Dynamic-0.3.0.dmg\"",
        );
        assert_ne!(evil, json);
        assert_eq!(parse(&evil).unwrap().unwrap().download(Platform::Mac, Allow::Release), None);
        // The URL's file is not the asset's name.
        let swapped = json.replace("download/v0.3.0/22nd-Dynamic-0.3.0.dmg\"", "download/v0.3.0/other.dmg\"");
        assert_eq!(parse(&swapped).unwrap().unwrap().download(Platform::Mac, Allow::Release), None);
        // A look-alike name is not picked.
        let lookalike = json.replace("\"name\": \"22nd-Dynamic-0.3.0.dmg\"", "\"name\": \"22nd-Dynamic-0.3.0.dmg.app\"");
        assert_eq!(parse(&lookalike).unwrap().unwrap().download(Platform::Mac, Allow::Release), None);
    }

    #[test]
    fn skips_drafts_and_prereleases() {
        let draft = SAMPLE.replace("\"draft\": false", "\"draft\": true");
        assert_eq!(parse(&draft), Ok(None));
        let pre = SAMPLE.replace("\"prerelease\": false", "\"prerelease\": true");
        assert_eq!(parse(&pre), Ok(None));
        let pre_tag = SAMPLE.replace("\"tag_name\": \"v0.2.0\"", "\"tag_name\": \"v0.3.0-rc.1\"");
        assert_eq!(parse(&pre_tag), Ok(None));
    }

    #[test]
    fn refuses_bad_tags_and_json() {
        let bad = SAMPLE.replace("\"tag_name\": \"v0.2.0\"", "\"tag_name\": \"v0.3.0/../../x\"");
        assert_eq!(parse(&bad), Err(ParseError::Tag));
        assert_eq!(parse("{"), Err(ParseError::Json));
        assert_eq!(parse("{\"message\":\"API rate limit exceeded\"}"), Err(ParseError::Json));
    }

    #[test]
    fn foreign_pages_fall_back_to_the_releases_page() {
        let evil = SAMPLE.replace("https://github.com/tiendat2204/22nd-dynamic/releases/tag/v0.2.0", "https://evil.example/");
        assert_eq!(parse(&evil).unwrap().unwrap().page, crate::releases_page());
    }

    #[test]
    fn first_lines() {
        assert_eq!(first_line("## 22nd Dynamic 0.3.0\n\nFaster **lyrics** and a [new card](https://x.y).\nMore."), "Faster lyrics and a new card.");
        assert_eq!(first_line("- `Update` button\n"), "Update button");
        assert_eq!(first_line("\n\n"), "");
        assert_eq!(first_line("# Only a heading"), "");
        assert_eq!(first_line("a\u{7}b\tc"), "a b c");
        let long = "x".repeat(200);
        let s = first_line(&long);
        assert_eq!(s.chars().count(), NOTE_MAX);
        assert!(s.ends_with('…'));
        assert_eq!(first_line("[unclosed link"), "[unclosed link");
    }
}
