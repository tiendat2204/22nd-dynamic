//! AI quota feeder for 22nd Dynamic: Claude Code's and Codex's usage windows as
//! `Event::Quota`, and threshold / reset alerts as `Event::Notice(SysNotice::Quota)`.
//!
//! [`QuotaService`] runs one thread that is idle (no timer, no I/O) until it is given a
//! [`QuotaConfig`] and while the island is hidden ([`QuotaService::set_active`]). Then:
//! - **Claude, account** (`claude_account`): `GET` [`CLAUDE_USAGE_URL`] with Claude Code's OAuth
//!   token every [`ACCOUNT_POLL`] (the endpoint is rate-limited), backing off on errors up to
//!   [`MAX_BACKOFF`] and honouring `Retry-After`. The token is read from Claude Code's store
//!   ([`TokenSource`]), kept in memory only, never logged or written, and sent only to
//!   `api.anthropic.com` over HTTPS (no redirects followed).
//! - **Claude, local estimate** (no account, no token, or the endpoint failing): the 5-hour block
//!   from `<claude>/projects/**/*.jsonl` every [`LOCAL_POLL`] (`dyn_core::quota::active_block`).
//! - **Codex**: the newest `rate_limits` in `<codex>/sessions/**/*.jsonl` every [`LOCAL_POLL`],
//!   re-read only when the newest file changed. No network.
//!
//! Every source is injectable ([`Sources`]) so tests use fixture folders, a fake token store
//! and a fake HTTP client; nothing here touches the real `~/.claude`, `~/.codex` or Keychain
//! unless the app passes [`Sources::system`].

pub(crate) mod scan;
pub(crate) mod sources;

pub use dyn_core::quota::CLAUDE_USAGE_URL;
pub use sources::{FileToken, Fetch, KeychainToken, NoToken, TokenRead, TokenSource, UreqHttp, UsageHttp, KEYCHAIN_TIMEOUT, SECURITY_NOT_FOUND};

use dyn_core::notice::SysNotice;
use dyn_core::quota::{self, Provider, QuotaAlerts, QuotaReading, Source, Thresholds};
use dyn_core::{Event, EventSink};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How often the Claude usage endpoint is asked (it is rate-limited; CodexBar and the research
/// say no more than every 5 minutes).
pub const ACCOUNT_POLL: Duration = Duration::from_secs(5 * 60);
/// How often local logs are looked at (cheap: a few `stat`s unless a file changed).
pub const LOCAL_POLL: Duration = Duration::from_secs(90);
/// Longest wait after repeated endpoint failures.
pub const MAX_BACKOFF: Duration = Duration::from_secs(30 * 60);

/// What to watch (`ai_quota.*`).
#[derive(Debug, Clone, PartialEq)]
pub struct QuotaConfig {
    pub claude: bool,
    pub codex: bool,
    /// Claude: ask the account's usage endpoint (else local estimate only).
    pub claude_account: bool,
    pub thresholds: Thresholds,
    /// Send threshold / reset alerts.
    pub alerts: bool,
}

/// Where the data comes from. [`Sources::system`] is the real machine; tests build their own.
pub struct Sources {
    /// Claude Code's folder (`~/.claude`, or `$CLAUDE_CONFIG_DIR`): its `projects/` logs.
    pub claude_dir: PathBuf,
    /// Codex's folder (`~/.codex`, or `$CODEX_HOME`): its `sessions/` logs.
    pub codex_dir: PathBuf,
    pub token: Box<dyn TokenSource>,
    pub http: Box<dyn UsageHttp>,
}

impl Sources {
    /// The real machine: Claude Code's Keychain item `Claude Code-credentials` (macOS, through
    /// `/usr/bin/security`, which Claude Code's item trusts) then `<claude>/.credentials.json`;
    /// the HTTPS client for the usage endpoint.
    pub fn system() -> Sources {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
        let env_dir = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let claude_dir = env_dir("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude"));
        let codex_dir = env_dir("CODEX_HOME").unwrap_or_else(|| home.join(".codex"));
        let file = FileToken(claude_dir.join(".credentials.json"));
        let token: Box<dyn TokenSource> =
            if cfg!(target_os = "macos") { Box::new(sources::Chain(Box::new(KeychainToken::default()), Box::new(file))) } else { Box::new(file) };
        Sources { claude_dir, codex_dir, token, http: Box::new(UreqHttp) }
    }
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn debug(msg: &str) {
    if std::env::var_os("DYN_DEBUG").is_some() {
        eprintln!("[quota] {msg}");
    }
}

// ------------------------------------------------------------------ poller

/// The feeder's state, stepped by the thread (and by tests, with their own clocks).
pub struct Poller {
    src: Sources,
    cfg: Option<QuotaConfig>,
    /// In memory only; dropped when turned off, on 401 / 403, and when expired.
    token: Option<quota::ClaudeToken>,
    /// The token store refused (Keychain access denied or timed out): no more reads until
    /// the settings change or [`Poller::refresh`].
    refused: bool,
    /// The token store was read and had nothing: wait for the next account poll to look again.
    next_account: Option<Instant>,
    backoff: Duration,
    /// The last account reading (kept between account polls; `None` = use the local estimate).
    account: Option<QuotaReading>,
    next_local: Option<Instant>,
    claude_logs: scan::ClaudeLogs,
    codex_log: scan::CodexLog,
    alerts: QuotaAlerts,
    /// What was last sent per provider.
    sent: [Option<QuotaReading>; 2],
}

fn slot(p: Provider) -> usize {
    match p {
        Provider::Claude => 0,
        Provider::Codex => 1,
    }
}

impl Poller {
    pub fn new(src: Sources) -> Poller {
        Poller {
            src,
            cfg: None,
            token: None,
            refused: false,
            next_account: None,
            backoff: ACCOUNT_POLL,
            account: None,
            next_local: None,
            claude_logs: scan::ClaudeLogs::default(),
            codex_log: scan::CodexLog::default(),
            alerts: QuotaAlerts::default(),
            sent: [None, None],
        }
    }

    /// New settings. Returns the events to send (providers turned off are cleared).
    pub fn set(&mut self, cfg: Option<QuotaConfig>, now: Instant) -> Vec<Event> {
        if cfg == self.cfg {
            return Vec::new();
        }
        let old = std::mem::replace(&mut self.cfg, cfg);
        // A settings change is the user's go-ahead to ask the token store again.
        let was_refused = std::mem::replace(&mut self.refused, false);
        let mut out = Vec::new();
        for p in Provider::ALL {
            let on = self.cfg.as_ref().is_some_and(|c| wants(c, p));
            if !on && old.as_ref().is_some_and(|c| wants(c, p)) {
                self.alerts.forget(p);
                out.extend(self.send(QuotaReading::empty(p)));
            }
        }
        let account_on = self.cfg.as_ref().is_some_and(|c| c.claude && c.claude_account);
        if !account_on {
            self.token = None;
            self.account = None;
            self.next_account = None;
        } else if was_refused || !old.as_ref().is_some_and(|c| c.claude && c.claude_account) {
            self.next_account = Some(now);
            self.backoff = ACCOUNT_POLL;
        }
        self.next_local = self.cfg.as_ref().map(|_| now);
        out
    }

    /// Look again now (Studio's refresh).
    pub fn refresh(&mut self, now: Instant) {
        if self.cfg.as_ref().is_some_and(|c| c.claude && c.claude_account) {
            self.refused = false;
            self.backoff = ACCOUNT_POLL;
            self.next_account = Some(now);
        }
        if self.cfg.is_some() {
            self.next_local = Some(now);
        }
    }

    /// When the thread should step next (`None` = idle until told something).
    pub fn deadline(&self) -> Option<Instant> {
        match (self.next_account, self.next_local) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Do what is due at `now` (`unix` = the same moment as Unix seconds).
    pub fn step(&mut self, now: Instant, unix: i64) -> Vec<Event> {
        let Some(cfg) = self.cfg.clone() else { return Vec::new() };
        let mut out = Vec::new();
        if self.next_account.is_some_and(|t| t <= now) {
            self.poll_account(now, unix);
        }
        if self.next_local.is_some_and(|t| t <= now) {
            self.next_local = Some(now + LOCAL_POLL);
            if cfg.claude {
                let reading = match &self.account {
                    Some(r) => r.clone(),
                    None => {
                        let mut r = self.claude_logs.estimate(&self.src.claude_dir, unix);
                        if self.refused {
                            r.source = Source::LoginRefused;
                        }
                        r
                    }
                };
                out.extend(self.observe(reading, &cfg, unix));
            }
            if cfg.codex {
                let windows = self.codex_log.latest(&self.src.codex_dir, unix);
                out.extend(self.observe(QuotaReading { provider: Provider::Codex, source: Source::SessionLog, windows }, &cfg, unix));
            }
        }
        out
    }

    fn poll_account(&mut self, now: Instant, unix: i64) {
        let now_ms = unix.saturating_mul(1000);
        if self.token.as_ref().is_some_and(|t| t.expired(now_ms)) {
            self.token = None;
        }
        if self.token.is_none() {
            match self.src.token.read() {
                // A stored token that has already expired is never sent: Claude Code refreshes
                // it when it next runs; until then the estimate shows.
                TokenRead::Found(t) if t.expired(now_ms) => return self.no_token(now, "stored login expired"),
                TokenRead::Found(t) => self.token = Some(t),
                TokenRead::Missing => return self.no_token(now, "no Claude login found"),
                TokenRead::Refused => {
                    debug("access to the Claude login refused: no more reads until Refresh");
                    self.refused = true;
                    self.account = None;
                    self.next_account = None;
                    self.next_local = Some(now);
                    return;
                }
            }
        }
        let Some(token) = self.token.as_ref() else { return };
        match self.src.http.get_usage(token) {
            Fetch::Body(body) => match quota::parse_claude_usage(&body) {
                Some(windows) => {
                    self.account = Some(QuotaReading { provider: Provider::Claude, source: Source::Account, windows });
                    self.backoff = ACCOUNT_POLL;
                    self.next_account = Some(now + ACCOUNT_POLL);
                    // Show it now rather than at the next local poll.
                    self.next_local = Some(now);
                }
                None => self.fail(now, "unexpected usage answer"),
            },
            Fetch::Unauthorized => {
                // Claude Code rotates its token: read the store again next time.
                self.token = None;
                self.fail(now, "token refused");
            }
            Fetch::RateLimited(after) => {
                let wait = after.unwrap_or(self.backoff).clamp(ACCOUNT_POLL, MAX_BACKOFF);
                debug(&format!("rate-limited, next try in {}s", wait.as_secs()));
                self.next_account = Some(now + wait);
                self.backoff = (self.backoff * 2).min(MAX_BACKOFF);
            }
            Fetch::Failed(why) => self.fail(now, &why),
        }
    }

    /// No usable token: the local estimate shows; the store is asked again after a backoff.
    fn no_token(&mut self, now: Instant, why: &str) {
        debug(&format!("{why}: local estimate"));
        if self.account.take().is_some() {
            self.next_local = Some(now);
        }
        self.next_account = Some(now + self.backoff);
        self.backoff = (self.backoff * 2).min(MAX_BACKOFF);
    }

    /// An endpoint failure: the local estimate shows until it works again; the next try backs off.
    fn fail(&mut self, now: Instant, why: &str) {
        debug(&format!("usage endpoint: {why}"));
        self.account = None;
        self.next_account = Some(now + self.backoff);
        self.backoff = (self.backoff * 2).min(MAX_BACKOFF);
        self.next_local = Some(now);
    }

    fn observe(&mut self, r: QuotaReading, cfg: &QuotaConfig, unix: i64) -> Vec<Event> {
        let mut out = Vec::new();
        let notices = self.alerts.observe(&r, &cfg.thresholds, unix);
        out.extend(self.send(r));
        if cfg.alerts {
            out.extend(notices.into_iter().map(|n| Event::Notice(SysNotice::Quota(n))));
        }
        out
    }

    /// The reading as an event. Sent on every local poll even when unchanged: the island's
    /// countdowns ("resets in 1h 12m") follow it.
    fn send(&mut self, r: QuotaReading) -> Option<Event> {
        let i = slot(r.provider);
        // Nothing to show (and nothing to explain) is sent once.
        let blank = |x: &QuotaReading| x.windows.is_empty() && x.source != Source::LoginRefused;
        if blank(&r) && self.sent[i].as_ref().is_some_and(blank) {
            return None;
        }
        self.sent[i] = Some(r.clone());
        Some(Event::Quota(r))
    }
}

fn wants(c: &QuotaConfig, p: Provider) -> bool {
    match p {
        Provider::Claude => c.claude,
        Provider::Codex => c.codex,
    }
}

// ------------------------------------------------------------------ service

enum Msg {
    Set(Option<QuotaConfig>),
    Active(bool),
    Refresh,
}

/// The quota thread; dropping it lets the thread end.
pub struct QuotaService {
    tx: Sender<Msg>,
}

impl QuotaService {
    /// Starts the (idle) thread.
    pub fn start(sink: EventSink, src: Sources) -> QuotaService {
        let (tx, rx) = mpsc::channel();
        let _ = std::thread::Builder::new().name("dyn-quota".into()).spawn(move || run(rx, sink, Poller::new(src)));
        QuotaService { tx }
    }

    /// `Some` = on with these settings; `None` = off (providers cleared, token dropped).
    pub fn set(&self, cfg: Option<QuotaConfig>) {
        let _ = self.tx.send(Msg::Set(cfg));
    }

    /// The island is shown (`true`) or hidden / the screen asleep: polling pauses while hidden.
    pub fn set_active(&self, active: bool) {
        let _ = self.tx.send(Msg::Active(active));
    }

    /// Look again now.
    pub fn refresh(&self) {
        let _ = self.tx.send(Msg::Refresh);
    }
}

fn run(rx: Receiver<Msg>, sink: EventSink, mut p: Poller) {
    let mut active = true;
    loop {
        let deadline = if active { p.deadline() } else { None };
        let msg = match deadline {
            Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let now = Instant::now();
        let mut out = Vec::new();
        match msg {
            Ok(Msg::Set(c)) => out = p.set(c, now),
            Ok(Msg::Active(a)) => {
                // Back from hidden: catch up at once on whatever fell due meanwhile.
                active = a;
            }
            Ok(Msg::Refresh) => p.refresh(now),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if active {
            out.extend(p.step(now, unix_now()));
        }
        for ev in out {
            sink(ev);
        }
    }
}

#[cfg(test)]
mod tests;
