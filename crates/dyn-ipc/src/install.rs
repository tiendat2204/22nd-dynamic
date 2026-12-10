//! Add / remove the `22nd-notify` hook entries in the agents' config files.
//!
//! Only ever run from an explicit Studio button, which first shows
//! [`FilePlan::diff`] for every file it would change; [`apply`] then keeps a
//! timestamped backup next to each file before writing it. Uninstall removes
//! exactly the entries this module added (hooks whose command runs
//! `22nd-notify … hook`, the TOML lines tagged [`TOML_MARK`], our own Copilot
//! hooks file) and nothing else.
//!
//! Every path is passed in ([`Paths::for_home`]), so tests run on temp
//! folders and never touch the real `~/.claude`, `~/.codex`, … files.
//!
//! - Claude Code: `~/.claude/settings.json` → `hooks.<Event>[] = {hooks: [{type, command, timeout}]}`,
//!   with `PermissionRequest` (answered from the island).
//! - Codex: `$CODEX_HOME` (default `~/.codex`) `hooks.json` (same shape, with
//!   `PermissionRequest`: Codex treats "no decision" as "ask the user", so it
//!   fails closed) and `[features] hooks = true` in `config.toml`. Codex asks
//!   the user to trust new hooks (`/hooks`).
//! - Gemini CLI: `~/.gemini/settings.json`, same shape, timeouts in ms; status only.
//! - Cursor: `~/.cursor/hooks.json` (`{version: 1, hooks: {event: [{command}]}}`); status only
//!   (only `after*` / `stop` events: never a hook whose silence could allow something).
//! - GitHub Copilot CLI: our own file `~/.copilot/hooks/22nd-dynamic.json`
//!   (`{version: 1, hooks: {event: [{type, bash, powershell, timeoutSec}]}}`); status only.
//!
//! Safety: a symlinked file is changed at its real path; the original
//! permissions are kept; CRLF files stay CRLF; a backup never overwrites
//! another; a file changed since the preview is refused; an app run from
//! macOS App Translocation is refused (its path changes every launch).

use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

/// Our hooks' command runs this binary.
pub const BRIDGE: &str = "22nd-notify";
/// Tag on every TOML line we add.
pub const TOML_MARK: &str = "# added by 22nd Dynamic";
/// Tag on a `hooks = false` line we turned on (restored on uninstall).
const TOML_WAS_OFF: &str = "# 22nd Dynamic: was false";
/// Seconds Claude / Codex wait for a permission hook (above the bridge's own
/// cap, which is above the island's longest wait).
pub const ASK_HOOK_TIMEOUT: u32 = 330;
/// Seconds for the other hooks (the bridge returns at once).
pub const STATUS_HOOK_TIMEOUT: u32 = 10;
/// Name of our Copilot hooks file (in `~/.copilot/hooks`).
pub const COPILOT_FILE: &str = "22nd-dynamic.json";

/// Which agent a file belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
    Gemini,
    Cursor,
    Copilot,
}

impl Agent {
    pub const ALL: [Agent; 5] = [Agent::Claude, Agent::Codex, Agent::Gemini, Agent::Cursor, Agent::Copilot];

    /// Events we hook, in the order they are written.
    pub fn events(self) -> &'static [&'static str] {
        match self {
            Agent::Claude => &[
                "SessionStart",
                "UserPromptSubmit",
                "PreToolUse",
                "PostToolUse",
                "PermissionRequest",
                "Notification",
                "Stop",
                "StopFailure",
                "SessionEnd",
            ],
            Agent::Codex => &["SessionStart", "UserPromptSubmit", "PreToolUse", "PostToolUse", "PermissionRequest", "Stop", "SessionEnd"],
            Agent::Gemini => &["SessionStart", "BeforeAgent", "AfterTool", "AfterAgent", "Notification", "SessionEnd"],
            Agent::Cursor => &["sessionStart", "postToolUse", "afterFileEdit", "afterShellExecution", "stop", "sessionEnd"],
            Agent::Copilot => &["sessionStart", "userPromptSubmitted", "postToolUse", "agentStop", "errorOccurred", "sessionEnd"],
        }
    }

    /// The bridge's `--agent` value.
    pub const fn flag(self) -> Option<&'static str> {
        match self {
            Agent::Claude => None,
            Agent::Codex => Some("codex"),
            Agent::Gemini => Some("gemini"),
            Agent::Cursor => Some("cursor"),
            Agent::Copilot => Some("copilot"),
        }
    }

    /// The agent may answer a permission request from our hook.
    pub const fn answers_permissions(self) -> bool {
        matches!(self, Agent::Claude | Agent::Codex)
    }
}

/// Why a file cannot be changed safely (left untouched).
#[derive(Debug, PartialEq, Eq)]
pub enum InstallError {
    /// Not valid JSON: the user must fix it first.
    BadJson(String),
    /// Valid content of an unexpected shape (`hooks` is not an object, a
    /// dotted / inline `features` key in `config.toml`, …).
    Shape(&'static str),
    /// The bridge path has characters we will not put in a shell command.
    UnsafePath,
    /// The app runs from macOS App Translocation (a random read-only path):
    /// move it to Applications first.
    Translocated,
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstallError::BadJson(e) => write!(f, "not valid JSON: {e}"),
            InstallError::Shape(what) => write!(f, "unexpected shape: {what}"),
            InstallError::UnsafePath => f.write_str("the helper's path has quotes or shell characters"),
            InstallError::Translocated => f.write_str("move 22nd Dynamic to the Applications folder first (it runs from a temporary copy)"),
        }
    }
}

impl std::error::Error for InstallError {}

fn bridge_text(bridge: &Path) -> Result<String, InstallError> {
    let p = bridge.to_string_lossy();
    if p.contains("/AppTranslocation/") {
        return Err(InstallError::Translocated);
    }
    #[cfg(windows)]
    let p = p.replace('\\', "/");
    if p.chars().any(|c| matches!(c, '"' | '`' | '$' | '\n' | '\r' | '\\')) {
        return Err(InstallError::UnsafePath);
    }
    Ok(p.to_string())
}

/// The hook command for `event` (`"<bridge>" hook <Event> [--agent …]`).
pub fn command(bridge: &Path, event: &str, agent: Agent) -> Result<String, InstallError> {
    let p = bridge_text(bridge)?;
    let flag = agent.flag().map(|f| format!(" --agent {f}")).unwrap_or_default();
    Ok(format!("\"{p}\" hook {event}{flag}"))
}

/// The hook entry for `event` in `agent`'s format.
fn entry(bridge: &Path, event: &str, agent: Agent) -> Result<Value, InstallError> {
    let cmd = command(bridge, event, agent)?;
    let ask = event == "PermissionRequest";
    Ok(match agent {
        Agent::Claude | Agent::Codex => {
            let t = if ask { ASK_HOOK_TIMEOUT } else { STATUS_HOOK_TIMEOUT };
            json!({ "hooks": [{ "type": "command", "command": cmd, "timeout": t }] })
        }
        Agent::Gemini => json!({ "hooks": [{ "name": "22nd-dynamic", "type": "command", "command": cmd, "timeout": STATUS_HOOK_TIMEOUT * 1000 }] }),
        Agent::Cursor => json!({ "command": cmd }),
        Agent::Copilot => json!({ "type": "command", "bash": cmd, "powershell": format!("& {cmd}"), "timeoutSec": STATUS_HOOK_TIMEOUT }),
    })
}

/// A hook handler (or a flat entry) is ours: a command field runs `22nd-notify … hook`.
fn is_ours(h: &Value) -> bool {
    ["command", "bash", "powershell"].iter().any(|k| {
        let c = h.get(*k).and_then(Value::as_str).unwrap_or("");
        c.contains(BRIDGE) && c.contains(" hook ")
    })
}

fn parse_obj(text: &str) -> Result<Map<String, Value>, InstallError> {
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err(InstallError::Shape("the file is not a JSON object")),
        Err(e) => Err(InstallError::BadJson(e.to_string())),
    }
}

fn to_text(m: Map<String, Value>) -> String {
    let mut s = serde_json::to_string_pretty(&Value::Object(m)).expect("JSON serialises");
    s.push('\n');
    s
}

/// Remove our handlers from a `hooks` object (nested or flat entries); drop
/// the groups and events they leave empty.
fn strip(hooks: &mut Map<String, Value>) {
    let mut empty = Vec::new();
    for (event, groups) in hooks.iter_mut() {
        let Some(groups) = groups.as_array_mut() else { continue };
        let before = groups.len();
        let mut touched = false;
        groups.retain(|g| {
            let ours = is_ours(g);
            touched |= ours;
            !ours
        });
        for g in groups.iter_mut() {
            if let Some(hs) = g.get_mut("hooks").and_then(Value::as_array_mut) {
                let n = hs.len();
                hs.retain(|h| !is_ours(h));
                touched |= hs.len() != n;
            }
        }
        if touched {
            groups.retain(|g| g.get("hooks").and_then(Value::as_array).is_none_or(|hs| !hs.is_empty()));
        }
        if groups.is_empty() && before > 0 {
            empty.push(event.clone());
        }
    }
    for e in empty {
        hooks.remove(&e);
    }
}

/// `text` with our hooks for `agent` (any older ones of ours replaced).
pub fn add_hooks(text: &str, bridge: &Path, agent: Agent) -> Result<String, InstallError> {
    let mut root = parse_obj(text)?;
    if matches!(agent, Agent::Cursor | Agent::Copilot) && !root.contains_key("version") {
        root.insert("version".into(), json!(1));
    }
    let hooks = root.entry("hooks").or_insert_with(|| Value::Object(Map::new()));
    let Some(hooks) = hooks.as_object_mut() else { return Err(InstallError::Shape("\"hooks\" is not an object")) };
    strip(hooks);
    for &event in agent.events() {
        let e = entry(bridge, event, agent)?;
        let groups = hooks.entry(event).or_insert_with(|| Value::Array(Vec::new()));
        let Some(groups) = groups.as_array_mut() else { return Err(InstallError::Shape("a hook event is not a list")) };
        groups.push(e);
    }
    Ok(to_text(root))
}

/// `text` without our hooks (other entries untouched; an emptied `hooks` goes).
pub fn remove_hooks(text: &str) -> Result<String, InstallError> {
    if text.trim().is_empty() {
        return Ok(text.to_string());
    }
    let mut root = parse_obj(text)?;
    let mut drop_hooks = false;
    if let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) {
        let had = !hooks.is_empty();
        strip(hooks);
        drop_hooks = had && hooks.is_empty();
    }
    if drop_hooks {
        root.remove("hooks");
    }
    Ok(to_text(root))
}

/// Nothing is left but `{"version": 1}` (or nothing at all).
fn only_version(text: &str) -> bool {
    parse_obj(text).is_ok_and(|m| m.iter().all(|(k, v)| k == "version" && v == &json!(1)))
}

/// Our hooks are in `text`.
pub fn has_hooks(text: &str) -> bool {
    let Ok(root) = parse_obj(text) else { return false };
    root.get("hooks").and_then(Value::as_object).is_some_and(|h| {
        h.values()
            .filter_map(Value::as_array)
            .flatten()
            .any(|g| is_ours(g) || g.get("hooks").and_then(Value::as_array).is_some_and(|hs| hs.iter().any(is_ours)))
    })
}

// ---------------------------------------------------------------- codex TOML

fn is_header(l: &str) -> bool {
    l.trim_start().starts_with('[')
}

fn is_features(l: &str) -> bool {
    let t = l.split('#').next().unwrap_or("").trim();
    t == "[features]"
}

fn key_of(l: &str) -> &str {
    l.split('=').next().unwrap_or("").trim()
}

/// `config.toml` with `[features] hooks = true` (tagged lines; nothing else
/// changes). A root-level dotted (`features.hooks = …`) or inline
/// (`features = { … }`) form is refused rather than guessed at.
pub fn codex_features_on(text: &str) -> Result<String, InstallError> {
    let root_end = text.lines().position(is_header).unwrap_or(usize::MAX);
    for l in text.lines().take(root_end) {
        let k = key_of(l);
        if l.contains('=') && (k == "features" || k.starts_with("features.") || k.starts_with("\"features\"")) {
            return Err(InstallError::Shape("config.toml sets `features` inline or with dotted keys: add `hooks = true` to it by hand"));
        }
    }
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    match lines.iter().position(|l| is_features(l)) {
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(format!("[features] {TOML_MARK}"));
            lines.push(format!("hooks = true {TOML_MARK}"));
        }
        Some(h) => {
            let end = lines[h + 1..].iter().position(|l| is_header(l)).map_or(lines.len(), |i| h + 1 + i);
            match lines[h + 1..end].iter().position(|l| key_of(l) == "hooks" || key_of(l) == "codex_hooks") {
                Some(i) => {
                    let i = h + 1 + i;
                    let value = lines[i].split('=').nth(1).unwrap_or("").split('#').next().unwrap_or("").trim().to_string();
                    if value == "false" {
                        lines[i] = format!("{} = true {TOML_WAS_OFF}", key_of(&lines[i]));
                    }
                }
                None => lines.insert(h + 1, format!("hooks = true {TOML_MARK}")),
            }
        }
    }
    let mut s = lines.join("\n");
    s.push('\n');
    Ok(s)
}

/// `config.toml` without what [`codex_features_on`] added.
pub fn codex_features_off(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for l in text.lines() {
        if l.contains(TOML_MARK) {
            continue;
        }
        if l.contains(TOML_WAS_OFF) {
            out.push(format!("{} = false", key_of(l)));
            continue;
        }
        out.push(l.to_string());
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    if out.is_empty() {
        return String::new();
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

// ---------------------------------------------------------------- plans

/// The files the installer may change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    pub claude_dir: PathBuf,
    pub claude_settings: PathBuf,
    pub codex_dir: PathBuf,
    pub codex_hooks: PathBuf,
    pub codex_config: PathBuf,
    pub gemini_dir: PathBuf,
    pub gemini_settings: PathBuf,
    pub cursor_dir: PathBuf,
    pub cursor_hooks: PathBuf,
    pub copilot_dir: PathBuf,
    /// Our own file in `~/.copilot/hooks`.
    pub copilot_hooks: PathBuf,
}

impl Paths {
    /// Under `home`, Codex at `codex_home` when given (`$CODEX_HOME`), else `home/.codex`.
    pub fn for_home_with(home: &Path, codex_home: Option<&Path>) -> Paths {
        let claude = home.join(".claude");
        let codex = codex_home.map_or_else(|| home.join(".codex"), Path::to_path_buf);
        let gemini = home.join(".gemini");
        let cursor = home.join(".cursor");
        let copilot = home.join(".copilot");
        Paths {
            claude_settings: claude.join("settings.json"),
            claude_dir: claude,
            codex_hooks: codex.join("hooks.json"),
            codex_config: codex.join("config.toml"),
            codex_dir: codex,
            gemini_settings: gemini.join("settings.json"),
            gemini_dir: gemini,
            cursor_hooks: cursor.join("hooks.json"),
            cursor_dir: cursor,
            copilot_hooks: copilot.join("hooks").join(COPILOT_FILE),
            copilot_dir: copilot,
        }
    }

    pub fn for_home(home: &Path) -> Paths {
        Paths::for_home_with(home, None)
    }

    /// The real home folder's paths (`HOME` / `USERPROFILE`, `CODEX_HOME`).
    pub fn user() -> Option<Paths> {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).filter(|h| !h.is_empty())?;
        let codex = std::env::var_os("CODEX_HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
        Some(Paths::for_home_with(Path::new(&home), codex.as_deref()))
    }

    /// (agent, its folder, its hooks file) for every agent.
    fn targets(&self) -> [(Agent, &Path, &Path); 5] {
        [
            (Agent::Claude, &self.claude_dir, &self.claude_settings),
            (Agent::Codex, &self.codex_dir, &self.codex_hooks),
            (Agent::Gemini, &self.gemini_dir, &self.gemini_settings),
            (Agent::Cursor, &self.cursor_dir, &self.cursor_hooks),
            (Agent::Copilot, &self.copilot_dir, &self.copilot_hooks),
        ]
    }

    /// The agents installed on this machine (their folder exists).
    pub fn present(&self) -> Vec<Agent> {
        self.targets().iter().filter(|t| t.1.is_dir()).map(|t| t.0).collect()
    }
}

/// One file's change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePlan {
    /// The real file (a symlink is followed).
    pub path: PathBuf,
    /// Current text (`None`: the file does not exist yet).
    pub before: Option<String>,
    pub after: String,
    /// Remove the file (our own Copilot hooks file on uninstall).
    pub delete: bool,
}

impl FilePlan {
    /// A line diff with the file's path as its header (the whole change: no
    /// part of it is left out).
    pub fn diff(&self) -> String {
        if self.delete {
            return format!("--- {} (removed)\n{}", self.path.display(), diff(self.before.as_deref().unwrap_or(""), ""));
        }
        format!("--- {}\n{}", self.path.display(), diff(self.before.as_deref().unwrap_or(""), &self.after))
    }
}

fn read_opt(p: &Path) -> io::Result<Option<String>> {
    match std::fs::read_to_string(p) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The file a path names: a symlink's target (it must exist), else the path.
fn real_path(p: &Path) -> io::Result<PathBuf> {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.file_type().is_symlink() => std::fs::canonicalize(p),
        _ => Ok(p.to_path_buf()),
    }
}

/// `after` with `before`'s line endings (a CRLF file stays CRLF).
fn keep_line_endings(before: Option<&str>, after: String) -> String {
    if before.is_some_and(|b| b.contains("\r\n")) {
        after.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        after
    }
}

/// Error of a plan: which file and why.
#[derive(Debug)]
pub struct PlanError {
    pub path: PathBuf,
    pub error: io::Error,
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.error)
    }
}

fn plan_err(path: &Path) -> impl Fn(io::Error) -> PlanError + '_ {
    move |error| PlanError { path: path.to_path_buf(), error }
}

fn bad(e: InstallError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e)
}

/// What installing (or with `install = false`, uninstalling) would change.
/// An agent whose folder does not exist is skipped (not installed on this
/// machine). Unchanged files are left out. Nothing is written.
pub fn plan(paths: &Paths, bridge: &Path, install: bool) -> Result<Vec<FilePlan>, PlanError> {
    let mut out = Vec::new();
    for (agent, dir, file) in paths.targets() {
        if !dir.is_dir() {
            continue;
        }
        let path = real_path(file).map_err(plan_err(file))?;
        let before = read_opt(&path).map_err(plan_err(&path))?;
        // Cursor / Copilot: an uninstall that leaves nothing but the
        // `version` we added removes the file (it was ours); otherwise only
        // our entries go.
        if matches!(agent, Agent::Cursor | Agent::Copilot) && !install {
            if let Some(text) = before.as_deref().filter(|t| has_hooks(t)) {
                let after = remove_hooks(text).map_err(bad).map_err(plan_err(&path))?;
                if only_version(&after) {
                    out.push(FilePlan { path, before, after: String::new(), delete: true });
                } else {
                    let after = keep_line_endings(before.as_deref(), after);
                    out.push(FilePlan { path, before, after, delete: false });
                }
            }
            continue;
        }
        if install || before.is_some() {
            let text = before.clone().unwrap_or_default();
            let after = if install { add_hooks(&text, bridge, agent) } else { remove_hooks(&text) };
            let after = keep_line_endings(before.as_deref(), after.map_err(bad).map_err(plan_err(&path))?);
            if before.as_deref() != Some(after.as_str()) {
                out.push(FilePlan { path, before, after, delete: false });
            }
        }
        if agent == Agent::Codex {
            let p = real_path(&paths.codex_config).map_err(plan_err(&paths.codex_config))?;
            let before = read_opt(&p).map_err(plan_err(&p))?;
            if install || before.is_some() {
                let text = before.clone().unwrap_or_default();
                let after = if install { codex_features_on(&text).map_err(bad).map_err(plan_err(&p))? } else { codex_features_off(&text) };
                let after = keep_line_endings(before.as_deref(), after);
                if before.as_deref() != Some(after.as_str()) && !(before.is_none() && after.is_empty()) {
                    out.push(FilePlan { path: p, before, after, delete: false });
                }
            }
        }
    }
    Ok(out)
}

/// Our hooks are installed in any of the files.
pub fn installed(paths: &Paths) -> bool {
    paths.targets().iter().any(|t| std::fs::read_to_string(t.2).is_ok_and(|s| has_hooks(&s)))
}

/// `<file>.22nd-backup-YYYYMMDD-HHMMSS` (UTC) beside `path`.
pub fn backup_path(path: &Path, unix_secs: u64) -> PathBuf {
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!("{name}.22nd-backup-{y:04}{m:02}{d:02}-{:02}{:02}{:02}", rem / 3600, rem % 3600 / 60, rem % 60))
}

/// Days since 1970-01-01 → (year, month, day) (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Copy `path` to a new backup beside it (never over an existing file:
/// `-2`, `-3`, … on a collision), with the original's permissions.
fn backup(path: &Path, unix_secs: u64) -> io::Result<PathBuf> {
    let base = backup_path(path, unix_secs);
    for n in 1..1000 {
        let b = if n == 1 { base.clone() } else { PathBuf::from(format!("{}-{n}", base.display())) };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&b) {
            Ok(mut f) => {
                std::fs::set_permissions(&b, std::fs::metadata(path)?.permissions())?;
                f.write_all(&std::fs::read(path)?)?;
                f.sync_all()?;
                return Ok(b);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "too many backups"))
}

/// Write every planned file: an existing one is first copied to a new
/// backup; each write is atomic (temp file with the original's permissions,
/// then rename onto the real file). Returns the backups made. Stops at the
/// first error (files already written stay, each with its backup).
pub fn apply(plans: &[FilePlan], unix_secs: u64) -> Result<Vec<PathBuf>, PlanError> {
    let mut backups = Vec::new();
    for p in plans {
        let e = plan_err(&p.path);
        // The file changed since the plan was shown: do not overwrite it blindly.
        let now = read_opt(&p.path).map_err(&e)?;
        if now != p.before {
            return Err(e(io::Error::other("the file changed since the preview; preview again")));
        }
        let perms = std::fs::metadata(&p.path).ok().map(|m| m.permissions());
        if p.path.exists() {
            backups.push(backup(&p.path, unix_secs).map_err(&e)?);
        }
        if p.delete {
            std::fs::remove_file(&p.path).map_err(&e)?;
            continue;
        }
        if let Some(dir) = p.path.parent() {
            std::fs::create_dir_all(dir).map_err(&e)?;
        }
        let tmp = p.path.with_extension(format!("tmp-22nd-{}", std::process::id()));
        let r = (|| {
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            if let Some(perms) = &perms {
                std::fs::set_permissions(&tmp, perms.clone())?;
            }
            f.write_all(p.after.as_bytes())?;
            f.sync_all()?;
            std::fs::rename(&tmp, &p.path)
        })();
        if r.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        r.map_err(&e)?;
    }
    Ok(backups)
}

// ---------------------------------------------------------------- diff

/// Line diff of `a` → `b`: changed lines with `-` / `+`, two lines of context
/// (` `), `…` between distant hunks.
pub fn diff(a: &str, b: &str) -> String {
    let a: Vec<&str> = a.lines().collect();
    let b: Vec<&str> = b.lines().collect();
    // LCS table (config files are small).
    let (n, m) = (a.len(), b.len());
    let mut t = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            t[i][j] = if a[i] == b[j] { t[i + 1][j + 1] + 1 } else { t[i + 1][j].max(t[i][j + 1]) };
        }
    }
    let mut ops: Vec<(char, &str)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            ops.push((' ', a[i]));
            i += 1;
            j += 1;
        } else if j < m && (i == n || t[i][j + 1] > t[i + 1][j]) {
            ops.push(('+', b[j]));
            j += 1;
        } else {
            ops.push(('-', a[i]));
            i += 1;
        }
    }
    const CONTEXT: usize = 2;
    let near = |k: usize| ops.iter().enumerate().any(|(x, o)| o.0 != ' ' && x.abs_diff(k) <= CONTEXT);
    let mut out = String::new();
    let mut skipped = false;
    for (k, (op, line)) in ops.iter().enumerate() {
        if *op == ' ' && !near(k) {
            skipped = true;
            continue;
        }
        if skipped && !out.is_empty() {
            out.push_str("…\n");
        }
        skipped = false;
        out.push(*op);
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    out
}


#[cfg(test)]
mod tests {
    use super::*;

    const BRIDGE_PATH: &str = "/Applications/22nd Dynamic.app/Contents/MacOS/22nd-notify";

    fn bridge() -> &'static Path {
        Path::new(BRIDGE_PATH)
    }

    /// A user's settings with their own hooks and other keys.
    const USER: &str = r#"{
  "model": "opus",
  "permissions": { "allow": ["Bash(ls)"] },
  "hooks": {
    "Stop": [ { "hooks": [ { "type": "command", "command": "say done" } ] } ],
    "PreToolUse": [ { "matcher": "Bash", "hooks": [ { "type": "command", "command": "/usr/local/bin/guard.sh" } ] } ]
  }
}"#;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dyn-install-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn commands_quote_the_path_and_refuse_shell_characters() {
        assert_eq!(command(bridge(), "Stop", Agent::Claude).unwrap(), format!("\"{BRIDGE_PATH}\" hook Stop"));
        assert_eq!(command(bridge(), "Stop", Agent::Codex).unwrap(), format!("\"{BRIDGE_PATH}\" hook Stop --agent codex"));
        for p in ["/a\"b/22nd-notify", "/a$(x)/22nd-notify", "/a`x`/22nd-notify"] {
            assert_eq!(command(Path::new(p), "Stop", Agent::Claude), Err(InstallError::UnsafePath));
        }
        let moved = Path::new("/private/var/folders/x/T/AppTranslocation/ABC/d/22nd Dynamic.app/Contents/MacOS/22nd-notify");
        assert_eq!(command(moved, "Stop", Agent::Claude), Err(InstallError::Translocated));
    }

    #[test]
    fn install_keeps_the_users_hooks_and_key_order() {
        let after = add_hooks(USER, bridge(), Agent::Claude).unwrap();
        assert!(has_hooks(&after) && !has_hooks(USER));
        let v: Value = serde_json::from_str(&after).unwrap();
        let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["model", "permissions", "hooks"], "order kept");
        assert_eq!(v["hooks"]["Stop"][0]["hooks"][0]["command"], "say done");
        assert_eq!(v["hooks"]["PreToolUse"][0]["matcher"], "Bash");
        for e in Agent::Claude.events() {
            let groups = v["hooks"][*e].as_array().unwrap();
            let ours: Vec<&Value> = groups.iter().filter(|g| g["hooks"][0]["command"].as_str().unwrap().contains(" hook ")).collect();
            assert_eq!(ours.len(), 1, "{e}");
            let timeout = ours[0]["hooks"][0]["timeout"].as_u64().unwrap();
            assert_eq!(timeout, if *e == "PermissionRequest" { 330 } else { 10 }, "{e}");
            assert!(ours[0].get("matcher").is_none(), "all tools / types");
        }
        assert_eq!(add_hooks(&after, bridge(), Agent::Claude).unwrap(), after);
        let back = remove_hooks(&after).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&back).unwrap(), serde_json::from_str::<Value>(USER).unwrap());
    }

    #[test]
    fn other_tools_get_status_hooks_in_their_own_format() {
        for agent in [Agent::Gemini, Agent::Cursor, Agent::Copilot] {
            assert!(!agent.answers_permissions());
            assert!(
                !agent.events().iter().any(|e| e.starts_with("before") || *e == "BeforeTool" || *e == "preToolUse" || *e == "PermissionRequest"),
                "{agent:?}: never a blocking hook"
            );
            let t = add_hooks("", bridge(), agent).unwrap();
            assert!(has_hooks(&t), "{agent:?}");
            let v: Value = serde_json::from_str(&t).unwrap();
            let first = &v["hooks"][agent.events()[0]][0];
            match agent {
                Agent::Gemini => assert_eq!(first["hooks"][0]["timeout"], 10_000, "milliseconds"),
                Agent::Cursor => {
                    assert_eq!(v["version"], 1);
                    assert!(first["command"].as_str().unwrap().ends_with("--agent cursor"));
                }
                Agent::Copilot => {
                    assert_eq!(v["version"], 1);
                    assert!(first["bash"].as_str().unwrap().ends_with("--agent copilot"));
                    assert!(first["powershell"].as_str().unwrap().starts_with("& \""));
                }
                _ => {}
            }
            // Uninstall leaves the user's other entries.
            let user = r#"{"version":1,"hooks":{"stop":[{"command":"./mine.sh"}]}}"#;
            let both = add_hooks(user, bridge(), agent).unwrap();
            let back: Value = serde_json::from_str(&remove_hooks(&both).unwrap()).unwrap();
            assert_eq!(back["hooks"]["stop"], json!([{ "command": "./mine.sh" }]), "{agent:?}");
        }
    }

    /// `rex skill setup` installs its own Claude Code / Codex hooks: ours are
    /// merged beside them (never replacing or removing them), including a
    /// group where the user put both handlers together.
    #[test]
    fn rex_skill_hooks_are_kept_through_install_and_uninstall() {
        let rex = r#"{
  "hooks": {
    "SessionStart": [ { "hooks": [ { "type": "command", "command": "rex skill hook claude-code session-start" } ] } ],
    "Stop": [ { "matcher": "", "hooks": [ { "type": "command", "command": "rex skill hook claude-code stop", "timeout": 5 } ] } ],
    "Notification": [ { "hooks": [ { "type": "command", "command": "\"/opt/rex/rex\" skill hook claude-code notify" } ] } ]
  }
}"#;
        for agent in [Agent::Claude, Agent::Codex] {
            let after = add_hooks(rex, bridge(), agent).unwrap();
            let v: Value = serde_json::from_str(&after).unwrap();
            for (event, cmd) in [("SessionStart", "session-start"), ("Stop", "stop"), ("Notification", "notify")] {
                let groups = v["hooks"][event].as_array().map(Vec::as_slice).unwrap_or_default();
                assert!(groups.iter().any(|g| g["hooks"][0]["command"].as_str().is_some_and(|c| c.ends_with(cmd) && c.contains("rex"))), "{agent:?} {event}");
            }
            // Reinstalling keeps exactly one of ours and theirs.
            let again = add_hooks(&after, bridge(), agent).unwrap();
            assert_eq!(again, after);
            // Uninstall gives back exactly what Rex had.
            let back: Value = serde_json::from_str(&remove_hooks(&after).unwrap()).unwrap();
            assert_eq!(back, serde_json::from_str::<Value>(rex).unwrap(), "{agent:?}");
        }
        // One group holding Rex's handler and ours: only ours goes.
        let mixed = format!(
            r#"{{"hooks":{{"Stop":[{{"hooks":[{{"type":"command","command":"rex skill hook claude-code stop"}},{{"type":"command","command":"\"{BRIDGE_PATH}\" hook Stop"}}]}}]}}}}"#
        );
        let v: Value = serde_json::from_str(&remove_hooks(&mixed).unwrap()).unwrap();
        assert_eq!(v["hooks"]["Stop"][0]["hooks"], json!([{ "type": "command", "command": "rex skill hook claude-code stop" }]));
        let v: Value = serde_json::from_str(&add_hooks(&mixed, bridge(), Agent::Claude).unwrap()).unwrap();
        let stop = v["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop[0]["hooks"], json!([{ "type": "command", "command": "rex skill hook claude-code stop" }]), "theirs stays in place");
        assert_eq!(stop.len(), 2, "ours added once, in its own group");
    }

    #[test]
    fn uninstall_drops_hooks_only_when_we_emptied_it() {
        let mine = add_hooks("", bridge(), Agent::Claude).unwrap();
        let v: Value = serde_json::from_str(&remove_hooks(&mine).unwrap()).unwrap();
        assert_eq!(v, json!({}));
        let v: Value = serde_json::from_str(&remove_hooks(r#"{"hooks":{}}"#).unwrap()).unwrap();
        assert_eq!(v, json!({ "hooks": {} }));
        let v: Value = serde_json::from_str(&remove_hooks(r#"{"hooks":{"Stop":[]}}"#).unwrap()).unwrap();
        assert_eq!(v, json!({ "hooks": { "Stop": [] } }));
    }

    #[test]
    fn bad_files_are_left_alone() {
        assert!(matches!(add_hooks("{ nope", bridge(), Agent::Claude), Err(InstallError::BadJson(_))));
        assert_eq!(add_hooks("[1]", bridge(), Agent::Claude), Err(InstallError::Shape("the file is not a JSON object")));
        assert_eq!(add_hooks(r#"{"hooks": 3}"#, bridge(), Agent::Claude), Err(InstallError::Shape("\"hooks\" is not an object")));
        assert_eq!(add_hooks(r#"{"hooks": {"Stop": {}}}"#, bridge(), Agent::Claude), Err(InstallError::Shape("a hook event is not a list")));
    }

    #[test]
    fn codex_toml_flag_on_and_off() {
        let user = "model = \"o4\"\n\n[features]\nweb = true\n\n[tui]\nx = 1\n";
        let on = codex_features_on(user).unwrap();
        assert_eq!(on, format!("model = \"o4\"\n\n[features]\nhooks = true {TOML_MARK}\nweb = true\n\n[tui]\nx = 1\n"));
        assert_eq!(codex_features_off(&on), user);
        let on = codex_features_on("model = \"o4\"\n").unwrap();
        assert_eq!(on, format!("model = \"o4\"\n\n[features] {TOML_MARK}\nhooks = true {TOML_MARK}\n"));
        assert_eq!(codex_features_off(&on), "model = \"o4\"\n");
        assert_eq!(codex_features_on("[features]\nhooks = true\n").unwrap(), "[features]\nhooks = true\n");
        let on = codex_features_on("[features]\nhooks = false\n").unwrap();
        assert_eq!(on, format!("[features]\nhooks = true {TOML_WAS_OFF}\n"));
        assert_eq!(codex_features_off(&on), "[features]\nhooks = false\n");
        assert_eq!(codex_features_off(&codex_features_on("").unwrap()), "");
        // Dotted or inline `features` at the root: refused, not guessed at.
        for t in ["features.hooks = false\n", "features = { web = true }\n", "model = 1\nfeatures.web = true\n[tui]\n"] {
            assert!(matches!(codex_features_on(t), Err(InstallError::Shape(_))), "{t}");
        }
        // A `features.x` key inside another table is not the root table's.
        assert!(codex_features_on("[profiles.a]\nfeatures.x = 1\n").is_ok());
    }

    #[test]
    fn plan_apply_backup_and_uninstall_on_a_temp_home() {
        let home = scratch("home");
        let paths = Paths::for_home(&home);
        assert!(plan(&paths, bridge(), true).unwrap().is_empty());
        std::fs::create_dir_all(&paths.claude_dir).unwrap();
        std::fs::write(&paths.claude_settings, USER).unwrap();
        std::fs::create_dir_all(&paths.codex_dir).unwrap();
        let plans = plan(&paths, bridge(), true).unwrap();
        assert_eq!(plans.iter().map(|p| p.path.clone()).collect::<Vec<_>>(), [paths.claude_settings.clone(), paths.codex_hooks.clone(), paths.codex_config.clone()]);
        assert!(plans[0].diff().contains("+ ") && plans[0].diff().starts_with("--- "));
        assert!(!installed(&paths));
        let backups = apply(&plans, 1_765_380_612).unwrap();
        assert_eq!(backups.len(), 1, "only the existing file is backed up");
        assert_eq!(std::fs::read_to_string(&backups[0]).unwrap(), USER);
        assert!(installed(&paths));
        assert!(apply(&plans, 1_765_380_613).is_err(), "a stale plan is refused");
        let un = plan(&paths, bridge(), false).unwrap();
        apply(&un, 1_765_380_700).unwrap();
        assert!(!installed(&paths));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&paths.claude_settings).unwrap()).unwrap();
        assert_eq!(v, serde_json::from_str::<Value>(USER).unwrap());
        assert_eq!(std::fs::read_to_string(&paths.codex_config).unwrap(), "");
        assert!(plan(&paths, bridge(), false).unwrap().is_empty(), "nothing left to remove");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn copilot_gets_its_own_file_and_loses_it_on_uninstall() {
        let home = scratch("copilot");
        let paths = Paths::for_home(&home);
        std::fs::create_dir_all(&paths.copilot_dir).unwrap();
        let plans = plan(&paths, bridge(), true).unwrap();
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].path, paths.copilot_hooks);
        apply(&plans, 1).unwrap();
        assert!(installed(&paths));
        let un = plan(&paths, bridge(), false).unwrap();
        assert!(un[0].delete && un[0].diff().contains("(removed)"));
        apply(&un, 2).unwrap();
        assert!(!paths.copilot_hooks.exists() && !installed(&paths));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn cursor_uninstall_removes_the_file_it_created_and_keeps_a_users() {
        let home = scratch("cursor");
        let paths = Paths::for_home(&home);
        std::fs::create_dir_all(&paths.cursor_dir).unwrap();
        // No file before: install creates it, uninstall removes it (no stray `version`).
        apply(&plan(&paths, bridge(), true).unwrap(), 1).unwrap();
        let un = plan(&paths, bridge(), false).unwrap();
        assert!(un[0].delete);
        apply(&un, 2).unwrap();
        assert!(!paths.cursor_hooks.exists());
        // The user's own file: only our entries go.
        std::fs::write(&paths.cursor_hooks, r#"{"version":1,"hooks":{"stop":[{"command":"./mine.sh"}]}}"#).unwrap();
        apply(&plan(&paths, bridge(), true).unwrap(), 3).unwrap();
        let un = plan(&paths, bridge(), false).unwrap();
        assert!(!un[0].delete);
        apply(&un, 4).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&paths.cursor_hooks).unwrap()).unwrap();
        assert_eq!(v, json!({ "version": 1, "hooks": { "stop": [{ "command": "./mine.sh" }] } }));
        // Copilot: entries the user added to our file survive.
        std::fs::create_dir_all(&paths.copilot_dir).unwrap();
        apply(&plan(&paths, bridge(), true).unwrap(), 5).unwrap();
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&paths.copilot_hooks).unwrap()).unwrap();
        v["hooks"]["sessionEnd"].as_array_mut().unwrap().push(json!({ "type": "command", "bash": "./log.sh" }));
        std::fs::write(&paths.copilot_hooks, v.to_string()).unwrap();
        let un = plan(&paths, bridge(), false).unwrap();
        let cp = un.iter().find(|p| p.path == paths.copilot_hooks).unwrap();
        assert!(!cp.delete && cp.after.contains("./log.sh") && !has_hooks(&cp.after));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn codex_home_is_honoured() {
        let home = scratch("codexhome");
        let elsewhere = home.join("custom-codex");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let paths = Paths::for_home_with(&home, Some(&elsewhere));
        assert_eq!(paths.codex_hooks, elsewhere.join("hooks.json"));
        let plans = plan(&paths, bridge(), true).unwrap();
        assert!(!plans.is_empty() && plans.iter().all(|p| p.path.starts_with(&elsewhere)));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn permissions_symlinks_crlf_and_backup_collisions() {
        use std::os::unix::fs::PermissionsExt;
        let home = scratch("perm");
        let paths = Paths::for_home(&home);
        std::fs::create_dir_all(&paths.claude_dir).unwrap();
        // settings.json is a symlink to a 0600 CRLF file kept elsewhere (a dotfiles repo).
        let real = home.join("dotfiles-settings.json");
        std::fs::write(&real, USER.replace('\n', "\r\n")).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&real, &paths.claude_settings).unwrap();
        let plans = plan(&paths, bridge(), true).unwrap();
        assert_eq!(plans[0].path, std::fs::canonicalize(&real).unwrap(), "the real file");
        // A backup with the same name exists already: a new one is made beside it.
        let clash = backup_path(&plans[0].path, 5);
        std::fs::write(&clash, "older backup").unwrap();
        let backups = apply(&plans, 5).unwrap();
        assert_ne!(backups[0], clash);
        assert_eq!(std::fs::read_to_string(&clash).unwrap(), "older backup", "never overwritten");
        assert!(std::fs::symlink_metadata(&paths.claude_settings).unwrap().file_type().is_symlink(), "the link stays");
        let text = std::fs::read_to_string(&real).unwrap();
        assert!(has_hooks(&text));
        assert!(text.contains("\r\n") && !text.replace("\r\n", "").contains('\n'), "still CRLF");
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600, "permissions kept");
        assert_eq!(std::fs::metadata(&backups[0]).unwrap().permissions().mode() & 0o777, 0o600, "the backup too");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn backup_names_are_utc_timestamps() {
        assert_eq!(backup_path(Path::new("/h/.claude/settings.json"), 1_765_380_612), Path::new("/h/.claude/settings.json.22nd-backup-20251210-153012"));
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    }

    #[test]
    fn diffs_show_changes_with_context() {
        let d = diff("a\nb\nc\nd\ne\nf\ng\n", "a\nb\nc\nX\ne\nf\ng\n");
        assert_eq!(d, "  b\n  c\n- d\n+ X\n  e\n  f\n");
        assert_eq!(diff("", "x\n"), "+ x\n");
        assert_eq!(diff("same\n", "same\n"), "");
    }
}
