//! Local log scans: Claude Code's project logs (the 5-hour estimate) and Codex's newest
//! session log (its rate limits). Each file is parsed again only when its size or time changed.

use dyn_core::quota::{self, QuotaReading, QuotaWindow, UsageEntry};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Claude entries older than this cannot be in the active block (two block lengths).
const CLAUDE_LOOKBACK: i64 = 2 * quota::BLOCK_SECS;
/// The most of a log's tail that is read (a long session log can be large).
const TAIL_BYTES: u64 = 4 * 1024 * 1024;
/// How deep the folders are walked (`projects/<project>/<session>.jsonl`, Codex
/// `sessions/YYYY/MM/DD/<file>.jsonl`).
const MAX_DEPTH: usize = 5;

type Stamp = (SystemTime, u64);

fn stamp(meta: &fs::Metadata) -> Stamp {
    (meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len())
}

fn unix_of(t: SystemTime) -> i64 {
    t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// The last [`TAIL_BYTES`] of `path` as text, starting at a whole line.
fn read_tail(path: &Path, len: u64) -> Option<String> {
    let mut f = fs::File::open(path).ok()?;
    let start = len.saturating_sub(TAIL_BYTES);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.take(TAIL_BYTES).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    Some(if start > 0 { text.split_once('\n').map(|x| x.1.to_string()).unwrap_or_default() } else { text })
}

/// `*.jsonl` files under `dir` (to [`MAX_DEPTH`]), with their metadata. With `newest_dirs`,
/// only that many subfolders per level are entered, newest name first (Codex's dated folders).
fn jsonl_files(dir: &Path, newest_dirs: Option<usize>) -> Vec<(PathBuf, fs::Metadata)> {
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        let mut subdirs = Vec::new();
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_dir() {
                if depth < MAX_DEPTH {
                    subdirs.push(p);
                }
            } else if ft.is_file() && p.extension().is_some_and(|x| x == "jsonl") {
                if let Ok(m) = e.metadata() {
                    out.push((p, m));
                }
            }
        }
        if let Some(n) = newest_dirs {
            subdirs.sort();
            subdirs.reverse();
            subdirs.truncate(n);
        }
        stack.extend(subdirs.into_iter().map(|p| (p, depth + 1)));
    }
    out
}

/// Claude Code's project logs, parsed per file.
#[derive(Default)]
pub struct ClaudeLogs {
    files: HashMap<PathBuf, (Stamp, Vec<UsageEntry>)>,
}

impl ClaudeLogs {
    /// The local estimate at `now` (Unix seconds) from `<claude_dir>/projects`.
    pub fn estimate(&mut self, claude_dir: &Path, now: i64) -> QuotaReading {
        let since = now - CLAUDE_LOOKBACK;
        let mut seen = HashMap::new();
        for (path, meta) in jsonl_files(&claude_dir.join("projects"), None) {
            let st = stamp(&meta);
            if unix_of(st.0) < since {
                continue;
            }
            let entries = match self.files.remove(&path) {
                Some((s, e)) if s == st => e,
                _ => read_tail(&path, st.1)
                    .map(|t| t.lines().filter_map(quota::claude_usage_entry).filter(|e| e.at >= since).collect())
                    .unwrap_or_default(),
            };
            seen.insert(path, (st, entries));
        }
        self.files = seen;
        let all: Vec<UsageEntry> = self.files.values().flat_map(|(_, e)| e.iter().filter(|e| e.at >= since).cloned()).collect();
        quota::local_estimate(&all, now)
    }
}

/// Codex's newest session log and the rate limits last found in it.
#[derive(Default)]
pub struct CodexLog {
    newest: Option<(PathBuf, Stamp)>,
    windows: Vec<QuotaWindow>,
}

impl CodexLog {
    /// The rate limits Codex last logged under `<codex_dir>/sessions`, without windows that
    /// have reset since (`now`, Unix seconds).
    pub fn latest(&mut self, codex_dir: &Path, now: i64) -> Vec<QuotaWindow> {
        let newest = jsonl_files(&codex_dir.join("sessions"), Some(3))
            .into_iter()
            .map(|(p, m)| (p, stamp(&m)))
            .max_by_key(|(_, s)| s.0);
        if newest != self.newest {
            if let Some((p, s)) = &newest {
                // A new session has no limits until its first answer: keep the last ones.
                if let Some(w) = read_tail(p, s.1).as_deref().and_then(quota::codex_latest) {
                    self.windows = w;
                }
            }
            self.newest = newest;
        }
        self.windows.iter().filter(|w| w.resets_at.is_none_or(|r| r > now)).copied().collect()
    }
}
