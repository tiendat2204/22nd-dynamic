//! Claude Code's stored login and the usage endpoint, behind traits so tests use fakes.

use dyn_core::quota::{self, ClaudeToken, Zeroizing, CLAUDE_USAGE_BETA, CLAUDE_USAGE_URL};
use std::path::PathBuf;
use std::time::Duration;

/// What a token store answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenRead {
    Found(ClaudeToken),
    /// No login there (signed out, no item, no file, unusable content): try again later.
    Missing,
    /// The store refused (Keychain access denied, the read timed out): do not ask again
    /// until the user switches the setting or presses Refresh.
    Refused,
}

/// Where Claude Code's OAuth token is read from.
pub trait TokenSource: Send {
    /// The current token. Must never log it.
    fn read(&self) -> TokenRead;
}

/// No login (tests; or a platform without a store).
pub struct NoToken;

impl TokenSource for NoToken {
    fn read(&self) -> TokenRead {
        TokenRead::Missing
    }
}

/// Claude Code's credentials file (`~/.claude/.credentials.json`: Windows, Linux, and older
/// macOS installs).
pub struct FileToken(pub PathBuf);

impl TokenSource for FileToken {
    fn read(&self) -> TokenRead {
        // Small file; refuse anything that is not.
        let Ok(meta) = std::fs::metadata(&self.0) else { return TokenRead::Missing };
        if meta.len() > 64 * 1024 {
            return TokenRead::Missing;
        }
        match std::fs::read_to_string(&self.0) {
            Ok(text) => {
                let text = Zeroizing::new(text);
                quota::parse_claude_credentials(&text).map_or(TokenRead::Missing, TokenRead::Found)
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => TokenRead::Refused,
            Err(_) => TokenRead::Missing,
        }
    }
}

/// The first store that has a token; refused when the first refused and the second has none.
pub(crate) struct Chain(pub Box<dyn TokenSource>, pub Box<dyn TokenSource>);

impl TokenSource for Chain {
    fn read(&self) -> TokenRead {
        match self.0.read() {
            TokenRead::Found(t) => TokenRead::Found(t),
            first => match self.1.read() {
                TokenRead::Found(t) => TokenRead::Found(t),
                TokenRead::Refused => TokenRead::Refused,
                TokenRead::Missing => first,
            },
        }
    }
}

/// `security`'s exit status when the item does not exist (`errSecItemNotFound`).
pub const SECURITY_NOT_FOUND: i32 = 44;
/// The longest a Keychain read may take (a permission dialog left open): the child is killed.
pub const KEYCHAIN_TIMEOUT: Duration = Duration::from_secs(10);

/// Claude Code's macOS Keychain item, read with `/usr/bin/security find-generic-password -s
/// <service> -w`. Claude Code writes the item through `security`, so `security` stays in its
/// access list and the read does not prompt (codex-island, MIT); the secret comes back on a
/// pipe into memory only, and the buffer is zeroed after parsing. Exit 44 = no item (Missing);
/// any other failure, or no answer within [`KEYCHAIN_TIMEOUT`] (killed), = Refused.
pub struct KeychainToken {
    /// `Claude Code-credentials` (Claude Code's service name).
    pub service: String,
    pub tool: PathBuf,
    pub timeout: Duration,
}

impl Default for KeychainToken {
    fn default() -> Self {
        KeychainToken { service: "Claude Code-credentials".into(), tool: PathBuf::from("/usr/bin/security"), timeout: KEYCHAIN_TIMEOUT }
    }
}

impl TokenSource for KeychainToken {
    fn read(&self) -> TokenRead {
        use std::io::Read;
        use std::process::{Command, Stdio};
        let Ok(mut child) = Command::new(&self.tool)
            .args(["find-generic-password", "-s", &self.service, "-w"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return TokenRead::Refused;
        };
        // The answer is a few KB: it fits the pipe, so waiting before reading cannot deadlock.
        let deadline = std::time::Instant::now() + self.timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return TokenRead::Refused;
                }
            }
        };
        let mut buf = Zeroizing::new(Vec::new());
        if let Some(mut out) = child.stdout.take() {
            let _ = out.by_ref().take(256 * 1024).read_to_end(&mut buf);
        }
        match status.code() {
            Some(0) => std::str::from_utf8(&buf).ok().and_then(quota::parse_claude_credentials).map_or(TokenRead::Missing, TokenRead::Found),
            Some(SECURITY_NOT_FOUND) => TokenRead::Missing,
            _ => TokenRead::Refused,
        }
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
            .set("Authorization", token.bearer().as_str())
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
