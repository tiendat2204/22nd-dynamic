//! Read a block's output tail and working directory, read-only, for the
//! island's running peek and first error ([`dyn_core::peek`]).
//!
//! The tail is two calls: `com.superlogical.terminal.format` with
//! `max_bytes` (text, `trim`, `unwrap`) answers the first part, the whole
//! output's `total` and a result `id`; `com.superlogical.terminal.blob_read`
//! then reads from `total - bytes`. A short output comes whole in the first
//! reply. The server keeps a handful of such results for a few minutes
//! (older ones are dropped), so reads stay slow ([`Watcher::read_output`]'s
//! callers: every few seconds at most, only while something shows them).

use std::path::Path;
use std::thread;

use serde_json::Value;

use super::{command, server_args, valid_id, Hub, Watcher, CALL_TIMEOUT};

/// The read-only output requests. Nothing else is sent from here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadCall {
    /// `com.superlogical.terminal.format` (plain text, at most `max_bytes`).
    Format { session: String, block: String, max_bytes: u64 },
    /// `com.superlogical.terminal.blob_read` of a `format` result.
    BlobRead { session: String, block: String, id: u64, offset: u64, max_bytes: u64 },
    /// `com.superlogical.terminal.pwd`.
    Pwd { session: String, block: String },
}

/// Most bytes a read asks for.
pub const MAX_READ: u64 = 64 * 1024;

impl ReadCall {
    /// The CLI arguments, or `None` for an invalid id.
    pub fn args(&self) -> Option<Vec<String>> {
        let (method, session, block, args) = match self {
            ReadCall::Format { session, block, max_bytes } => (
                "com.superlogical.terminal.format",
                session,
                block,
                format!(r#"{{"format":"text","max_bytes":{},"trim":true,"unwrap":true}}"#, (*max_bytes).clamp(1, MAX_READ)),
            ),
            ReadCall::BlobRead { session, block, id, offset, max_bytes } => (
                "com.superlogical.terminal.blob_read",
                session,
                block,
                format!(r#"{{"id":{id},"offset":{offset},"max_bytes":{}}}"#, (*max_bytes).clamp(1, MAX_READ)),
            ),
            ReadCall::Pwd { session, block } => ("com.superlogical.terminal.pwd", session, block, "{}".to_string()),
        };
        if !(valid_id(session) && valid_id(block)) {
            return None;
        }
        let json = format!(r#"{{"session_id":"{session}","block_id":"{block}","args":{args}}}"#);
        Some(["--autostart=false", CALL_TIMEOUT, "api", "call", method].into_iter().map(String::from).chain([json]).collect())
    }
}

/// What a read found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    /// The last bytes of the output (plain text).
    pub tail: String,
    /// The tail starts part-way through the output (its first line is a fragment).
    pub partial: bool,
    /// The whole output's length in bytes (0: unknown).
    pub total: u64,
    /// The directory a program last reported (`file://` URL or a path), when asked.
    pub pwd: Option<String>,
}

/// A `format` reply: its content, the result id when more remains, the total.
pub fn parse_format(json: &str) -> Option<(String, Option<u64>, u64)> {
    let v: Value = serde_json::from_str(json).ok()?;
    let content = v.get("content")?.as_str()?.to_string();
    let id = v.get("id").and_then(Value::as_u64);
    let total = v.get("total").and_then(Value::as_u64).unwrap_or(content.len() as u64);
    Some((content, id, total))
}

/// A `blob_read` reply's data.
pub fn parse_blob(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    Some(v.get("data")?.as_str()?.to_string())
}

/// A `pwd` reply's directory.
pub fn parse_pwd(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    v.get("pwd").and_then(Value::as_str).map(str::to_string).filter(|s| !s.is_empty())
}

fn run(bin: &Path, server: Option<&str>, c: &ReadCall) -> Option<String> {
    let out = command(bin, &server_args(server, c.args()?)?).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Read the last `bytes` of a block's output (and its directory when `pwd`)
/// on `server` (a remote host's label; `None`: this machine's).
pub fn read(bin: &Path, server: Option<&str>, session: &str, block: &str, bytes: u64, pwd: bool) -> Option<Output> {
    let (s, b) = (session.to_string(), block.to_string());
    let bytes = bytes.clamp(1, MAX_READ);
    let (content, id, total) = parse_format(&run(bin, server, &ReadCall::Format { session: s.clone(), block: b.clone(), max_bytes: bytes })?)?;
    let (tail, partial) = match id {
        None => (content, false),
        Some(id) => {
            let offset = total.saturating_sub(bytes);
            let data = parse_blob(&run(bin, server, &ReadCall::BlobRead { session: s.clone(), block: b.clone(), id, offset, max_bytes: bytes })?)?;
            (data, offset > 0)
        }
    };
    let pwd = if pwd { run(bin, server, &ReadCall::Pwd { session: s, block: b }).and_then(|j| parse_pwd(&j)) } else { None };
    Some(Output { tail, partial, total, pwd })
}

impl Watcher {
    /// Read a block's output tail off the caller's thread with the CLI the
    /// watcher found; `done` gets the result on that worker thread (`None`:
    /// not connected yet, an invalid id, or the read failed). Returns
    /// whether a read started.
    pub fn read_output(&self, session: &str, block: &str, bytes: u64, pwd: bool, done: impl FnOnce(Option<Output>) + Send + 'static) -> bool {
        if !(valid_id(session) && valid_id(block)) {
            return false;
        }
        let Some(bin) = self.shared.bin.lock().ok().and_then(|b| b.clone()) else { return false };
        let server = self.shared.server.clone();
        let (session, block) = (session.to_string(), block.to_string());
        thread::Builder::new().name("rex-output".into()).spawn(move || done(read(&bin, server.as_deref(), &session, &block, bytes, pwd))).is_ok()
    }
}

impl Hub {
    /// [`Watcher::read_output`] on the server the block's session belongs
    /// to. A remote host's block never reports a directory (`pwd` is not
    /// asked): its paths are not this Mac's files.
    pub fn read_output(&self, session: &str, block: &str, bytes: u64, pwd: bool, done: impl FnOnce(Option<Output>) + Send + 'static) -> bool {
        let server = self.state.lock().ok().and_then(|s| s.sessions.get(session).cloned()).unwrap_or_default();
        match self.remotes.get(&server) {
            Some(w) => w.read_output(session, block, bytes, false, done),
            None => self.local.as_ref().is_some_and(|w| w.read_output(session, block, bytes, pwd, done)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: &str = "session:01a258cc-12de-768b-b4ed-000000000000";
    const B: &str = "block:01a258a1-2192-7d0b-a07c-000000000000";

    #[test]
    fn only_read_only_output_requests() {
        let calls = [
            ReadCall::Format { session: S.into(), block: B.into(), max_bytes: 6144 },
            ReadCall::BlobRead { session: S.into(), block: B.into(), id: 7, offset: 100, max_bytes: 6144 },
            ReadCall::Pwd { session: S.into(), block: B.into() },
        ];
        let args: Vec<Vec<String>> = calls.iter().map(|c| c.args().unwrap()).collect();
        for a in &args {
            assert_eq!(a[..4], ["--autostart=false", CALL_TIMEOUT, "api", "call"]);
        }
        assert_eq!(args.iter().map(|a| a[4].as_str()).collect::<Vec<_>>(), [
            "com.superlogical.terminal.format",
            "com.superlogical.terminal.blob_read",
            "com.superlogical.terminal.pwd",
        ]);
        assert_eq!(args[0][5], format!(r#"{{"session_id":"{S}","block_id":"{B}","args":{{"format":"text","max_bytes":6144,"trim":true,"unwrap":true}}}}"#));
        assert_eq!(args[1][5], format!(r#"{{"session_id":"{S}","block_id":"{B}","args":{{"id":7,"offset":100,"max_bytes":6144}}}}"#));
        // Bytes are bounded; ids are validated.
        let big = ReadCall::Format { session: S.into(), block: B.into(), max_bytes: u64::MAX }.args().unwrap();
        assert!(big[5].contains(&format!("\"max_bytes\":{MAX_READ}")));
        assert_eq!(ReadCall::Pwd { session: S.into(), block: "block:\"}".into() }.args(), None);
        assert_eq!(ReadCall::Format { session: "--all".into(), block: B.into(), max_bytes: 1 }.args(), None);
    }

    #[test]
    fn replies_parse() {
        // Shapes seen from Rex 1.0.1 (API revision 31).
        assert_eq!(parse_format(r#"{"content":"abc","id":1,"total":368106}"#), Some(("abc".into(), Some(1), 368_106)));
        assert_eq!(parse_format(r#"{"content":"all of it\n","eof":true,"total":10}"#), Some(("all of it\n".into(), None, 10)));
        assert_eq!(parse_format(r#"{"nope":1}"#), None);
        assert_eq!(parse_blob(r#"{"id":1,"data":"tail\n","total":9,"eof":true}"#), Some("tail\n".into()));
        assert_eq!(parse_pwd(r#"{"pwd":"file://Mac.local/Users/a","owner":{"pid":5,"name":"zsh"}}"#), Some("file://Mac.local/Users/a".into()));
        assert_eq!(parse_pwd("{}"), None);
    }

    /// A fake `rex` serving a long output: the tail is read from its end.
    #[cfg(unix)]
    #[test]
    fn reads_the_tail_with_a_fake_rex() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("dyn-rex-output-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = r#"#!/bin/sh
case "$*" in
  *terminal.format*) echo '{"content":"head","id":3,"total":5000}' ;;
  *blob_read*'"offset":4000'*) printf '%s\n' '{"id":3,"data":"rtial\nlast line\n","total":5000,"eof":true}' ;;
  *terminal.pwd*) echo '{"pwd":"file:///tmp"}' ;;
  *) exit 2 ;;
esac
"#;
        let bin = dir.join("rex");
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        let out = read(&bin, None, S, B, 1000, true).unwrap();
        assert_eq!(out, Output { tail: "rtial\nlast line\n".into(), partial: true, total: 5000, pwd: Some("file:///tmp".into()) });
        assert_eq!(read(&bin, None, S, "nope", 1000, true), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
