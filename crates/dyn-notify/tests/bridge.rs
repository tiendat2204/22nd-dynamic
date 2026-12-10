//! The bridge binary against a scratch listener (a temp socket via
//! `DYN_IPC_ENDPOINT`; never the real app, never a real agent).
#![cfg(unix)]

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use dyn_core::agent::{AgentEvent, Decision, Phase, Source};
use dyn_ipc::{server, Endpoint, ENDPOINT_ENV};

const ASK: &str = r#"{"session_id":"abc","cwd":"/tmp/proj","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"cargo test"},"permission_suggestions":[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"cargo test"}],"behavior":"allow","destination":"localSettings"}]}"#;

fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("dyn-notify-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d.join("ipc").join("a.sock")
}

fn run(endpoint: &std::path::Path, args: &[&str], stdin: &str) -> (String, i32) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_22nd-notify"))
        .args(args)
        .env(ENDPOINT_ENV, endpoint)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let out = c.wait_with_output().unwrap();
    (String::from_utf8(out.stdout).unwrap(), out.status.code().unwrap_or(-1))
}

fn listen(path: &std::path::Path, answer: Option<Decision>) -> (server::Listener, mpsc::Receiver<AgentEvent>) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let l = server::listen(
        Endpoint(path.to_path_buf()),
        server::agents_only(move |e: AgentEvent| {
            if let (Some(r), Some(d)) = (&e.reply, answer) {
                r.respond(d);
            }
            tx.lock().unwrap().send(e).unwrap();
        }),
        Arc::new(std::sync::atomic::AtomicU64::new(60)),
    )
    .unwrap();
    (l, rx)
}

#[test]
fn allow_always_prints_the_decision_json() {
    let path = scratch("allow");
    let (_l, rx) = listen(&path, Some(Decision::AllowAlways));
    let (out, code) = run(&path, &["hook", "PermissionRequest"], ASK);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["hookSpecificOutput"]["decision"]["behavior"], "allow");
    assert_eq!(v["hookSpecificOutput"]["decision"]["updatedPermissions"][0]["destination"], "localSettings", "saved like the terminal");
    let ev = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!((ev.msg.source, ev.msg.phase, ev.msg.detail.as_str()), (Source::Claude, Phase::Ask, "cargo test"));
    assert!(ev.msg.can_always);
    let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
}

#[test]
fn deny_and_pass() {
    let path = scratch("deny");
    let (l, _rx) = listen(&path, Some(Decision::Deny));
    let (out, code) = run(&path, &["hook"], ASK);
    assert_eq!(code, 0);
    assert!(out.contains("\"deny\""), "{out}");
    drop(l);
    let (l, _rx) = listen(&path, Some(Decision::Pass));
    let (out, code) = run(&path, &["hook"], ASK);
    assert_eq!((out.as_str(), code), ("", 0), "no decision: nothing printed");
    drop(l);
    let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
}

#[test]
fn no_island_means_no_output_and_success() {
    let path = scratch("none");
    let (out, code) = run(&path, &["hook"], ASK);
    assert_eq!((out.as_str(), code), ("", 0));
    // Garbage input: the same.
    let (out, code) = run(&path, &["hook"], "not json");
    assert_eq!((out.as_str(), code), ("", 0));
    // A script's send reports the missing island.
    let (_, code) = run(&path, &["send", "--title", "Build"], "");
    assert_eq!(code, 1);
}

#[test]
fn a_listener_others_can_reach_is_not_trusted() {
    use std::os::unix::fs::PermissionsExt;
    let path = scratch("open");
    let (_l, rx) = listen(&path, Some(Decision::Allow));
    // Someone loosened (or planted) the folder: the bridge does not talk to it.
    std::fs::set_permissions(path.parent().unwrap(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let (out, code) = run(&path, &["hook"], ASK);
    assert_eq!((out.as_str(), code), ("", 0), "no decision from an untrusted endpoint");
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "nothing was sent");
    let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
}

#[test]
fn command_done_reports_the_shell_command() {
    let path = scratch("cmd");
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let _l = server::listen(
        Endpoint(path.clone()),
        Arc::new(move |i| {
            if let server::Incoming::Command(c) = i {
                tx.lock().unwrap().send(c).unwrap();
            }
        }),
        Arc::new(std::sync::atomic::AtomicU64::new(60)),
    )
    .unwrap();
    let (out, code) = run(&path, &["command-done", "--exit", "2", "--duration-ms", "5100", "--term", "rex", "--rex-block", "b1", "--", "cargo", "build", "--release"], "");
    assert_eq!((out.as_str(), code), ("", 0));
    let c = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!((c.name.as_str(), c.exit, c.duration_ms), ("cargo build --release", Some(2), Some(5100)));
    assert_eq!(c.rex_block(), Some("b1"));
    // No island: still silent and 0.
    let (out, code) = run(&scratch("cmd-none"), &["command-done", "--exit", "0", "--", "ls"], "");
    assert_eq!((out.as_str(), code), ("", 0));
    let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
}

#[test]
fn timeout_prints_nothing() {
    let path = scratch("slow");
    let (_l, rx) = listen(&path, None);
    let started = std::time::Instant::now();
    let (out, code) = run(&path, &["hook", "--timeout", "1"], ASK);
    assert_eq!((out.as_str(), code), ("", 0));
    assert!(started.elapsed() < Duration::from_secs(5));
    // The island hears the request withdrawn.
    let ask = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let w = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!((w.msg.phase, w.msg.ask_id), (Phase::Withdrawn, ask.msg.ask_id));
    let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
}

#[test]
fn status_hooks_and_script_messages_arrive() {
    let path = scratch("status");
    let (_l, rx) = listen(&path, None);
    let (out, code) = run(&path, &["hook", "--agent", "codex"], r#"{"session_id":"c1","cwd":"/w/app","hook_event_name":"Stop"}"#);
    assert_eq!((out.as_str(), code), ("", 0));
    let ev = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!((ev.msg.source, ev.msg.phase, ev.msg.project.as_str()), (Source::Codex, Phase::Done, "app"));
    let (_, code) = run(&path, &["send", "--title", "Build", "--body", "passed", "--status", "done", "--icon", "hammer.fill", "--id", "ci"], "");
    assert_eq!(code, 0);
    let ev = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!((ev.msg.source, ev.msg.phase, ev.msg.title.as_str(), ev.msg.detail.as_str(), ev.msg.icon.as_str(), ev.msg.session.as_str()), (Source::Script, Phase::Done, "Build", "passed", "hammer.fill", "ci"));
    let (_, code) = run(&path, &["send"], "");
    assert_eq!(code, 2);
    let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
}
