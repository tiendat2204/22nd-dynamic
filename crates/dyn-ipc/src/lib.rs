//! Local IPC between 22nd Dynamic and AI-agent hooks / scripts.
//!
//! - Transport: a Unix socket in the app's support folder (`ipc/agent.sock`,
//!   folder 0700, socket 0600, peer uid checked) on macOS; a named pipe with a
//!   current-user-only DACL that rejects remote clients on Windows. No network
//!   listener.
//! - Protocol: one newline-terminated JSON line each way, at most
//!   [`MAX_LINE`] bytes. The client sends a [`Hello`]; when it asked to
//!   `wait`, the app answers one [`Reply`] line (or closes without one: no
//!   decision).
//! - [`hook`]: Claude Code / Codex hook JSON → [`dyn_core::agent::AgentMsg`],
//!   and the decision JSON the hook prints.
//! - [`install`]: add / remove our hook entries in `~/.claude/settings.json`
//!   and `~/.codex/hooks.json` (paths injectable; diff and timestamped backup).
//!
//! The app never executes anything a client sends: it shows short text and
//! answers Allow / Deny.

use std::io::{self, BufRead, Read};
use std::path::PathBuf;

use dyn_core::agent::{AgentMsg, Decision};
use dyn_core::schedule::ScheduleOp;
use serde::{Deserialize, Serialize};

pub mod client;
pub mod hook;
pub mod install;
pub mod server;
#[cfg(windows)]
pub mod winsec;

/// Protocol version.
pub const VERSION: u32 = 1;
/// Longest line accepted either way (bytes, newline included).
pub const MAX_LINE: usize = 64 * 1024;
/// Environment variable that overrides the endpoint (tests, manual runs
/// against a scratch listener; never needed in normal use).
pub const ENDPOINT_ENV: &str = "DYN_IPC_ENDPOINT";

/// What a client sends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub v: u32,
    /// The client waits for a [`Reply`] (a permission request).
    #[serde(default)]
    pub wait: bool,
    #[serde(default)]
    pub msg: AgentMsg,
    /// A shell command finished (`22nd-notify command-done`, the Developer
    /// snippets): delivered as a command report instead of `msg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<dyn_core::dev::CommandEvent>,
    /// A scheduled card to add or cancel (`22nd-notify schedule`):
    /// delivered as a schedule op instead of `msg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<dyn_core::schedule::ScheduleOp>,
}

/// The first line to an asking client: how long the island waits for the
/// user (seconds; the client waits a little longer, within its own cap).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ack {
    pub wait: u64,
}

/// The app's answer to a waiting client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub decision: Decision,
}

/// Where the listener lives: a socket path (Unix) or a pipe name (Windows).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint(pub PathBuf);

impl Endpoint {
    /// [`ENDPOINT_ENV`] when set, else the per-user default:
    /// `<data dir>/ipc/agent.sock` (Unix), `\\.\pipe\22nd-dynamic-<user SID>` (Windows).
    pub fn default_for_user() -> Option<Endpoint> {
        if let Some(p) = std::env::var_os(ENDPOINT_ENV).filter(|p| !p.is_empty()) {
            return Some(Endpoint(PathBuf::from(p)));
        }
        #[cfg(windows)]
        {
            // The SID, not the user name (names can be reused or spoofed by environment).
            let sid = winsec::current_user_sid().ok()?;
            Some(Endpoint(PathBuf::from(pipe_name(&sid))))
        }
        #[cfg(not(windows))]
        {
            Some(Endpoint(dyn_core::paths::data_dir()?.join("ipc").join("agent.sock")))
        }
    }
}

/// `\\.\pipe\22nd-dynamic-<id>` with the id (the user's SID) reduced to safe characters.
pub fn pipe_name(user: &str) -> String {
    let u: String = user.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).take(64).collect();
    format!(r"\\.\pipe\22nd-dynamic-{}", if u.is_empty() { "user" } else { &u })
}

/// Read one line of at most [`MAX_LINE`] bytes (without its newline).
/// `Ok(None)` at a clean end of stream; an over-long line is an error.
pub fn read_line(r: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    let n = r.by_ref().take(MAX_LINE as u64).read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
    } else if n >= MAX_LINE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"));
    }
    String::from_utf8(buf).map(Some).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not UTF-8"))
}

/// A value as one protocol line (JSON + newline).
pub fn to_line<T: Serialize>(v: &T) -> String {
    let mut s = serde_json::to_string(v).expect("protocol types serialise");
    s.push('\n');
    s
}

/// The local time's offset from UTC now (seconds east of UTC): the bridge
/// turns `schedule --at HH:MM` into a Unix time with it.
pub fn utc_offset() -> i64 {
    #[cfg(windows)]
    {
        use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        let mut tz = TIME_ZONE_INFORMATION::default();
        // SAFETY: writes the struct we own.
        let id = unsafe { GetTimeZoneInformation(&mut tz) };
        // TIME_ZONE_ID_STANDARD (1) / TIME_ZONE_ID_DAYLIGHT (2); else no zone bias.
        let bias = tz.Bias + match id {
            1 => tz.StandardBias,
            2 => tz.DaylightBias,
            _ => 0,
        };
        -i64::from(bias) * 60
    }
    #[cfg(unix)]
    {
        // SAFETY: `time` with a null pointer only returns; `localtime_r` writes the struct we own.
        unsafe {
            let t = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&t, &mut tm).is_null() {
                0
            } else {
                tm.tm_gmtoff as i64
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        0
    }
}

/// Longest terminal name / bundle id / Rex block id kept from a command report.
pub const SOURCE_FIELD_MAX: usize = 128;

/// Parse a client's line: known version, sane message (sanitised).
pub fn parse_hello(line: &str) -> Option<Hello> {
    let mut h: Hello = serde_json::from_str(line).ok()?;
    // A schedule op is cleaned like a message; an invalid one drops the line.
    h.schedule = match h.schedule.take() {
        None => None,
        Some(ScheduleOp::Add(item)) => Some(ScheduleOp::Add(item.sanitized()?)),
        Some(ScheduleOp::Cancel { id }) => Some(ScheduleOp::Cancel { id: dyn_core::schedule::valid_id(&id).then_some(id)? }),
    };
    (h.v == VERSION).then(|| Hello {
        msg: h.msg.sanitized(),
        command: h.command.map(|mut c| {
            // Matched against the ignore rules only; never shown whole.
            c.name = dyn_core::agent::clean(&c.name, 2000);
            if let dyn_core::dev::CommandSource::Shell { term, bundle, rex_block } = &mut c.source {
                for f in [term, bundle, rex_block] {
                    *f = dyn_core::agent::clean(f, SOURCE_FIELD_MAX);
                }
            }
            c
        }),
        ..h
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_core::agent::Phase;
    use std::io::Cursor;

    #[test]
    fn lines_are_bounded() {
        let mut r = Cursor::new(b"one\ntwo".to_vec());
        assert_eq!(read_line(&mut r).unwrap().as_deref(), Some("one"));
        assert_eq!(read_line(&mut r).unwrap().as_deref(), Some("two"));
        assert_eq!(read_line(&mut r).unwrap(), None);
        let mut big = Cursor::new(vec![b'x'; MAX_LINE + 10]);
        assert!(read_line(&mut big).is_err());
        let mut bad = Cursor::new(vec![0xff, 0xfe, b'\n']);
        assert!(read_line(&mut bad).is_err());
    }

    #[test]
    fn hello_round_trip_and_version_check() {
        let h = Hello { v: VERSION, wait: true, command: None, schedule: None, msg: AgentMsg { session: "s".into(), phase: Phase::Ask, ..Default::default() } };
        let line = to_line(&h);
        assert!(line.ends_with('\n'));
        assert_eq!(parse_hello(line.trim_end()), Some(h.clone()));
        let old = line.replace("\"v\":1", "\"v\":99");
        assert_eq!(parse_hello(old.trim_end()), None);
        assert_eq!(parse_hello("not json"), None);
        // The message is sanitised on the way in.
        let dirty = Hello { msg: AgentMsg { detail: "a\u{7}b\u{202E}\nc".into(), ..Default::default() }, ..h };
        assert_eq!(parse_hello(to_line(&dirty).trim_end()).unwrap().msg.detail, "ab\nc");
    }

    #[test]
    fn command_reports_are_cleaned_and_capped() {
        let cmd = dyn_core::dev::CommandEvent {
            name: "make\u{202E}x".into(),
            exit: Some(0),
            duration_ms: None,
            source: dyn_core::dev::CommandSource::Shell { term: "iTerm\u{200B}.app\n".into(), bundle: "b".repeat(500), rex_block: "r\u{E0041}1".into() },
        };
        let h = Hello { v: VERSION, wait: false, command: Some(cmd), schedule: None, msg: AgentMsg::default() };
        let got = parse_hello(to_line(&h).trim_end()).unwrap().command.unwrap();
        assert_eq!(got.name, "makex");
        let dyn_core::dev::CommandSource::Shell { term, bundle, rex_block } = got.source else { panic!() };
        assert_eq!((term.as_str(), rex_block.as_str()), ("iTerm.app", "r1"));
        assert_eq!(bundle.chars().count(), SOURCE_FIELD_MAX);
    }

    #[test]
    fn schedule_ops_are_cleaned_or_dropped() {
        use dyn_core::schedule::Scheduled;
        let add = |id: &str, text: &str| Hello {
            v: VERSION,
            wait: false,
            command: None,
            schedule: Some(ScheduleOp::Add(Scheduled { id: id.into(), at: 100, text: text.into(), title: String::new() })),
            msg: AgentMsg::default(),
        };
        let got = parse_hello(to_line(&add("a1", "tea\u{7}time")).trim_end()).unwrap();
        assert_eq!(got.schedule, Some(ScheduleOp::Add(Scheduled { id: "a1".into(), at: 100, text: "tea time".into(), title: String::new() })));
        assert_eq!(parse_hello(to_line(&add("a 1", "x")).trim_end()), None, "bad id");
        assert_eq!(parse_hello(to_line(&add("a1", " ")).trim_end()), None, "no text");
        let cancel = |id: &str| Hello { schedule: Some(ScheduleOp::Cancel { id: id.into() }), ..add("a1", "x") };
        assert!(parse_hello(to_line(&cancel("a1")).trim_end()).is_some());
        assert_eq!(parse_hello(to_line(&cancel("../x")).trim_end()), None);
        // Without one, the field stays off the wire (older islands read the same line).
        let plain = Hello { schedule: None, ..add("a1", "x") };
        assert!(!to_line(&plain).contains("schedule"));
    }

    /// The local UTC offset is whole minutes and within ±14 h.
    #[test]
    fn utc_offset_is_sane() {
        let o = utc_offset();
        assert!(o.abs() <= 14 * 3600 && o % 60 == 0, "{o}");
    }

    #[test]
    fn pipe_names_are_safe() {
        assert_eq!(pipe_name("S-1-5-21-1-2-3-1001"), r"\\.\pipe\22nd-dynamic-S-1-5-21-1-2-3-1001");
        assert_eq!(pipe_name(r"a\b c"), r"\\.\pipe\22nd-dynamic-abc");
        assert_eq!(pipe_name(""), r"\\.\pipe\22nd-dynamic-user");
    }
}
