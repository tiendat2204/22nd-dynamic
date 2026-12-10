//! A long command's output, read from its terminal's tail: the last line
//! (the "peek"), a progress fraction from known formats, and the first
//! meaningful error after a failure, with the file it names.
//!
//! Pure functions over text; the Rex reads live in `dyn_rex::output`, the
//! cards in `dyn_style::dev`. Nothing here runs or opens anything: a path
//! found in the output is only a candidate until [`resolve`] checks it
//! against the block's working directory and the file system.
//!
//! - **Peek** ([`last_line`]): the last non-empty line, with escape
//!   sequences, control and format characters (bidi overrides included)
//!   removed, whitespace collapsed and truncated.
//! - **Progress** ([`progress`]): cargo's `Building [==>  ] 12/34`, a
//!   bracketed or parenthesised `n/m` (ninja, docker, `(3/10)`), Jest /
//!   Vitest test counters, and a `NN%` on the last line. Anything else is
//!   `None`: no progress is better than a fake one.
//! - **First error** ([`first_error`]): rustc / cargo (`error[E0308]` and
//!   its `-->`, a test's panic), TypeScript (both `tsc` forms), ESLint
//!   (stylish and unix), GCC / Clang, Go (build and test), Vitest / Jest,
//!   pytest and Python tracebacks; then a plain `error:` line as a fallback.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

/// How much of a terminal's tail is read (bytes).
pub const TAIL_BYTES: u64 = 6 * 1024;
/// Longest peek / error line kept (characters; the card truncates further).
pub const LINE_MAX: usize = 120;
/// Longest file path taken from the output.
const PATH_MAX: usize = 1024;

// ---------------------------------------------------------------- sanitising

/// `s` without terminal escape sequences (CSI, OSC, DCS / APC / PM / SOS
/// strings, two-character escapes) and without control or format
/// characters other than `\n` and `\r`.
pub fn strip_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\u{1b}' => match it.next() {
                // CSI: parameters and intermediates, then one final byte.
                Some('[') => {
                    for c in it.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&c) {
                            break;
                        }
                    }
                }
                // OSC / DCS / SOS / PM / APC: up to BEL or ST (ESC \).
                Some(']' | 'P' | 'X' | '^' | '_') => {
                    while let Some(c) = it.next() {
                        if c == '\u{07}' {
                            break;
                        }
                        if c == '\u{1b}' {
                            if it.peek() == Some(&'\\') {
                                it.next();
                            }
                            break;
                        }
                    }
                }
                // Character set designations take one more character.
                Some('(' | ')' | '*' | '+' | '-' | '.' | '/' | '#' | '%') => {
                    it.next();
                }
                _ => {}
            },
            // C1 CSI / OSC.
            '\u{9b}' => {
                for c in it.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            }
            '\u{9d}' => {
                for c in it.by_ref() {
                    if c == '\u{07}' || c == '\u{9c}' {
                        break;
                    }
                }
            }
            '\n' | '\r' => out.push(c),
            '\t' => out.push(' '),
            c if is_hidden(c) => {}
            c => out.push(c),
        }
    }
    out
}

/// Control characters, and format characters that would make the shown
/// text differ from what it says (bidi overrides, zero-width joiners), and
/// the line / paragraph separators.
fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}')
}

/// The output's lines as a terminal shows them: escapes removed, and a line
/// rewritten with `\r` (a progress bar) reduced to its last non-empty
/// rewrite. Trailing spaces trimmed; empty lines kept.
pub fn screen_lines(text: &str) -> Vec<String> {
    strip_escapes(text)
        .split('\n')
        .map(|l| l.split('\r').rev().find(|seg| !seg.trim().is_empty()).unwrap_or("").trim_end().to_string())
        .collect()
}

/// Whitespace runs collapsed to one space, trimmed, at most `max`
/// characters (an ellipsis marks the cut).
pub fn collapse(s: &str, max: usize) -> String {
    let joined = s.split_whitespace().collect::<Vec<_>>().join(" ");
    crate::dev::ellipsize(&joined, max)
}

/// The tail's lines; when the tail starts part-way through a line (a read
/// from an offset), that first fragment is dropped.
fn tail_lines(tail: &str, partial: bool) -> Vec<String> {
    let mut lines = screen_lines(tail);
    if partial && !lines.is_empty() {
        lines.remove(0);
    }
    lines
}

/// The last non-empty line, cleaned and shortened to `max` characters.
pub fn last_line(tail: &str, partial: bool, max: usize) -> Option<String> {
    tail_lines(tail, partial).iter().rev().map(|l| collapse(l, max)).find(|l| !l.is_empty())
}

// ---------------------------------------------------------------- progress

/// A fraction in 0..=1 and how the output put it ("123/456", "45%").
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    pub fraction: f32,
    pub label: String,
}

impl Progress {
    fn of(done: u64, total: u64) -> Option<Progress> {
        (total > 0 && done <= total && total <= 10_000_000)
            .then(|| Progress { fraction: done as f32 / total as f32, label: format!("{done}/{total}") })
    }

    /// The fraction as a whole percentage ("45%").
    pub fn percent(&self) -> String {
        format!("{}%", (self.fraction.clamp(0.0, 1.0) * 100.0).floor() as u32)
    }
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("valid pattern"))
}

macro_rules! regex {
    ($p:expr) => {{
        static R: OnceLock<Regex> = OnceLock::new();
        re(&R, $p)
    }};
}

/// Lines from the bottom a progress counter may sit on (cargo's bar under
/// a "Compiling" line, a test runner's summary).
const PROGRESS_LINES: usize = 4;

/// Progress from the tail's last lines, or `None` (unknown: show nothing).
pub fn progress(tail: &str, partial: bool) -> Option<Progress> {
    let lines = tail_lines(tail, partial);
    let recent: Vec<&str> = lines.iter().rev().map(|l| l.trim()).filter(|l| !l.is_empty()).take(PROGRESS_LINES).collect();
    for (i, line) in recent.iter().enumerate() {
        if let Some(p) = strong_progress(line) {
            return Some(p);
        }
        // Weaker forms only on the last line (what is drawn now).
        if i == 0 {
            if let Some(p) = percent(line).or_else(|| counter(line)) {
                return Some(p);
            }
        }
    }
    None
}

fn num(s: &str) -> Option<u64> {
    s.parse().ok()
}

/// Formats that only ever mean progress, wherever they sit near the end.
fn strong_progress(line: &str) -> Option<Progress> {
    // cargo: `Building [=======>     ] 123/456: dyn-core, ...`
    if let Some(c) = regex!(r"^Building \[[=> -]*\] (\d+)/(\d+)").captures(line) {
        return Progress::of(num(&c[1])?, num(&c[2])?);
    }
    // ninja / docker / bazel: a counter in brackets at the start of the line.
    if let Some(c) = regex!(r"^(?:=> |#\d+ )?\[(\d+)/(\d+)\]").captures(line) {
        return Progress::of(num(&c[1])?, num(&c[2])?);
    }
    // Jest: `Tests:       1 failed, 5 passed, 12 total`
    if let Some(c) = regex!(r"^Tests:\s+(.+?),\s*(\d+) total$").captures(line) {
        return Progress::of(sum_counts(&c[1]), num(&c[2])?);
    }
    // Vitest: ` Tests  3 passed | 1 failed (40)`, ` Test Files  2 passed (12)`
    if let Some(c) = regex!(r"^Test(?:s| Files)\s+(.+?)\s*\((\d+)\)$").captures(line) {
        return Progress::of(sum_counts(&c[1]), num(&c[2])?);
    }
    None
}

/// "1 failed, 5 passed | 2 skipped" -> 8.
fn sum_counts(s: &str) -> u64 {
    regex!(r"(\d+) (?:passed|failed|skipped|todo|pending)").captures_iter(s).filter_map(|c| num(&c[1])).sum()
}

/// `45%`, `12.5 %` (0..=100), the first on the line.
fn percent(line: &str) -> Option<Progress> {
    let c = regex!(r"(?:^|[^\w.])(\d{1,3}(?:\.\d+)?) ?%").captures(line)?;
    let v: f32 = c[1].parse().ok()?;
    (0.0..=100.0).contains(&v).then(|| Progress { fraction: v / 100.0, label: format!("{}%", v.floor() as u32) })
}

/// `(3/10)` or `[3/10]` anywhere on the last line.
fn counter(line: &str) -> Option<Progress> {
    let c = regex!(r"[\[(](\d+)/(\d+)[\])]").captures(line)?;
    Progress::of(num(&c[1])?, num(&c[2])?)
}

// ---------------------------------------------------------------- first error

/// Where an error points: a path as the output wrote it (relative to the
/// command's working directory, or absolute), a line and maybe a column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub path: String,
    pub line: u32,
    pub col: Option<u32>,
}

/// The first meaningful error of a failed command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstError {
    /// One line, cleaned, at most [`LINE_MAX`] characters.
    pub message: String,
    pub location: Option<Location>,
}

/// A path the output may name: a plain relative or absolute path, no URL,
/// no home shortcut, nothing that is not printable.
fn plausible_path(p: &str) -> Option<String> {
    let p = p.trim();
    let ok = !p.is_empty()
        && p.len() <= PATH_MAX
        && !p.starts_with('~')
        && !p.starts_with('-')
        && !p.contains("://")
        && !p.starts_with('<')
        && !p.chars().any(|c| c.is_control() || is_hidden(c));
    ok.then(|| p.to_string())
}

fn loc(path: &str, line: &str, col: Option<&str>) -> Option<Location> {
    let line: u32 = line.parse().ok().filter(|l| *l > 0)?;
    Some(Location { path: plausible_path(path)?, line, col: col.and_then(|c| c.parse().ok()).filter(|c| *c > 0) })
}

fn hit(message: &str, location: Option<Location>) -> Option<FirstError> {
    let message = collapse(message, LINE_MAX);
    (!message.is_empty()).then_some(FirstError { message, location })
}

/// How far below an error its location may be.
const LOOKAHEAD: usize = 12;
const TEST_LOOKAHEAD: usize = 40;

/// One tool's error form, tried at a line (it may look further down).
type Matcher = fn(&[String], usize) -> Option<FirstError>;

/// The first meaningful error in the tail of a failed command's output.
pub fn first_error(tail: &str, partial: bool) -> Option<FirstError> {
    let lines = tail_lines(tail, partial);
    let matchers: [Matcher; 10] =
        [rust_error, rust_panic, typescript, eslint_stylish, c_like, go_error, js_test, pytest, python_traceback, go_test];
    for i in 0..lines.len() {
        if let Some(e) = matchers.iter().find_map(|m| m(&lines, i)) {
            return Some(e);
        }
    }
    lines.iter().find_map(|l| generic(l))
}

fn after(lines: &[String], i: usize, n: usize) -> impl Iterator<Item = &str> {
    lines.iter().skip(i + 1).take(n).map(|l| l.as_str())
}

/// rustc / cargo: `error[E0308]: mismatched types` then ` --> src/x.rs:42:5`.
fn rust_error(lines: &[String], i: usize) -> Option<FirstError> {
    let c = regex!(r"^error(\[E\d{4}\])?: (.+)$").captures(&lines[i])?;
    let msg = c[2].trim();
    // Cargo's own summary lines, not the error.
    const SUMMARY: [&str; 7] = [
        "could not compile",
        "aborting due to",
        "process didn't exit successfully",
        "test failed, to rerun",
        "build failed",
        "Recipe `",
        "recipe `",
    ];
    if c.get(1).is_none() && SUMMARY.iter().any(|s| msg.starts_with(s)) {
        return None;
    }
    let location = after(lines, i, LOOKAHEAD)
        .take_while(|l| !l.starts_with("error") && !l.starts_with("warning"))
        .find_map(|l| regex!(r"^\s*--> (.+?):(\d+):(\d+)$").captures(l).and_then(|c| loc(&c[1], &c[2], Some(&c[3]))));
    let code = c.get(1).map_or("", |m| m.as_str());
    hit(&format!("error{code}: {msg}"), location)
}

/// A Rust test's panic: `thread 'x' panicked at src/lib.rs:42:9:` and the
/// message on the next line (Rust ≥ 1.73), or the older one-line form.
fn rust_panic(lines: &[String], i: usize) -> Option<FirstError> {
    let line = &lines[i];
    if let Some(c) = regex!(r"^thread '.*'(?: \(\d+\))? panicked at (.+?):(\d+):(\d+):$").captures(line) {
        let msg = after(lines, i, 3).map(str::trim).find(|l| !l.is_empty() && !l.starts_with("note:")).unwrap_or("panicked");
        return hit(msg, loc(&c[1], &c[2], Some(&c[3])));
    }
    let c = regex!(r"^thread '.*'(?: \(\d+\))? panicked at '(.*)', (.+?):(\d+):(\d+)$").captures(line)?;
    hit(&c[1], loc(&c[2], &c[3], Some(&c[4])))
}

/// `src/a.ts(12,5): error TS2322: …` and `src/a.ts:12:5 - error TS2322: …`.
fn typescript(lines: &[String], i: usize) -> Option<FirstError> {
    let l = &lines[i];
    let c = regex!(r"^(.+?)\((\d+),(\d+)\): error (TS\d+): (.+)$")
        .captures(l)
        .or_else(|| regex!(r"^(.+?):(\d+):(\d+) - error (TS\d+): (.+)$").captures(l))?;
    hit(&format!("{}: {}", &c[4], &c[5]), loc(&c[1], &c[2], Some(&c[3])))
}

/// ESLint's default output: the file on its own line, then
/// `  12:5  error  'x' is not defined  no-undef`.
fn eslint_stylish(lines: &[String], i: usize) -> Option<FirstError> {
    let c = regex!(r"^\s+(\d+):(\d+)\s+error\s+(.+?)(?:\s{2,}\S+)?$").captures(&lines[i])?;
    // The file heading above this group of problems.
    let file = lines[..i].iter().rev().take(200).find(|l| !l.starts_with(' ') && !l.trim().is_empty())?;
    let file = file.trim();
    if file.contains(' ') && !Path::new(file).is_absolute() {
        return None;
    }
    hit(&c[3], loc(file, &c[1], Some(&c[2])))
}

/// GCC / Clang / swiftc / ESLint unix: `x.c:12:5: error: msg`, `x.js:1:2: msg [Error/rule]`.
fn c_like(lines: &[String], i: usize) -> Option<FirstError> {
    let l = &lines[i];
    if let Some(c) = regex!(r"^(.+?):(\d+):(\d+): (?:fatal )?error: (.+)$").captures(l) {
        return hit(&format!("error: {}", &c[4]), loc(&c[1], &c[2], Some(&c[3])));
    }
    let c = regex!(r"^(.+?):(\d+):(\d+): (.+?) \[Error/[\w@/-]+\]$").captures(l)?;
    hit(&c[4], loc(&c[1], &c[2], Some(&c[3])))
}

/// `go build`: `./main.go:12:5: undefined: foo`.
fn go_error(lines: &[String], i: usize) -> Option<FirstError> {
    let c = regex!(r"^(\S+\.go):(\d+):(\d+): (.+)$").captures(&lines[i])?;
    hit(&c[4], loc(&c[1], &c[2], Some(&c[3])))
}

/// `go test`: `--- FAIL: TestX (0.00s)` then `    x_test.go:12: message`.
fn go_test(lines: &[String], i: usize) -> Option<FirstError> {
    if !regex!(r"^\s*--- FAIL: \S+").is_match(&lines[i]) {
        return None;
    }
    let found = after(lines, i, 10).find_map(|l| regex!(r"^\s+(\S+_test\.go):(\d+): (.+)$").captures(l).map(|c| (c[3].to_string(), loc(&c[1], &c[2], None))));
    match found {
        Some((msg, location)) => hit(&msg, location),
        None => hit(lines[i].trim(), None),
    }
}

/// A test location in a stack: Vitest's ` ❯ src/a.test.ts:12:5`, a stack
/// frame's `(src/a.test.ts:12:5)` or `at src/a.test.ts:12:5`.
fn js_location(l: &str) -> Option<Location> {
    let c = regex!(r"(?:❯|\bat)\s+\(?((?:/|\.{1,2}/|[\w@-])[^\s():]*):(\d+):(\d+)\)?")
        .captures(l)
        .or_else(|| regex!(r"\(((?:/|\.{1,2}/|[\w@-])[^\s():]*):(\d+):(\d+)\)").captures(l))?;
    (!c[1].contains("node_modules") && !c[1].starts_with("node:")).then(|| loc(&c[1], &c[2], Some(&c[3]))).flatten()
}

/// Vitest `FAIL  src/a.test.ts > suite > name` / Jest `● suite › name`:
/// the assertion that failed and where.
fn js_test(lines: &[String], i: usize) -> Option<FirstError> {
    let head = regex!(r"^\s*(?:FAIL\s+(\S+.*)|● (.+))$").captures(&lines[i])?;
    let title = head.get(1).or(head.get(2))?.as_str().trim();
    if title == "Console" {
        return None;
    }
    // Jest's "FAIL path" heading is followed by the ● block: let that match.
    if head.get(1).is_some() && !title.contains(" > ") && after(lines, i, 3).any(|l| l.trim_start().starts_with('●')) {
        return None;
    }
    let block: Vec<&str> = after(lines, i, TEST_LOOKAHEAD).take_while(|l| !regex!(r"^\s*(?:FAIL\s|● )").is_match(l)).collect();
    let msg = block
        .iter()
        .map(|l| l.trim())
        .find(|l| regex!(r"^(?:\w*Error|AssertionError)(?:\[\w+\])?: .+").is_match(l) || l.starts_with("expect("))
        .unwrap_or(title);
    let location = block.iter().find_map(|l| js_location(l));
    hit(msg, location)
}

/// pytest: the first `E   …` line and the `tests/x.py:12: AssertionError`
/// under it, or the short summary's `FAILED tests/x.py::name - msg`.
fn pytest(lines: &[String], i: usize) -> Option<FirstError> {
    let l = &lines[i];
    if let Some(c) = regex!(r"^E\s+(.+)$").captures(l) {
        let location = after(lines, i, LOOKAHEAD).find_map(|l| regex!(r"^(\S+\.py):(\d+): \w+").captures(l).and_then(|c| loc(&c[1], &c[2], None)));
        // Only pytest's: an `E` line with its location below.
        return location.is_some().then(|| hit(&c[1], location)).flatten();
    }
    let c = regex!(r"^FAILED (\S+?\.py)::\S+ - (.+)$").captures(l)?;
    let path = c[1].to_string();
    // Its line, when the report above names it.
    let location = lines.iter().find_map(|l| {
        regex!(r"^(\S+\.py):(\d+): \w+").captures(l).filter(|c| c[1] == path).and_then(|c| loc(&c[1], &c[2], None))
    });
    hit(&c[2], location)
}

/// `Traceback (most recent call last):` … `File "x.py", line 12` …
/// `ValueError: msg`: the exception, at the innermost frame.
fn python_traceback(lines: &[String], i: usize) -> Option<FirstError> {
    if lines[i].trim() != "Traceback (most recent call last):" {
        return None;
    }
    let mut location = None;
    for l in after(lines, i, 200) {
        if let Some(c) = regex!(r#"^\s*File "(.+?)", line (\d+)"#).captures(l) {
            location = loc(&c[1], &c[2], None);
        } else if !l.starts_with(' ') && !l.trim().is_empty() {
            return hit(l, location);
        }
    }
    None
}

/// Anything that plainly says error: `error: …`, `Error: …`, `npm ERR! …`.
fn generic(l: &str) -> Option<FirstError> {
    let t = l.trim();
    let c = regex!(r"^(?:\w+ )?(?:error|Error|ERROR)(?:!|:| -)\s*(.+)$").captures(t).or_else(|| regex!(r"^npm (?:ERR!|error) (.+)$").captures(t))?;
    let rest = c[1].trim();
    // Cargo's summary isn't the error either.
    if rest.is_empty() || rest.starts_with("could not compile") || rest.starts_with("Recipe `") || rest.starts_with("recipe `") {
        return None;
    }
    hit(t, None)
}

// ---------------------------------------------------------------- files

/// The directory a terminal reported (`com.superlogical.terminal.pwd`): a
/// `file://` URL (OSC 7) on this machine (`local_host`: this Mac's name;
/// empty and `localhost` always count) or a plain absolute path.
pub fn pwd_dir(pwd: &str, local_host: &str) -> Option<PathBuf> {
    let pwd = pwd.trim();
    let path = match pwd.strip_prefix("file://") {
        Some(rest) => {
            let (host, path) = rest.split_at(rest.find('/')?);
            let host = host.trim_end_matches('.');
            let local = |h: &str| h.trim_end_matches(".local").eq_ignore_ascii_case(local_host.trim_end_matches(".local"));
            if !(host.is_empty() || host.eq_ignore_ascii_case("localhost") || (!local_host.is_empty() && local(host))) {
                return None;
            }
            url_path(&percent_decode(path)?)
        }
        None => pwd.to_string(),
    };
    let p = PathBuf::from(path);
    (p.is_absolute() && !p.as_os_str().is_empty()).then_some(p)
}

/// `C:/…` or `C:\…`: a Windows path with its drive.
fn has_drive(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\')
}

/// A `file://` URL's path as a path: `/C:/Users/a` (Windows, OSC 7) is
/// `C:/Users/a`; any other is kept.
fn url_path(path: &str) -> String {
    match path.strip_prefix('/') {
        Some(rest) if has_drive(rest) => rest.to_string(),
        _ => path.to_string(),
    }
}

/// A canonical path without Windows' verbatim prefix (`\\?\C:\x` is
/// `C:\x`, as Explorer and editors take it); any other is kept.
pub fn plain_path(p: &Path) -> PathBuf {
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(rest) if has_drive(rest) => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    let s = String::from_utf8(out).ok()?;
    (!s.chars().any(|c| c.is_control())).then_some(s)
}

/// Extensions of files the island opens: source and plain text that the
/// usual default apps show, never run (no scripts a double-click executes,
/// no `.command`, `.app`, `.jar`, `.pkg`, `.html`, `.webloc`, …).
pub const OPENABLE: [&str; 58] = [
    "rs", "toml", "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "json", "jsonc", "vue", "svelte", "astro", "css", "scss", "sass", "less",
    "py", "pyi", "go", "mod", "c", "h", "cc", "cpp", "cxx", "hpp", "hh", "m", "mm", "swift", "java", "kt", "kts", "scala", "rb", "php", "cs",
    "fs", "ex", "exs", "erl", "hs", "ml", "zig", "lua", "dart", "sql", "proto", "graphql", "yaml", "yml", "md", "txt", "ini", "cfg",
];

/// Whether the island may open `path` (by its extension, [`OPENABLE`]).
pub fn openable(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| OPENABLE.iter().any(|o| o.eq_ignore_ascii_case(e)))
}

/// The file an error names, if it is safe to open: `path` (relative to
/// `dir`, or absolute) canonicalised, inside the canonical `dir`, an
/// existing regular file of an [`OPENABLE`] kind. Symlinks are followed
/// before the check, so one pointing out of `dir` is refused.
pub fn resolve(dir: &Path, path: &str) -> Option<PathBuf> {
    let path = plausible_path(path)?;
    if !dir.is_absolute() {
        return None;
    }
    let dir = dir.canonicalize().ok()?;
    let p = Path::new(&path);
    let joined = if p.is_absolute() { p.to_path_buf() } else { dir.join(p) };
    let real = joined.canonicalize().ok()?;
    let ok = real.starts_with(&dir) && real != dir && std::fs::metadata(&real).is_ok_and(|m| m.is_file()) && openable(&real);
    ok.then_some(real)
}

/// `vscode://file/<abs>:<line>[:<col>]` for an absolute path (percent-encoded).
/// A Windows path (`C:\x\y.rs`, verbatim prefix dropped) reads
/// `vscode://file/C:/x/y.rs:12`.
pub fn vscode_url(abs: &Path, line: u32, col: Option<u32>) -> Option<String> {
    let plain = plain_path(abs);
    let s = plain.to_str()?;
    let (drive, s) = if has_drive(s) { (format!("/{}", &s[..2]), s[2..].replace('\\', "/")) } else { (String::new(), s.to_string()) };
    if !s.starts_with('/') {
        return None;
    }
    let mut enc = String::with_capacity(s.len() + 3);
    enc.push_str(&drive);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => enc.push(b as char),
            _ => enc.push_str(&format!("%{b:02X}")),
        }
    }
    let at = col.map_or(format!("{line}"), |c| format!("{line}:{c}"));
    Some(format!("vscode://file{enc}:{at}"))
}

#[cfg(test)]
mod tests;
