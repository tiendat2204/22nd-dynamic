//! Fixture folders, a fake token store and a fake HTTP client: nothing here reads the real
//! `~/.claude`, `~/.codex` or Keychain, and nothing goes on the network.

use super::*;
use dyn_core::quota::{ClaudeToken, Level, QuotaNotice, WindowKind};
use std::sync::{Arc, Mutex};

/// A token store answering from a script of reads (the last answer repeats).
struct FakeToken(Arc<Mutex<u32>>, Arc<Mutex<Vec<TokenRead>>>);

impl TokenSource for FakeToken {
    fn read(&self) -> TokenRead {
        *self.0.lock().unwrap() += 1;
        let mut a = self.1.lock().unwrap();
        if a.len() > 1 {
            a.remove(0)
        } else {
            a.first().cloned().unwrap_or(TokenRead::Missing)
        }
    }
}

fn found(t: &str) -> TokenRead {
    TokenRead::Found(ClaudeToken::new(t, None))
}

#[derive(Clone, Default)]
struct FakeHttp {
    answers: Arc<Mutex<Vec<Fetch>>>,
    seen: Arc<Mutex<Vec<String>>>,
}

impl UsageHttp for FakeHttp {
    fn get_usage(&self, token: &ClaudeToken) -> Fetch {
        self.seen.lock().unwrap().push(token.bearer().to_string());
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
    store: Arc<Mutex<Vec<TokenRead>>>,
    http: FakeHttp,
    p: Poller,
    t: Instant,
    unix: i64,
}

fn rig(token: Option<&'static str>, answers: Vec<Fetch>) -> Rig {
    rig_with(vec![token.map_or(TokenRead::Missing, found)], answers)
}

fn rig_with(store_answers: Vec<TokenRead>, answers: Vec<Fetch>) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let reads = Arc::new(Mutex::new(0));
    let store = Arc::new(Mutex::new(store_answers));
    let http = FakeHttp { answers: Arc::new(Mutex::new(answers)), ..Default::default() };
    let src = Sources {
        claude_dir: dir.path().join("claude"),
        codex_dir: dir.path().join("codex"),
        token: Box::new(FakeToken(reads.clone(), store.clone())),
        http: Box::new(http.clone()),
    };
    Rig { dir, reads, store, http, p: Poller::new(src), t: Instant::now(), unix: unix_now() }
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

fn set_mtime(path: &std::path::Path, unix: i64) {
    let t = std::time::UNIX_EPOCH + Duration::from_secs(unix as u64);
    std::fs::File::options().write(true).open(path).unwrap().set_modified(t).unwrap();
}

/// A folder's modified time (Windows opens a folder only with backup semantics,
/// and needs write-attributes access to set its time).
fn set_dir_mtime(dir: &std::path::Path, unix: i64) {
    let t = std::time::UNIX_EPOCH + Duration::from_secs(unix as u64);
    #[cfg(windows)]
    let f = {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        std::fs::File::options().access_mode(FILE_WRITE_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(dir)
    };
    #[cfg(not(windows))]
    let f = std::fs::File::open(dir);
    f.unwrap().set_modified(t).unwrap();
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
    write(&sessions.join("10/rollout-b.jsonl"), &format!("{{\"type\":\"session_meta\"}}\n{}\n", line(96.0, r.unix + 3600)));
    set_mtime(&sessions.join("09/rollout-a.jsonl"), r.unix - 600);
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
    let json = r#"{"claudeAiOauth":{"accessToken":"FILE-TOKEN","refreshToken":"R","expiresAt":4102444800000}}"#;
    let file = dir.path().join(".credentials.json");
    write(&file, json);
    let TokenRead::Found(t) = FileToken(file).read() else { panic!("file token") };
    assert_eq!(t.bearer().as_str(), "Bearer FILE-TOKEN");
    assert_eq!(FileToken(dir.path().join("missing")).read(), TokenRead::Missing);
    assert_eq!(NoToken.read(), TokenRead::Missing);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // A fake `security`: prints the item hex-encoded for one service, exits 44 (not
        // found) for "Missing", 51 (denied) for "Denied", and hangs for "Hang"
        // (`exec`, so killing it ends the sleep too).
        let hex: String = json.bytes().map(|b| format!("{b:02x}")).collect();
        let tool = dir.path().join("fake-security");
        write(
            &tool,
            &format!(
                "#!/bin/sh\n[ \"$1\" = find-generic-password ] || exit 1\ncase \"$3\" in\n  Fake-credentials) echo {hex} ;;\n  Missing) exit 44 ;;\n  Hang) exec sleep 60 ;;\n  *) exit 51 ;;\nesac\n"
            ),
        );
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Answers get a generous deadline (a loaded machine can take a while
        // to start `sh`); only the hang uses a short one, and its bound is far
        // below the 60 s it would otherwise wait.
        let k = |service: &str| KeychainToken { service: service.into(), tool: tool.clone(), timeout: Duration::from_secs(30) };
        let TokenRead::Found(t) = k("Fake-credentials").read() else { panic!("keychain token") };
        assert_eq!(t.bearer().as_str(), "Bearer FILE-TOKEN");
        assert_eq!(k("Missing").read(), TokenRead::Missing, "exit 44: no item");
        assert_eq!(k("Denied").read(), TokenRead::Refused, "any other failure: refused");
        let started = Instant::now();
        let hang = KeychainToken { timeout: Duration::from_millis(300), ..k("Hang") };
        assert_eq!(hang.read(), TokenRead::Refused, "a read left waiting is killed");
        assert!(started.elapsed() < Duration::from_secs(30), "killed, not waited out");
        let missing = KeychainToken { tool: dir.path().join("no-such-tool"), ..k("x") };
        assert_eq!(missing.read(), TokenRead::Refused);
        // The chain: a refused Keychain still lets the file answer.
        let chain = sources::Chain(Box::new(k("Denied")), Box::new(FileToken(dir.path().join(".credentials.json"))));
        assert!(matches!(chain.read(), TokenRead::Found(_)));
        let chain = sources::Chain(Box::new(k("Denied")), Box::new(NoToken));
        assert_eq!(chain.read(), TokenRead::Refused);
        let chain = sources::Chain(Box::new(k("Missing")), Box::new(NoToken));
        assert_eq!(chain.read(), TokenRead::Missing);
    }
}

#[test]
fn a_refused_store_is_not_asked_again_until_refresh_or_a_setting() {
    let mut r = rig_with(vec![TokenRead::Refused], vec![usage(10.0, 1.0), usage(10.0, 1.0)]);
    r.p.set(Some(QuotaConfig { codex: false, ..cfg() }), r.t);
    let ev = r.p.step(r.t, r.unix);
    assert_eq!(quotas(&ev)[0].source, Source::LoginRefused, "the estimate, marked");
    assert_eq!(r.p.next_account, None);
    for i in 1..20 {
        let _ = r.p.step(r.t + LOCAL_POLL * i, r.unix);
    }
    assert_eq!(*r.reads.lock().unwrap(), 1, "never asked again on its own");
    // Refresh asks again.
    *r.store.lock().unwrap() = vec![found("T")];
    r.p.refresh(r.t + MAX_BACKOFF);
    let ev = r.p.step(r.t + MAX_BACKOFF, r.unix);
    assert_eq!(quotas(&ev)[0].source, Source::Account);
    // So does a settings change.
    let mut r = rig_with(vec![TokenRead::Refused, found("T")], vec![usage(10.0, 1.0)]);
    r.p.set(Some(QuotaConfig { codex: false, ..cfg() }), r.t);
    let _ = r.p.step(r.t, r.unix);
    r.p.set(Some(QuotaConfig { codex: false, alerts: false, ..cfg() }), r.t);
    assert_eq!(r.p.next_account, Some(r.t));
}

#[test]
fn no_login_backs_off_and_an_expired_one_is_never_sent() {
    let mut r = rig_with(vec![TokenRead::Missing], vec![]);
    r.p.set(Some(QuotaConfig { codex: false, ..cfg() }), r.t);
    let _ = r.p.step(r.t, r.unix);
    assert_eq!(r.p.next_account, Some(r.t + ACCOUNT_POLL));
    let t1 = r.t + ACCOUNT_POLL;
    let _ = r.p.step(t1, r.unix);
    assert_eq!(r.p.next_account, Some(t1 + 2 * ACCOUNT_POLL), "backed off");
    // A stored token that already expired: not sent, estimate, backoff.
    let mut r = rig_with(vec![TokenRead::Found(ClaudeToken::new("OLD", Some(1_000)))], vec![usage(10.0, 1.0)]);
    r.p.set(Some(QuotaConfig { codex: false, ..cfg() }), r.t);
    let ev = r.p.step(r.t, r.unix);
    assert!(r.http.seen.lock().unwrap().is_empty(), "a stale token is never sent");
    assert_eq!(quotas(&ev)[0].source, Source::LocalEstimate);
    assert!(r.p.token.is_none());
}

#[test]
fn claude_logs_are_read_incrementally_and_stale_projects_skipped() {
    let r = rig(None, vec![]);
    let line = |at: i64, id: &str, n: u64| {
        format!(r#"{{"type":"assistant","timestamp":"{}","requestId":"{id}","message":{{"id":"{id}","usage":{{"output_tokens":{n}}}}}}}"#, iso(at))
    };
    let live = r.dir.path().join("claude/projects/live/s.jsonl");
    write(&live, &format!("{}\n", line(r.unix - 60, "a", 100)));
    // A project last written two days ago.
    let old = r.dir.path().join("claude/projects/old/s.jsonl");
    write(&old, &format!("{}\n", line(r.unix - 172_800, "o", 7)));
    set_mtime(&old, r.unix - 172_800);
    set_dir_mtime(old.parent().unwrap(), r.unix - 172_800);
    let mut logs = scan::ClaudeLogs::default();
    let claude = r.dir.path().join("claude");
    assert_eq!(logs.estimate(&claude, r.unix).windows[0].tokens, Some(100));
    // Appended, with a line still being written: only whole lines count.
    {
        use std::io::Write;
        let mut f = std::fs::File::options().append(true).open(&live).unwrap();
        write!(f, "{}\n{{\"type\":\"assist", line(r.unix - 30, "b", 20)).unwrap();
    }
    assert_eq!(logs.estimate(&claude, r.unix).windows[0].tokens, Some(120));
    {
        use std::io::Write;
        let mut f = std::fs::File::options().append(true).open(&live).unwrap();
        writeln!(f, "ant\"}}").unwrap();
    }
    assert_eq!(logs.estimate(&claude, r.unix).windows[0].tokens, Some(120), "the finished junk line adds nothing");
    // Replaced by a shorter file: read again from the start.
    write(&live, &format!("{}\n", line(r.unix - 10, "c", 5)));
    assert_eq!(logs.estimate(&claude, r.unix).windows[0].tokens, Some(5));
    // A stale project is not looked into between listings: a resumed old session shows at the
    // next listing (appending does not change the folder's time).
    {
        use std::io::Write;
        let mut f = std::fs::File::options().append(true).open(&old).unwrap();
        writeln!(f, "{}", line(r.unix - 5, "d", 1000)).unwrap();
    }
    assert_eq!(logs.estimate(&claude, r.unix).windows[0].tokens, Some(5));
    assert_eq!(logs.estimate(&claude, r.unix + scan::RELIST_SECS).windows[0].tokens, Some(1005), "seen at the next listing");
}
