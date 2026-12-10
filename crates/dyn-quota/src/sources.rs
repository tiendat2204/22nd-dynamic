//! Claude Code's stored login and the usage endpoint, behind traits so tests use fakes.

use dyn_core::quota::{self, ClaudeToken, CLAUDE_USAGE_BETA, CLAUDE_USAGE_URL};
use std::path::PathBuf;
use std::time::Duration;

/// Where Claude Code's OAuth token is read from.
pub trait TokenSource: Send {
    /// The current token, or `None` (signed out, no access, unreadable). Must never log it.
    fn read(&self) -> Option<ClaudeToken>;
}

/// No login (tests; or a platform without a store).
pub struct NoToken;

impl TokenSource for NoToken {
    fn read(&self) -> Option<ClaudeToken> {
        None
    }
}

/// Claude Code's credentials file (`~/.claude/.credentials.json`: Windows, Linux, and older
/// macOS installs).
pub struct FileToken(pub PathBuf);

impl TokenSource for FileToken {
    fn read(&self) -> Option<ClaudeToken> {
        // Small file; refuse anything that is not.
        let meta = std::fs::metadata(&self.0).ok()?;
        if meta.len() > 64 * 1024 {
            return None;
        }
        quota::parse_claude_credentials(&std::fs::read_to_string(&self.0).ok()?)
    }
}

/// The first source that has a token.
pub(crate) struct Chain(pub Box<dyn TokenSource>, pub Box<dyn TokenSource>);

impl TokenSource for Chain {
    fn read(&self) -> Option<ClaudeToken> {
        self.0.read().or_else(|| self.1.read())
    }
}

/// Claude Code's macOS Keychain item, read with `/usr/bin/security find-generic-password -s
/// <service> -w`. Claude Code writes the item through `security`, so `security` stays in its
/// access list and the read does not prompt (codex-island, MIT); the secret comes back on a
/// pipe into memory only.
pub struct KeychainToken {
    /// `Claude Code-credentials` (Claude Code's service name).
    pub service: String,
    pub tool: PathBuf,
}

impl Default for KeychainToken {
    fn default() -> Self {
        KeychainToken { service: "Claude Code-credentials".into(), tool: PathBuf::from("/usr/bin/security") }
    }
}

impl TokenSource for KeychainToken {
    fn read(&self) -> Option<ClaudeToken> {
        use std::process::{Command, Stdio};
        let out = Command::new(&self.tool)
            .args(["find-generic-password", "-s", &self.service, "-w"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() || out.stdout.len() > 256 * 1024 {
            return None;
        }
        let text = String::from_utf8(out.stdout).ok()?;
        quota::parse_claude_credentials(&text)
    }
}

/// One usage request's outcome.
#[derive(Debug, Clone, PartialEq)]
pub enum Fetch {
    /// HTTP 200 and its body.
    Body(String),
    /// HTTP 401 / 403: the token is stale or lacks the `user:profile` scope.
    Unauthorized,
    /// HTTP 429, with `Retry-After` when given.
    RateLimited(Option<Duration>),
    /// Anything else (offline, 5xx): a short reason without the token or body.
    Failed(String),
}

/// The usage endpoint.
pub trait UsageHttp: Send {
    fn get_usage(&self, token: &ClaudeToken) -> Fetch;
}

/// Our User-Agent for the usage request.
const USER_AGENT: &str = "22nd-Dynamic-quota/0.1";

/// The real client: `GET` [`CLAUDE_USAGE_URL`] over HTTPS, no redirects (the token never goes
/// anywhere else), short timeouts.
pub struct UreqHttp;

impl UsageHttp for UreqHttp {
    fn get_usage(&self, token: &ClaudeToken) -> Fetch {
        debug_assert!(CLAUDE_USAGE_URL.starts_with("https://api.anthropic.com/"));
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .redirects(0)
            .user_agent(USER_AGENT)
            .build();
        let res = agent
            .get(CLAUDE_USAGE_URL)
            .set("Authorization", &token.bearer())
            .set("anthropic-beta", CLAUDE_USAGE_BETA)
            .set("Accept", "application/json")
            .call();
        match res {
            Ok(r) => match r.into_string() {
                Ok(body) => Fetch::Body(body),
                Err(_) => Fetch::Failed("unreadable body".into()),
            },
            Err(ureq::Error::Status(401 | 403, _)) => Fetch::Unauthorized,
            Err(ureq::Error::Status(429, r)) => {
                Fetch::RateLimited(r.header("retry-after").and_then(|v| v.trim().parse::<u64>().ok()).map(Duration::from_secs))
            }
            Err(ureq::Error::Status(code, _)) => Fetch::Failed(format!("HTTP {code}")),
            Err(ureq::Error::Transport(t)) => Fetch::Failed(format!("{:?}", t.kind())),
        }
    }
}
