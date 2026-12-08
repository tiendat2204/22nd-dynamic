//! File Drop Shelf model (behaviour mirrors `app/src/widgets/shelf.rs`).
//!
//! A short list of file references — newest first, unique, at most
//! [`Shelf::MAX`] — persisted as a plain JSON array of path strings (the exact
//! shape the macOS app writes, so the file is portable). Files are never copied
//! or moved. Filesystem checks are injected (`exists`) so the model stays
//! deterministic in tests; the host passes `Path::exists`.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The shelf contents, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shelf {
    items: Vec<PathBuf>,
}

impl Shelf {
    /// Most entries kept; the oldest fall off.
    pub const MAX: usize = 24;

    pub fn new() -> Shelf {
        Shelf::default()
    }

    pub fn items(&self) -> &[PathBuf] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Add paths to the front, in the given order. Paths already on the shelf
    /// move to the front; empty and non-UTF-8 paths are ignored; the oldest
    /// entries fall off past [`Shelf::MAX`]. Returns whether anything changed.
    pub fn add(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> bool {
        let mut front: Vec<PathBuf> = Vec::new();
        for p in paths {
            if p.as_os_str().is_empty() || p.to_str().is_none() {
                continue;
            }
            if !front.iter().any(|f| same_path(f, &p)) {
                front.push(p);
            }
        }
        let rest: Vec<PathBuf> = self
            .items
            .iter()
            .filter(|i| !front.iter().any(|f| same_path(f, i)))
            .cloned()
            .collect();
        front.extend(rest);
        front.truncate(Self::MAX);
        let unchanged = front.len() == self.items.len()
            && front.iter().zip(&self.items).all(|(a, b)| same_path(a, b));
        if unchanged {
            return false;
        }
        self.items = front;
        true
    }

    /// Like [`Shelf::add`], but ignores paths for which `exists` is false
    /// (dropped files that vanished before they were stored).
    pub fn add_existing(
        &mut self,
        paths: impl IntoIterator<Item = PathBuf>,
        exists: impl Fn(&Path) -> bool,
    ) -> bool {
        self.add(paths.into_iter().filter(|p| exists(p)))
    }

    /// Remove `path`. Returns whether it was on the shelf.
    pub fn remove(&mut self, path: &Path) -> bool {
        let n = self.items.len();
        self.items.retain(|i| !same_path(i, path));
        self.items.len() != n
    }

    /// Remove the entry at `index` (0 = newest).
    pub fn remove_at(&mut self, index: usize) -> Option<PathBuf> {
        (index < self.items.len()).then(|| self.items.remove(index))
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Drop entries for which `exists` is false. Returns whether anything changed.
    pub fn prune_missing(&mut self, exists: impl Fn(&Path) -> bool) -> bool {
        let n = self.items.len();
        self.items.retain(|i| exists(i));
        self.items.len() != n
    }

    /// Read the shelf from `path`. A missing or corrupt file gives an empty
    /// shelf; unusable entries are skipped. Files are *not* checked — call
    /// [`Shelf::prune_missing`] afterwards.
    pub fn load(path: &Path) -> Shelf {
        let saved: Vec<PathBuf> = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|json| match json {
                serde_json::Value::Array(entries) => Some(entries),
                _ => None,
            })
            .unwrap_or_default()
            .into_iter()
            .filter_map(|entry| match entry {
                serde_json::Value::String(s) => Some(PathBuf::from(s)),
                _ => None,
            })
            .collect();
        let mut shelf = Shelf::new();
        // `add` keeps the saved order, drops empties, dedups and caps.
        shelf.add(saved);
        shelf
    }

    /// Atomic save: write a sibling temp file, fsync, rename over the target,
    /// creating the directory first.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let list: Vec<&str> = self.items.iter().filter_map(|p| p.to_str()).collect();
        let mut json = serde_json::to_vec_pretty(&list).map_err(io::Error::other)?;
        json.push(b'\n');
        let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
        let result = (|| {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&json)?;
            f.sync_all()?;
            std::fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }
}

/// Whether two paths name the same entry as far as the shelf is concerned.
/// `Path` equality already ignores trailing separators (and `/` vs `\` on
/// Windows); on Windows the comparison is also case-insensitive, as NTFS is.
#[cfg(windows)]
fn same_path(a: &Path, b: &Path) -> bool {
    let fold = |p: &Path| {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect::<Vec<_>>()
    };
    a == b || fold(a) == fold(b)
}

#[cfg(not(windows))]
fn same_path(a: &Path, b: &Path) -> bool {
    a == b
}

/// Where the shelf lives: `~/Library/Application Support/22nd Dynamic/shelf.json`
/// on macOS, `%APPDATA%\22nd Dynamic\shelf.json` on Windows,
/// `~/.config/22nd Dynamic/shelf.json` elsewhere. `None` if the base
/// environment variable is not set.
pub fn default_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let dir = PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support");
    #[cfg(target_os = "windows")]
    let dir = PathBuf::from(std::env::var_os("APPDATA")?);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let dir = PathBuf::from(std::env::var_os("HOME")?).join(".config");
    Some(dir.join("22nd Dynamic").join("shelf.json"))
}

/// Name shown under a shelf tile: the file name, without the extension that
/// the platform file manager hides (`.app` bundles, `.lnk` shortcuts). Paths
/// with no file name (a drive root) show in full.
pub fn display_name(path: &Path) -> String {
    let Some(name) = path.file_name() else {
        return path.to_string_lossy().into_owned();
    };
    let name = name.to_string_lossy();
    for ext in [".app", ".lnk"] {
        let Some(cut) = name
            .len()
            .checked_sub(ext.len())
            .filter(|&cut| cut > 0 && name.is_char_boundary(cut))
        else {
            continue;
        };
        if name[cut..].eq_ignore_ascii_case(ext) {
            return name[..cut].to_string();
        }
    }
    name.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    fn tmp_dir(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("22nd-widgets-shelf-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn new_shelf_is_empty() {
        let s = Shelf::new();
        assert!(s.is_empty());
        assert_eq!(s.len(), 0);
        assert!(s.items().is_empty());
        assert_eq!(s, Shelf::default());
    }

    #[test]
    fn add_puts_newest_first_in_the_given_order() {
        let mut s = Shelf::new();
        assert!(s.add([p("/x/a"), p("/x/b")]));
        assert_eq!(s.items(), [p("/x/a"), p("/x/b")]);
        // A later batch goes in front of earlier items, keeping its own order.
        assert!(s.add([p("/x/c"), p("/x/d")]));
        assert_eq!(s.items(), [p("/x/c"), p("/x/d"), p("/x/a"), p("/x/b")]);
    }

    #[test]
    fn add_dedups_and_moves_to_front() {
        let mut s = Shelf::new();
        s.add([p("/x/a"), p("/x/b")]);
        // Duplicate inside one batch and against existing entries.
        assert!(s.add([p("/x/c"), p("/x/a"), p("/x/c")]));
        assert_eq!(s.items(), [p("/x/c"), p("/x/a"), p("/x/b")]);
        // Re-adding the front item changes nothing.
        assert!(!s.add([p("/x/c")]));
        // A trailing separator is the same path.
        assert!(!s.add([p("/x/c/")]));
        assert_eq!(s.len(), 3);
        // Adding nothing changes nothing.
        assert!(!s.add(Vec::new()));
    }

    #[test]
    fn re_adding_an_older_item_reorders_and_reports_a_change() {
        let mut s = Shelf::new();
        s.add([p("/x/a"), p("/x/b"), p("/x/c")]);
        assert!(s.add([p("/x/c")]));
        assert_eq!(s.items(), [p("/x/c"), p("/x/a"), p("/x/b")]);
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_dedupe_case_and_separator_insensitively() {
        let mut s = Shelf::new();
        s.add([p(r"C:\Users\Me\Report.PDF")]);
        assert!(!s.add([p(r"c:\users\me\report.pdf")]));
        assert!(!s.add([p("C:/Users/Me/Report.PDF")]));
        assert_eq!(s.len(), 1);
        // The newest spelling wins when an entry moves to the front.
        s.add([p(r"C:\other.txt")]);
        s.add([p(r"c:\users\me\REPORT.pdf")]);
        assert_eq!(
            s.items(),
            [p(r"c:\users\me\REPORT.pdf"), p(r"C:\other.txt")]
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn case_differs_means_different_path_off_windows() {
        let mut s = Shelf::new();
        s.add([p("/x/File"), p("/x/file")]);
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn add_ignores_empty_paths() {
        let mut s = Shelf::new();
        assert!(!s.add([p("")]));
        assert!(s.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn add_ignores_non_utf8_paths() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        let bad = PathBuf::from(OsString::from_vec(vec![b'/', 0xff, 0xfe]));
        let mut s = Shelf::new();
        assert!(!s.add([bad]));
        assert!(s.is_empty());
    }

    #[test]
    fn add_caps_at_max_dropping_the_oldest() {
        let mut s = Shelf::new();
        let files: Vec<PathBuf> = (0..30).map(|i| p(&format!("/x/f{i}"))).collect();
        for f in &files {
            s.add([f.clone()]);
        }
        assert_eq!(s.len(), Shelf::MAX);
        assert_eq!(Shelf::MAX, 24);
        // Newest first; the 6 oldest fell off.
        assert_eq!(s.items()[0], files[29]);
        assert_eq!(s.items()[Shelf::MAX - 1], files[6]);
        // One oversized batch is capped too, keeping the batch's own front.
        let mut s = Shelf::new();
        s.add(files.clone());
        assert_eq!(s.len(), Shelf::MAX);
        assert_eq!(s.items()[0], files[0]);
    }

    #[test]
    fn add_existing_skips_missing_files() {
        let present: HashSet<PathBuf> = [p("/x/a"), p("/x/b")].into_iter().collect();
        let exists = |q: &Path| present.contains(q);
        let mut s = Shelf::new();
        assert!(!s.add_existing([p("/x/nope")], exists));
        assert!(s.is_empty());
        assert!(s.add_existing([p("/x/a"), p("/x/gone"), p("/x/b")], exists));
        assert_eq!(s.items(), [p("/x/a"), p("/x/b")]);
    }

    #[test]
    fn remove_by_path_and_by_index() {
        let mut s = Shelf::new();
        s.add([p("/x/a"), p("/x/b"), p("/x/c")]);
        assert!(s.remove(&p("/x/b")));
        assert!(!s.remove(&p("/x/b")));
        assert_eq!(s.items(), [p("/x/a"), p("/x/c")]);
        assert_eq!(s.remove_at(0), Some(p("/x/a")));
        assert_eq!(s.remove_at(5), None);
        assert_eq!(s.items(), [p("/x/c")]);
        s.clear();
        assert!(s.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn remove_by_path_is_case_insensitive_on_windows() {
        let mut s = Shelf::new();
        s.add([p(r"C:\Docs\A.txt")]);
        assert!(s.remove(&p(r"c:\docs\a.TXT")));
        assert!(s.is_empty());
    }

    #[test]
    fn prune_missing_drops_vanished_files() {
        let mut s = Shelf::new();
        s.add([p("/x/a"), p("/x/b"), p("/x/c")]);
        let present: HashSet<PathBuf> = [p("/x/a"), p("/x/c")].into_iter().collect();
        assert!(s.prune_missing(|q| present.contains(q)));
        assert_eq!(s.items(), [p("/x/a"), p("/x/c")]);
        assert!(
            !s.prune_missing(|q| present.contains(q)),
            "second prune changes nothing"
        );
        assert!(s.prune_missing(|_| false));
        assert!(s.is_empty());
        assert!(!s.prune_missing(|_| false));
    }

    #[test]
    fn persists_round_trip_in_the_macos_json_shape() {
        let d = tmp_dir("roundtrip");
        let store = d.join("nested/dir/shelf.json");
        let mut s = Shelf::new();
        s.add([p("/x/a.txt"), p("/x/b.txt")]);
        s.save(&store).unwrap();

        // Same shape as the macOS app: a bare JSON array of path strings.
        let raw: Vec<String> = serde_json::from_slice(&std::fs::read(&store).unwrap()).unwrap();
        assert_eq!(
            raw,
            [
                p("/x/a.txt").to_str().unwrap(),
                p("/x/b.txt").to_str().unwrap()
            ]
        );

        assert_eq!(Shelf::load(&store), s);
        // No temp files left behind.
        let entries: Vec<_> = std::fs::read_dir(store.parent().unwrap())
            .unwrap()
            .collect();
        assert_eq!(entries.len(), 1);
        // Saving again over an existing file replaces it.
        s.remove(&p("/x/a.txt"));
        s.save(&store).unwrap();
        assert_eq!(Shelf::load(&store).items(), [p("/x/b.txt")]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn loads_a_file_written_by_the_macos_app() {
        let d = tmp_dir("macos");
        let store = d.join("shelf.json");
        std::fs::write(
            &store,
            "[\n  \"/Users/me/a.pdf\",\n  \"/Applications/Notes.app\"\n]",
        )
        .unwrap();
        let s = Shelf::load(&store);
        assert_eq!(
            s.items(),
            [p("/Users/me/a.pdf"), p("/Applications/Notes.app")]
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn load_missing_or_corrupt_gives_an_empty_shelf() {
        let d = tmp_dir("corrupt");
        assert!(Shelf::load(&d.join("absent.json")).is_empty());
        let store = d.join("shelf.json");
        std::fs::write(&store, b"{not json").unwrap();
        assert!(Shelf::load(&store).is_empty());
        std::fs::write(&store, br#"{"files": ["/x/a"]}"#).unwrap();
        assert!(
            Shelf::load(&store).is_empty(),
            "wrong shape is ignored, not guessed at"
        );
        std::fs::write(&store, b"").unwrap();
        assert!(Shelf::load(&store).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn load_skips_bad_entries_dedupes_and_caps() {
        let d = tmp_dir("lenient");
        let store = d.join("shelf.json");
        let mut json = String::from(r#"["/x/a", 7, null, "", "/x/b", "/x/a""#);
        for i in 0..40 {
            json.push_str(&format!(r#", "/x/f{i}""#));
        }
        json.push(']');
        std::fs::write(&store, json).unwrap();
        let s = Shelf::load(&store);
        assert_eq!(s.len(), Shelf::MAX);
        assert_eq!(&s.items()[..3], [p("/x/a"), p("/x/b"), p("/x/f0")]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn load_then_prune_drops_vanished_files() {
        let d = tmp_dir("prune");
        let store = d.join("shelf.json");
        let (a, b) = (d.join("a.txt"), d.join("b.txt"));
        std::fs::write(&a, b"x").unwrap();
        std::fs::write(&b, b"x").unwrap();
        let mut s = Shelf::new();
        s.add([a.clone(), b.clone()]);
        s.save(&store).unwrap();

        std::fs::remove_file(&a).unwrap();
        let mut s = Shelf::load(&store);
        assert_eq!(s.len(), 2, "load alone does not touch the filesystem");
        assert!(s.prune_missing(Path::exists));
        assert_eq!(s.items(), [b]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn default_path_is_in_the_app_folder() {
        // `None` only when HOME / APPDATA is unset; otherwise the layout is fixed.
        if let Some(path) = default_path() {
            assert!(
                path.ends_with("22nd Dynamic/shelf.json"),
                "{}",
                path.display()
            );
            #[cfg(windows)]
            assert!(
                path.starts_with(std::env::var_os("APPDATA").unwrap()),
                "{}",
                path.display()
            );
            #[cfg(target_os = "macos")]
            assert!(
                path.to_string_lossy()
                    .contains("Library/Application Support"),
                "{}",
                path.display()
            );
        }
    }

    #[test]
    fn display_name_hides_platform_hidden_extensions() {
        assert_eq!(display_name(Path::new("/Applications/Notes.app")), "Notes");
        assert_eq!(display_name(Path::new("/x/Notes.APP")), "Notes");
        assert_eq!(
            display_name(Path::new("/x/Visual Studio Code.lnk")),
            "Visual Studio Code"
        );
        assert_eq!(display_name(Path::new("/x/Chrome.LNK")), "Chrome");
        assert_eq!(display_name(Path::new("/x/report.pdf")), "report.pdf");
        assert_eq!(
            display_name(Path::new("/x/archive.tar.gz")),
            "archive.tar.gz"
        );
        assert_eq!(display_name(Path::new("/x/Folder")), "Folder");
        // Never an empty label.
        assert_eq!(display_name(Path::new("/x/.app")), ".app");
        assert_eq!(display_name(Path::new("/x/.lnk")), ".lnk");
        // No file name: show the path.
        assert_eq!(display_name(Path::new("/")), "/");
    }

    #[cfg(windows)]
    #[test]
    fn display_name_for_windows_paths() {
        assert_eq!(
            display_name(Path::new(r"C:\Users\Me\Desktop\Notes.lnk")),
            "Notes"
        );
        assert_eq!(
            display_name(Path::new(r"C:\Users\Me\Desktop\Report Final.docx")),
            "Report Final.docx"
        );
        assert_eq!(display_name(Path::new(r"C:\")), r"C:\");
    }
}
