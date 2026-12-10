//! Windows install in place: the plan, the names and the swap, as pure
//! logic (tested on every platform); `app-win/src/update.rs` supplies the
//! Win32 calls through [`Ops`].
//!
//! The app (after the zip's signature checked out):
//!
//! 1. [`install_dir_of`]: the running exe must be `22nd Dynamic.exe`, and its
//!    folder ([`is_package_dir`]) must hold only what the zip ships, so the
//!    swap never moves or deletes a folder that holds anything else.
//! 2. Extract (`crate::archive`) straight into [`staged_dir`] =
//!    `<install>.new-<pid>`, a sibling (same volume, so the swap is two
//!    renames), created here; check the exe is there and its version.
//! 3. Copy its own exe to the updates folder ([`helper_name`]) and run it as
//!    `--apply-update <staged> <install> <pid>` ([`apply_args`],
//!    [`command_line`]: one argument vector, Windows quoting, no shell), then
//!    quit.
//!
//! The helper ([`parse_apply_args`] → [`apply`]): wait for the app to exit;
//! rename the install folder to [`old_dir`] (`<install>.old-<pid>`, refused
//! if the name exists); rename the staged folder in; start the new exe; only
//! then empty `.old-<pid>` of the package's own files and remove it (a file
//! it does not know stays, and so does the folder). If the new exe does not
//! start, the new folder goes back to its staged name, the old one back in
//! place, and the old exe is started again.

use std::path::{Path, PathBuf};

use crate::version::Version;

/// The app's exe, at the top of the package folder.
pub const EXE_NAME: &str = "22nd Dynamic.exe";
/// The package's one top-level folder (`build-windows.ps1`).
pub const TOP_DIR: &str = "22nd Dynamic";
/// The helper mode's flag.
pub const APPLY_FLAG: &str = "--apply-update";
/// What the zip ships (`build-windows.ps1`): the only names an install
/// folder may hold for the swap, and the only ones removed afterwards.
pub const PACKAGE_FILES: [&str; 6] = [EXE_NAME, "22nd-notify.exe", "LICENSE", "NOTICE", "THIRD_PARTY_NOTICES.md", "README.md"];

/// Rename attempts while something (a guard process, the notify bridge, an
/// antivirus scan) still holds a file, and the pause between them.
pub const RENAME_TRIES: u32 = 40;
pub const RENAME_PAUSE_MS: u64 = 250;
/// How long the helper waits for the app to exit.
pub const WAIT_EXIT_MS: u32 = 60_000;
/// A started exe that exits within this with a failure code did not start.
pub const START_GRACE_MS: u32 = 4_000;

/// `%LOCALAPPDATA%\22nd Dynamic\updates`.
pub fn updates_dir(local_app_data: &Path) -> PathBuf {
    local_app_data.join("22nd Dynamic").join("updates")
}

/// The helper's own copy of the exe.
pub fn helper_name(pid: u32) -> String {
    format!("22nd-Dynamic-update-{pid}.exe")
}

fn sibling(install: &Path, suffix: &str) -> Option<PathBuf> {
    let name = install.file_name()?;
    let parent = install.parent().filter(|p| !p.as_os_str().is_empty())?;
    let mut s = name.to_os_string();
    s.push(suffix);
    Some(parent.join(s))
}

/// `<install>.new-<pid>`: the new version, extracted beside the install.
pub fn staged_dir(install: &Path, pid: u32) -> Option<PathBuf> {
    sibling(install, &format!(".new-{pid}"))
}

/// `<install>.old-<pid>`: where the old version waits during the swap.
pub fn old_dir(install: &Path, pid: u32) -> Option<PathBuf> {
    sibling(install, &format!(".old-{pid}"))
}

/// The folder of `exe` when it is the packaged app (`22nd Dynamic.exe`;
/// `cargo run`'s `22nd-dynamic-win.exe` is not).
pub fn install_dir_of(exe: &Path) -> Option<PathBuf> {
    let name = exe.file_name()?.to_str()?;
    if !name.eq_ignore_ascii_case(EXE_NAME) {
        return None;
    }
    let dir = exe.parent()?;
    (dir.file_name().is_some() && dir.parent().is_some()).then(|| dir.to_path_buf())
}

/// Whether a folder listing (names only) is our package: the exe is there
/// and nothing else but [`PACKAGE_FILES`] (case-insensitive, as Windows).
pub fn is_package_dir<S: AsRef<str>>(names: &[S]) -> bool {
    let known = |n: &str| PACKAGE_FILES.iter().any(|k| k.eq_ignore_ascii_case(n));
    names.iter().any(|n| n.as_ref().eq_ignore_ascii_case(EXE_NAME)) && names.iter().all(|n| known(n.as_ref()))
}

/// Whether an exe's fixed version (`VS_FIXEDFILEINFO.dwProductVersionMS /
/// LS`: major.minor.patch.0, `app-win/build.rs`) and its `ProductVersion`
/// string are both `v`.
pub fn exe_version_matches(ms: u32, ls: u32, product_version: &str, v: &Version) -> bool {
    let fixed = (u64::from(ms >> 16), u64::from(ms & 0xFFFF), u64::from(ls >> 16), ls & 0xFFFF);
    fixed == (v.major, v.minor, v.patch, 0) && Version::parse(product_version.trim_end_matches('\0').trim()).as_ref() == Some(v)
}

/// One argument quoted for `CommandLineToArgvW` / the MSVC runtime: as is
/// when it needs nothing, else in quotes with backslashes doubled before a
/// quote (or the closing quote) and quotes escaped.
pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\u{b}', '"']) {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut slashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

/// The command line for `CreateProcessW`: every argument quoted, the
/// program first. `None` if any holds a NUL.
pub fn command_line<S: AsRef<str>>(args: &[S]) -> Option<String> {
    if args.iter().any(|a| a.as_ref().contains('\0')) {
        return None;
    }
    Some(args.iter().map(|a| quote_arg(a.as_ref())).collect::<Vec<_>>().join(" "))
}

/// The helper's arguments after its own path.
pub fn apply_args(staged: &Path, install: &Path, pid: u32) -> Option<Vec<String>> {
    Some(vec![APPLY_FLAG.to_string(), staged.to_str()?.to_string(), install.to_str()?.to_string(), pid.to_string()])
}

/// What the helper does, from validated arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplyPlan {
    pub staged: PathBuf,
    pub install: PathBuf,
    pub old: PathBuf,
    pub pid: u32,
}

impl ApplyPlan {
    pub fn exe(&self) -> PathBuf {
        self.install.join(EXE_NAME)
    }
}

/// Read `--apply-update <staged> <install> <pid>` (the process's arguments
/// after the program). Refused unless the paths are absolute, the install
/// folder is not a drive root, and `staged` is exactly the install's
/// `.new-<pid>` sibling: the helper never moves any other folder.
pub fn parse_apply_args<S: AsRef<str>>(args: &[S]) -> Option<ApplyPlan> {
    let [flag, staged, install, pid] = args else { return None };
    if flag.as_ref() != APPLY_FLAG {
        return None;
    }
    let pid: u32 = pid.as_ref().parse().ok().filter(|&p| p != 0)?;
    let install = PathBuf::from(install.as_ref());
    let staged = PathBuf::from(staged.as_ref());
    if !absolute(&install) || install.file_name().is_none() || install.parent().is_none() {
        return None;
    }
    if install.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::CurDir)) {
        return None;
    }
    if Some(&staged) != staged_dir(&install, pid).as_ref() {
        return None;
    }
    let old = old_dir(&install, pid)?;
    Some(ApplyPlan { staged, install, old, pid })
}

/// Absolute on Windows (`C:\…`, `\\server\share\…`) and, for the tests on
/// this Mac, on Unix.
fn absolute(p: &Path) -> bool {
    if p.is_absolute() {
        return true;
    }
    let s = p.to_string_lossy();
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')) || s.starts_with("\\\\")
}

/// The file-system and process calls the swap needs.
pub trait Ops {
    /// Wait (bounded) for process `pid` to exit; `true` once it has (or it
    /// is already gone).
    fn wait_exit(&mut self, pid: u32) -> bool;
    fn exists(&mut self, p: &Path) -> bool;
    /// Rename `from` to `to`, never replacing `to`.
    fn rename(&mut self, from: &Path, to: &Path) -> bool;
    /// Start `exe` (its folder as the working folder); `true` if it is
    /// running (or exited cleanly) after a short grace.
    fn launch(&mut self, exe: &Path) -> bool;
    /// Remove a file (never a folder).
    fn remove_file(&mut self, p: &Path) -> bool;
    /// Remove an empty folder.
    fn remove_dir(&mut self, p: &Path) -> bool;
    fn pause(&mut self, ms: u64);
    fn log(&mut self, line: &str);
}

/// How the swap ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// The new version runs; `.old-<pid>` removed (`false`: it held a file
    /// not ours, or one was busy, and was kept).
    Updated { cleaned: bool },
    /// The new version did not start: the old one is back and started.
    RolledBack,
    /// Nothing was moved (why); the old version was started again when it
    /// had exited.
    Aborted(&'static str),
    /// The old folder could not be put back: it is at `.old-<pid>` and was
    /// started from there.
    Stranded,
}

fn rename_retry(ops: &mut dyn Ops, from: &Path, to: &Path) -> bool {
    for i in 0..RENAME_TRIES {
        if ops.rename(from, to) {
            return true;
        }
        if i + 1 < RENAME_TRIES {
            ops.pause(RENAME_PAUSE_MS);
        }
    }
    false
}

/// Remove the package's own files from `dir`, then the folder if empty.
pub fn remove_package(ops: &mut dyn Ops, dir: &Path) -> bool {
    for name in PACKAGE_FILES {
        let p = dir.join(name);
        if ops.exists(&p) && !ops.remove_file(&p) {
            ops.pause(RENAME_PAUSE_MS);
            ops.remove_file(&p);
        }
    }
    ops.remove_dir(dir)
}

/// The swap (see the module docs).
pub fn apply(plan: &ApplyPlan, ops: &mut dyn Ops) -> ApplyOutcome {
    if !ops.wait_exit(plan.pid) {
        ops.log("the app did not exit; nothing changed");
        return ApplyOutcome::Aborted("still running");
    }
    let relaunch_old = |ops: &mut dyn Ops, why: &'static str| {
        ops.log(why);
        ops.launch(&plan.exe());
        ApplyOutcome::Aborted(why)
    };
    if !ops.exists(&plan.staged.join(EXE_NAME)) {
        return relaunch_old(ops, "the staged folder has no exe");
    }
    if ops.exists(&plan.old) {
        return relaunch_old(ops, "the .old name is taken");
    }
    if !rename_retry(ops, &plan.install, &plan.old) {
        return relaunch_old(ops, "could not move the install folder aside");
    }
    let restore = |ops: &mut dyn Ops| -> ApplyOutcome {
        if rename_retry(ops, &plan.old, &plan.install) {
            ops.launch(&plan.exe());
            ApplyOutcome::RolledBack
        } else {
            ops.log("could not put the old folder back; starting it from .old");
            ops.launch(&plan.old.join(EXE_NAME));
            ApplyOutcome::Stranded
        }
    };
    if !rename_retry(ops, &plan.staged, &plan.install) {
        ops.log("could not move the new folder in; restoring");
        return restore(ops);
    }
    if !ops.launch(&plan.exe()) {
        ops.log("the new version did not start; restoring");
        if !rename_retry(ops, &plan.install, &plan.staged) {
            // The new folder holds the install name: start the old one
            // where it is rather than leave nothing running.
            ops.launch(&plan.old.join(EXE_NAME));
            return ApplyOutcome::Stranded;
        }
        return restore(ops);
    }
    let cleaned = remove_package(ops, &plan.old);
    if !cleaned {
        ops.log("kept the .old folder (a file in it is not ours, or busy)");
    }
    ApplyOutcome::Updated { cleaned }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn names() {
        let install = Path::new("/apps/22nd Dynamic");
        assert_eq!(staged_dir(install, 42).unwrap(), Path::new("/apps/22nd Dynamic.new-42"));
        assert_eq!(old_dir(install, 42).unwrap(), Path::new("/apps/22nd Dynamic.old-42"));
        assert_eq!(staged_dir(Path::new("/"), 1), None);
        assert_eq!(helper_name(7), "22nd-Dynamic-update-7.exe");
        assert_eq!(updates_dir(Path::new("/lad")), Path::new("/lad/22nd Dynamic/updates"));
        assert_eq!(install_dir_of(Path::new("/apps/22nd Dynamic/22nd Dynamic.exe")).unwrap(), install);
        assert_eq!(install_dir_of(Path::new("/apps/x/22ND DYNAMIC.EXE")).unwrap(), Path::new("/apps/x"));
        assert_eq!(install_dir_of(Path::new("/target/release/22nd-dynamic-win.exe")), None);
        assert_eq!(install_dir_of(Path::new("/22nd Dynamic.exe")), None);
    }

    #[test]
    fn package_dir_holds_only_our_files() {
        assert!(is_package_dir(&["22nd Dynamic.exe", "LICENSE", "README.md", "22nd-notify.exe"]));
        assert!(is_package_dir(&["22nd dynamic.EXE"]));
        assert!(!is_package_dir(&["LICENSE"]));
        assert!(!is_package_dir(&["22nd Dynamic.exe", "My Documents"]));
        assert!(!is_package_dir(&["22nd Dynamic.exe", "notes.txt"]));
        assert!(!is_package_dir::<&str>(&[]));
    }

    #[test]
    fn exe_version() {
        let ms = 3; // 0.3
        let ls = 1 << 16;
        assert!(exe_version_matches(ms, ls, "0.3.1", &v("0.3.1")));
        assert!(exe_version_matches(ms, ls, "0.3.1\0", &v("0.3.1")));
        assert!(!exe_version_matches(ms, ls, "0.3.2", &v("0.3.1")));
        assert!(!exe_version_matches(ms, ls + 1, "0.3.1", &v("0.3.1")));
        assert!(!exe_version_matches(ms, ls, "0.3.1", &v("0.3.0")));
        assert!(!exe_version_matches(ms, ls, "", &v("0.3.1")));
    }

    /// `CommandLineToArgvW`'s rules, to check [`quote_arg`] round-trips.
    fn split(cmd: &str) -> Vec<String> {
        let mut out = Vec::new();
        let chars: Vec<char> = cmd.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') {
                i += 1;
            }
            if i >= chars.len() {
                break;
            }
            let mut arg = String::new();
            let mut quoted = false;
            while i < chars.len() {
                let c = chars[i];
                if c == '\\' {
                    let mut n = 0;
                    while i < chars.len() && chars[i] == '\\' {
                        n += 1;
                        i += 1;
                    }
                    if i < chars.len() && chars[i] == '"' {
                        arg.extend(std::iter::repeat_n('\\', n / 2));
                        if n % 2 == 1 {
                            arg.push('"');
                            i += 1;
                        }
                    } else {
                        arg.extend(std::iter::repeat_n('\\', n));
                    }
                    continue;
                }
                if c == '"' {
                    quoted = !quoted;
                    i += 1;
                    continue;
                }
                if !quoted && (c == ' ' || c == '\t') {
                    break;
                }
                arg.push(c);
                i += 1;
            }
            out.push(arg);
        }
        out
    }

    #[test]
    fn quoting_round_trips() {
        let args = [
            r"C:\Users\Tiến Đạt\AppData\Local\22nd Dynamic\updates\0.3.1\22nd-Dynamic-update-9.exe",
            "--apply-update",
            r"C:\Apps\22nd Dynamic.new-9",
            r"C:\Apps\22nd Dynamic",
            "9",
            r"ends with slash\",
            r"C:\a b\",
            r#"quote " inside"#,
            r#"back\\"quote"#,
            "tab\there",
            "",
            "&|<>^%",
        ];
        let line = command_line(&args).unwrap();
        assert_eq!(split(&line), args.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(quote_arg("plain"), "plain");
        assert_eq!(quote_arg(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(command_line(&["a\0b"]), None);
    }

    /// An absolute path on this host: `/apps/…` as written, `C:/apps/…` on
    /// Windows (where a path without a drive is not absolute: refused).
    fn abs(p: &str) -> String {
        if cfg!(windows) && p.starts_with('/') {
            format!("C:{p}")
        } else {
            p.to_string()
        }
    }

    #[test]
    fn apply_args_are_validated() {
        let install = PathBuf::from(abs("/apps/22nd Dynamic"));
        let staged = staged_dir(&install, 9).unwrap();
        let args = apply_args(&staged, &install, 9).unwrap();
        let plan = parse_apply_args(&args).unwrap();
        assert_eq!(plan.old, Path::new(&abs("/apps/22nd Dynamic.old-9")));
        assert_eq!(plan.exe(), Path::new(&abs("/apps/22nd Dynamic/22nd Dynamic.exe")));
        // Windows forms parse too; there a path without its drive is refused.
        let w = ["--apply-update", r"C:\Apps\22nd Dynamic.new-9", r"C:\Apps\22nd Dynamic", "9"];
        if cfg!(windows) {
            assert!(parse_apply_args(&w).is_some());
            assert_eq!(parse_apply_args(&["--apply-update", "/apps/22nd Dynamic.new-9", "/apps/22nd Dynamic", "9"]), None);
        }
        let bad: [[&str; 4]; 7] = [
            ["--apply-update", "/apps/other", "/apps/22nd Dynamic", "9"],
            ["--apply-update", "/apps/22nd Dynamic.new-8", "/apps/22nd Dynamic", "9"],
            ["--apply-update", "rel.new-9", "rel", "9"],
            ["--apply-update", "/apps/22nd Dynamic.new-0", "/apps/22nd Dynamic", "0"],
            ["--apply-update", "/apps/22nd Dynamic.new-9", "/apps/22nd Dynamic", "x"],
            ["--other", "/apps/22nd Dynamic.new-9", "/apps/22nd Dynamic", "9"],
            ["--apply-update", "/apps/../x.new-9", "/apps/../x", "9"],
        ];
        for b in bad {
            let b = b.map(abs);
            assert_eq!(parse_apply_args(&b), None, "{b:?}");
        }
        assert_eq!(parse_apply_args(&["--apply-update", &abs("/.new-9"), &abs("/"), "9"]), None);
        assert_eq!(parse_apply_args(&["--apply-update"]), None);
    }

    /// An in-memory file system: folder paths, files, and what happens.
    #[derive(Default)]
    struct Fake {
        dirs: BTreeSet<PathBuf>,
        files: BTreeSet<PathBuf>,
        running: bool,
        /// Launching any exe in these folders fails.
        broken: BTreeSet<PathBuf>,
        /// Renames from these paths fail.
        stuck: BTreeSet<PathBuf>,
        launched: Vec<PathBuf>,
        log: Vec<String>,
    }

    impl Fake {
        fn with_install() -> (Fake, ApplyPlan) {
            let install = PathBuf::from(abs("/apps/22nd Dynamic"));
            let staged = staged_dir(&install, 5).unwrap();
            let mut f = Fake::default();
            f.dirs.insert(install.clone());
            f.dirs.insert(staged.clone());
            for n in ["22nd Dynamic.exe", "LICENSE"] {
                f.files.insert(install.join(n));
                f.files.insert(staged.join(n));
            }
            f.files.insert(staged.join("NEW.dll"));
            let plan = parse_apply_args(&apply_args(&staged, &install, 5).unwrap()).unwrap();
            (f, plan)
        }

        fn move_tree(&mut self, from: &Path, to: &Path) {
            let re = |s: &BTreeSet<PathBuf>| -> BTreeSet<PathBuf> {
                s.iter().map(|p| p.strip_prefix(from).map(|rest| to.join(rest)).unwrap_or_else(|_| p.clone())).collect()
            };
            self.dirs = re(&self.dirs);
            self.files = re(&self.files);
        }
    }

    impl Ops for Fake {
        fn wait_exit(&mut self, _pid: u32) -> bool {
            !self.running
        }
        fn exists(&mut self, p: &Path) -> bool {
            self.dirs.contains(p) || self.files.contains(p)
        }
        fn rename(&mut self, from: &Path, to: &Path) -> bool {
            if self.stuck.contains(from) || !self.dirs.contains(from) || self.exists(to) {
                return false;
            }
            self.move_tree(from, to);
            true
        }
        fn launch(&mut self, exe: &Path) -> bool {
            self.launched.push(exe.to_path_buf());
            self.files.contains(exe) && !exe.parent().is_some_and(|d| self.broken.contains(d))
        }
        fn remove_file(&mut self, p: &Path) -> bool {
            self.files.remove(p)
        }
        fn remove_dir(&mut self, p: &Path) -> bool {
            let empty = !self.files.iter().chain(self.dirs.iter()).any(|q| q != p && q.starts_with(p));
            empty && self.dirs.remove(p)
        }
        fn pause(&mut self, _ms: u64) {}
        fn log(&mut self, line: &str) {
            self.log.push(line.into());
        }
    }

    #[test]
    fn swaps_and_cleans_up() {
        let (mut f, plan) = Fake::with_install();
        assert_eq!(apply(&plan, &mut f), ApplyOutcome::Updated { cleaned: true });
        assert!(f.files.contains(&plan.install.join("NEW.dll")));
        assert!(!f.dirs.contains(&plan.old) && !f.dirs.contains(&plan.staged));
        assert_eq!(f.launched, [plan.exe()]);
    }

    #[test]
    fn keeps_an_old_folder_holding_something_else() {
        let (mut f, plan) = Fake::with_install();
        f.files.insert(plan.install.join("user notes.txt"));
        assert_eq!(apply(&plan, &mut f), ApplyOutcome::Updated { cleaned: false });
        assert!(f.files.contains(&plan.old.join("user notes.txt")));
        assert!(!f.files.contains(&plan.old.join("22nd Dynamic.exe")));
    }

    #[test]
    fn rolls_back_when_the_new_exe_fails() {
        let (mut f, plan) = Fake::with_install();
        f.broken.insert(plan.install.clone());
        // The old exe lives at the install path again after the rollback, so
        // only the first launch (the new one) is broken.
        struct Once(Fake, bool);
        impl Ops for Once {
            fn wait_exit(&mut self, pid: u32) -> bool {
                self.0.wait_exit(pid)
            }
            fn exists(&mut self, p: &Path) -> bool {
                self.0.exists(p)
            }
            fn rename(&mut self, a: &Path, b: &Path) -> bool {
                self.0.rename(a, b)
            }
            fn launch(&mut self, exe: &Path) -> bool {
                let r = self.0.launch(exe);
                if !self.1 {
                    self.1 = true;
                    self.0.broken.clear();
                }
                r
            }
            fn remove_file(&mut self, p: &Path) -> bool {
                self.0.remove_file(p)
            }
            fn remove_dir(&mut self, p: &Path) -> bool {
                self.0.remove_dir(p)
            }
            fn pause(&mut self, ms: u64) {
                self.0.pause(ms)
            }
            fn log(&mut self, l: &str) {
                self.0.log(l)
            }
        }
        let mut o = Once(f, false);
        assert_eq!(apply(&plan, &mut o), ApplyOutcome::RolledBack);
        let f = o.0;
        assert!(!f.files.contains(&plan.install.join("NEW.dll")), "the old folder is back");
        assert!(f.files.contains(&plan.staged.join("NEW.dll")), "the new one is staged again");
        assert!(!f.dirs.contains(&plan.old));
        assert_eq!(f.launched, [plan.exe(), plan.exe()]);
    }

    #[test]
    fn refuses_a_taken_old_name_without_moving_anything() {
        let (mut f, plan) = Fake::with_install();
        f.dirs.insert(plan.old.clone());
        f.files.insert(plan.old.join("precious"));
        assert_eq!(apply(&plan, &mut f), ApplyOutcome::Aborted("the .old name is taken"));
        assert!(f.files.contains(&plan.old.join("precious")));
        assert!(f.files.contains(&plan.install.join("LICENSE")));
        assert_eq!(f.launched, [plan.exe()]);
    }

    #[test]
    fn waits_for_the_app_and_aborts_if_it_stays() {
        let (mut f, plan) = Fake::with_install();
        f.running = true;
        assert_eq!(apply(&plan, &mut f), ApplyOutcome::Aborted("still running"));
        assert!(f.launched.is_empty());
        assert!(f.dirs.contains(&plan.install) && f.dirs.contains(&plan.staged));
    }

    #[test]
    fn a_busy_install_folder_is_left_alone() {
        let (mut f, plan) = Fake::with_install();
        f.stuck.insert(plan.install.clone());
        assert_eq!(apply(&plan, &mut f), ApplyOutcome::Aborted("could not move the install folder aside"));
        assert!(f.dirs.contains(&plan.install));
        assert_eq!(f.launched, [plan.exe()]);
    }

    #[test]
    fn a_stuck_staged_folder_restores_the_old_one() {
        let (mut f, plan) = Fake::with_install();
        f.stuck.insert(plan.staged.clone());
        assert_eq!(apply(&plan, &mut f), ApplyOutcome::RolledBack);
        assert!(f.files.contains(&plan.install.join("LICENSE")));
        assert!(!f.dirs.contains(&plan.old));
    }

    #[test]
    fn missing_staged_exe_aborts() {
        let (mut f, plan) = Fake::with_install();
        f.files.remove(&plan.staged.join(EXE_NAME));
        assert_eq!(apply(&plan, &mut f), ApplyOutcome::Aborted("the staged folder has no exe"));
    }

    /// The same swap on real folders with `std::fs` (this Mac's rename
    /// refuses to replace a non-empty folder, like `MoveFileExW` without
    /// `MOVEFILE_REPLACE_EXISTING`).
    #[test]
    fn swaps_real_folders() {
        struct Real(Vec<PathBuf>);
        impl Ops for Real {
            fn wait_exit(&mut self, _: u32) -> bool {
                true
            }
            fn exists(&mut self, p: &Path) -> bool {
                p.symlink_metadata().is_ok()
            }
            fn rename(&mut self, a: &Path, b: &Path) -> bool {
                b.symlink_metadata().is_err() && std::fs::rename(a, b).is_ok()
            }
            fn launch(&mut self, exe: &Path) -> bool {
                self.0.push(exe.to_path_buf());
                exe.is_file()
            }
            fn remove_file(&mut self, p: &Path) -> bool {
                std::fs::remove_file(p).is_ok()
            }
            fn remove_dir(&mut self, p: &Path) -> bool {
                std::fs::remove_dir(p).is_ok()
            }
            fn pause(&mut self, _: u64) {}
            fn log(&mut self, _: &str) {}
        }
        let root = crate::archive::tests::scratch("swap");
        let install = root.join("22nd Dynamic");
        let staged = staged_dir(&install, 3).unwrap();
        std::fs::create_dir_all(&install).unwrap();
        std::fs::create_dir_all(&staged).unwrap();
        std::fs::write(install.join(EXE_NAME), b"old").unwrap();
        std::fs::write(staged.join(EXE_NAME), b"new").unwrap();
        let plan = parse_apply_args(&apply_args(&staged, &install, 3).unwrap()).unwrap();
        let mut ops = Real(Vec::new());
        assert_eq!(apply(&plan, &mut ops), ApplyOutcome::Updated { cleaned: true });
        assert_eq!(std::fs::read(install.join(EXE_NAME)).unwrap(), b"new");
        assert!(!plan.old.exists() && !staged.exists());
    }
}
