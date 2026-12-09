//! Pure pieces of the Wave C live activities on macOS: when the "Up Next"
//! peek shows, how downloads, Keep Awake and the weather read, where the idle
//! pill's glyphs sit, and how a recorded shortcut becomes `island.hotkey`
//! text. No AppKit, so the tests run on every host
//! (`cargo test -p twentysecond-dynamic`).
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

// ---------------------------------------------------------------- up next peek

/// Seconds the compact island shows "Title · Artist" after a track change.
pub const PEEK_SECS: f64 = 2.5;
/// A next / previous pressed on the island this recently (seconds): the
/// user is looking at it already, no peek.
pub const SKIP_QUIET: f64 = 3.0;

/// The peek's line: "Title · Artist", or the title alone; nothing without a title.
pub fn peek_text(title: &str, artist: &str) -> Option<String> {
    let (title, artist) = (title.trim(), artist.trim());
    if title.is_empty() {
        None
    } else if artist.is_empty() {
        Some(title.to_string())
    } else {
        Some(format!("{title} · {artist}"))
    }
}

/// What decides a peek on a now-playing update.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PeekInput {
    /// A track was seen before (the launch's first track does not peek).
    pub had_track: bool,
    /// The track differs from the last one seen (`None` gaps between tracks
    /// do not count as a change).
    pub changed: bool,
    pub playing: bool,
    /// The island is open: the expanded page shows the new track already.
    pub expanded: bool,
    /// The island is hidden (a fullscreen app, the status menu).
    pub hidden: bool,
    /// Seconds since next / previous was pressed on the island, if ever.
    pub since_user_skip: Option<f64>,
}

/// A track change briefly peeks (boring.notch "sneak peek"): a new playing
/// track after another, the island closed and on screen, not skipped from
/// the island itself just now.
pub fn peeks(i: PeekInput) -> bool {
    i.had_track
        && i.changed
        && i.playing
        && !i.expanded
        && !i.hidden
        && !i.since_user_skip.is_some_and(|s| (0.0..SKIP_QUIET).contains(&s))
}

// ---------------------------------------------------------------- downloads

use dyn_core::download::{DownloadEvent, DownloadState};

/// A progress ring in place of the activity's level bar (downloads): the
/// ring's fraction (`None`: size unknown, the ring spins) and the text at the
/// pill's right end ("46%", "12.3 MB").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ring {
    pub progress: Option<f32>,
    pub label: String,
}

/// One download in flight.
#[derive(Clone, Debug, PartialEq)]
struct Item {
    name: String,
    progress: Option<f32>,
    bytes: u64,
}

/// The downloads in flight, newest last ([`DownloadEvent`]s folded in).
#[derive(Clone, Debug, Default)]
pub struct DownloadBoard {
    items: Vec<Item>,
}

/// What the island shows for the downloads now.
#[derive(Clone, Debug, PartialEq)]
pub struct DownloadShown {
    /// File name (empty: Chrome's "Unconfirmed" file before it is named).
    pub name: String,
    pub ring: Ring,
    /// Other downloads in flight ("+1").
    pub others: usize,
}

impl DownloadBoard {
    /// The item `name` belongs to: its own, else the unnamed one (a Chrome
    /// download renamed from "Unconfirmed …" reports under its real name).
    fn find(&self, name: &str) -> Option<usize> {
        self.items.iter().position(|i| i.name == name).or_else(|| self.items.iter().position(|i| i.name.is_empty()))
    }

    /// Fold `ev` in. Returns the finished file's name for a `Done`.
    pub fn apply(&mut self, ev: &DownloadEvent) -> Option<String> {
        match ev.state {
            DownloadState::Started => {
                self.items.retain(|i| i.name != ev.name || ev.name.is_empty());
                self.items.push(Item { name: ev.name.clone(), progress: ev.progress, bytes: ev.bytes });
                None
            }
            DownloadState::Progress => {
                match self.find(&ev.name) {
                    Some(i) => {
                        let it = &mut self.items[i];
                        it.name = ev.name.clone();
                        it.progress = ev.progress;
                        it.bytes = ev.bytes;
                    }
                    None => self.items.push(Item { name: ev.name.clone(), progress: ev.progress, bytes: ev.bytes }),
                }
                None
            }
            DownloadState::Done | DownloadState::Cancelled => {
                if let Some(i) = self.find(&ev.name) {
                    self.items.remove(i);
                }
                (ev.state == DownloadState::Done).then(|| ev.name.clone())
            }
        }
    }

    /// The newest download in flight, if any.
    pub fn shown(&self) -> Option<DownloadShown> {
        let it = self.items.last()?;
        let label = match it.progress {
            Some(p) => percent_label(p),
            None => bytes_label(it.bytes),
        };
        Some(DownloadShown { name: it.name.clone(), ring: Ring { progress: it.progress, label }, others: self.items.len() - 1 })
    }
}

/// `0.456` → `"46%"`.
pub fn percent_label(p: f32) -> String {
    format!("{}%", (p.clamp(0.0, 1.0) * 100.0).round() as u32)
}

/// Bytes so far, when the size is unknown: `"850 KB"`, `"12.3 MB"`, `"1.2 GB"`.
pub fn bytes_label(b: u64) -> String {
    const K: f64 = 1000.0;
    let b = b as f64;
    if b < K * K {
        format!("{} KB", (b / K).round() as u64)
    } else if b < K * K * K {
        format!("{:.1} MB", b / (K * K))
    } else {
        format!("{:.1} GB", b / (K * K * K))
    }
}

/// The pill's name: the file (+ how many more), or `fallback` while unnamed.
pub fn download_title(shown: &DownloadShown, fallback: &str) -> String {
    let name = if shown.name.is_empty() { fallback } else { &shown.name };
    if shown.others == 0 {
        name.to_string()
    } else {
        format!("{name} +{}", shown.others)
    }
}

/// The finished file to select in Finder: `dir/name` for a plain file name
/// (never a path out of the folder).
pub fn reveal_target(dir: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    let plain = !name.is_empty() && name != "." && name != ".." && !name.contains('/') && !name.contains('\0');
    plain.then(|| dir.join(name))
}

/// Which way a ring's label rolls: up while the percentage grows.
pub fn ring_rolls_up(old: &str, new: &str) -> Option<bool> {
    let n = |s: &str| s.strip_suffix('%')?.trim().parse::<u32>().ok();
    let (o, n) = (n(old)?, n(new)?);
    (o != n).then_some(n > o)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(name: &str, state: DownloadState, progress: Option<f32>, bytes: u64) -> DownloadEvent {
        DownloadEvent { name: name.into(), progress, bytes, state }
    }

    #[test]
    fn board_follows_a_chrome_download_to_done() {
        let mut b = DownloadBoard::default();
        assert!(b.shown().is_none());
        assert_eq!(b.apply(&ev("", DownloadState::Started, None, 0)), None);
        assert_eq!(b.shown().unwrap().name, "");
        // Renamed from "Unconfirmed 123.crdownload": the real name arrives.
        b.apply(&ev("a.zip", DownloadState::Progress, Some(0.456), 456));
        let s = b.shown().unwrap();
        assert_eq!((s.name.as_str(), s.ring.label.as_str(), s.others), ("a.zip", "46%", 0));
        assert_eq!(s.ring.progress, Some(0.456));
        assert_eq!(b.apply(&ev("a.zip", DownloadState::Done, Some(1.0), 1000)).as_deref(), Some("a.zip"));
        assert!(b.shown().is_none());
    }

    #[test]
    fn board_shows_the_newest_and_counts_the_rest() {
        let mut b = DownloadBoard::default();
        b.apply(&ev("a.iso", DownloadState::Started, None, 0));
        b.apply(&ev("b.pdf", DownloadState::Started, None, 0));
        b.apply(&ev("a.iso", DownloadState::Progress, None, 12_300_000));
        let s = b.shown().unwrap();
        assert_eq!((s.name.as_str(), s.others), ("b.pdf", 1));
        assert_eq!(download_title(&s, "Download"), "b.pdf +1");
        // Cancelled: dismissed, no "done".
        assert_eq!(b.apply(&ev("b.pdf", DownloadState::Cancelled, None, 0)), None);
        let s = b.shown().unwrap();
        assert_eq!((s.name.as_str(), s.ring.label.as_str(), s.ring.progress), ("a.iso", "12.3 MB", None));
        assert_eq!(download_title(&DownloadShown { name: String::new(), ..s }, "Download"), "Download");
        // An unknown file's end changes nothing.
        b.apply(&ev("zzz", DownloadState::Cancelled, None, 0));
        assert!(b.shown().is_some());
    }

    #[test]
    fn labels_read_short() {
        assert_eq!(percent_label(0.0), "0%");
        assert_eq!(percent_label(0.996), "100%");
        assert_eq!(percent_label(2.0), "100%");
        assert_eq!(bytes_label(850_000), "850 KB");
        assert_eq!(bytes_label(12_340_000), "12.3 MB");
        assert_eq!(bytes_label(1_260_000_000), "1.3 GB");
        assert_eq!(ring_rolls_up("45%", "46%"), Some(true));
        assert_eq!(ring_rolls_up("46%", "46%"), None);
        assert_eq!(ring_rolls_up("12.3 MB", "46%"), None);
    }

    #[test]
    fn reveal_stays_in_the_folder() {
        let dir = std::path::Path::new("/Users/me/Downloads");
        assert_eq!(reveal_target(dir, "a.zip"), Some(dir.join("a.zip")));
        assert_eq!(reveal_target(dir, ""), None);
        assert_eq!(reveal_target(dir, ".."), None);
        assert_eq!(reveal_target(dir, "../x"), None);
    }

    #[test]
    fn peek_line_reads_title_then_artist() {
        assert_eq!(peek_text("Midnight City", "M83").as_deref(), Some("Midnight City · M83"));
        assert_eq!(peek_text(" Intro ", "  ").as_deref(), Some("Intro"));
        assert_eq!(peek_text("", "M83"), None);
    }

    #[test]
    fn peek_only_for_a_new_track_on_a_closed_visible_island() {
        let base = PeekInput { had_track: true, changed: true, playing: true, ..Default::default() };
        assert!(peeks(base));
        assert!(!peeks(PeekInput { had_track: false, ..base }), "first track at launch");
        assert!(!peeks(PeekInput { changed: false, ..base }), "same track (pause / seek)");
        assert!(!peeks(PeekInput { playing: false, ..base }), "paused on a new track");
        assert!(!peeks(PeekInput { expanded: true, ..base }), "already open");
        assert!(!peeks(PeekInput { hidden: true, ..base }), "fullscreen / hidden");
        assert!(!peeks(PeekInput { since_user_skip: Some(1.0), ..base }), "skipped on the island");
        assert!(peeks(PeekInput { since_user_skip: Some(SKIP_QUIET + 0.1), ..base }));
    }
}
