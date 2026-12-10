//! Developer activities: a long command finished (from a Rex block or the
//! shell integration snippet), as the island sees it.
//!
//! Pure and platform-free: command-name shortening (arguments trimmed, so a
//! token passed as a flag never reaches the island), duration text, the
//! threshold / ignore list / "terminal is frontmost" rule, and
//! [`DoneMerger`], which prefers the shell snippet's report (it has the exit
//! code and the full command name) over the one Rex derives for the same
//! block.
//!
//! The apps only adapt: they feed [`CommandEvent`]s in, ask
//! [`DevRules::should_show`] with the frontmost app, and draw the card.

use serde::{Deserialize, Serialize};

/// Longest shortened command name (characters, ellipsis included).
pub const NAME_MAX: usize = 28;
/// Default threshold: a command that ran at least this long is reported.
pub const DEFAULT_THRESHOLD_SECS: u32 = 10;
/// Threshold range offered in Studio (seconds).
pub const THRESHOLD_RANGE: (u32, u32) = (2, 3600);
/// Seconds a Rex-derived report waits for the shell snippet's report of the
/// same block (which carries the exit code) before it is shown on its own.
pub const MERGE_GRACE_SECS: f64 = 1.5;

/// Interactive or long-lived commands that never produce a "finished" card
/// (editors, pagers, remote shells, monitors, watchers, dev servers, REPLs).
/// An entry of several words matches when the command starts with its first
/// word and contains the others (`tail -f` matches `tail -n 50 -f log`).
pub const DEFAULT_IGNORE: &[&str] = &[
    "vim", "nvim", "vi", "nano", "emacs", "hx", "micro", "less", "more", "most", "man", "ssh", "mosh", "et", "top", "htop",
    "btop", "glances", "watch", "tail -f", "tail -F", "journalctl -f", "cargo watch", "bacon", "tmux", "screen", "zellij",
    "fzf", "lazygit", "tig", "k9s", "psql", "mysql", "sqlite3", "redis-cli", "irb", "ghci", "claude", "codex",
    "npm run dev", "npm start", "pnpm dev", "pnpm run dev", "yarn dev", "bun dev", "bun run dev", "vite", "next dev",
    "rails server", "rails s", "flask run", "uvicorn", "hugo server", "jekyll serve", "python -m http.server",
];

/// Where a finished command ran.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandSource {
    /// A Rex block (from the Rex server's event stream).
    Rex {
        session_id: String,
        block_id: String,
        /// The session / block name shown on the card.
        #[serde(default)]
        label: String,
    },
    /// The shell integration snippet (any terminal).
    Shell {
        /// `$TERM_PROGRAM` (`Apple_Terminal`, `iTerm.app`, `vscode`, `rex`, …); may be empty.
        #[serde(default)]
        term: String,
        /// macOS: `$__CFBundleIdentifier` of the terminal app; empty when unknown.
        #[serde(default)]
        bundle: String,
        /// `$REX_BLOCK` when the shell runs inside Rex (merges with the Rex report).
        #[serde(default)]
        rex_block: String,
    },
}

/// A command finished.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandEvent {
    /// The command. From the shell snippet (through `22nd-notify` and the
    /// local IPC): the **full command line**, so multi-word ignore entries
    /// (`tail -f`) can match; the app passes it through [`DevRules::admit`]
    /// at once, which keeps only the [`short_command`] name; the full line
    /// is never stored or logged. From Rex: the process name.
    pub name: String,
    /// Exit code; `None` when the source cannot tell (a Rex block's command).
    #[serde(default)]
    pub exit: Option<i32>,
    /// How long it ran, in milliseconds; `None` when unknown (it was already
    /// running when we started watching).
    #[serde(default)]
    pub duration_ms: Option<u64>,
    pub source: CommandSource,
}

impl CommandEvent {
    /// Success tick (`Some(true)`), error (`Some(false)`), or unknown exit.
    pub fn succeeded(&self) -> Option<bool> {
        self.exit.map(|c| c == 0)
    }

    /// The user cancelled it (Ctrl+C: exit 130 from a POSIX shell, or
    /// Windows' `STATUS_CONTROL_C_EXIT`): not "done", so no card (Rex's rule).
    pub fn cancelled(&self) -> bool {
        matches!(self.exit, Some(130) | Some(-1_073_741_510))
    }

    /// The Rex block this ran in, if known (either source).
    pub fn rex_block(&self) -> Option<&str> {
        match &self.source {
            CommandSource::Rex { block_id, .. } => Some(block_id),
            CommandSource::Shell { rex_block, .. } if !rex_block.is_empty() => Some(rex_block),
            CommandSource::Shell { .. } => None,
        }
    }

    /// The card's display name ([`short_command`]).
    pub fn short_name(&self) -> String {
        short_command(&self.name)
    }
}

/// What developer sources report to the app (`Event::Dev`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DevEvent {
    /// Rex blocks running a command or a working program, after every
    /// change (empty: nothing runs).
    RexRunning(Vec<crate::rex::RunningBlock>),
    /// A Rex block waits for the user, finished or failed (or stopped waiting).
    RexStatus(crate::rex::StatusChange),
    /// A command finished (a Rex block or the shell snippet).
    CommandDone(CommandEvent),
    /// The Rex blocks on screen (each shown session's focused block), after
    /// every change: cards for them are hidden while Rex is in front.
    RexOnScreen(Vec<String>),
    /// Rex quit, cannot be reached, or was turned off: drop every Rex activity.
    RexGone,
    /// A dev server port opened in a Rex block (one card per appearance).
    PortOpened(crate::rex_ports::PortCard),
    /// That port closed, or its block / host went away: drop its card silently.
    PortClosed { block_id: String, port: u16 },
    /// A terminal's own notification (OSC 9 / 777) or bell in a Rex block.
    RexNotice(crate::rex::RexNotice),
    /// This machine's Rex toggled its Quick Terminal for a script
    /// (`rex do client.quick_terminal.toggle`): look at Rex's windows
    /// ([`crate::rex::quick_terminal_down`]).
    RexQuickTerminal,
}

// ---------------------------------------------------------------- names

/// Wrappers skipped before the real program (`sudo cargo build` → `cargo build`).
const WRAPPERS: &[&str] = &["sudo", "doas", "env", "time", "nohup", "nice", "command", "builtin", "exec", "noglob", "caffeinate", "rtk"];

/// Wrapper flags followed by a value.
const WRAPPER_VALUE_FLAGS: &[&str] = &["-n", "-u", "-g", "-C", "-D", "-p", "-h", "-S", "-T", "-U", "-r", "-t"];

/// Tools whose first argument is a subcommand worth keeping (`cargo build`).
const SUBCOMMAND_TOOLS: &[&str] = &[
    "cargo", "git", "npm", "pnpm", "yarn", "bun", "deno", "go", "docker", "podman", "kubectl", "helm", "brew", "pip", "pip3",
    "uv", "poetry", "swift", "terraform", "tofu", "gradle", "gradlew", "mvn", "dotnet", "rustup", "gh", "npx", "bunx", "pnpx",
    "pod", "flutter", "dart", "just", "make", "mise", "nx", "turbo", "rails", "bundle", "mix", "composer", "xcrun", "zig",
    "stack", "cabal", "sbt", "bazel", "pulumi", "aws", "gcloud", "az", "fly", "vercel", "wrangler", "rex",
];

/// Runners whose subcommand runs a named script (`npm run build`): keep both.
const SCRIPT_RUNNERS: &[&str] = &["npm", "pnpm", "yarn", "bun"];

/// `NAME=value` (POSIX) or `$env:NAME=value` / `$NAME=value` (PowerShell),
/// the value possibly quoted (the tokenizer keeps quoted spans in the token).
fn is_env_assignment(tok: &str) -> bool {
    let Some((k, _)) = tok.split_once('=') else { return false };
    let k = k.strip_prefix("$env:").or_else(|| k.strip_prefix('$')).unwrap_or(k);
    let mut c = k.chars();
    c.next().is_some_and(|f| f.is_ascii_alphabetic() || f == '_') && c.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn basename(tok: &str) -> &str {
    let t = tok.rsplit(['/', '\\']).next().unwrap_or(tok);
    let t = t.strip_suffix(".exe").unwrap_or(t);
    t.trim_start_matches('-')
}

/// A word that can stand for a subcommand / script name (not a flag, path,
/// assignment, URL or quoted text).
fn is_word(tok: &str) -> bool {
    !tok.is_empty()
        && !tok.starts_with('-')
        && tok.chars().all(|c| c.is_alphanumeric() || matches!(c, ':' | '_' | '-' | '.' | '@' | '…'))
        && !tok.contains("..")
}

/// A program name we may show: its basename is a plain word (no `=`, `$`,
/// quotes, `;`, backticks, parentheses: those are shell syntax and may carry
/// a secret).
fn is_program(tok: &str) -> bool {
    let b = basename(tok);
    !b.is_empty() && b.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '@' | ':' | '…')) && !tok.contains(['=', '$', '\'', '"', '`', ';', '(', ')'])
}

/// The command line as statements of words: split at whitespace and at
/// `;`, `&&`, `||`, `|`, `&` and newlines, quoted spans (`'…'`, `"…"`) kept
/// inside their word (so a quoted secret never becomes a word of its own).
fn statements(cmdline: &str) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = vec![Vec::new()];
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let flush = |word: &mut String, out: &mut Vec<Vec<String>>| {
        if !word.is_empty() {
            if let Some(st) = out.last_mut() {
                st.push(std::mem::take(word));
            }
        }
    };
    for c in cmdline.chars() {
        match quote {
            Some(q) => {
                word.push(c);
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                '\'' | '"' => {
                    word.push(c);
                    quote = Some(c);
                }
                ';' | '&' | '|' | '\n' => {
                    flush(&mut word, &mut out);
                    if !out.last().is_some_and(Vec::is_empty) {
                        out.push(Vec::new());
                    }
                }
                c if c.is_whitespace() => flush(&mut word, &mut out),
                c => word.push(c),
            },
        }
    }
    flush(&mut word, &mut out);
    out.retain(|s| !s.is_empty());
    out
}

/// One statement's words after leading assignments and wrappers (with a
/// wrapper's own flags), the program as a basename; `None` when what is left
/// does not start with a plain program name.
fn statement_words(st: &[String]) -> Option<Vec<String>> {
    let mut toks = st.iter().map(String::as_str).peekable();
    // Assignments and wrappers, in any order.
    loop {
        match toks.peek() {
            Some(t) if is_env_assignment(t) => {
                toks.next();
            }
            Some(t) if WRAPPERS.contains(&basename(t)) => {
                toks.next();
                while let Some(t) = toks.next_if(|t| t.starts_with('-') || is_env_assignment(t)) {
                    // A wrapper flag that takes a value (`nice -n 5`, `sudo -u bob`).
                    if WRAPPER_VALUE_FLAGS.contains(&t) {
                        toks.next();
                    }
                }
            }
            _ => break,
        }
    }
    let prog = toks.next().filter(|p| is_program(p))?;
    Some(std::iter::once(basename(prog).to_string()).chain(toks.map(str::to_string)).collect())
}

/// The words of the command's first statement that runs a plain program
/// (`TOKEN=x; cargo build` → `cargo build`), the program as a basename.
/// Empty when there is none.
pub fn command_words(cmdline: &str) -> Vec<String> {
    statements(cmdline).iter().find_map(|st| statement_words(st)).unwrap_or_default()
}

/// Cap `s` at `max` characters with a trailing ellipsis.
pub fn ellipsize(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out = out.trim_end().to_string();
    out.push('…');
    out
}

/// The card's command name: the program, plus its subcommand for tools that
/// have one (`cargo build`, `npm run build`, `git push`); arguments, flags,
/// paths and assignments trimmed; at most [`NAME_MAX`] characters.
/// Idempotent, so the notify CLI and the app may both apply it.
pub fn short_command(cmdline: &str) -> String {
    let w = command_words(cmdline);
    let Some(prog) = w.first() else { return String::new() };
    let mut parts = vec![prog.as_str()];
    if SUBCOMMAND_TOOLS.contains(&prog.as_str()) {
        if let Some(sub) = w.get(1).filter(|s| is_word(s)) {
            parts.push(sub);
            if SCRIPT_RUNNERS.contains(&prog.as_str()) && sub == "run" {
                if let Some(script) = w.get(2).filter(|s| is_word(s)) {
                    parts.push(script);
                }
            }
        }
    }
    ellipsize(&parts.join(" "), NAME_MAX)
}

// ---------------------------------------------------------------- duration

/// Unit labels for [`format_duration`] (from i18n: `dev.unit.*`).
#[derive(Clone, Copy, Debug)]
pub struct Units<'a> {
    pub h: &'a str,
    pub m: &'a str,
    pub s: &'a str,
    /// Between parts (`" "` in en / vi, `""` in zh).
    pub sep: &'a str,
}

impl Units<'static> {
    /// English: `1m 23s`.
    pub const EN: Units<'static> = Units { h: "h", m: "m", s: "s", sep: " " };
}

/// `42s`, `1m 23s`, `5m`, `1h 5m`, `2h` (seconds dropped from an hour up).
pub fn format_duration(ms: u64, u: Units<'_>) -> String {
    let secs = (ms + 500) / 1000;
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    let mut parts = Vec::new();
    if h > 0 {
        parts.push(format!("{h}{}", u.h));
        if m > 0 {
            parts.push(format!("{m}{}", u.m));
        }
    } else if m > 0 {
        parts.push(format!("{m}{}", u.m));
        if s > 0 {
            parts.push(format!("{s}{}", u.s));
        }
    } else {
        parts.push(format!("{s}{}", u.s));
    }
    parts.join(u.sep)
}

// ---------------------------------------------------------------- rules

/// The user's "long command finished" rules (Studio › Developer).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevRules {
    pub threshold_secs: u32,
    /// Ignore entries ([`DEFAULT_IGNORE`] format).
    pub ignore: Vec<String>,
    /// Show the card even when the terminal that ran the command is frontmost.
    pub always_show: bool,
}

impl Default for DevRules {
    fn default() -> Self {
        DevRules { threshold_secs: DEFAULT_THRESHOLD_SECS, ignore: default_ignore(), always_show: false }
    }
}

/// [`DEFAULT_IGNORE`] as owned strings.
pub fn default_ignore() -> Vec<String> {
    DEFAULT_IGNORE.iter().map(|s| s.to_string()).collect()
}

/// Parse a comma / newline separated ignore list (Studio's text field).
pub fn parse_ignore(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in text.split([',', '\n', ';']) {
        let e = e.split_whitespace().collect::<Vec<_>>().join(" ");
        if !e.is_empty() && !out.contains(&e) {
            out.push(e);
        }
    }
    out
}

/// The ignore list as Studio shows it.
pub fn join_ignore(list: &[String]) -> String {
    list.join(", ")
}

/// `cmdline` (the full command line) matches an ignore entry: same program
/// (basename), and every further word of the entry appears among the
/// command's words. An empty command (nothing showable) is ignored.
pub fn is_ignored(cmdline: &str, ignore: &[String]) -> bool {
    let w = command_words(cmdline);
    let Some(prog) = w.first() else { return true };
    ignore.iter().any(|entry| {
        let mut e = entry.split_whitespace();
        e.next().is_some_and(|p| basename(p).eq_ignore_ascii_case(prog)) && e.all(|t| w[1..].iter().any(|x| x == t))
    })
}

impl DevRules {
    /// A report as it arrives (full command line): `None` when it is on the
    /// ignore list, else the event with only its [`short_command`] name kept.
    /// Call this first; the full line is never kept or logged.
    pub fn admit(&self, mut ev: CommandEvent) -> Option<CommandEvent> {
        if is_ignored(&ev.name, &self.ignore) {
            return None;
        }
        ev.name = short_command(&ev.name);
        Some(ev)
    }

    /// Show the card for `ev`? It ran at least the threshold (an unknown
    /// duration never counts), is not on the ignore list, and the terminal
    /// that ran it is not the frontmost app (unless "always show").
    pub fn should_show(&self, ev: &CommandEvent, terminal_frontmost: bool) -> bool {
        let long = ev.duration_ms.is_some_and(|ms| ms >= u64::from(self.threshold_secs) * 1000);
        long && !ev.cancelled() && !is_ignored(&ev.name, &self.ignore) && (self.always_show || !terminal_frontmost)
    }
}

// ---------------------------------------------------------------- frontmost

/// The Rex app (client) bundle id.
pub const REX_BUNDLE: &str = "com.superlogical.rex";

/// Executable names of the Rex app / server on Windows (lower case).
const REX_EXES: &[&str] = &["rex.exe", "rex server.exe", "rex-server.exe", "rexserver.exe"];

/// Windows: `exe` (a process's executable name, any case) is Rex's.
pub fn is_rex_exe(exe: &str) -> bool {
    let exe = exe.trim();
    REX_EXES.iter().any(|r| r.eq_ignore_ascii_case(exe))
}

/// The frontmost app as [`terminal_is_frontmost`] wants it: on Windows a
/// Rex executable stands for Rex's bundle id (so a Rex block on screen is
/// recognised as on macOS); anything else is passed on as it is.
pub fn frontmost_id(front: &str) -> &str {
    if is_rex_exe(front) {
        REX_BUNDLE
    } else {
        front
    }
}

/// `$TERM_PROGRAM` → the terminal app (macOS bundle id / Windows exe name).
const TERM_APPS: &[(&str, &str)] = &[
    ("Apple_Terminal", "com.apple.Terminal"),
    ("iTerm.app", "com.googlecode.iterm2"),
    ("WezTerm", "com.github.wez.wezterm"),
    ("ghostty", "com.mitchellh.ghostty"),
    ("vscode", "com.microsoft.VSCode"),
    ("WarpTerminal", "dev.warp.Warp-Stable"),
    ("rex", REX_BUNDLE),
    ("kitty", "net.kovidgoyal.kitty"),
    ("Alacritty", "org.alacritty"),
    ("Hyper", "co.zeit.hyper"),
    ("zed", "dev.zed.Zed"),
    ("tabby", "org.tabby"),
];

/// The terminal that ran `source` is the frontmost app. `frontmost` is the
/// frontmost app's bundle id (macOS) or executable name (Windows). Unknown
/// terminals are never frontmost (the card shows: better than missing it).
///
/// Rex: the card is hidden only for the block on screen (`rex_on_screen`:
/// the focused block of each session a Rex window shows; `None` when not
/// known, then any Rex block counts as on screen).
pub fn terminal_is_frontmost(source: &CommandSource, frontmost: Option<&str>, rex_on_screen: Option<&[String]>) -> bool {
    let Some(front) = frontmost.filter(|f| !f.is_empty()) else { return false };
    let same = |id: &str| !id.is_empty() && id.eq_ignore_ascii_case(front);
    let rex_shown = |block: &str| same(REX_BUNDLE) && rex_on_screen.is_none_or(|on| on.iter().any(|b| b == block));
    match source {
        CommandSource::Rex { block_id, .. } => rex_shown(block_id),
        CommandSource::Shell { term, bundle, rex_block } => {
            if !rex_block.is_empty() {
                return rex_shown(rex_block);
            }
            if same(bundle) {
                return true;
            }
            TERM_APPS.iter().any(|(t, app)| t.eq_ignore_ascii_case(term) && same(app))
                // Windows: `$TERM_PROGRAM` is rarely set; the snippet sends the host exe.
                || same(term)
        }
    }
}

// ---------------------------------------------------------------- merge

/// Prefers the shell snippet's report over Rex's for the same block: a
/// Rex-derived report waits [`MERGE_GRACE_SECS`]; a shell report naming that
/// Rex block (`$REX_BLOCK`) in the meantime replaces it. Shell reports and
/// Rex reports without a matching shell report pass through.
#[derive(Clone, Debug, Default)]
pub struct DoneMerger {
    pending: Vec<(f64, CommandEvent)>,
    /// Rex blocks whose shell report arrived first: (block, until).
    recent_shell: Vec<(String, f64)>,
}

impl DoneMerger {
    /// A report arrived at `now`. Returns what to show at once.
    pub fn offer(&mut self, ev: CommandEvent, now: f64) -> Option<CommandEvent> {
        self.recent_shell.retain(|(_, until)| *until > now);
        match &ev.source {
            CommandSource::Shell { rex_block, .. } => {
                if !rex_block.is_empty() {
                    self.pending.retain(|(_, p)| p.rex_block() != Some(rex_block.as_str()));
                    self.recent_shell.push((rex_block.clone(), now + MERGE_GRACE_SECS));
                }
                Some(ev)
            }
            CommandSource::Rex { block_id, .. } => {
                if self.recent_shell.iter().any(|(b, _)| b == block_id) {
                    return None;
                }
                self.pending.push((now + MERGE_GRACE_SECS, ev));
                None
            }
        }
    }

    /// Rex reports whose grace ran out by `now` (show them).
    pub fn due(&mut self, now: f64) -> Vec<CommandEvent> {
        let (due, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending).into_iter().partition(|(t, _)| *t <= now);
        self.pending = keep;
        due.into_iter().map(|(_, e)| e).collect()
    }

    /// When the next pending report is due.
    pub fn next_due(&self) -> Option<f64> {
        self.pending.iter().map(|(t, _)| *t).min_by(f64::total_cmp)
    }
}

/// A stable 64-bit key for a text id (FNV-1a): keyed arbiter slots per Rex
/// block / command.
pub fn key_of(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h.max(1)
}

// ---------------------------------------------------------------- shell snippets

/// The variable the shell snippets (`assets/shell/`) call the bridge through;
/// it defaults to `22nd-notify` (on `PATH`). The Studio's copy sets it to the
/// bridge inside the app, so nothing is installed into `PATH`.
pub const BRIDGE_VAR: &str = "DYN_NOTIFY_BIN";

/// Which quoting a snippet's first line uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnippetShell {
    /// zsh, bash.
    Posix,
    Fish,
    PowerShell,
}

/// Why the snippet cannot point at the bridge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnippetError {
    /// The app runs from macOS App Translocation (a temporary path): move it
    /// to Applications first.
    Translocated,
}

/// `snippet` with a first line that sets [`BRIDGE_VAR`] to the absolute
/// `bridge` path, quoted for `shell`.
pub fn snippet_with_bridge(shell: SnippetShell, snippet: &str, bridge: &str) -> Result<String, SnippetError> {
    if bridge.contains("/AppTranslocation/") {
        return Err(SnippetError::Translocated);
    }
    let line = match shell {
        SnippetShell::Posix => format!("{BRIDGE_VAR}='{}'", bridge.replace('\'', "'\\''")),
        SnippetShell::Fish => format!("set -g {BRIDGE_VAR} '{}'", bridge.replace('\\', "\\\\").replace('\'', "\\'")),
        SnippetShell::PowerShell => format!("$env:{BRIDGE_VAR} = '{}'", bridge.replace('\'', "''")),
    };
    Ok(format!("# The bridge inside 22nd Dynamic (no PATH change needed).\n{line}\n{snippet}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(name: &str, exit: i32, ms: u64) -> CommandEvent {
        CommandEvent {
            name: name.into(),
            exit: Some(exit),
            duration_ms: Some(ms),
            source: CommandSource::Shell { term: "Apple_Terminal".into(), bundle: "com.apple.Terminal".into(), rex_block: String::new() },
        }
    }

    fn rex(block: &str, name: &str, ms: u64) -> CommandEvent {
        CommandEvent {
            name: name.into(),
            exit: None,
            duration_ms: Some(ms),
            source: CommandSource::Rex { session_id: "session:s".into(), block_id: block.into(), label: "build".into() },
        }
    }

    #[test]
    fn short_names_keep_the_subcommand_and_trim_arguments() {
        let cases = [
            ("cargo build --release -p dyn-core", "cargo build"),
            ("RUST_LOG=debug cargo test --workspace", "cargo test"),
            ("sudo -E make install", "make install"),
            ("/usr/local/bin/rsync -av ./a host:/b", "rsync"),
            ("npm run build -- --watch", "npm run build"),
            ("pnpm install", "pnpm install"),
            ("git push origin main", "git push"),
            ("time ./scripts/check.sh --all", "check.sh"),
            ("curl -H 'Authorization: Bearer abc' https://x", "curl"),
            ("git -C repo status", "git"),
            ("docker compose up -d", "docker compose"),
            ("  \n  python3 train.py --epochs 3\nnext line", "python3"),
            ("env FOO=1 nice -n 5 bun run test:unit", "bun run test:unit"),
            ("sudo -u build make all", "make all"),
            ("npx tsc --noEmit", "npx tsc"),
            ("", ""),
        ];
        for (cmd, want) in cases {
            assert_eq!(short_command(cmd), want, "{cmd:?}");
        }
    }

    #[test]
    fn short_names_never_carry_secrets_or_paths() {
        assert_eq!(short_command("TOKEN=hunter2 ./deploy.sh --key sk-123"), "deploy.sh");
        assert_eq!(short_command("git clone https://user:pw@example.com/r.git"), "git clone");
        assert_eq!(short_command("cargo /tmp/x"), "cargo");
        // PowerShell assignment statement first.
        assert_eq!(short_command("$env:TOKEN='hunter2'; cargo build"), "cargo build");
        assert_eq!(short_command("$token = 'hunter2'; cargo build"), "cargo build");
        // Quoted assignment values with spaces stay in their word.
        assert_eq!(short_command(r#"API_KEY="sk-abc def" curl https://x"#), "curl");
        assert_eq!(short_command("A='x y' B=\"p q\" make"), "make");
        // Nothing showable: empty (the card shows a placeholder).
        assert_eq!(short_command("'secret value'"), "");
        assert_eq!(short_command("$(cat key)"), "");
        assert_eq!(short_command("echo hi && make test"), "echo");
        for cmd in ["$env:TOKEN='hunter2'; cargo build", r#"API_KEY="sk-abc def" curl x"#, "X=\"a;b c\" ls"] {
            let out = short_command(cmd);
            for bad in ["hunter2", "sk-abc", "def", "a;b", "=", "$", "'", "\""] {
                assert!(!out.contains(bad), "{cmd:?} → {out:?}");
            }
        }
    }

    #[test]
    fn short_names_are_capped_and_idempotent() {
        let long = "a-very-long-program-name-that-goes-on-and-on --flag";
        let s = short_command(long);
        assert_eq!(s.chars().count(), NAME_MAX);
        assert!(s.ends_with('…'));
        for cmd in ["cargo build --release", "npm run build", long, "sudo make", "x=1 y=2 ls -la"] {
            let once = short_command(cmd);
            assert_eq!(short_command(&once), once, "{cmd:?}");
        }
    }

    #[test]
    fn durations_read_like_apple() {
        let f = |ms| format_duration(ms, Units::EN);
        assert_eq!(f(0), "0s");
        assert_eq!(f(9_600), "10s");
        assert_eq!(f(42_000), "42s");
        assert_eq!(f(60_000), "1m");
        assert_eq!(f(83_000), "1m 23s");
        assert_eq!(f(3_599_000), "59m 59s");
        assert_eq!(f(3_600_000), "1h");
        assert_eq!(f(3_900_000), "1h 5m");
        assert_eq!(f(3_929_000), "1h 5m", "seconds dropped from an hour up");
        let zh = Units { h: "小时", m: "分", s: "秒", sep: "" };
        assert_eq!(format_duration(83_000, zh), "1分23秒");
    }

    #[test]
    fn threshold_ignore_and_frontmost() {
        let r = DevRules::default();
        assert!(r.should_show(&shell("cargo build", 0, 12_000), false));
        assert!(!r.should_show(&shell("cargo build", 0, 9_000), false), "under the threshold");
        assert!(!r.should_show(&shell("cargo build", 0, 12_000), true), "terminal frontmost");
        assert!(!r.should_show(&shell("vim notes.md", 0, 600_000), false), "interactive");
        assert!(!r.should_show(&shell("tail -n 50 -f app.log", 130, 60_000), false), "tail -f");
        assert!(r.should_show(&shell("tail -n 50 app.log", 0, 60_000), false), "plain tail");
        assert!(!r.should_show(&shell("cargo watch -x test", 0, 60_000), false));
        assert!(r.should_show(&shell("cargo test", 101, 60_000), false));
        assert!(!r.should_show(&shell("/usr/bin/ssh host", 255, 60_000), false), "path basename");
        let mut unknown = shell("make", 0, 60_000);
        unknown.duration_ms = None;
        assert!(!r.should_show(&unknown, false), "an unknown duration never counts");
        let always = DevRules { always_show: true, ..DevRules::default() };
        assert!(always.should_show(&shell("cargo build", 0, 12_000), true));
        // Cancelled (Ctrl+C) is not done, even with "always show".
        assert!(!always.should_show(&shell("cargo build", 130, 60_000), false));
        assert!(!r.should_show(&shell("cargo build", -1_073_741_510, 60_000), false));
        assert!(shell("x", 130, 1).cancelled() && !shell("x", 1, 1).cancelled());
    }

    #[test]
    fn admit_checks_the_full_line_then_keeps_only_the_short_name() {
        let r = DevRules::default();
        // Multi-word entries match the full line (they would not after shortening).
        assert_eq!(r.admit(shell("tail -n 50 -f app.log", 130, 60_000)), None);
        assert_eq!(r.admit(shell("python -m http.server 8000", 0, 60_000)), None);
        assert_eq!(r.admit(shell("journalctl -u x -f", 0, 60_000)), None);
        let ev = r.admit(shell("TOKEN=hunter2 cargo build --release", 0, 60_000)).unwrap();
        assert_eq!(ev.name, "cargo build");
        assert_eq!(r.admit(shell("'only quoted'", 0, 60_000)), None, "nothing showable");
    }

    #[test]
    fn ignore_list_text_round_trips() {
        let l = parse_ignore(" vim,  tail   -f ,\n\ncargo watch, vim ;less");
        assert_eq!(l, ["vim", "tail -f", "cargo watch", "less"]);
        assert_eq!(parse_ignore(&join_ignore(&l)), l);
        assert!(is_ignored("", &l), "an empty command never shows");
        assert!(!is_ignored("make", &[]));
    }

    #[test]
    fn frontmost_terminal_detection() {
        let s = |term: &str, bundle: &str, rex: &str| CommandSource::Shell { term: term.into(), bundle: bundle.into(), rex_block: rex.into() };
        assert!(terminal_is_frontmost(&s("Apple_Terminal", "", ""), Some("com.apple.Terminal"), None));
        assert!(terminal_is_frontmost(&s("", "com.googlecode.iterm2", ""), Some("com.googlecode.iterm2"), None));
        assert!(!terminal_is_frontmost(&s("Apple_Terminal", "", ""), Some("com.apple.Safari"), None));
        assert!(!terminal_is_frontmost(&s("", "", ""), Some("com.apple.Terminal"), None), "unknown terminal");
        assert!(terminal_is_frontmost(&s("", "", "block:1"), Some(REX_BUNDLE), None), "inside Rex");
        assert!(terminal_is_frontmost(&s("WindowsTerminal.exe", "", ""), Some("windowsterminal.exe"), None), "Windows exe");
        assert!(!terminal_is_frontmost(&s("Apple_Terminal", "", ""), None, None));
        let r = rex("block:1", "cargo", 1);
        assert!(terminal_is_frontmost(&r.source, Some(REX_BUNDLE), None));
        assert!(!terminal_is_frontmost(&r.source, Some("com.apple.Terminal"), None));
        // Rex in front: hidden only for the block on screen.
        let on = ["block:9".to_string()];
        assert!(!terminal_is_frontmost(&r.source, Some(REX_BUNDLE), Some(&on)), "another tab");
        assert!(terminal_is_frontmost(&rex("block:9", "make", 1).source, Some(REX_BUNDLE), Some(&on)));
        assert!(!terminal_is_frontmost(&s("rex", "", "block:1"), Some(REX_BUNDLE), Some(&on)), "shell in another tab");
        assert!(terminal_is_frontmost(&s("rex", "", "block:9"), Some(REX_BUNDLE), Some(&on)));
    }

    #[test]
    fn rex_on_windows_reads_as_rex() {
        for exe in ["rex.exe", "Rex.exe", "REX SERVER.EXE", " rex-server.exe "] {
            assert!(is_rex_exe(exe), "{exe}");
            assert_eq!(frontmost_id(exe), REX_BUNDLE);
        }
        for exe in ["rexx.exe", "windowsterminal.exe", "rex", ""] {
            assert!(!is_rex_exe(exe), "{exe}");
            assert_eq!(frontmost_id(exe), exe);
        }
        // A Rex window in front hides the card of the block on screen only.
        let r = rex("block:9", "make", 1);
        let on = ["block:9".to_string()];
        assert!(terminal_is_frontmost(&r.source, Some(frontmost_id("rex.exe")), Some(&on)));
        assert!(!terminal_is_frontmost(&rex("block:1", "make", 1).source, Some(frontmost_id("rex.exe")), Some(&on)));
    }

    #[test]
    fn merger_prefers_the_shell_report_for_a_rex_block() {
        let mut m = DoneMerger::default();
        // Rex reports first; the shell report for the same block replaces it.
        assert_eq!(m.offer(rex("block:1", "cargo", 20_000), 0.0), None);
        assert_eq!(m.next_due(), Some(MERGE_GRACE_SECS));
        let mut sh = shell("cargo build --release", 0, 20_100);
        sh.source = CommandSource::Shell { term: "rex".into(), bundle: String::new(), rex_block: "block:1".into() };
        assert_eq!(m.offer(sh.clone(), 0.4), Some(sh.clone()));
        assert!(m.due(10.0).is_empty());
        // Shell first: the Rex report that follows is dropped.
        assert_eq!(m.offer(sh.clone(), 20.0), Some(sh));
        assert_eq!(m.offer(rex("block:1", "cargo", 20_000), 20.5), None);
        assert!(m.due(30.0).is_empty());
        // No shell report: the Rex one shows after the grace.
        assert_eq!(m.offer(rex("block:2", "make", 15_000), 40.0), None);
        assert!(m.due(40.0 + MERGE_GRACE_SECS - 0.1).is_empty());
        assert_eq!(m.due(40.0 + MERGE_GRACE_SECS).len(), 1);
        assert_eq!(m.next_due(), None);
        // A plain shell report passes through.
        assert!(m.offer(shell("make", 2, 30_000), 50.0).is_some());
    }

    #[test]
    fn events_round_trip_as_json() {
        let ev = shell("cargo build", 101, 83_000);
        let json = serde_json::to_string(&ev).unwrap();
        assert_eq!(serde_json::from_str::<CommandEvent>(&json).unwrap(), ev);
        // The minimal message the notify CLI sends.
        let min: CommandEvent = serde_json::from_str(r#"{"name":"make","exit":0,"duration_ms":12000,"source":{"shell":{}}}"#).unwrap();
        assert_eq!(min.succeeded(), Some(true));
        assert_eq!(min.rex_block(), None);
    }

    #[test]
    fn keys_are_stable_and_never_zero() {
        assert_eq!(key_of("block:1"), key_of("block:1"));
        assert_ne!(key_of("block:1"), key_of("block:2"));
        assert_ne!(key_of(""), 0);
    }

    #[test]
    fn snippets_point_at_the_bundled_bridge_quoted() {
        let p = "/Applications/22nd Dynamic.app/Contents/MacOS/22nd-notify";
        let s = snippet_with_bridge(SnippetShell::Posix, "body\n", p).unwrap();
        assert!(s.contains(&format!("{BRIDGE_VAR}='{p}'\nbody")), "{s}");
        let odd = "/Users/o'neil/x $y/22nd-notify";
        assert!(snippet_with_bridge(SnippetShell::Posix, "", odd).unwrap().contains("DYN_NOTIFY_BIN='/Users/o'\\''neil/x $y/22nd-notify'"));
        assert!(snippet_with_bridge(SnippetShell::Fish, "", odd).unwrap().contains("set -g DYN_NOTIFY_BIN '/Users/o\\'neil/x $y/22nd-notify'"));
        let win = r"C:\Users\o'neil\22nd Dynamic\22nd-notify.exe";
        assert!(snippet_with_bridge(SnippetShell::PowerShell, "", win).unwrap().contains(r"$env:DYN_NOTIFY_BIN = 'C:\Users\o''neil\22nd Dynamic\22nd-notify.exe'"));
        let moved = "/private/var/folders/x/AppTranslocation/1/d/22nd Dynamic.app/Contents/MacOS/22nd-notify";
        assert_eq!(snippet_with_bridge(SnippetShell::Posix, "", moved), Err(SnippetError::Translocated));
    }
}
