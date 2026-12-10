//! Downloads in progress in the user's Downloads folder.
//!
//! Browsers write to a partial file (`report.pdf.crdownload`, `setup.exe.part`, Safari's
//! `song.mp3.download` bundle, …) and rename it, or replace it with the final file, when the
//! download ends. [`Tracker`] turns the folder's file-name changes into [`DownloadEvent`]s.
//! It is pure: the platform watcher feeds it the changes, file sizes and the time (ms, any
//! monotonic epoch), and samples sizes only while [`Tracker::busy`] (at most every
//! [`TICK_MS`]), so a quiet folder costs nothing. A partial file whose size has not moved for
//! [`STALL_MS`] (a paused, failed or abandoned download) is no longer sampled: it is left
//! alone until the folder changes again ([`Tracker::poke`]), so a leftover `.crdownload`
//! never keeps the watcher ticking.

/// Size sampling interval while a download runs (≤ 2 Hz).
pub const TICK_MS: u64 = 500;
/// A partial file removed without a rename gets this long for its final file to show up.
pub const GRACE_MS: u64 = 2000;
/// A partial file already there at start that was not written for this long is a leftover
/// of an interrupted download, not a running one.
pub const STALE_SECS: u64 = 30;
/// A tracked partial file whose size has not changed for this long stops being sampled
/// (until [`Tracker::poke`]).
pub const STALL_MS: u64 = 30_000;

/// Chromium / Edge, Firefox, Safari, Opera, Free Download Manager and other tools.
const SUFFIXES: [&str; 6] = [".crdownload", ".part", ".download", ".opdownload", ".fdmdownload", ".partial"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadState {
    /// A partial file appeared.
    Started,
    /// The partial file grew (or was given its real name).
    Progress,
    /// The final file is there.
    Done,
    /// The partial file went away without a final file.
    Cancelled,
}

/// One change of one download.
#[derive(Debug, Clone, PartialEq)]
pub struct DownloadEvent {
    /// The final file name (`"report.pdf"`); empty while Chrome has not named it yet
    /// (`Unconfirmed 12345.crdownload`).
    pub name: String,
    /// 0.0..=1.0 when the total size is known (Safari bundles), else `None`. `Done` = 1.0.
    pub progress: Option<f32>,
    /// Bytes written so far.
    pub bytes: u64,
    pub state: DownloadState,
}

/// What the watcher read for one partial file.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Sample {
    pub bytes: u64,
    /// 0.0..=1.0 when the total is known.
    pub progress: Option<f32>,
}

/// The final name of a partial download file, or `None` for any other file. Chrome's
/// `Unconfirmed 12345.crdownload`, written before the real name is known, gives `""`.
pub fn final_name(file: &str) -> Option<String> {
    let lower = file.to_ascii_lowercase();
    let suffix = SUFFIXES.iter().find(|s| lower.len() > s.len() && lower.ends_with(*s))?;
    let name = &file[..file.len() - suffix.len()];
    let unconfirmed = name
        .strip_prefix("Unconfirmed ")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    Some(if unconfirmed { String::new() } else { name.to_string() })
}

struct Active {
    /// The partial file's name in the folder.
    file: String,
    name: String,
    last: Sample,
    /// When its size last moved (or it was first sampled, or the folder was poked).
    moved_at: Option<u64>,
    /// Not sampled: unchanged for [`STALL_MS`].
    stalled: bool,
}

/// A removed partial file waiting for its final file.
struct Pending {
    name: String,
    last: Sample,
    deadline: u64,
}

/// The downloads in one folder, from its file-name changes.
#[derive(Default)]
pub struct Tracker {
    active: Vec<Active>,
    pending: Vec<Pending>,
}

fn event(name: &str, s: Sample, state: DownloadState) -> DownloadEvent {
    DownloadEvent { name: name.to_string(), progress: s.progress, bytes: s.bytes, state }
}

fn done(name: &str, last: Sample) -> DownloadEvent {
    DownloadEvent { progress: Some(1.0), ..event(name, last, DownloadState::Done) }
}

impl Tracker {
    /// A download is running or a removed one waits for its final file: sample every
    /// [`TICK_MS`]; otherwise only wait for changes.
    pub fn busy(&self) -> bool {
        self.active.iter().any(|d| !d.stalled) || !self.pending.is_empty()
    }

    /// Partial files are tracked but none is sampled (all stalled): the watcher should
    /// wake on any write in the folder (and then [`Self::poke`]), not on a timer.
    pub fn stalled(&self) -> bool {
        !self.busy() && !self.active.is_empty()
    }

    /// Something in the folder changed (a write, a name): stalled downloads are sampled
    /// again, from `now`.
    pub fn poke(&mut self, now: u64) {
        for d in self.active.iter_mut().filter(|d| d.stalled) {
            d.stalled = false;
            d.moved_at = Some(now);
        }
    }

    /// Partial files being tracked (folder names).
    pub fn files(&self) -> Vec<String> {
        self.active.iter().map(|d| d.file.clone()).collect()
    }

    /// A file appeared (created, or moved in). A partial one starts a download; any other
    /// may be the final file of a removed partial one.
    pub fn added(&mut self, file: &str) -> Vec<DownloadEvent> {
        match final_name(file) {
            Some(name) => {
                if self.active.iter().any(|d| d.file == file) {
                    return Vec::new();
                }
                let e = event(&name, Sample::default(), DownloadState::Started);
                self.active.push(Active { file: file.into(), name, last: Sample::default(), moved_at: None, stalled: false });
                vec![e]
            }
            None => {
                let Some(i) = self.pending.iter().position(|p| !p.name.is_empty() && p.name.eq_ignore_ascii_case(file)) else {
                    return Vec::new();
                };
                let p = self.pending.remove(i);
                vec![done(file, p.last)]
            }
        }
    }

    /// A file went away (deleted, or moved out). A tracked partial file waits
    /// [`GRACE_MS`] for its final file.
    pub fn removed(&mut self, file: &str, now: u64) {
        if let Some(i) = self.active.iter().position(|d| d.file == file) {
            let d = self.active.remove(i);
            self.pending.push(Pending { name: d.name, last: d.last, deadline: now + GRACE_MS });
        }
    }

    /// A file was renamed inside the folder.
    pub fn renamed(&mut self, old: &str, new: &str) -> Vec<DownloadEvent> {
        let Some(i) = self.active.iter().position(|d| d.file == old) else {
            return self.added(new);
        };
        match final_name(new) {
            // Chrome naming an Unconfirmed download: the same download goes on.
            Some(name) => {
                let d = &mut self.active[i];
                d.file = new.into();
                if d.name == name {
                    return Vec::new();
                }
                d.name = name;
                vec![event(&d.name, d.last, DownloadState::Progress)]
            }
            None => {
                let d = self.active.remove(i);
                vec![done(new, d.last)]
            }
        }
    }

    /// Reads each download's size; emits `Progress` for those that changed. A partial file
    /// that is gone counts as removed, in case its change was missed.
    pub fn sample(&mut self, now: u64, read: impl Fn(&str) -> Option<Sample>) -> Vec<DownloadEvent> {
        let mut out = Vec::new();
        let mut gone = Vec::new();
        for d in self.active.iter_mut().filter(|d| !d.stalled) {
            match read(&d.file) {
                Some(s) => {
                    if s != d.last {
                        d.last = s;
                        d.moved_at = Some(now);
                        out.push(event(&d.name, s, DownloadState::Progress));
                    } else if now.saturating_sub(*d.moved_at.get_or_insert(now)) >= STALL_MS {
                        d.stalled = true;
                    }
                }
                None => gone.push(d.file.clone()),
            }
        }
        for file in gone {
            self.removed(&file, now);
        }
        out
    }

    /// Removed downloads whose grace ran out: `Done` if their final file is there, else
    /// `Cancelled`.
    pub fn expire(&mut self, now: u64, exists: impl Fn(&str) -> bool) -> Vec<DownloadEvent> {
        let (due, wait): (Vec<_>, Vec<_>) = self.pending.drain(..).partition(|p| p.deadline <= now);
        self.pending = wait;
        due.into_iter()
            .map(|p| {
                if !p.name.is_empty() && exists(&p.name) {
                    done(&p.name, p.last)
                } else {
                    DownloadEvent { progress: None, ..event(&p.name, p.last, DownloadState::Cancelled) }
                }
            })
            .collect()
    }

    /// Forget everything; returns `Cancelled` for downloads still shown (watcher stopping).
    pub fn clear(&mut self) -> Vec<DownloadEvent> {
        let mut out: Vec<DownloadEvent> = self
            .active
            .drain(..)
            .map(|d| DownloadEvent { progress: None, ..event(&d.name, d.last, DownloadState::Cancelled) })
            .collect();
        out.extend(
            self.pending
                .drain(..)
                .map(|p| DownloadEvent { progress: None, ..event(&p.name, p.last, DownloadState::Cancelled) }),
        );
        out
    }
}

/// One change between two listings of the folder (watchers that only learn "something in
/// the folder changed", like FSEvents, diff the names).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Renamed(String, String),
    Removed(String),
    Added(String),
}

/// The changes from `old` to `new`, in the order to feed a [`Tracker`] ([`Tracker::apply`]).
/// A partial file that went away while its final file (or, for Chrome's unnamed
/// `Unconfirmed …` file, another partial file) appeared is paired as a rename.
pub fn diff(old: &std::collections::BTreeSet<String>, new: &std::collections::BTreeSet<String>) -> Vec<Change> {
    let mut removed: Vec<&String> = old.difference(new).collect();
    let mut added: Vec<&String> = new.difference(old).collect();
    let mut out = Vec::new();
    removed.retain(|p| {
        let Some(name) = final_name(p) else { return true };
        let pair = if name.is_empty() {
            added.iter().position(|a| final_name(a).is_some())
        } else {
            added.iter().position(|a| final_name(a).is_none() && a.eq_ignore_ascii_case(&name))
                .or_else(|| added.iter().position(|a| final_name(a).as_deref() == Some(name.as_str())))
        };
        match pair {
            Some(i) => {
                out.push(Change::Renamed((*p).clone(), added.remove(i).clone()));
                false
            }
            None => true,
        }
    });
    out.extend(removed.into_iter().map(|r| Change::Removed(r.clone())));
    out.extend(added.into_iter().map(|a| Change::Added(a.clone())));
    out
}

impl Tracker {
    /// Feed one [`Change`] at `now`.
    pub fn apply(&mut self, change: &Change, now: u64) -> Vec<DownloadEvent> {
        match change {
            Change::Renamed(old, new) => self.renamed(old, new),
            Change::Removed(f) => {
                self.removed(f, now);
                Vec::new()
            }
            Change::Added(f) => self.added(f),
        }
    }
}

/// `bytes_so_far / total` clamped to 0..=1; `None` without a usable total.
pub fn fraction(bytes_so_far: u64, total: u64) -> Option<f32> {
    (total > 0).then(|| (bytes_so_far as f64 / total as f64).clamp(0.0, 1.0) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use DownloadState::*;

    fn s(bytes: u64) -> Sample {
        Sample { bytes, progress: None }
    }

    fn states(ev: &[DownloadEvent]) -> Vec<(String, DownloadState)> {
        ev.iter().map(|e| (e.name.clone(), e.state)).collect()
    }

    #[test]
    fn partial_names() {
        assert_eq!(final_name("report.pdf.crdownload").as_deref(), Some("report.pdf"));
        assert_eq!(final_name("setup.exe.part").as_deref(), Some("setup.exe"));
        assert_eq!(final_name("song.mp3.download").as_deref(), Some("song.mp3"));
        assert_eq!(final_name("movie.mkv.opdownload").as_deref(), Some("movie.mkv"));
        assert_eq!(final_name("disk.iso.fdmdownload").as_deref(), Some("disk.iso"));
        assert_eq!(final_name("disk.iso.partial").as_deref(), Some("disk.iso"));
        assert_eq!(final_name("Photo.JPG.CRDOWNLOAD").as_deref(), Some("Photo.JPG"));
        assert_eq!(final_name("Unconfirmed 123456.crdownload").as_deref(), Some(""));
        assert_eq!(final_name("Unconfirmed plans.pdf.crdownload").as_deref(), Some("Unconfirmed plans.pdf"));
        assert_eq!(final_name("report.pdf"), None);
        assert_eq!(final_name("notes.parts"), None);
        assert_eq!(final_name(".part"), None);
    }

    #[test]
    fn chrome_flow_starts_progresses_and_finishes_on_rename() {
        let mut t = Tracker::default();
        assert_eq!(states(&t.added("Unconfirmed 4711.crdownload")), [("".into(), Started)]);
        // Named: the same download goes on, with its name.
        assert_eq!(states(&t.renamed("Unconfirmed 4711.crdownload", "a.zip.crdownload")), [("a.zip".into(), Progress)]);
        let ev = t.sample(0, |_| Some(s(10)));
        assert_eq!(ev, [DownloadEvent { name: "a.zip".into(), progress: None, bytes: 10, state: Progress }]);
        // No growth, no event.
        assert!(t.sample(500, |_| Some(s(10))).is_empty());
        let ev = t.renamed("a.zip.crdownload", "a.zip");
        assert_eq!(ev, [DownloadEvent { name: "a.zip".into(), progress: Some(1.0), bytes: 10, state: Done }]);
        assert!(!t.busy());
        // Other files in the folder change nothing.
        assert!(t.added("b.txt").is_empty());
        assert!(t.renamed("b.txt", "c.txt").is_empty());
        assert!(!t.busy());
    }

    #[test]
    fn firefox_flow_placeholder_then_rename() {
        let mut t = Tracker::default();
        assert!(t.added("a.zip").is_empty()); // the empty placeholder
        assert_eq!(states(&t.added("a.zip.part")), [("a.zip".into(), Started)]);
        assert!(t.added("a.zip.part").is_empty(), "a second add of the same file is no new download");
        t.removed("a.zip", 0); // placeholder replaced
        assert_eq!(states(&t.renamed("a.zip.part", "a.zip")), [("a.zip".into(), Done)]);
        assert!(!t.busy());
    }

    #[test]
    fn removed_then_final_file_finishes() {
        let mut t = Tracker::default();
        t.added("a.zip.download");
        t.sample(0, |_| Some(Sample { bytes: 50, progress: fraction(50, 100) }));
        t.removed("a.zip.download", 100);
        assert!(t.busy());
        let ev = t.added("A.ZIP");
        assert_eq!(ev, [DownloadEvent { name: "A.ZIP".into(), progress: Some(1.0), bytes: 50, state: Done }]);
        assert!(!t.busy());
    }

    #[test]
    fn a_missed_removal_is_found_by_sampling() {
        let mut t = Tracker::default();
        t.added("b.zip.part");
        assert!(t.sample(0, |_| None).is_empty());
        assert!(t.files().is_empty());
        assert_eq!(states(&t.expire(GRACE_MS, |_| false)), [("b.zip".into(), Cancelled)]);
    }

    #[test]
    fn removed_without_final_file_is_cancelled_after_the_grace() {
        let mut t = Tracker::default();
        t.added("a.zip.part");
        t.added("b.zip.part");
        t.removed("a.zip.part", 0);
        t.removed("b.zip.part", 0);
        assert!(t.expire(GRACE_MS - 1, |_| true).is_empty());
        let mut out = states(&t.expire(GRACE_MS, |f| f == "b.zip"));
        out.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(out, [("a.zip".into(), Cancelled), ("b.zip".into(), Done)]);
        assert!(!t.busy());
        // An Unconfirmed download has no final name to find.
        t.added("Unconfirmed 1.crdownload");
        t.removed("Unconfirmed 1.crdownload", 0);
        assert_eq!(states(&t.expire(GRACE_MS, |_| true)), [("".into(), Cancelled)]);
    }

    #[test]
    fn progress_comes_from_the_sample() {
        let mut t = Tracker::default();
        t.added("song.mp3.download");
        let ev = t.sample(0, |_| Some(Sample { bytes: 25, progress: fraction(25, 100) }));
        assert_eq!(ev[0].progress, Some(0.25));
        assert_eq!(fraction(5, 0), None);
        assert_eq!(fraction(150, 100), Some(1.0));
    }

    fn set(names: &[&str]) -> std::collections::BTreeSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn listing_diffs_pair_renames() {
        use Change::*;
        // Chrome: named, then finished.
        assert_eq!(
            diff(&set(&["x.txt", "Unconfirmed 9.crdownload"]), &set(&["x.txt", "a.zip.crdownload"])),
            [Renamed("Unconfirmed 9.crdownload".into(), "a.zip.crdownload".into())]
        );
        assert_eq!(diff(&set(&["a.zip.crdownload"]), &set(&["a.zip"])), [Renamed("a.zip.crdownload".into(), "a.zip".into())]);
        // Firefox: the placeholder stays, the .part goes.
        assert_eq!(diff(&set(&["a.zip", "a.zip.part"]), &set(&["a.zip"])), [Removed("a.zip.part".into())]);
        // Unrelated files.
        assert_eq!(
            diff(&set(&["b.part"]), &set(&["c.txt", "d.part"])),
            [Removed("b.part".into()), Added("c.txt".into()), Added("d.part".into())]
        );
        assert!(diff(&set(&["a"]), &set(&["a"])).is_empty());
    }

    #[test]
    fn listing_diffs_drive_the_tracker() {
        let mut t = Tracker::default();
        let (a, b, c) = (set(&[]), set(&["Unconfirmed 1.crdownload"]), set(&["s.iso.crdownload"]));
        let mut ev = Vec::new();
        for (old, new) in [(&a, &b), (&b, &c), (&c, &set(&["s.iso"]))] {
            for ch in diff(old, new) {
                ev.extend(t.apply(&ch, 0));
            }
        }
        assert_eq!(states(&ev), [("".into(), Started), ("s.iso".into(), Progress), ("s.iso".into(), Done)]);
        assert!(!t.busy());
    }

    #[test]
    fn an_abandoned_partial_file_stops_the_ticks_until_the_folder_changes() {
        let mut t = Tracker::default();
        t.added("big.iso.crdownload");
        // Waiting for the server at 0 bytes: the stall clock starts at the first sample.
        assert!(t.sample(1000, |_| Some(s(0))).is_empty());
        assert!(t.sample(1000 + STALL_MS - 1, |_| Some(s(0))).is_empty());
        assert!(t.busy());
        assert_eq!(t.sample(1000, |_| Some(s(10))).len(), 1);
        // Paused: the size stays put; still sampled until the stall time is up.
        assert!(t.sample(1000 + STALL_MS - 1, |_| Some(s(10))).is_empty());
        assert!(t.busy());
        assert!(t.sample(1000 + STALL_MS, |_| Some(s(10))).is_empty());
        assert!(!t.busy(), "no more ticks for an abandoned download");
        assert!(t.stalled());
        assert_eq!(t.files(), ["big.iso.crdownload"], "still tracked: a rename still finishes it");
        // Stalled files are not read at all.
        assert!(t.sample(99_999, |_| panic!("read while stalled")).is_empty());
        // The user resumes it: a write in the folder pokes the tracker; growth shows again.
        t.poke(100_000);
        assert!(t.busy());
        assert_eq!(states(&t.sample(100_000, |_| Some(s(20)))), [("big.iso".into(), Progress)]);
        // A fresh stall clock: no stall until STALL_MS after the poke.
        assert!(t.sample(100_000 + STALL_MS - 1, |_| Some(s(20))).is_empty());
        assert!(t.busy());
        // Finishing still works from the stalled state.
        t.sample(100_000 + 2 * STALL_MS, |_| Some(s(20)));
        assert!(t.stalled());
        assert_eq!(states(&t.renamed("big.iso.crdownload", "big.iso")), [("big.iso".into(), Done)]);
        assert!(!t.busy() && !t.stalled());
    }

    #[test]
    fn clear_cancels_whatever_is_shown() {
        let mut t = Tracker::default();
        t.added("a.part");
        t.added("b.part");
        t.removed("b.part", 0);
        let mut out = states(&t.clear());
        out.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(out, [("a".into(), Cancelled), ("b".into(), Cancelled)]);
        assert!(!t.busy());
    }
}
