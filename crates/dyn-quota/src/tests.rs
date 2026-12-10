//! Fixture folders, a fake token store and a fake HTTP client: nothing here reads the real
//! `~/.claude`, `~/.codex` or Keychain, and nothing goes on the network.

use super::*;
use dyn_core::quota::{ClaudeToken, Level, QuotaNotice, WindowKind};
use std::sync::{Arc, Mutex};

struct FakeToken(Arc<Mutex<u32>>, Option<&'static str>);

impl TokenSource for FakeToken {
    fn read(&self) -> Option<ClaudeToken> {
        *self.0.lock().unwrap() += 1;
        self.1.map(|t| ClaudeToken::new(t, None))
    }
}

#[derive(Clone, Default)]
struct FakeHttp {
    answers: Arc<Mutex<Vec<Fetch>>>,
    seen: Arc<Mutex<Vec<String>>>,
}

impl UsageHttp for FakeHttp {
    fn get_usage(&self, token: &ClaudeToken) -> Fetch {
        self.seen.lock().unwrap().push(token.bearer());
        let mut a = self.answers.lock().unwrap();
        if a.is_empty() {
            Fetch::Failed("no answer".into())
        } else {
            a.remove(0)
        }
    }
}

struct Rig {
    dir: tempfile::TempDir,
    reads: Arc<Mutex<u32>>,
    http: FakeHttp,
    p: Poller,
    t: Instant,
    unix: i64,
}

fn rig(token: Option<&'static str>, answers: Vec<Fetch>) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let reads = Arc::new(Mutex::new(0));
    let http = FakeHttp { answers: Arc::new(Mutex::new(answers)), ..Default::default() };
    let src = Sources {
        claude_dir: dir.path().join("claude"),
        codex_dir: dir.path().join("codex"),
        token: Box::new(FakeToken(reads.clone(), token)),
        http: Box::new(http.clone()),
    };
    Rig { dir, reads, http, p: Poller::new(src), t: Instant::now(), unix: unix_now() }
}

fn cfg() -> QuotaConfig {
    QuotaConfig { claude: true, codex: true, claude_account: true, thresholds: Thresholds::default(), alerts: true }
}

fn usage(five: f64, week: f64) -> Fetch {
    Fetch::Body(format!(
        r#"{{"five_hour":{{"utilization":{five},"resets_at":"2099-01-01T00:00:00Z"}},"seven_day":{{"utilization":{week},"resets_at":"2099-01-05T00:00:00+00:00"}}}}"#
    ))
}

fn quotas(ev: &[Event]) -> Vec<&QuotaReading> {
    ev.iter().filter_map(|e| if let Event::Quota(r) = e { Some(r) } else { None }).collect()
}

fn notices(ev: &[Event]) -> Vec<&QuotaNotice> {
    ev.iter().filter_map(|e| if let Event::Notice(SysNotice::Quota(n)) = e { Some(n) } else { None }).collect()
}

fn iso(unix: i64) -> String {
    // Days → civil date (inverse of days_from_civil), enough for fixtures.
    let (days, secs) = (unix.div_euclid(86_400), unix.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs % 3600 / 60, secs % 60)
}

fn write(path: &std::path::Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn iso_fixture_helper_round_trips() {
    for t in [0, 1_796_911_500, 4_102_444_800] {
        assert_eq!(quota::parse_rfc3339(&iso(t)), Some(t));
    }
}

#[test]
fn the_account_is_polled_slowly_with_the_token() {
    let mut r = rig(Some("FAKE-TOKEN"), vec![usage(82.0, 40.0), usage(83.0, 40.0)]);
    let ev = r.p.set(Some(QuotaConfig { codex: false, ..cfg() }), r.t);
    assert!(ev.is_empty());
    let ev = r.p.step(r.t, r.unix);
    let q = quotas(&ev);
    assert_eq!(q.len(), 1);
    assert_eq!((q[0].provider, q[0].source), (Provider::Claude, Source::Account));
    assert_eq!(quota::percent(q[0].window(WindowKind::FiveHour).unwrap().used), Some(82));
    assert_eq!(*r.http.seen.lock().unwrap(), ["Bearer FAKE-TOKEN"]);
    // A local poll later: the same reading again (countdowns follow), no new request.
    let ev = r.p.step(r.t + LOCAL_POLL, r.unix + 90);
    assert_eq!(quotas(&ev).len(), 1);
    assert_eq!(r.http.seen.lock().unwrap().len(), 1);
    assert_eq!(r.p.next_account, Some(r.t + ACCOUNT_POLL));
    let _ = r.p.step(r.t + ACCOUNT_POLL, r.unix + 300);
    assert_eq!(r.http.seen.lock().unwrap().len(), 2);
    assert_eq!(*r.reads.lock().unwrap(), 1, "the token is kept in memory between polls");
}

#[test]
fn no_login_falls_back_to_the_local_estimate() {
    let mut r = rig(None, vec![]);
    let at = r.unix - 600;
    let line = format!(
        r#"{{"type":"assistant","timestamp":"{}","requestId":"r1","message":{{"id":"m1","usage":{{"input_tokens":1000,"output_tokens":234}}}}}}"#,
        iso(at)
    );
    write(&r.dir.path().join("claude/projects/-Users-x-proj/s1.jsonl"), &format!("{line}\n{line}\n{{\"type\":\"user\"}}\n"));
    r.p.set(Some(QuotaConfig { codex: false, ..cfg() }), r.t);
    let ev = r.p.step(r.t, r.unix);
    let q = quotas(&ev);
    assert_eq!(q[0].source, Source::LocalEstimate);
    let w = q[0].windows[0];
    assert_eq!((w.used, w.tokens), (None, Some(1234)), "the streamed duplicate counts once");
    assert!(w.resets_at.unwrap() > r.unix);
    assert!(r.http.seen.lock().unwrap().is_empty(), "no token, no request");
}

#[test]
fn a_refused_token_is_read_again_and_failures_back_off() {
    let mut r = rig(Some("OLD"), vec![Fetch::Unauthorized, Fetch::Failed("HTTP 500".into()), usage(10.0, 5.0)]);
    r.p.set(Some(QuotaConfig { codex: false, ..cfg() }), r.t);
    let ev = r.p.step(r.t, r.unix);
    assert_eq!(quotas(&ev)[0].source, Source::LocalEstimate, "the estimate stands in");
    assert_eq!(r.p.next_account, Some(r.t + ACCOUNT_POLL));
    let _ = r.p.step(r.t + ACCOUNT_POLL, r.unix);
    assert_eq!(*r.reads.lock().unwrap(), 2, "read again after 401");
    assert_eq!(r.p.next_account, Some(r.t + ACCOUNT_POLL + 2 * ACCOUNT_POLL), "backed off");
    let ev = r.p.step(r.t + 3 * ACCOUNT_POLL, r.unix);
    assert_eq!(quotas(&ev)[0].source, Source::Account);
    assert_eq!(r.p.backoff, ACCOUNT_POLL, "success resets the backoff");
}

#[test]
fn rate_limits_honour_retry_after_within_bounds() {
    let mut r = rig(Some("T"), vec![Fetch::RateLimited(Some(Duration::from_secs(10 * 60))), Fetch::RateLimited(Some(Duration::from_secs(5 * 3600)))]);
    r.p.set(Some(QuotaConfig { codex: false, ..cfg() }), r.t);
    let _ = r.p.step(r.t, r.unix);
    assert_eq!(r.p.next_account, Some(r.t + Duration::from_secs(600)));
    let t = r.t + Duration::from_secs(600);
    let _ = r.p.step(t, r.unix);
    assert_eq!(r.p.next_account, Some(t + MAX_BACKOFF));
}

#[test]
fn codex_reads_the_newest_session_log() {
    let mut r = rig(None, vec![]);
    let sessions = r.dir.path().join("codex/sessions/2026/12");
    let line = |used: f64, resets: i64| {
        format!(
            r#"{{"timestamp":"{}","type":"event_msg","payload":{{"type":"token_count","rate_limits":{{"primary":{{"used_percent":{used},"window_minutes":300,"resets_at":{resets}}},"secondary":{{"used_percent":20,"window_minutes":10080,"resets_at":{}}}}}}}}}"#,
            iso(r.unix),
            r.unix + 86_400
        )
    };
    write(&sessions.join("09/rollout-a.jsonl"), &format!("{}\n", line(50.0, r.unix + 3600)));
    std::thread::sleep(Duration::from_millis(20));
    write(&sessions.join("10/rollout-b.jsonl"), &format!("{{\"type\":\"session_meta\"}}\n{}\n", line(96.0, r.unix + 3600)));
    r.p.set(Some(QuotaConfig { claude: false, ..cfg() }), r.t);
    let ev = r.p.step(r.t, r.unix);
    let q = quotas(&ev);
    assert_eq!((q[0].provider, q[0].source), (Provider::Codex, Source::SessionLog));
    assert_eq!(quota::percent(q[0].window(WindowKind::FiveHour).unwrap().used), Some(96));
    // An hour later the 5-hour window has reset: only the weekly one is left.
    let ev = r.p.step(r.t + LOCAL_POLL, r.unix + 3601);
    let q = quotas(&ev);
    assert_eq!(q[0].windows.len(), 1);
    assert_eq!(q[0].windows[0].kind, WindowKind::Weekly);
}

#[test]
fn crossings_alert_only_when_alerts_are_on() {
    let mut r = rig(Some("T"), vec![usage(70.0, 1.0), usage(85.0, 1.0)]);
    r.p.set(Some(QuotaConfig { codex: false, ..cfg() }), r.t);
    assert!(notices(&r.p.step(r.t, r.unix)).is_empty(), "baseline");
    let ev = r.p.step(r.t + ACCOUNT_POLL, r.unix);
    assert!(matches!(notices(&ev)[..], [QuotaNotice::Crossed { level: Level::Warning, percent: 85, .. }]));

    let mut r = rig(Some("T"), vec![usage(70.0, 1.0), usage(85.0, 1.0)]);
    r.p.set(Some(QuotaConfig { codex: false, alerts: false, ..cfg() }), r.t);
    let _ = r.p.step(r.t, r.unix);
    assert!(notices(&r.p.step(r.t + ACCOUNT_POLL, r.unix)).is_empty());
}

#[test]
fn turning_off_clears_and_forgets_the_token() {
    let mut r = rig(Some("T"), vec![usage(10.0, 1.0)]);
    r.p.set(Some(cfg()), r.t);
    let _ = r.p.step(r.t, r.unix);
    assert!(r.p.token.is_some());
    let ev = r.p.set(None, r.t);
    let q = quotas(&ev);
    // Claude is cleared; Codex had nothing (an empty reading is not sent twice).
    assert_eq!(q.len(), 1);
    assert!(q[0].provider == Provider::Claude && q[0].windows.is_empty());
    assert!(r.p.token.is_none() && r.p.deadline().is_none(), "idle, token dropped");
    assert!(r.p.step(r.t + ACCOUNT_POLL, r.unix).is_empty());
    // Local only: never asks the token store or the network.
    let mut r = rig(Some("T"), vec![usage(10.0, 1.0)]);
    r.p.set(Some(QuotaConfig { claude_account: false, ..cfg() }), r.t);
    let _ = r.p.step(r.t, r.unix);
    assert_eq!(*r.reads.lock().unwrap(), 0);
    assert!(r.http.seen.lock().unwrap().is_empty());
}

#[test]
fn token_stores_read_fixtures_only() {
    let dir = tempfile::tempdir().unwrap();
    let json = r#"{"claudeAiOauth":{"accessToken":"FILE-TOKEN","expiresAt":4102444800000}}"#;
    let file = dir.path().join(".credentials.json");
    write(&file, json);
    assert_eq!(FileToken(file).read().unwrap().bearer(), "Bearer FILE-TOKEN");
    assert_eq!(FileToken(dir.path().join("missing")).read(), None);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // A fake `security` that prints the item hex-encoded, as the real one may.
        let hex: String = json.bytes().map(|b| format!("{b:02x}")).collect();
        let tool = dir.path().join("fake-security");
        write(&tool, &format!("#!/bin/sh\n[ \"$1\" = find-generic-password ] && [ \"$3\" = \"Fake-credentials\" ] && echo {hex}\n"));
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let k = KeychainToken { service: "Fake-credentials".into(), tool: tool.clone() };
        assert_eq!(k.read().unwrap().bearer(), "Bearer FILE-TOKEN");
        let none = KeychainToken { service: "Other".into(), tool };
        assert_eq!(none.read(), None);
        assert_eq!(NoToken.read(), None);
    }
}
