//! AI quota (`Event::Quota`): how much of Claude Code's and Codex's usage limits is used and
//! when each window resets.
//!
//! Pure and platform-free; the feeder thread (`dyn-quota`) does the I/O and hands the text to
//! the parsers here:
//! - **Claude, account**: `GET https://api.anthropic.com/api/oauth/usage` with Claude Code's
//!   OAuth token ([`parse_claude_credentials`], [`parse_claude_usage`]). Response shape and
//!   window mapping ported from CodexBar (MIT) and codex-island (MIT).
//! - **Claude, local estimate**: the 5-hour block of `~/.claude/projects/**/*.jsonl` usage
//!   ([`claude_usage_entry`], [`active_block`]); the block rules are ccusage's (MIT). No limit
//!   is known locally, so the estimate has tokens and a reset time but no percentage.
//! - **Codex**: the newest `rate_limits` in `~/.codex/sessions/**/*.jsonl` ([`parse_codex_line`];
//!   format from the Codex protocol's `TokenCountEvent`).
//!
//! [`QuotaAlerts`] turns successive readings into threshold-crossing and reset alerts (each
//! once; the first reading is the baseline), like the battery alerts in [`crate::notice`].

use serde_json::Value;
pub use zeroize::Zeroizing;
use std::collections::HashSet;

/// Which coding agent a reading is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Provider {
    Claude,
    Codex,
}

impl Provider {
    pub const ALL: [Provider; 2] = [Provider::Claude, Provider::Codex];

    /// Brand name (not translated).
    pub fn name(self) -> &'static str {
        match self {
            Provider::Claude => "Claude",
            Provider::Codex => "Codex",
        }
    }
}

/// A usage window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum WindowKind {
    /// The rolling 5-hour session limit.
    FiveHour,
    /// The 7-day limit.
    Weekly,
}

impl WindowKind {
    /// Codex reports a window by its length: up to a day is the session lane, longer is weekly.
    pub fn from_minutes(minutes: i64) -> WindowKind {
        if minutes <= 24 * 60 {
            WindowKind::FiveHour
        } else {
            WindowKind::Weekly
        }
    }
}

/// Where a reading came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The provider's usage endpoint (exact percentages).
    Account,
    /// Local Claude logs only: tokens in the current 5-hour block, no percentage.
    LocalEstimate,
    /// The local estimate because reading Claude Code's login was refused (Keychain access
    /// denied or timed out): no more reads until the setting is switched or Refresh is pressed.
    LoginRefused,
    /// Codex's own session log (the percentages Codex was last told).
    SessionLog,
}

impl Source {
    /// A local estimate (tokens, no percentage).
    pub fn is_estimate(self) -> bool {
        matches!(self, Source::LocalEstimate | Source::LoginRefused)
    }
}

/// One window of one provider.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuotaWindow {
    pub kind: WindowKind,
    /// Used fraction (1.0 = the limit; may exceed it). `None` = unknown (local estimate).
    pub used: Option<f32>,
    /// When the window resets, Unix seconds.
    pub resets_at: Option<i64>,
    /// Tokens counted in the window (local estimate only).
    pub tokens: Option<u64>,
}

/// The latest usage of one provider. `windows` empty = nothing known (off, signed out, no logs).
#[derive(Debug, Clone, PartialEq)]
pub struct QuotaReading {
    pub provider: Provider,
    pub source: Source,
    pub windows: Vec<QuotaWindow>,
}

impl QuotaReading {
    /// Nothing to show for `provider` (clears what the island shows).
    pub fn empty(provider: Provider) -> QuotaReading {
        QuotaReading { provider, source: Source::Account, windows: Vec::new() }
    }

    /// The window that matters most: the highest known used fraction (ties: the 5-hour one).
    pub fn headline(&self) -> Option<&QuotaWindow> {
        self.windows
            .iter()
            .filter(|w| w.used.is_some_and(f32::is_finite))
            .fold(None, |best: Option<&QuotaWindow>, w| match best {
                Some(b) if b.used >= w.used => Some(b),
                _ => Some(w),
            })
    }

    pub fn window(&self, kind: WindowKind) -> Option<&QuotaWindow> {
        self.windows.iter().find(|w| w.kind == kind)
    }
}

/// Whole percent of a used fraction, clamped to 0..=100 (`None` for unknown / not finite).
pub fn percent(used: Option<f32>) -> Option<u32> {
    let u = used.filter(|u| u.is_finite())?;
    Some((f64::from(u) * 100.0).round().clamp(0.0, 100.0) as u32)
}

/// Seconds until `resets_at` (never negative).
pub fn seconds_left(resets_at: i64, now: i64) -> i64 {
    (resets_at - now).max(0)
}

// ------------------------------------------------------------------ time

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// RFC 3339 / ISO 8601 date-time (`2026-12-10T14:05:00.123456+00:00`, `…Z`) to Unix seconds
/// (fractions dropped). `None` for anything else.
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let s = s.trim();
    let b = s.as_bytes();
    if b.len() < 19 || !matches!(b[10], b'T' | b't' | b' ') || b[4] != b'-' || b[7] != b'-' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let t = s.get(r)?;
        t.bytes().all(|c| c.is_ascii_digit()).then(|| t.parse().ok())?
    };
    let (y, mo, d, h, mi, se) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    let mut rest = &s[19..];
    if let Some(r) = rest.strip_prefix('.') {
        let n = r.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 {
            return None;
        }
        rest = &r[n..];
    }
    let offset = match rest {
        "Z" | "z" => 0,
        _ => {
            let sign = match rest.as_bytes().first()? {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let r = &rest[1..];
            let (oh, om) = match r.len() {
                5 if r.as_bytes()[2] == b':' => (r[0..2].parse::<i64>().ok()?, r[3..5].parse::<i64>().ok()?),
                4 => (r[0..2].parse::<i64>().ok()?, r[2..4].parse::<i64>().ok()?),
                2 => (r.parse::<i64>().ok()?, 0),
                _ => return None,
            };
            sign * (oh * 3600 + om * 60)
        }
    };
    Some(days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + se - offset)
}

// ------------------------------------------------------------------ Claude: credentials

/// Claude Code's OAuth access token. Never printed: `Debug` is redacted; read it with
/// [`ClaudeToken::bearer`] only to build the request's `Authorization` header. Its memory is
/// zeroed when dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct ClaudeToken {
    access: Zeroizing<String>,
    /// Expiry, Unix milliseconds, when the store says.
    pub expires_at_ms: Option<i64>,
}

impl std::fmt::Debug for ClaudeToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaudeToken").field("access", &"<redacted>").field("expires_at_ms", &self.expires_at_ms).finish()
    }
}

impl ClaudeToken {
    /// The `Authorization` header value (zeroed when dropped).
    pub fn bearer(&self) -> Zeroizing<String> {
        let mut s = Zeroizing::new(String::with_capacity(7 + self.access.len()));
        s.push_str("Bearer ");
        s.push_str(&self.access);
        s
    }

    /// Expired at `now_ms` (a token without an expiry is tried).
    pub fn expired(&self, now_ms: i64) -> bool {
        self.expires_at_ms.is_some_and(|e| e <= now_ms)
    }

    /// A token from another store (tests use fakes).
    pub fn new(access: &str, expires_at_ms: Option<i64>) -> ClaudeToken {
        ClaudeToken { access: Zeroizing::new(access.into()), expires_at_ms }
    }
}

/// Only the two fields used; everything else in the store (the refresh token, scopes) is
/// skipped by serde, never held.
#[derive(serde::Deserialize)]
struct StoredCredentials {
    #[serde(rename = "claudeAiOauth")]
    oauth: Option<StoredOAuth>,
}

#[derive(serde::Deserialize)]
struct StoredOAuth {
    #[serde(rename = "accessToken")]
    access_token: Option<String>,
    #[serde(rename = "expiresAt")]
    expires_at: Option<i64>,
}

fn token_from(c: StoredCredentials) -> Option<ClaudeToken> {
    let o = c.oauth?;
    let access = Zeroizing::new(o.access_token?);
    let trimmed = access.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(ClaudeToken { access: Zeroizing::new(trimmed.to_string()), expires_at_ms: o.expires_at })
}

/// Claude Code's stored credentials (`~/.claude/.credentials.json`, or the Keychain item
/// `Claude Code-credentials` read with `security find-generic-password -w`, which hex-dumps a
/// secret holding non-printable bytes): `{"claudeAiOauth":{"accessToken":…,"expiresAt":ms}}`.
/// `None` when there is no usable Claude login (e.g. an item holding only `mcpOAuth`).
/// Ported from codex-island's `decodeClaudeKeychainBlob` / `selectClaudeCreds` (MIT).
pub fn parse_claude_credentials(text: &str) -> Option<ClaudeToken> {
    let text = text.trim();
    if let Ok(c) = serde_json::from_str::<StoredCredentials>(text) {
        return token_from(c);
    }
    if text.is_empty() || !text.len().is_multiple_of(2) || !text.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect();
    let bytes = Zeroizing::new(bytes?);
    token_from(serde_json::from_slice(&bytes).ok()?)
}

// ------------------------------------------------------------------ Claude: usage endpoint

/// The usage endpoint (`api.anthropic.com`, HTTPS only).
pub const CLAUDE_USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
/// The beta header the endpoint requires (`anthropic-beta`).
pub const CLAUDE_USAGE_BETA: &str = "oauth-2025-04-20";

fn claude_window(v: &Value, kind: WindowKind) -> Option<QuotaWindow> {
    let used = v.get("utilization")?.as_f64()?;
    if !used.is_finite() {
        return None;
    }
    let resets_at = v.get("resets_at").and_then(|r| match r {
        Value::String(s) => parse_rfc3339(s),
        Value::Number(n) => n.as_f64().map(|f| f as i64),
        _ => None,
    });
    Some(QuotaWindow { kind, used: Some((used / 100.0) as f32), resets_at, tokens: None })
}

/// The usage endpoint's answer: `five_hour` (session) and `seven_day` (weekly, with
/// `seven_day_oauth_apps` as its fallback), each `{"utilization": percent, "resets_at": RFC 3339}`.
/// A window without a numeric utilization is left out; `None` when the body is not a JSON object.
pub fn parse_claude_usage(json: &str) -> Option<Vec<QuotaWindow>> {
    let v: Value = serde_json::from_str(json).ok()?;
    let o = v.as_object()?;
    let mut out = Vec::new();
    if let Some(w) = o.get("five_hour").and_then(|w| claude_window(w, WindowKind::FiveHour)) {
        out.push(w);
    }
    let weekly = ["seven_day", "seven_day_oauth_apps"].iter().find_map(|k| o.get(*k).and_then(|w| claude_window(w, WindowKind::Weekly)));
    out.extend(weekly);
    Some(out)
}

// ------------------------------------------------------------------ Claude: local estimate

/// Length of a Claude session block.
pub const BLOCK_SECS: i64 = 5 * 3600;

/// One assistant turn's usage from a Claude Code project log line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageEntry {
    /// Unix seconds.
    pub at: i64,
    pub tokens: u64,
    /// `message.id:requestId` (empty when the line has neither): streaming repeats count once.
    pub key: String,
}

/// A `type: "assistant"` line with `message.usage` (input, output, cache creation and read
/// tokens); `None` for every other line.
pub fn claude_usage_entry(line: &str) -> Option<UsageEntry> {
    // Cheap pre-filter: most lines are tool output.
    if !line.contains("\"usage\"") {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    if v.get("type")?.as_str()? != "assistant" {
        return None;
    }
    let at = parse_rfc3339(v.get("timestamp")?.as_str()?)?;
    let msg = v.get("message")?;
    let u = msg.get("usage")?;
    let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
    let tokens = n("input_tokens")
        .saturating_add(n("output_tokens"))
        .saturating_add(n("cache_creation_input_tokens"))
        .saturating_add(n("cache_read_input_tokens"));
    let id = msg.get("id").and_then(Value::as_str).unwrap_or("");
    let req = v.get("requestId").and_then(Value::as_str).unwrap_or("");
    let key = if id.is_empty() && req.is_empty() { String::new() } else { format!("{id}:{req}") };
    Some(UsageEntry { at, tokens, key })
}

/// The 5-hour block that is active at `now`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    /// Block start: the first entry's time floored to the hour (Unix seconds).
    pub start: i64,
    /// `start + 5 h`: when the block (and the limit it counts against) resets.
    pub end: i64,
    pub tokens: u64,
}

/// ccusage's session blocks (`identifySessionBlocks`): entries sorted by time; a block starts
/// at its first entry floored to the hour and runs 5 hours; an entry more than 5 hours after
/// the block's start or after the previous entry starts a new one. The last block is active
/// when `now` is before its end and within 5 hours of its last entry. Repeated keys count once.
pub fn active_block(entries: &[UsageEntry], now: i64) -> Option<Block> {
    let mut seen = HashSet::new();
    let mut es: Vec<&UsageEntry> = entries.iter().filter(|e| e.key.is_empty() || seen.insert(e.key.as_str())).collect();
    es.sort_by_key(|e| e.at);
    let mut block: Option<(Block, i64)> = None;
    for e in es {
        match block.as_mut() {
            Some((b, last)) if e.at - b.start <= BLOCK_SECS && e.at - *last <= BLOCK_SECS => {
                b.tokens = b.tokens.saturating_add(e.tokens);
                *last = e.at;
            }
            _ => {
                let start = e.at - e.at.rem_euclid(3600);
                block = Some((Block { start, end: start + BLOCK_SECS, tokens: e.tokens }, e.at));
            }
        }
    }
    let (b, last) = block?;
    (now < b.end && now - last < BLOCK_SECS && now >= b.start).then_some(b)
}

/// The local Claude estimate as a reading (the 5-hour window, tokens, no percentage); empty
/// windows without an active block.
pub fn local_estimate(entries: &[UsageEntry], now: i64) -> QuotaReading {
    let windows = active_block(entries, now)
        .map(|b| QuotaWindow { kind: WindowKind::FiveHour, used: None, resets_at: Some(b.end), tokens: Some(b.tokens) })
        .into_iter()
        .collect();
    QuotaReading { provider: Provider::Claude, source: Source::LocalEstimate, windows }
}

// ------------------------------------------------------------------ Codex

fn codex_window(v: &Value, line_at: Option<i64>) -> Option<QuotaWindow> {
    let used = v.get("used_percent")?.as_f64()?;
    if !used.is_finite() {
        return None;
    }
    let kind = v.get("window_minutes").and_then(Value::as_i64).map_or(WindowKind::FiveHour, WindowKind::from_minutes);
    let resets_at = v
        .get("resets_at")
        .and_then(Value::as_i64)
        .or_else(|| Some(line_at? + v.get("resets_in_seconds")?.as_i64()?));
    Some(QuotaWindow { kind, used: Some((used / 100.0) as f32), resets_at, tokens: None })
}

/// A Codex session log line carrying rate limits: `{"timestamp":…,"type":"event_msg","payload":
/// {"type":"token_count","rate_limits":{"primary":{"used_percent":…,"window_minutes":…,
/// "resets_at":unix},"secondary":{…}}}}` (older Codex: `resets_in_seconds`, from the line's
/// timestamp). `None` for every other line. Each window is placed by its length, so a weekly
/// limit reported as `primary` stays weekly; the first of a kind wins.
pub fn parse_codex_line(line: &str) -> Option<Vec<QuotaWindow>> {
    if !line.contains("rate_limits") {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    let p = v.get("payload")?;
    if p.get("type").and_then(Value::as_str) != Some("token_count") {
        return None;
    }
    let rl = p.get("rate_limits").filter(|r| r.is_object())?;
    let at = v.get("timestamp").and_then(Value::as_str).and_then(parse_rfc3339);
    let mut out: Vec<QuotaWindow> = Vec::new();
    for w in ["primary", "secondary"].iter().filter_map(|k| rl.get(*k)).filter_map(|w| codex_window(w, at)) {
        if out.iter().all(|o| o.kind != w.kind) {
            out.push(w);
        }
    }
    Some(out)
}

/// The newest rate limits in a Codex session log (the last line that has any).
pub fn codex_latest(text: &str) -> Option<Vec<QuotaWindow>> {
    text.lines().rev().find_map(|l| parse_codex_line(l).filter(|w| !w.is_empty()))
}

// ------------------------------------------------------------------ alerts

/// Warning / critical thresholds as used fractions (`ai_quota.warn_percent` / `critical_percent`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thresholds {
    pub warn: f32,
    pub critical: f32,
}

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds { warn: 0.80, critical: 0.95 }
    }
}

/// How full a window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Level {
    #[default]
    Normal,
    Warning,
    Critical,
}

impl Thresholds {
    pub fn level(&self, used: Option<f32>) -> Level {
        match used.filter(|u| u.is_finite()) {
            Some(u) if u >= self.critical => Level::Critical,
            Some(u) if u >= self.warn => Level::Warning,
            _ => Level::Normal,
        }
    }
}

/// A quota alert (`SysNotice::Quota`).
#[derive(Debug, Clone, PartialEq)]
pub enum QuotaNotice {
    /// A window rose to `level` (Warning or Critical) at `percent`.
    Crossed { provider: Provider, kind: WindowKind, level: Level, percent: u32, resets_at: Option<i64> },
    /// A window that was at Warning or above reset (its reset time moved on and usage dropped).
    Reset { provider: Provider, kind: WindowKind },
}

/// Threshold and reset alerts from successive readings, each once. The first reading of a
/// window is its baseline (launching at 90 % says nothing until 95 %); a level re-arms when
/// usage falls below it.
#[derive(Debug, Default)]
pub struct QuotaAlerts {
    seen: std::collections::HashMap<(Provider, WindowKind), (Level, Option<i64>)>,
}

impl QuotaAlerts {
    /// Fold a reading seen at `now` (Unix seconds).
    pub fn observe(&mut self, r: &QuotaReading, th: &Thresholds, now: i64) -> Vec<QuotaNotice> {
        let mut out = Vec::new();
        for w in r.windows.iter().filter(|w| w.used.is_some()) {
            let level = th.level(w.used);
            let key = (r.provider, w.kind);
            match self.seen.insert(key, (level, w.resets_at)) {
                None => {}
                Some((was, was_reset)) => {
                    // A reset: the reset time moved on, or the old one has passed (the
                    // provider may leave the new one out until the window is used again).
                    let reset_moved = matches!((was_reset, w.resets_at), (Some(a), Some(b)) if b > a + 60);
                    let reset_passed = was_reset.is_some_and(|a| a <= now);
                    if was >= Level::Warning && level < was && (reset_moved || reset_passed) {
                        out.push(QuotaNotice::Reset { provider: r.provider, kind: w.kind });
                    } else if level > was {
                        out.push(QuotaNotice::Crossed {
                            provider: r.provider,
                            kind: w.kind,
                            level,
                            percent: percent(w.used).unwrap_or(0),
                            resets_at: w.resets_at,
                        });
                    }
                }
            }
        }
        out
    }

    /// Forget `provider` (turned off): its next reading is a new baseline.
    pub fn forget(&mut self, provider: Provider) {
        self.seen.retain(|(p, _), _| *p != provider);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_796_000_000; // a fixed instant (2026-11-30)

    #[test]
    fn rfc3339_parses_offsets_and_fractions() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339("2026-12-10T14:05:00Z"), Some(1_796_911_500));
        assert_eq!(parse_rfc3339("2026-12-10T14:05:00.123456+00:00"), Some(1_796_911_500));
        assert_eq!(parse_rfc3339("2026-12-10T21:05:00+07:00"), Some(1_796_911_500));
        assert_eq!(parse_rfc3339("2026-12-10T09:05:00-0500"), Some(1_796_911_500));
        assert_eq!(parse_rfc3339("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        for bad in ["", "2026-12-10", "2026-13-10T00:00:00Z", "2026-12-10T00:00:00", "2026-12-10T00:00:00.Z", "x026-12-10T00:00:00Z"] {
            assert_eq!(parse_rfc3339(bad), None, "{bad}");
        }
    }

    #[test]
    fn credentials_parse_json_and_hex_and_never_print_the_token() {
        let json = r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat01-FAKE","refreshToken":"r","expiresAt":1796911500000,"scopes":["user:inference","user:profile"],"subscriptionType":"max"}}"#;
        let t = parse_claude_credentials(json).unwrap();
        assert_eq!(t.bearer().as_str(), "Bearer sk-ant-oat01-FAKE");
        assert_eq!(t.expires_at_ms, Some(1_796_911_500_000));
        assert!(!format!("{t:?}").contains("FAKE"), "Debug is redacted");
        assert!(t.expired(1_796_911_500_000) && !t.expired(1_796_911_499_999));
        let hex: String = json.bytes().map(|b| format!("{b:02x}")).collect();
        assert_eq!(parse_claude_credentials(&format!("{hex}\n")), Some(t));
        // An item with only MCP state, an empty token, junk.
        assert_eq!(parse_claude_credentials(r#"{"mcpOAuth":{}}"#), None);
        assert_eq!(parse_claude_credentials(r#"{"claudeAiOauth":{"accessToken":"  "}}"#), None);
        assert_eq!(parse_claude_credentials("abc"), None);
        assert_eq!(parse_claude_credentials(""), None);
    }

    #[test]
    fn claude_usage_maps_session_and_weekly() {
        let body = r#"{"five_hour":{"utilization":82.0,"resets_at":"2026-12-10T14:05:00.000000+00:00"},"seven_day":{"utilization":40.5,"resets_at":"2026-12-14T00:00:00+00:00"},"seven_day_opus":null,"extra_usage":{"is_enabled":false}}"#;
        let w = parse_claude_usage(body).unwrap();
        assert_eq!(w.len(), 2);
        assert_eq!((w[0].kind, percent(w[0].used), w[0].resets_at), (WindowKind::FiveHour, Some(82), Some(1_796_911_500)));
        assert_eq!((w[1].kind, percent(w[1].used)), (WindowKind::Weekly, Some(41)));
        // Null session, weekly from the OAuth-apps fallback.
        let w = parse_claude_usage(r#"{"five_hour":null,"seven_day":{"utilization":null},"seven_day_oauth_apps":{"utilization":12,"resets_at":null}}"#).unwrap();
        assert_eq!(w, [QuotaWindow { kind: WindowKind::Weekly, used: Some(0.12), resets_at: None, tokens: None }]);
        assert_eq!(parse_claude_usage("{}"), Some(vec![]));
        assert_eq!(parse_claude_usage("[1]"), None);
        assert_eq!(parse_claude_usage(r#"{"error":{"type":"rate_limit_error""#), None);
    }

    fn entry(at: i64, tokens: u64, key: &str) -> UsageEntry {
        UsageEntry { at, tokens, key: key.into() }
    }

    #[test]
    fn claude_log_lines_give_usage_entries() {
        let line = r#"{"type":"assistant","timestamp":"2026-12-10T14:05:00.000Z","requestId":"req_1","message":{"id":"msg_1","model":"claude-x","usage":{"input_tokens":10,"output_tokens":200,"cache_creation_input_tokens":30,"cache_read_input_tokens":1000}}}"#;
        assert_eq!(claude_usage_entry(line), Some(entry(1_796_911_500, 1240, "msg_1:req_1")));
        assert_eq!(claude_usage_entry(r#"{"type":"user","timestamp":"2026-12-10T14:05:00Z","message":{"usage":{}}}"#), None);
        assert_eq!(claude_usage_entry(r#"{"type":"assistant","message":{"content":"x"}}"#), None);
        assert_eq!(claude_usage_entry("not json \"usage\""), None);
    }

    #[test]
    fn blocks_follow_ccusage() {
        let h = 3600;
        let t0 = NOW - NOW.rem_euclid(h) + 20 * 60; // :20 past an hour
        // Two entries 1 h apart, a duplicate: one block from the hour.
        let es = [entry(t0, 100, "a:1"), entry(t0 + h, 50, "b:2"), entry(t0 + h, 50, "b:2")];
        let b = active_block(&es, t0 + 2 * h).unwrap();
        assert_eq!((b.start, b.end, b.tokens), (t0 - 20 * 60, t0 - 20 * 60 + 5 * h, 150));
        // Past the block's end: none active.
        assert_eq!(active_block(&es, b.end), None);
        // An entry after the block's end starts a new block.
        let es2 = [entry(t0, 100, ""), entry(t0 + 5 * h, 7, "")];
        let b2 = active_block(&es2, t0 + 5 * h + 60).unwrap();
        assert_eq!((b2.tokens, b2.start), (7, t0 + 5 * h - 20 * 60));
        assert_eq!(active_block(&[], NOW), None);
        let r = local_estimate(&es, t0 + 2 * h);
        assert_eq!((r.source, r.windows[0].used, r.windows[0].tokens), (Source::LocalEstimate, None, Some(150)));
        assert!(local_estimate(&es, t0 + 9 * h).windows.is_empty());
    }

    #[test]
    fn codex_lines_give_rate_limits() {
        let line = r#"{"timestamp":"2026-12-10T14:05:00.000Z","type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":{"primary":{"used_percent":96.0,"window_minutes":300,"resets_at":1797090000},"secondary":{"used_percent":20.0,"window_minutes":10080,"resets_at":1797600000}}}}"#;
        let w = parse_codex_line(line).unwrap();
        assert_eq!((w[0].kind, percent(w[0].used), w[0].resets_at), (WindowKind::FiveHour, Some(96), Some(1_797_090_000)));
        assert_eq!((w[1].kind, percent(w[1].used)), (WindowKind::Weekly, Some(20)));
        // Older Codex: seconds from the line's time; a weekly-only plan reports it as primary.
        let old = r#"{"timestamp":"2026-12-10T14:05:00Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":5,"window_minutes":10080,"resets_in_seconds":600},"secondary":null}}}"#;
        assert_eq!(parse_codex_line(old).unwrap(), [QuotaWindow { kind: WindowKind::Weekly, used: Some(0.05), resets_at: Some(1_796_912_100), tokens: None }]);
        assert_eq!(parse_codex_line(r#"{"type":"event_msg","payload":{"type":"agent_message","rate_limits":{}}}"#), None);
        assert_eq!(parse_codex_line(r#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":null}}"#), None);
        let text = format!("{line}\n{{\"type\":\"turn_context\"}}\n{old}\n{{\"payload\":{{\"type\":\"token_count\",\"rate_limits\":{{}}}}}}\n");
        assert_eq!(codex_latest(&text).unwrap()[0].kind, WindowKind::Weekly, "the newest non-empty one");
    }

    fn reading(p: Provider, five: f32, reset: i64) -> QuotaReading {
        QuotaReading { provider: p, source: Source::Account, windows: vec![QuotaWindow { kind: WindowKind::FiveHour, used: Some(five), resets_at: Some(reset), tokens: None }] }
    }

    #[test]
    fn headline_is_the_fullest_window() {
        let mut r = reading(Provider::Claude, 0.3, NOW);
        r.windows.push(QuotaWindow { kind: WindowKind::Weekly, used: Some(0.7), resets_at: None, tokens: None });
        assert_eq!(r.headline().unwrap().kind, WindowKind::Weekly);
        r.windows[1].used = Some(0.3);
        assert_eq!(r.headline().unwrap().kind, WindowKind::FiveHour, "ties keep the session window");
        assert_eq!(local_estimate(&[], NOW).headline(), None);
        assert_eq!(percent(Some(1.4)), Some(100));
        assert_eq!(percent(Some(f32::NAN)), None);
        assert_eq!(seconds_left(NOW - 5, NOW), 0);
    }

    #[test]
    fn alerts_fire_once_per_crossing_and_on_reset() {
        let th = Thresholds::default();
        let mut a = QuotaAlerts::default();
        let c = Provider::Claude;
        assert!(a.observe(&reading(c, 0.85, NOW), &th, NOW - 3600).is_empty(), "baseline");
        assert!(a.observe(&reading(c, 0.86, NOW), &th, NOW - 3600).is_empty());
        let out = a.observe(&reading(c, 0.951, NOW), &th, NOW - 3600);
        assert_eq!(out, [QuotaNotice::Crossed { provider: c, kind: WindowKind::FiveHour, level: Level::Critical, percent: 95, resets_at: Some(NOW) }]);
        assert!(a.observe(&reading(c, 0.99, NOW), &th, NOW - 3600).is_empty());
        // The window resets: usage drops and the reset time moves on.
        assert_eq!(a.observe(&reading(c, 0.02, NOW + 5 * 3600), &th, NOW - 3600), [QuotaNotice::Reset { provider: c, kind: WindowKind::FiveHour }]);
        let out = a.observe(&reading(c, 0.81, NOW + 5 * 3600), &th, NOW - 3600);
        assert!(matches!(out[..], [QuotaNotice::Crossed { level: Level::Warning, percent: 81, .. }]));
        // A drop without a new reset time (a correction) re-arms silently.
        assert!(a.observe(&reading(c, 0.5, NOW + 5 * 3600), &th, NOW - 3600).is_empty());
        // Providers are separate; forgetting makes a new baseline.
        assert!(a.observe(&reading(Provider::Codex, 0.97, NOW), &th, NOW - 3600).is_empty());
        a.forget(c);
        assert!(a.observe(&reading(c, 0.97, NOW), &th, NOW - 3600).is_empty());
        // The reset time passed and the provider left the new one out: still a reset.
        let mut b = QuotaAlerts::default();
        let _ = b.observe(&reading(c, 0.97, NOW), &th, NOW - 60);
        let mut after = reading(c, 0.0, NOW);
        after.windows[0].resets_at = None;
        assert_eq!(b.observe(&after, &th, NOW + 5), [QuotaNotice::Reset { provider: c, kind: WindowKind::FiveHour }]);
        // Unknown usage (local estimate) never alerts.
        assert!(a.observe(&local_estimate(&[entry(NOW, 5, "")], NOW + 1), &th, NOW - 3600).is_empty());
    }

    #[test]
    fn levels_follow_thresholds() {
        let th = Thresholds { warn: 0.7, critical: 0.9 };
        assert_eq!(th.level(Some(0.69)), Level::Normal);
        assert_eq!(th.level(Some(0.7)), Level::Warning);
        assert_eq!(th.level(Some(0.9)), Level::Critical);
        assert_eq!(th.level(None), Level::Normal);
        assert_eq!(WindowKind::from_minutes(300), WindowKind::FiveHour);
        assert_eq!(WindowKind::from_minutes(10080), WindowKind::Weekly);
    }
}
