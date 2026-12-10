//! Add / remove the `22nd-notify` hook entries in the agents' config files.
//!
//! Only ever run from an explicit Studio button, which first shows
//! [`FilePlan::diff`] for every file it would change; [`apply`] then keeps a
//! timestamped backup next to each file before writing it. Uninstall removes
//! exactly the entries this module added (hooks whose command runs
//! `22nd-notify hook`, the TOML lines tagged [`TOML_MARK`]) and nothing else.
//!
//! Every path is passed in ([`Paths::for_home`] takes the home folder), so
//! tests run on temp folders and never touch the real `~/.claude` / `~/.codex`.
//!
//! - Claude Code: `~/.claude/settings.json` → `hooks.<Event>[] = {hooks: [{type, command, timeout}]}`.
//! - Codex: `~/.codex/hooks.json` (same shape) and `[features] hooks = true`
//!   in `~/.codex/config.toml`. Codex asks the user to trust new hooks (`/hooks`).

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
/// Seconds Claude / Codex wait for a permission hook (the bridge's own cap is below it).
pub const ASK_HOOK_TIMEOUT: u32 = 330;
/// Seconds for the other hooks (the bridge returns at once).
pub const STATUS_HOOK_TIMEOUT: u32 = 10;

/// Which agent a file belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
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
        }
    }
}

/// Why a file cannot be changed safely (left untouched).
#[derive(Debug, PartialEq, Eq)]
pub enum InstallError {
    /// Not valid JSON: the user must fix it first.
    BadJson(String),
    /// Valid JSON of an unexpected shape (`hooks` is not an object, an event is not a list).
    Shape(&'static str),
    /// The bridge path has characters we will not put in a shell command.
    UnsafePath,
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstallError::BadJson(e) => write!(f, "not valid JSON: {e}"),
            InstallError::Shape(what) => write!(f, "unexpected shape: {what}"),
            InstallError::UnsafePath => f.write_str("the helper's path has quotes or shell characters"),
        }
    }
}

impl std::error::Error for InstallError {}

/// The hook command for `event` (`"<bridge>" hook <Event> [--agent codex]`).
pub fn command(bridge: &Path, event: &str, agent: Agent) -> Result<String, InstallError> {
    let p = bridge.to_string_lossy();
    #[cfg(windows)]
    let p = p.replace('\\', "/");
    if p.chars().any(|c| matches!(c, '"' | '`' | '$' | '\n' | '\r' | '\\')) {
        return Err(InstallError::UnsafePath);
    }
    let agent = match agent {
        Agent::Claude => "",
        Agent::Codex => " --agent codex",
    };
    Ok(format!("\"{p}\" hook {event}{agent}"))
}

/// A hook handler is ours: its command runs `22nd-notify … hook`.
fn is_ours(h: &Value) -> bool {
    let c = h.get("command").and_then(Value::as_str).unwrap_or("");
    c.contains(BRIDGE) && c.contains(" hook ")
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

/// Remove our handlers from a `hooks` object; drop groups and events they leave empty.
fn strip(hooks: &mut Map<String, Value>) -> Result<(), InstallError> {
    let mut empty = Vec::new();
    for (event, groups) in hooks.iter_mut() {
        let Some(groups) = groups.as_array_mut() else { continue };
        let before = groups.len();
        let mut touched = false;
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
    Ok(())
}

/// `text` with our hooks for `agent` (any older ones of ours replaced).
pub fn add_hooks(text: &str, bridge: &Path, agent: Agent) -> Result<String, InstallError> {
    let mut root = parse_obj(text)?;
    let hooks = root.entry("hooks").or_insert_with(|| Value::Object(Map::new()));
    let Some(hooks) = hooks.as_object_mut() else { return Err(InstallError::Shape("\"hooks\" is not an object")) };
    strip(hooks)?;
    for &event in agent.events() {
        let timeout = if event == "PermissionRequest" { ASK_HOOK_TIMEOUT } else { STATUS_HOOK_TIMEOUT };
        let entry = json!({ "hooks": [{ "type": "command", "command": command(bridge, event, agent)?, "timeout": timeout }] });
        let groups = hooks.entry(event).or_insert_with(|| Value::Array(Vec::new()));
        let Some(groups) = groups.as_array_mut() else { return Err(InstallError::Shape("a hook event is not a list")) };
        groups.push(entry);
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
        strip(hooks)?;
        drop_hooks = had && hooks.is_empty();
    }
    if drop_hooks {
        root.remove("hooks");
    }
    Ok(to_text(root))
}

/// Our hooks are in `text`.
pub fn has_hooks(text: &str) -> bool {
    let Ok(root) = parse_obj(text) else { return false };
    root.get("hooks").and_then(Value::as_object).is_some_and(|h| {
        h.values().filter_map(Value::as_array).flatten().filter_map(|g| g.get("hooks").and_then(Value::as_array)).flatten().any(is_ours)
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

/// `config.toml` with `[features] hooks = true` (tagged lines; nothing else changes).
pub fn codex_features_on(text: &str) -> String {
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
    s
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

/// The files the installer may change, under one home folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    pub claude_dir: PathBuf,
    pub claude_settings: PathBuf,
    pub codex_dir: PathBuf,
    pub codex_hooks: PathBuf,
    pub codex_config: PathBuf,
}

impl Paths {
    pub fn for_home(home: &Path) -> Paths {
        let claude = home.join(".claude");
        let codex = home.join(".codex");
        Paths {
            claude_settings: claude.join("settings.json"),
            claude_dir: claude,
            codex_hooks: codex.join("hooks.json"),
            codex_config: codex.join("config.toml"),
            codex_dir: codex,
        }
    }

    /// The real home folder's paths (`HOME` / `USERPROFILE`).
    pub fn user() -> Option<Paths> {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).filter(|h| !h.is_empty())?;
        Some(Paths::for_home(Path::new(&home)))
    }
}

/// One file's change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePlan {
    pub path: PathBuf,
    /// Current text (`None`: the file does not exist yet).
    pub before: Option<String>,
    pub after: String,
}

impl FilePlan {
    /// A short line diff with the file's path as its header.
    pub fn diff(&self) -> String {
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
    let mut json_file = |path: &Path, agent: Agent| -> Result<(), PlanError> {
        let before = read_opt(path).map_err(plan_err(path))?;
        if !install && before.is_none() {
            return Ok(());
        }
        let text = before.clone().unwrap_or_default();
        let after = if install { add_hooks(&text, bridge, agent) } else { remove_hooks(&text) };
        let after = after.map_err(bad).map_err(plan_err(path))?;
        if before.as_deref() != Some(after.as_str()) {
            out.push(FilePlan { path: path.to_path_buf(), before, after });
        }
        Ok(())
    };
    if paths.claude_dir.is_dir() {
        json_file(&paths.claude_settings, Agent::Claude)?;
    }
    if paths.codex_dir.is_dir() {
        json_file(&paths.codex_hooks, Agent::Codex)?;
        let p = &paths.codex_config;
        let before = read_opt(p).map_err(plan_err(p))?;
        if install || before.is_some() {
            let text = before.clone().unwrap_or_default();
            let after = if install { codex_features_on(&text) } else { codex_features_off(&text) };
            if before.as_deref() != Some(after.as_str()) && !(before.is_none() && after.is_empty()) {
                out.push(FilePlan { path: p.clone(), before, after });
            }
        }
    }
    Ok(out)
}

/// Our hooks are installed in any of the files.
pub fn installed(paths: &Paths) -> bool {
    [&paths.claude_settings, &paths.codex_hooks].iter().any(|p| std::fs::read_to_string(p).is_ok_and(|t| has_hooks(&t)))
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

/// Write every planned file: an existing one is first copied to its
/// [`backup_path`]; each write is atomic (temp file + rename). Returns the
/// backups made. Stops at the first error (files already written stay, each
/// with its backup).
pub fn apply(plans: &[FilePlan], unix_secs: u64) -> Result<Vec<PathBuf>, PlanError> {
    let mut backups = Vec::new();
    for p in plans {
        let e = plan_err(&p.path);
        // The file changed since the plan was shown: do not overwrite it blindly.
        let now = read_opt(&p.path).map_err(&e)?;
        if now != p.before {
            return Err(e(io::Error::other("the file changed since the preview; preview again")));
        }
        if p.path.exists() {
            let b = backup_path(&p.path, unix_secs);
            std::fs::copy(&p.path, &b).map_err(&e)?;
            backups.push(b);
        }
        if let Some(dir) = p.path.parent() {
            std::fs::create_dir_all(dir).map_err(&e)?;
        }
        let tmp = p.path.with_extension(format!("tmp-22nd-{}", std::process::id()));
        let r = (|| {
            let mut f = std::fs::File::create(&tmp)?;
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
        // Installing twice changes nothing.
        assert_eq!(add_hooks(&after, bridge(), Agent::Claude).unwrap(), after);
        // Uninstall restores exactly the user's content.
        let back = remove_hooks(&after).unwrap();
        let orig: Value = serde_json::from_str(USER).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&back).unwrap(), orig);
    }

    #[test]
    fn uninstall_drops_hooks_only_when_we_emptied_it() {
        let mine = add_hooks("", bridge(), Agent::Claude).unwrap();
        let v: Value = serde_json::from_str(&remove_hooks(&mine).unwrap()).unwrap();
        assert_eq!(v, json!({}));
        // The user's empty `hooks` stays.
        let v: Value = serde_json::from_str(&remove_hooks(r#"{"hooks":{}}"#).unwrap()).unwrap();
        assert_eq!(v, json!({ "hooks": {} }));
        // The user's own empty event list stays too.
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
        let on = codex_features_on(user);
        assert_eq!(on, format!("model = \"o4\"\n\n[features]\nhooks = true {TOML_MARK}\nweb = true\n\n[tui]\nx = 1\n"));
        assert_eq!(codex_features_off(&on), user);
        // No [features] table yet.
        let on = codex_features_on("model = \"o4\"\n");
        assert_eq!(on, format!("model = \"o4\"\n\n[features] {TOML_MARK}\nhooks = true {TOML_MARK}\n"));
        assert_eq!(codex_features_off(&on), "model = \"o4\"\n");
        // Already on: nothing to do; off: turned on and restored.
        assert_eq!(codex_features_on("[features]\nhooks = true\n"), "[features]\nhooks = true\n");
        let on = codex_features_on("[features]\nhooks = false\n");
        assert_eq!(on, format!("[features]\nhooks = true {TOML_WAS_OFF}\n"));
        assert_eq!(codex_features_off(&on), "[features]\nhooks = false\n");
        assert_eq!(codex_features_on(""), format!("[features] {TOML_MARK}\nhooks = true {TOML_MARK}\n"));
        assert_eq!(codex_features_off(&codex_features_on("")), "");
    }

    #[test]
    fn plan_apply_backup_and_uninstall_on_a_temp_home() {
        let home = scratch("home");
        let paths = Paths::for_home(&home);
        // Neither agent installed: nothing to do.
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
        // A stale plan is refused.
        assert!(apply(&plans, 1_765_380_613).is_err());
        // Uninstall: back to the user's content; the codex files keep nothing of ours.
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
    fn backup_names_are_utc_timestamps() {
        // 2025-12-10 15:30:12 UTC.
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
