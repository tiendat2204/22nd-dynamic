//! `22nd-notify`: tells the 22nd Dynamic island about AI-agent sessions and
//! script events over the local IPC listener (`dyn-ipc`).
//!
//! ```text
//! 22nd-notify hook [<Event>] [--agent claude|codex|gemini|cursor|copilot] [--timeout <secs>] [--rex-block <id>]
//!     Reads the hook's JSON on stdin and forwards it. For a PermissionRequest
//!     it waits for the island's Allow / Deny and prints the decision JSON.
//!     When the island is not running, turned off, or does not answer in
//!     time, it prints NOTHING and exits 0: the agent asks in its terminal.
//! 22nd-notify command-done --exit <code> --duration-ms <ms> [--term <t>]
//!                          [--bundle <id>] [--rex-block <id>] -- <command line>
//!     A shell command finished (the Developer snippets in `assets/shell`);
//!     silent, exit 0, whether or not the island listens.
//! 22nd-notify send --title <text> [--body <text>] [--icon <symbol>]
//!                  [--status info|working|waiting|done|error] [--id <key>]
//!     Shows a message from a script. Exits 1 when the island is not running
//!     (or Agents is off), 2 on a usage error, 0 when shown.
//! 22nd-notify schedule (--at <HH:MM> | --in <10m>) [--title <text>] <text>
//! 22nd-notify schedule list
//! 22nd-notify schedule cancel <id>
//!     A card that shows on the island at a time (kept by the island in
//!     `schedule.json` next to its config, across restarts). `list` reads
//!     that file; adding and cancelling need the island running (exit 1
//!     otherwise), 2 on a usage error.
//! ```
//!
//! It never runs anything it receives.

use std::io::Read;
use std::process::ExitCode;
use std::time::Duration;

use dyn_core::agent::{AgentMsg, Phase, Source};
use dyn_core::schedule::{Schedule, ScheduleOp, Scheduled};
use dyn_ipc::{client, hook, Endpoint, Hello, VERSION};

/// Longest hook input read from stdin.
const STDIN_MAX: u64 = 1024 * 1024;
/// Default and largest wait for a decision (seconds). The installed hook's own
/// timeout (`dyn_ipc::install::ASK_HOOK_TIMEOUT`) is above the default.
const WAIT_DEFAULT: u64 = 320;
const WAIT_MAX: u64 = 3600;

const USAGE: &str = "usage:
  22nd-notify hook [<Event>] [--agent claude|codex|gemini|cursor|copilot] [--timeout <secs>] [--rex-block <id>]
  22nd-notify send --title <text> [--body <text>] [--icon <symbol>] [--status info|working|waiting|done|error] [--id <key>]
  22nd-notify schedule (--at <HH:MM> | --in <10m>) [--title <text>] <text>
  22nd-notify schedule list
  22nd-notify schedule cancel <id>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("hook") => {
            run_hook(&args[1..]);
            // Whatever happened, never block or fail the agent.
            ExitCode::SUCCESS
        }
        Some("send") => run_send(&args[1..]),
        Some("schedule") => run_schedule(&args[1..]),
        Some("command-done") => {
            run_command_done(&args[1..]);
            // The shell snippets never wait on or report the bridge.
            ExitCode::SUCCESS
        }
        Some("--version" | "-V") => {
            println!("22nd-notify {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("--help" | "-h") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// `command-done`: report a finished shell command (best effort, silent).
fn run_command_done(args: &[String]) {
    let (opts, cmd) = match args.iter().position(|a| a == "--") {
        Some(i) => (&args[..i], args[i + 1..].join(" ")),
        None => (args, String::new()),
    };
    let Ok(a) = parse_args(opts) else { return };
    let get = |k: &str| a.get(k).unwrap_or("").to_string();
    let command = dyn_core::dev::CommandEvent {
        name: cmd,
        exit: a.get("exit").and_then(|v| v.parse().ok()),
        duration_ms: a.get("duration-ms").and_then(|v| v.parse().ok()),
        source: dyn_core::dev::CommandSource::Shell { term: get("term"), bundle: get("bundle"), rex_block: get("rex-block") },
    };
    let Some(endpoint) = Endpoint::default_for_user() else { return };
    let hello = Hello { v: VERSION, wait: false, command: Some(command), schedule: None, msg: AgentMsg::default() };
    let _ = client::post(&endpoint, &hello, Duration::from_secs(2));
}

/// `--name value` pairs and bare words.
struct Args {
    words: Vec<String>,
    flags: Vec<(String, String)>,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut a = Args { words: Vec::new(), flags: Vec::new() };
    let mut it = args.iter();
    while let Some(x) = it.next() {
        if let Some(name) = x.strip_prefix("--") {
            let v = it.next().ok_or_else(|| format!("--{name} needs a value"))?;
            a.flags.push((name.to_string(), v.clone()));
        } else {
            a.words.push(x.clone());
        }
    }
    Ok(a)
}

impl Args {
    fn get(&self, name: &str) -> Option<&str> {
        self.flags.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

fn run_hook(args: &[String]) {
    let Ok(a) = parse_args(args) else { return };
    let source = match a.get("agent") {
        Some("codex") => Source::Codex,
        Some("gemini") => Source::Gemini,
        Some("cursor") => Source::Cursor,
        Some("copilot") => Source::Copilot,
        _ => Source::Claude,
    };
    let wait = a.get("timeout").and_then(|t| t.parse::<u64>().ok()).unwrap_or(WAIT_DEFAULT).clamp(1, WAIT_MAX);
    let mut input = String::new();
    if std::io::stdin().take(STDIN_MAX).read_to_string(&mut input).is_err() {
        return;
    }
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&input) else { return };
    let Some(mut call) = hook::parse(source, a.words.first().map(String::as_str), &json) else { return };
    // The agent runs in a Rex pane: the hook inherits `$REX_BLOCK` (or the
    // command line names it), so its card opens that pane and Rex's own
    // card for it stays away. Checked again by the listener.
    let rex_block = a.get("rex-block").map(str::to_string).or_else(|| std::env::var("REX_BLOCK").ok());
    call.msg = hook::with_rex_block(call.msg, rex_block.as_deref());
    let Some(endpoint) = Endpoint::default_for_user() else { return };
    let hello = Hello { v: VERSION, wait: call.wait, command: None, schedule: None, msg: call.msg };
    let Ok(Some(decision)) = client::post(&endpoint, &hello, Duration::from_secs(wait)) else { return };
    if let Some(out) = hook::decision_output(decision, call.always_rule.as_ref()) {
        println!("{out}");
    }
}

fn run_send(args: &[String]) -> ExitCode {
    let a = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("22nd-notify: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let Some(title) = a.get("title").filter(|t| !t.trim().is_empty()) else {
        eprintln!("22nd-notify: --title is required\n{USAGE}");
        return ExitCode::from(2);
    };
    let phase = match a.get("status").unwrap_or("info") {
        "info" => Phase::Info,
        "working" => Phase::Working,
        "waiting" => Phase::Waiting,
        "done" => Phase::Done,
        "error" => Phase::Error,
        other => {
            eprintln!("22nd-notify: unknown --status {other}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let msg = AgentMsg {
        source: Source::Script,
        session: a.get("id").unwrap_or("script").to_string(),
        phase,
        title: title.to_string(),
        detail: a.get("body").unwrap_or("").to_string(),
        icon: a.get("icon").unwrap_or("").to_string(),
        ..Default::default()
    };
    let Some(endpoint) = Endpoint::default_for_user() else {
        eprintln!("22nd-notify: no home folder");
        return ExitCode::FAILURE;
    };
    match client::post(&endpoint, &Hello { v: VERSION, wait: false, command: None, schedule: None, msg }, Duration::from_secs(2)) {
        Ok(_) => ExitCode::SUCCESS,
        Err(_) => {
            eprintln!("22nd-notify: 22nd Dynamic is not running, or Agents is turned off");
            ExitCode::FAILURE
        }
    }
}

// ---------------------------------------------------------------- schedule

const NOT_RUNNING: &str = "22nd-notify: 22nd Dynamic is not running, or Agents is turned off";

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// The island's list (`schedule.json` next to its config); empty when none.
fn read_schedule() -> Schedule {
    dyn_core::schedule::load()
}

fn usage_error(e: &str) -> ExitCode {
    eprintln!("22nd-notify: {e}\n{USAGE}");
    ExitCode::from(2)
}

/// "in 1h 05m" / "in 3m" / "now" for the list.
fn in_words(secs: i64) -> String {
    match (secs.max(0) + 59) / 60 {
        0 => "now".into(),
        m if m < 60 => format!("in {m}m"),
        m => format!("in {}h {:02}m", m / 60, m % 60),
    }
}

fn post_schedule(op: ScheduleOp) -> bool {
    let Some(endpoint) = Endpoint::default_for_user() else { return false };
    let hello = Hello { v: VERSION, wait: false, command: None, schedule: Some(op), msg: AgentMsg::default() };
    client::post(&endpoint, &hello, Duration::from_secs(2)).is_ok()
}

fn run_schedule(args: &[String]) -> ExitCode {
    let a = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return usage_error(&e),
    };
    let now = unix_now();
    let offset = dyn_ipc::utc_offset();
    let timed = a.get("at").is_some() || a.get("in").is_some();
    match a.words.first().map(String::as_str) {
        Some("list") if !timed => {
            let s = read_schedule();
            if s.items.is_empty() {
                println!("Nothing scheduled.");
            }
            for i in &s.items {
                let title = if i.title.is_empty() { String::new() } else { format!("{} · ", i.title) };
                println!("{}  {}  ({})  {title}{}", i.id, dyn_core::schedule::local_hhmm(i.at, offset), in_words(i.at - now), i.text);
            }
            ExitCode::SUCCESS
        }
        Some("cancel") if !timed => {
            let Some(id) = a.words.get(1).filter(|id| dyn_core::schedule::valid_id(id)) else {
                return usage_error("cancel needs an id from the list");
            };
            if !read_schedule().items.iter().any(|i| &i.id == id) {
                eprintln!("22nd-notify: nothing scheduled with id {id}");
                return ExitCode::FAILURE;
            }
            if !post_schedule(ScheduleOp::Cancel { id: id.clone() }) {
                eprintln!("{NOT_RUNNING}");
                return ExitCode::FAILURE;
            }
            println!("Cancelled {id}.");
            ExitCode::SUCCESS
        }
        _ => {
            let at = match (a.get("at"), a.get("in")) {
                (Some(t), None) => match dyn_core::schedule::parse_at(t, now, offset) {
                    Some(at) => at,
                    None => return usage_error(&format!("--at {t}: use HH:MM (24-hour) or 3:30pm")),
                },
                (None, Some(d)) => match dyn_core::schedule::parse_in(d) {
                    Some(secs) => now + secs,
                    None => return usage_error(&format!("--in {d}: use 10m, 90s, 2h or 1h30m")),
                },
                _ => return usage_error("give one of --at or --in"),
            };
            if at > now + dyn_core::schedule::AHEAD_MAX {
                return usage_error("at most a week ahead");
            }
            let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
            let id = dyn_core::schedule::new_id(seed, &read_schedule().items);
            let item = Scheduled { id: id.clone(), at, text: a.words.join(" "), title: a.get("title").unwrap_or("").to_string() };
            let Some(item) = item.sanitized() else { return usage_error("the card needs a text") };
            if !post_schedule(ScheduleOp::Add(item)) {
                eprintln!("{NOT_RUNNING}");
                return ExitCode::FAILURE;
            }
            println!("Scheduled {id} for {} ({}).", dyn_core::schedule::local_hhmm(at, offset), in_words(at - now));
            ExitCode::SUCCESS
        }
    }
}
