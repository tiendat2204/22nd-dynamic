//! On-disk lyrics cache: one JSON file per track key.
//!
//! - found entries live [`FOUND_TTL`], negative ("no lyrics") entries [`NEGATIVE_TTL`]
//! - expired entries are still returned (marked stale) so they can be served
//!   when the network is down
//! - total size is capped at [`MAX_BYTES`]; least recently used files (by mtime,
//!   refreshed on every hit) are evicted first
//! - writes are atomic (temp file + rename)

use dyn_core::{LyricLine, LyricWord};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const FOUND_TTL: Duration = Duration::from_secs(14 * 24 * 3600);
pub const NEGATIVE_TTL: Duration = Duration::from_secs(3 * 24 * 3600);
pub const MAX_BYTES: u64 = 5 * 1024 * 1024;

/// v2: word timings, video-id keys, MV / speed-edit retiming. Older entries
/// read as misses and are refetched (no migration).
const FORMAT_VERSION: u32 = 2;

pub type Clock = Arc<dyn Fn() -> SystemTime + Send + Sync>;

#[derive(Debug, Clone, PartialEq)]
pub struct CacheHit {
    pub lines: Vec<LyricLine>,
    /// False once the TTL has passed.
    pub fresh: bool,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    v: u32,
    key: String,
    /// Unix seconds.
    saved_at: u64,
    provider: String,
    lines: Vec<Line>,
}

#[derive(Serialize, Deserialize)]
struct Line {
    s: f64,
    t: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tr: Option<String>,
    /// Word timings as `[start, end, text]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    w: Vec<(f64, f64, String)>,
}

pub struct DiskCache {
    dir: PathBuf,
    clock: Clock,
    max_bytes: u64,
}

impl DiskCache {
    pub fn new(dir: PathBuf, clock: Clock) -> Self {
        DiskCache { dir, clock, max_bytes: MAX_BYTES }
    }

    #[cfg(test)]
    fn with_cap(mut self, max_bytes: u64) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{:016x}.json", fnv1a64(key.as_bytes())))
    }

    /// Look up `key`. Returns stale entries too (see [`CacheHit::fresh`]).
    pub fn get(&self, key: &str) -> Option<CacheHit> {
        let path = self.path(key);
        let bytes = fs::read(&path).ok()?;
        let entry: Entry = serde_json::from_slice(&bytes).ok()?;
        if entry.v != FORMAT_VERSION || entry.key != key {
            return None; // old format or hash collision
        }
        let now = (self.clock)();
        let saved = UNIX_EPOCH + Duration::from_secs(entry.saved_at);
        let age = now.duration_since(saved).unwrap_or(Duration::ZERO);
        let ttl = if entry.lines.is_empty() { NEGATIVE_TTL } else { FOUND_TTL };
        touch(&path, now);
        Some(CacheHit {
            fresh: age < ttl,
            lines: entry
                .lines
                .into_iter()
                .map(|l| LyricLine {
                    start: l.s,
                    text: l.t,
                    translation: l.tr,
                    words: l.w.into_iter().map(|(start, end, text)| LyricWord { start, end, text }).collect(),
                })
                .collect(),
        })
    }

    /// Store `lines` (empty = negative entry) for `key`, then enforce the size cap.
    pub fn put(&self, key: &str, provider: &str, lines: &[LyricLine]) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let now = (self.clock)();
        let entry = Entry {
            v: FORMAT_VERSION,
            key: key.to_string(),
            saved_at: now.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_secs(),
            provider: provider.to_string(),
            lines: lines
                .iter()
                .map(|l| Line {
                    s: l.start,
                    t: l.text.clone(),
                    tr: l.translation.clone(),
                    w: l.words.iter().map(|w| (w.start, w.end, w.text.clone())).collect(),
                })
                .collect(),
        };
        let json = serde_json::to_vec(&entry).map_err(std::io::Error::other)?;
        let path = self.path(key);
        let tmp = path.with_extension(format!("json.tmp{}", std::process::id()));
        fs::write(&tmp, &json)?;
        if let Err(e) = fs::rename(&tmp, &path) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        touch(&path, now);
        self.evict(&path);
        Ok(())
    }

    /// Delete least-recently-used files until the total size fits the cap.
    /// `keep` (the file just written) is never evicted.
    fn evict(&self, keep: &Path) {
        let Ok(rd) = fs::read_dir(&self.dir) else { return };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = rd
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                Some((m.modified().unwrap_or(UNIX_EPOCH), m.len(), e.path()))
            })
            .collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        if total <= self.max_bytes {
            return;
        }
        files.sort_by_key(|f| f.0);
        for (_, len, path) in files {
            if total <= self.max_bytes {
                break;
            }
            if path == keep {
                continue;
            }
            if fs::remove_file(&path).is_ok() {
                total -= len;
            }
        }
    }
}

/// Set mtime (LRU marker). Best effort.
fn touch(path: &Path, t: SystemTime) {
    if let Ok(f) = fs::File::options().write(true).open(path) {
        let _ = f.set_modified(t);
    }
}

/// FNV-1a 64-bit: stable across Rust versions (unlike `DefaultHasher`).
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct TestClock(Mutex<SystemTime>);
    impl TestClock {
        fn advance(&self, d: Duration) {
            *self.0.lock().unwrap() += d;
        }
    }

    fn setup() -> (tempfile::TempDir, Arc<TestClock>, DiskCache) {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(TestClock(Mutex::new(UNIX_EPOCH + Duration::from_secs(1_800_000_000))));
        let c2 = clock.clone();
        let cache = DiskCache::new(dir.path().join("lyrics"), Arc::new(move || *c2.0.lock().unwrap()));
        (dir, clock, cache)
    }

    fn line(s: f64, t: &str) -> LyricLine {
        LyricLine { start: s, text: t.into(), translation: Some(format!("tr {t}")), words: Vec::new() }
    }

    const DAY: Duration = Duration::from_secs(24 * 3600);

    #[test]
    fn roundtrip() {
        let (_d, _c, cache) = setup();
        assert_eq!(cache.get("k"), None);
        let lines = vec![line(1.5, "a"), LyricLine {
            start: 3.0,
            text: "b".into(),
            words: vec![LyricWord { start: 3.0, end: 3.5, text: "b".into() }],
            ..Default::default()
        }];
        cache.put("k", "lrclib", &lines).unwrap();
        assert_eq!(cache.get("k"), Some(CacheHit { lines, fresh: true }));
        assert_eq!(cache.get("other"), None);
    }

    #[test]
    fn found_ttl_14_days() {
        let (_d, clock, cache) = setup();
        cache.put("k", "lrclib", &[line(1.0, "a")]).unwrap();
        clock.advance(13 * DAY);
        assert!(cache.get("k").unwrap().fresh);
        clock.advance(DAY + Duration::from_secs(1));
        let hit = cache.get("k").unwrap();
        assert!(!hit.fresh, "stale but still returned");
        assert_eq!(hit.lines.len(), 1);
    }

    #[test]
    fn negative_ttl_3_days() {
        let (_d, clock, cache) = setup();
        cache.put("k", "lrclib", &[]).unwrap();
        clock.advance(2 * DAY);
        assert_eq!(cache.get("k"), Some(CacheHit { lines: vec![], fresh: true }));
        clock.advance(DAY + Duration::from_secs(1));
        assert!(!cache.get("k").unwrap().fresh);
    }

    #[test]
    fn overwrite_resets_ttl() {
        let (_d, clock, cache) = setup();
        cache.put("k", "lrclib", &[]).unwrap();
        clock.advance(4 * DAY);
        cache.put("k", "netease", &[line(1.0, "a")]).unwrap();
        assert!(cache.get("k").unwrap().fresh);
    }

    #[test]
    fn old_format_is_a_miss() {
        let (_d, _c, cache) = setup();
        cache.put("k", "lrclib", &[line(1.0, "a")]).unwrap();
        let old = fs::read_to_string(cache.path("k")).unwrap().replace(r#""v":2"#, r#""v":1"#);
        fs::write(cache.path("k"), old).unwrap();
        assert_eq!(cache.get("k"), None);
    }

    #[test]
    fn corrupt_file_is_a_miss() {
        let (_d, _c, cache) = setup();
        cache.put("k", "lrclib", &[line(1.0, "a")]).unwrap();
        fs::write(cache.path("k"), b"{not json").unwrap();
        assert_eq!(cache.get("k"), None);
    }

    #[test]
    fn no_tmp_files_left() {
        let (_d, _c, cache) = setup();
        cache.put("k", "lrclib", &[line(1.0, "a")]).unwrap();
        let names: Vec<_> = fs::read_dir(&cache.dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 1);
        assert!(names[0].to_string_lossy().ends_with(".json"));
    }

    #[test]
    fn lru_eviction_by_mtime() {
        let (_d, clock, cache) = setup();
        let big: Vec<LyricLine> = (0..40).map(|i| line(i as f64, "some lyric text here")).collect();
        cache.put("a", "lrclib", &big).unwrap();
        let one = fs::metadata(cache.path("a")).unwrap().len();
        let cache = cache.with_cap(one * 3 + one / 2);
        clock.advance(Duration::from_secs(10));
        cache.put("b", "lrclib", &big).unwrap();
        clock.advance(Duration::from_secs(10));
        cache.put("c", "lrclib", &big).unwrap();
        clock.advance(Duration::from_secs(10));
        // Touch "a" so "b" becomes least recently used.
        assert!(cache.get("a").is_some());
        clock.advance(Duration::from_secs(10));
        cache.put("d", "lrclib", &big).unwrap();
        assert!(cache.get("a").is_some());
        assert_eq!(cache.get("b"), None, "LRU entry evicted");
        assert!(cache.get("c").is_some());
        assert!(cache.get("d").is_some());
    }

    #[test]
    fn hash_is_stable() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
    }
}
