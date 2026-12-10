//! Windows' own notification banners off for the apps whose toasts the island shows, so a
//! notification pops up once, in the island (opt-in: `notifications.hide_system_banner`).
//!
//! Per app, Windows keeps `ShowBanner` under `Notifications\Settings\<AUMID>` (the "Show
//! notification banners" switch in Settings). With it at 0 the toast still reaches the
//! notification centre, which is where the island reads it. Only apps Windows already has a
//! key for are touched, and only when their banner is on: one the user switched off is theirs.
//!
//! Every change is first recorded with the value it replaced (none, or a number) in
//! `hidden-banners.txt` in the app's data folder, then written. Turning the option off, turning
//! notifications off, quitting, or starting again after any unclean end puts every recorded
//! value back, unless the user changed it in the meantime (then it is theirs). Nothing is
//! written without a guard process (this exe with `--banner-guard <pid>`, see
//! [`banner_guard`]), which waits for the app to end in any way (crash, Task Manager, log off)
//! and restores from the same file; restoring is idempotent, so the guard and a clean quit
//! never fight.
//!
//! Windows only creates an app's key (and shows its banner) with that app's first toast, and
//! the island only learns the app from the Action Center after that banner is up. So:
//! - apps the island hid before are remembered in `banner-apps.txt` and hidden again as soon
//!   as hiding starts, before their next toast;
//! - for an app met for the first time, whose banner Windows has just shown,
//!   [`BannerHider::hide`] says so and the island skips its own banner for that toast (one
//!   pop-up, not two); from the next toast on, only the island shows it.

use std::collections::HashSet;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteKeyValueW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    REG_DWORD, RRF_RT_REG_DWORD,
};

pub(crate) const SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
const BANNER: PCWSTR = w!("ShowBanner");
const STATE_FILE: &str = "hidden-banners.txt";
const KNOWN_FILE: &str = "banner-apps.txt";
/// Apps remembered for hiding ahead of their toast (the oldest are dropped).
const KNOWN_MAX: usize = 256;
/// The command-line flag the host app must answer with [`banner_guard`].
pub const GUARD_FLAG: &str = "--banner-guard";

/// The `ShowBanner` value an app had before the island turned its banner off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Prev {
    /// No value: Windows' default (banner on).
    Absent,
    Value(u32),
}

/// What to do for one app when hiding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hide {
    Skip,
    /// Record this previous value (and save) first, then write 0.
    Record(Prev),
    /// Already recorded; the banner came back on, so write 0 again.
    Rewrite,
}

/// What to do for one recorded app when restoring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Restore {
    DeleteValue,
    Write(u32),
    /// The value is no longer the 0 the island wrote: the user (or Windows) changed it.
    Leave,
}

/// The apps whose banner the island turned off, with what each had before. Pure.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Ledger {
    apps: Vec<(String, Prev)>,
}

impl Ledger {
    /// One app per line: the previous value (`-` for none) and the app id, tab-separated.
    /// Malformed lines are dropped.
    pub fn parse(text: &str) -> Self {
        let mut l = Ledger::default();
        for line in text.lines() {
            let Some((prev, app)) = line.split_once('\t') else { continue };
            let prev = match prev {
                "-" => Prev::Absent,
                n => match n.parse() {
                    Ok(v) => Prev::Value(v),
                    Err(_) => continue,
                },
            };
            if plain(app) && l.get(app).is_none() {
                l.apps.push((app.to_string(), prev));
            }
        }
        l
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for (app, prev) in &self.apps {
            match prev {
                Prev::Absent => out.push('-'),
                Prev::Value(v) => out.push_str(&v.to_string()),
            }
            out.push('\t');
            out.push_str(app);
            out.push('\n');
        }
        out
    }

    /// Registry key names ignore case.
    pub fn get(&self, app: &str) -> Option<Prev> {
        self.apps.iter().find(|(a, _)| a.eq_ignore_ascii_case(app)).map(|(_, p)| *p)
    }

    pub fn insert(&mut self, app: &str, prev: Prev) {
        if self.get(app).is_none() {
            self.apps.push((app.to_string(), prev));
        }
    }

    pub fn remove(&mut self, app: &str) {
        self.apps.retain(|(a, _)| !a.eq_ignore_ascii_case(app));
    }

    pub fn is_empty(&self) -> bool {
        self.apps.is_empty()
    }

    pub fn entries(&self) -> Vec<(String, Prev)> {
        self.apps.clone()
    }

    /// Hiding `app`'s banner, given whether its key exists and its `ShowBanner` now.
    pub fn plan_hide(&self, app: &str, key_exists: bool, current: Option<u32>) -> Hide {
        if !plain(app) || !key_exists || current == Some(0) {
            return Hide::Skip;
        }
        if self.get(app).is_some() {
            Hide::Rewrite
        } else {
            Hide::Record(current.map_or(Prev::Absent, Prev::Value))
        }
    }
}

/// Restoring a recorded app whose `ShowBanner` is now `current`.
pub(crate) fn plan_restore(prev: Prev, current: Option<u32>) -> Restore {
    match (current, prev) {
        (Some(0), Prev::Absent) => Restore::DeleteValue,
        (Some(0), Prev::Value(v)) => Restore::Write(v),
        _ => Restore::Leave,
    }
}

/// An app id that names a key below Settings. A desktop app's id such as
/// `{GUID}\App\app.exe` is a path of nested keys; `/` is an ordinary character in a key name.
pub(crate) fn plain(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 512
        && !id.starts_with('\\')
        && !id.ends_with('\\')
        && !id.contains(r"\\")
        && id.chars().all(|c| !c.is_control())
}

/// Apps the island hid before, one id per line, oldest first. Pure.
pub(crate) fn parse_known(text: &str) -> Vec<String> {
    let mut apps: Vec<String> = Vec::new();
    for app in text.lines() {
        if plain(app) && !apps.iter().any(|a| a.eq_ignore_ascii_case(app)) {
            apps.push(app.to_string());
        }
    }
    let extra = apps.len().saturating_sub(KNOWN_MAX);
    apps.drain(..extra);
    apps
}

/// Adds `app` (once, case-insensitively) at the end, dropping the oldest past [`KNOWN_MAX`].
/// True when the list changed. Pure.
pub(crate) fn remember(known: &mut Vec<String>, app: &str) -> bool {
    if !plain(app) || known.iter().any(|a| a.eq_ignore_ascii_case(app)) {
        return false;
    }
    known.push(app.to_string());
    let extra = known.len().saturating_sub(KNOWN_MAX);
    known.drain(..extra);
    true
}

/// Whether Windows showed its own banner for the toast that brought `app` to the island:
/// the app's banner was on (or the app had no key yet) when it was first looked at. Pure.
pub(crate) fn system_banner_was_on(key_exists: bool, current: Option<u32>) -> bool {
    !key_exists || current != Some(0)
}

/// The state file in the app's data folder.
pub(crate) fn default_state_file() -> Option<PathBuf> {
    Some(dyn_core::paths::data_dir()?.join(STATE_FILE))
}

/// Applies [`Ledger`] decisions to the registry below `root` (Settings, or a test key).
pub(crate) struct BannerHider {
    root: String,
    file: Option<PathBuf>,
    ledger: Ledger,
    /// Apps looked at since the last restore: each is read from the registry once.
    checked: HashSet<String>,
    /// Apps hidden before (`banner-apps.txt` beside the state file), hidden again up front.
    known: Vec<String>,
    known_done: bool,
}

impl BannerHider {
    pub fn load(root: &str, file: Option<PathBuf>) -> Self {
        let ledger = file.as_deref().and_then(|f| std::fs::read_to_string(f).ok()).map_or_else(Ledger::default, |t| Ledger::parse(&t));
        let mut known = known_file(file.as_deref()).and_then(|f| std::fs::read_to_string(f).ok()).map_or_else(Vec::new, |t| parse_known(&t));
        // A ledger left by a run that did not end cleanly names apps hidden before, too.
        for (app, _) in ledger.entries() {
            remember(&mut known, &app);
        }
        Self { root: root.to_string(), file, ledger, checked: HashSet::new(), known, known_done: false }
    }

    /// True when a previous run left banners hidden (it did not end cleanly).
    pub fn left_hidden(&self) -> bool {
        !self.ledger.is_empty()
    }

    /// Hides every app hidden in an earlier run, ahead of its toast (once until the next restore).
    pub fn hide_known(&mut self) {
        if std::mem::replace(&mut self.known_done, true) {
            return;
        }
        for app in self.known.clone() {
            self.hide(&app);
        }
    }

    #[cfg(test)]
    pub fn has_hidden(&self) -> bool {
        !self.ledger.is_empty()
    }

    /// Turns `app`'s banner off (once per app until the next restore). True when this is the
    /// first look at `app` and Windows' own banner was on: the toast that brought it here
    /// has already popped up as Windows' banner.
    pub fn hide(&mut self, app: &str) -> bool {
        if !self.checked.insert(app.to_ascii_lowercase()) {
            return false;
        }
        let key = self.key(app);
        let exists = key_exists(&key);
        let current = if exists { read(&key, BANNER) } else { None };
        match self.ledger.plan_hide(app, exists, current) {
            Hide::Skip => {}
            Hide::Record(prev) => {
                self.ledger.insert(app, prev);
                // Nothing is written that could not be put back after a crash.
                if self.save() {
                    let _ = write(&key, BANNER, 0);
                    if remember(&mut self.known, app) {
                        self.save_known();
                    }
                } else {
                    self.ledger.remove(app);
                }
            }
            Hide::Rewrite => {
                let _ = write(&key, BANNER, 0);
            }
        }
        system_banner_was_on(exists, current)
    }

    /// Every recorded banner back as it was; the state file ends empty (removed).
    pub fn restore_all(&mut self) {
        self.checked.clear();
        self.known_done = false;
        if self.ledger.is_empty() {
            return;
        }
        for (app, prev) in self.ledger.entries() {
            let key = self.key(&app);
            let ok = match plan_restore(prev, read(&key, BANNER)) {
                Restore::DeleteValue => delete(&key, BANNER),
                Restore::Write(v) => write(&key, BANNER, v).is_ok(),
                Restore::Leave => true,
            };
            if ok {
                self.ledger.remove(&app);
            }
        }
        self.save();
    }

    fn key(&self, app: &str) -> HSTRING {
        HSTRING::from(format!(r"{}\{app}", self.root))
    }

    /// Writes the ledger (removes the file when empty). False when it could not be saved.
    fn save(&self) -> bool {
        let Some(file) = &self.file else { return true };
        if self.ledger.is_empty() {
            return std::fs::remove_file(file).is_ok() || !file.exists();
        }
        save_atomic(file, &self.ledger.to_text()).is_ok()
    }

    fn save_known(&self) {
        if let Some(f) = known_file(self.file.as_deref()) {
            let mut text = self.known.join("\n");
            text.push('\n');
            let _ = save_atomic(&f, &text);
        }
    }
}

/// `banner-apps.txt` beside the state file.
fn known_file(state: Option<&Path>) -> Option<PathBuf> {
    Some(state?.with_file_name(KNOWN_FILE))
}

fn save_atomic(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, file)
}

/// Puts back every banner a previous run turned off (a crash, or for an uninstaller /
/// `--restore-banners`). Safe to call any time; does nothing when nothing is recorded.
pub fn restore_system_banners() {
    BannerHider::load(SETTINGS, default_state_file()).restore_all();
}

/// The guard process (the host's `main` on `--banner-guard <pid>`, before anything else):
/// waits for that process to end, however it ends, then puts every recorded banner back. A pid
/// it cannot open restores at once. Returns the exit code.
pub fn banner_guard(pid: &str) -> i32 {
    if let Ok(pid) = pid.parse::<u32>() {
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                WaitForSingleObject(process, INFINITE);
                let _ = CloseHandle(process);
            }
        }
    }
    restore_system_banners();
    0
}

/// A guard that ends sooner than this after its start could not wait for the app (a pid it
/// could not open): it is not respawned until the option is toggled.
const GUARD_MIN_LIFE: Duration = Duration::from_secs(1);
/// Guards started per option toggle (the first one included).
const GUARD_MAX_SPAWNS: u32 = 3;

/// What [`Guard::ensure`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Guarded {
    /// The guard keeps running: hiding may go on.
    Up,
    /// A guard was just started. An earlier guard that ended has already restored the banners
    /// behind the ledger's back, so the caller restores (idempotent) before hiding again.
    Fresh,
    /// No guard: nothing may be hidden.
    Down,
}

/// After the last guard ended (`lived`, `None` = none started yet), start another one? Pure.
pub(crate) fn may_spawn_guard(lived: Option<Duration>, spawns: u32) -> bool {
    lived.is_none_or(|l| l >= GUARD_MIN_LIFE) && spawns < GUARD_MAX_SPAWNS
}

/// The guard of this process, started on demand before the first banner is hidden.
#[derive(Default)]
pub(crate) struct Guard {
    child: Option<(Child, Instant)>,
    spawns: u32,
    given_up: bool,
}

impl Guard {
    /// A running guard, started now if needed and allowed. Without one nothing may be hidden.
    pub fn ensure(&mut self) -> Guarded {
        if self.given_up {
            return Guarded::Down;
        }
        let lived = match self.child.as_mut() {
            Some((c, at)) => {
                if matches!(c.try_wait(), Ok(None)) {
                    return Guarded::Up;
                }
                Some(at.elapsed())
            }
            None => None,
        };
        self.child = None;
        if !may_spawn_guard(lived, self.spawns) {
            eprintln!("banners: the guard keeps ending, Windows' banners stay until the option is toggled");
            self.given_up = true;
            return Guarded::Down;
        }
        self.spawns += 1;
        match spawn_guard() {
            Ok(c) => {
                self.child = Some((c, Instant::now()));
                Guarded::Fresh
            }
            Err(e) => {
                eprintln!("banners: guard failed, Windows' banners stay: {e}");
                Guarded::Down
            }
        }
    }

    /// Stops the guard (after a restore: nothing is left for it to do).
    pub fn stop(&mut self) {
        if let Some((mut c, _)) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// The option was toggled: stop, and allow new guards again.
    pub fn reset(&mut self) {
        self.stop();
        self.spawns = 0;
        self.given_up = false;
    }
}

fn spawn_guard() -> std::io::Result<Child> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new(std::env::current_exe()?)
        .arg(GUARD_FLAG)
        .arg(std::process::id().to_string())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
}

fn key_exists(key: &HSTRING) -> bool {
    let mut h = HKEY::default();
    let ok = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, key, Some(0), KEY_READ, &mut h) } == ERROR_SUCCESS;
    if ok {
        unsafe {
            let _ = RegCloseKey(h);
        }
    }
    ok
}

fn read(key: &HSTRING, name: PCWSTR) -> Option<u32> {
    let (mut value, mut size) = (0u32, 4u32);
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    } == ERROR_SUCCESS;
    ok.then_some(value)
}

fn write(key: &HSTRING, name: PCWSTR, value: u32) -> Result<(), String> {
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_DWORD.0, Some(&value as *const u32 as *const _), 4) }
        .ok()
        .map_err(|e| e.to_string())
}

/// True when the value is gone (also when it was never there).
fn delete(key: &HSTRING, name: PCWSTR) -> bool {
    let r = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name) };
    r == ERROR_SUCCESS || read(key, name).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_ids_stay_below_settings() {
        assert!(plain("Microsoft.ScreenSketch_8wekyb3d8bbwe!App"));
        assert!(plain(r"{6D809377-6AF0-444B-8957-A3773F02200E}\App\app.exe"));
        assert!(plain("C:/ProgramData/ASUS/AsusSurvey/AsusSurvey.exe"));
        assert!(!plain("") && !plain(r"\Root") && !plain(r"a\\b") && !plain(r"a\") && !plain("a\nb"));
    }

    #[test]
    fn hide_plan_touches_only_existing_keys_with_the_banner_on() {
        let l = Ledger::default();
        assert_eq!(l.plan_hide("App", false, None), Hide::Skip, "no key: Windows never showed it");
        assert_eq!(l.plan_hide("App", true, Some(0)), Hide::Skip, "the user's own choice");
        assert_eq!(l.plan_hide("App", true, None), Hide::Record(Prev::Absent));
        assert_eq!(l.plan_hide("App", true, Some(1)), Hide::Record(Prev::Value(1)));
        assert_eq!(l.plan_hide(r"\bad", true, None), Hide::Skip);
    }

    #[test]
    fn a_recorded_app_keeps_its_first_previous_value() {
        let mut l = Ledger::default();
        l.insert("App", Prev::Value(1));
        l.insert("app", Prev::Absent);
        assert_eq!(l.get("APP"), Some(Prev::Value(1)), "case-insensitive, first record wins");
        assert_eq!(l.plan_hide("App", true, Some(1)), Hide::Rewrite);
        assert_eq!(l.plan_hide("App", true, Some(0)), Hide::Skip);
    }

    #[test]
    fn restore_plan_puts_back_only_the_zero_it_wrote() {
        assert_eq!(plan_restore(Prev::Absent, Some(0)), Restore::DeleteValue);
        assert_eq!(plan_restore(Prev::Value(1), Some(0)), Restore::Write(1));
        assert_eq!(plan_restore(Prev::Value(1), Some(1)), Restore::Leave, "user turned it back on");
        assert_eq!(plan_restore(Prev::Absent, None), Restore::Leave, "value or app gone");
    }

    #[test]
    fn ledger_round_trips_and_drops_garbage() {
        let mut l = Ledger::default();
        l.insert("A.App!x", Prev::Absent);
        l.insert(r"{GUID}\App\app.exe", Prev::Value(1));
        let text = l.to_text();
        assert_eq!(Ledger::parse(&text), l);
        let messy = format!("{text}junk\nx\t\n7\t\\bad\nabc\tApp2\n-\tApp3\n");
        let p = Ledger::parse(&messy);
        assert_eq!(p.entries().len(), 3);
        assert_eq!(p.get("App3"), Some(Prev::Absent));
        l.remove("a.app!X");
        assert_eq!(l.entries().len(), 1);
    }

    #[test]
    fn known_apps_stay_unique_plain_and_capped() {
        let k = parse_known("A.App\na.app\n\\bad\n\nB.App\n");
        assert_eq!(k, vec!["A.App".to_string(), "B.App".to_string()]);
        let mut k = k;
        assert!(!remember(&mut k, "b.APP"), "case-insensitive");
        assert!(!remember(&mut k, r"\bad"));
        assert!(remember(&mut k, "C.App"));
        let mut many: Vec<String> = Vec::new();
        for i in 0..KNOWN_MAX + 5 {
            remember(&mut many, &format!("App{i}"));
        }
        assert_eq!(many.len(), KNOWN_MAX);
        assert_eq!(many[0], "App5", "the oldest go first");
        let text: String = (0..KNOWN_MAX + 3).map(|i| format!("X{i}\n")).collect();
        assert_eq!(parse_known(&text).len(), KNOWN_MAX);
    }

    #[test]
    fn a_guard_that_ends_at_once_or_too_often_is_not_respawned() {
        assert!(may_spawn_guard(None, 0), "the first one");
        assert!(may_spawn_guard(Some(Duration::from_secs(60)), 1), "killed after a while: once more");
        assert!(!may_spawn_guard(Some(Duration::from_millis(50)), 1), "ended at once: it cannot wait for us");
        assert!(!may_spawn_guard(Some(Duration::from_secs(60)), GUARD_MAX_SPAWNS), "capped");
        assert!(!may_spawn_guard(None, GUARD_MAX_SPAWNS), "spawn failures count too");
    }

    #[test]
    fn the_first_toast_popped_up_unless_the_banner_was_already_off() {
        assert!(system_banner_was_on(false, None), "no key: Windows' default banner");
        assert!(system_banner_was_on(true, None));
        assert!(system_banner_was_on(true, Some(1)));
        assert!(!system_banner_was_on(true, Some(0)), "off already: only the island shows it");
    }

    /// A registry key of the test's own, removed with it (also when an assert fails).
    struct TestRoot(String);

    impl TestRoot {
        fn new(name: &str) -> Self {
            TestRoot(format!(r"Software\22nd-dynamic-test-{}-{name}", std::process::id()))
        }

        fn settings(&self) -> String {
            format!(r"{}\Settings", self.0)
        }

        fn key(&self, app: &str) -> HSTRING {
            HSTRING::from(format!(r"{}\{app}", self.settings()))
        }
    }

    impl Drop for TestRoot {
        fn drop(&mut self) {
            unsafe {
                let _ = windows::Win32::System::Registry::RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(self.0.as_str()));
            }
        }
    }

    /// Hides and restores made-up apps below a key of the test's own, through the state file
    /// (as after a crash: a fresh hider restores what the first one recorded).
    #[test]
    fn hides_and_restores_banners_through_the_state_file() {
        let root = TestRoot::new("banners");
        let dir = std::env::temp_dir().join(format!("22nd-banners-{}", std::process::id()));
        let file = dir.join(STATE_FILE);
        let _ = std::fs::remove_file(&file);
        let (absent, one, off, nested, missing) = ("T.Absent", "T.One", "T.UserOff", r"T.Nested\App\app.exe", "T.Missing");
        let [k_absent, k_one, k_off, k_nested] = [absent, one, off, nested].map(|a| root.key(a));
        for k in [&k_absent, &k_one, &k_off, &k_nested] {
            write(k, w!("Enabled"), 1).unwrap();
        }
        write(&k_one, BANNER, 1).unwrap();
        write(&k_off, BANNER, 0).unwrap();

        let mut h = BannerHider::load(&root.settings(), Some(file.clone()));
        assert!(!h.left_hidden());
        let shown: Vec<bool> = [absent, one, off, nested, missing].iter().map(|a| h.hide(a)).collect();
        assert_eq!(shown, [true, true, false, true, true], "Windows showed the first toast of each, except the user's off");
        assert!(!h.hide(one), "looked at once per run");
        for k in [&k_absent, &k_one, &k_nested] {
            assert_eq!(read(k, BANNER), Some(0));
        }
        assert!(!key_exists(&root.key(missing)), "a missing key is never created");
        let saved = Ledger::parse(&std::fs::read_to_string(&file).unwrap());
        assert_eq!(saved.entries().len(), 3, "{saved:?}");
        assert_eq!(saved.get(off), None, "the user's own off is not recorded");

        // A new run (after a crash) restores from the file alone.
        drop(h);
        let mut again = BannerHider::load(&root.settings(), Some(file.clone()));
        assert!(again.has_hidden() && again.left_hidden());
        again.restore_all();
        again.restore_all();
        assert_eq!(read(&k_absent, BANNER), None);
        assert_eq!(read(&k_one, BANNER), Some(1));
        assert_eq!(read(&k_nested, BANNER), None);
        assert_eq!(read(&k_off, BANNER), Some(0), "left as the user set it");
        assert!(!file.exists(), "an empty ledger leaves no file");

        // The next run hides the remembered apps before any toast of theirs.
        let mut next = BannerHider::load(&root.settings(), Some(file.clone()));
        next.hide_known();
        for k in [&k_absent, &k_one, &k_nested] {
            assert_eq!(read(k, BANNER), Some(0), "hidden ahead of the toast");
        }
        assert!(!next.hide(one), "its next toast shows in the island only");
        next.restore_all();
        assert_eq!(read(&k_one, BANNER), Some(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Live, against Windows' real Settings key, for a throwaway app id the tester created and
    /// toasted (`DYN_TEST_AUMID`, must start with `22ndDynamic.Test`): the Action Center pass
    /// lists it, its banner goes off and comes back, nothing else is touched.
    /// `cargo test -p dyn-win-notify -- --ignored --nocapture live_throwaway`
    #[test]
    #[ignore = "writes ShowBanner for the tester's throwaway app id"]
    fn live_throwaway_aumid_hides_and_restores() {
        let aumid = std::env::var("DYN_TEST_AUMID").expect("set DYN_TEST_AUMID");
        assert!(aumid.starts_with("22ndDynamic.Test"), "only a throwaway id");
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let access = std::sync::atomic::AtomicU8::new(0);
        let (tx, _rx) = std::sync::mpsc::channel::<()>();
        let mut toasts = crate::toast::Toasts::open(tx, || (), &access).expect("listener");
        assert!(toasts.allowed(), "notification access");
        let mut apps = Vec::new();
        toasts.poll(Some(&mut apps));
        println!("apps in the Action Center: {}", apps.len());
        assert!(apps.iter().any(|a| a == &aumid), "the throwaway toast is listed");

        let key = HSTRING::from(format!(r"{SETTINGS}\{aumid}"));
        let before = read(&key, BANNER);
        println!("key exists: {}, ShowBanner before: {before:?}", key_exists(&key));
        let file = std::env::temp_dir().join(format!("22nd-live-banners-{}.txt", std::process::id()));
        let mut h = BannerHider::load(SETTINGS, Some(file.clone()));
        h.hide(&aumid);
        let hidden = read(&key, BANNER);
        println!("ShowBanner while hidden: {hidden:?}; ledger: {:?}", std::fs::read_to_string(&file).ok());
        h.restore_all();
        let after = read(&key, BANNER);
        println!("ShowBanner after restore: {after:?}; ledger file left: {}", file.exists());
        assert_eq!(hidden, Some(0));
        assert_eq!(after, before);
        assert!(!file.exists());
    }

    /// A banner the user turned back on while hidden stays on after the restore.
    #[test]
    fn restore_leaves_a_value_the_user_changed() {
        let root = TestRoot::new("changed");
        let k = root.key("T.App");
        write(&k, w!("Enabled"), 1).unwrap();
        let mut h = BannerHider::load(&root.settings(), None);
        h.hide("T.App");
        assert_eq!(read(&k, BANNER), Some(0));
        write(&k, BANNER, 1).unwrap();
        h.restore_all();
        assert_eq!(read(&k, BANNER), Some(1));
        assert!(!h.has_hidden());
    }
}
