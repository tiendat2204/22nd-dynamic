//! Local log scans: Claude Code's project logs (the 5-hour estimate) and Codex's newest
//! session log (its rate limits). Claude logs are read incrementally; Codex's newest log is
//! read again only when its size or time changed.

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

/// The last [`TAIL_BYTES`] of `path` as text, starting at a whole line (Codex logs its latest
/// rate limits in its last lines, so the tail is enough).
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

/// How often a project folder's file list is taken again even when the folder itself did not
/// change (new files in nested `subagents/` folders do not touch it), and how often a stale
/// project (nothing written within the lookback) is looked at at all.
pub(crate) const RELIST_SECS: i64 = 10 * 60;

/// One project folder (`projects/<project>`).
struct ProjectDir {
    mtime: SystemTime,
    files: Vec<PathBuf>,
    /// Newest file time seen at the last listing (Unix seconds).
    newest: i64,
    listed_at: i64,
}

/// One log file read so far.
struct LogFile {
    mtime: SystemTime,
    /// Bytes consumed: the end of the last whole line read.
    offset: u64,
    entries: Vec<UsageEntry>,
}

/// Claude Code's project logs. Each file is read once and then only from where the last read
/// stopped (logs are appended to); a project folder is listed again only when it changed or
/// every [`RELIST_SECS`]; projects with nothing inside the lookback are skipped between
/// listings.
///
/// A file first seen bigger than [`TAIL_BYTES`] is read from its last 4 MiB only: an older
/// part of the active block in that file is not counted (an under-count, only for a single
/// session log over 4 MiB that was already that big when the glance started).
#[derive(Default)]
pub struct ClaudeLogs {
    dirs: HashMap<PathBuf, ProjectDir>,
    files: HashMap<PathBuf, LogFile>,
}

impl ClaudeLogs {
    /// The local estimate at `now` (Unix seconds) from `<claude_dir>/projects`.
    pub fn estimate(&mut self, claude_dir: &Path, now: i64) -> QuotaReading {
        let since = now - CLAUDE_LOOKBACK;
        let root = claude_dir.join("projects");
        let mut dirs = HashMap::new();
        let mut live_files = Vec::new();
        for e in fs::read_dir(&root).into_iter().flatten().flatten() {
            let path = e.path();
            if !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let mtime = e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
            let mut relisted = false;
            let mut d = match self.dirs.remove(&path) {
                Some(d) if d.mtime == mtime && now - d.listed_at < RELIST_SECS => d,
                _ => {
                    relisted = true;
                    let listed = jsonl_files(&path, None);
                    let newest = listed.iter().map(|(_, m)| unix_of(stamp(m).0)).max().unwrap_or(0);
                    ProjectDir { mtime, files: listed.into_iter().map(|(p, _)| p).collect(), newest, listed_at: now }
                }
            };
            if relisted || d.newest.max(unix_of(mtime)) >= since {
                for f in &d.files {
                    if let Ok(m) = fs::metadata(f) {
                        let t = unix_of(stamp(&m).0);
                        d.newest = d.newest.max(t);
                        if t >= since {
                            live_files.push((f.clone(), m));
                        }
                    }
                }
            }
            dirs.insert(path, d);
        }
        self.dirs = dirs;
        let mut files = HashMap::new();
        for (path, meta) in live_files {
            let (mtime, len) = stamp(&meta);
            let mut f = match self.files.remove(&path) {
                Some(f) if f.offset <= len => f,
                // New, or truncated / replaced: start over (from the tail).
                _ => LogFile { mtime: SystemTime::UNIX_EPOCH, offset: len.saturating_sub(TAIL_BYTES), entries: Vec::new() },
            };
            if len > f.offset || f.mtime != mtime {
                read_lines_from(&path, &mut f, len, since);
                f.mtime = mtime;
            }
            f.entries.retain(|e| e.at >= since);
            files.insert(path, f);
        }
        self.files = files;
        let all: Vec<UsageEntry> = self.files.values().flat_map(|f| f.entries.iter().cloned()).collect();
        quota::local_estimate(&all, now)
    }
}

/// Read `path` from `f.offset` to `len`, parse its whole lines and move the offset past the
/// last newline (a line still being written is read next time). Reading from the middle (a
/// tail start) drops the partial first line.
fn read_lines_from(path: &Path, f: &mut LogFile, len: u64, since: i64) {
    let Ok(mut file) = fs::File::open(path) else { return };
    // A file seen for the first time (no time yet) and opened at a tail start.
    let mid_line = f.offset > 0 && f.mtime == SystemTime::UNIX_EPOCH;
    if file.seek(SeekFrom::Start(f.offset)).is_err() {
        return;
    }
    let mut buf = Vec::new();
    if file.take(len - f.offset).read_to_end(&mut buf).is_err() {
        return;
    }
    let Some(last_nl) = buf.iter().rposition(|b| *b == b'\n') else { return };
    let mut text = &buf[..last_nl];
    if mid_line {
        text = text.iter().position(|b| *b == b'\n').map_or(&[][..], |i| &text[i + 1..]);
    }
    let text = String::from_utf8_lossy(text);
    f.entries.extend(text.lines().filter_map(quota::claude_usage_entry).filter(|e| e.at >= since));
    f.offset += last_nl as u64 + 1;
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
