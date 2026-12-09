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
//! notifications off, quitting, or starting again after a crash with the option off puts every
//! recorded value back, unless the user changed it in the meantime (then it is theirs).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteKeyValueW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    REG_DWORD, RRF_RT_REG_DWORD,
};

pub(crate) const SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
const BANNER: PCWSTR = w!("ShowBanner");
const STATE_FILE: &str = "hidden-banners.txt";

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
}

impl BannerHider {
    pub fn load(root: &str, file: Option<PathBuf>) -> Self {
        let ledger = file.as_deref().and_then(|f| std::fs::read_to_string(f).ok()).map_or_else(Ledger::default, |t| Ledger::parse(&t));
        Self { root: root.to_string(), file, ledger, checked: HashSet::new() }
    }

    #[cfg(test)]
    pub fn has_hidden(&self) -> bool {
        !self.ledger.is_empty()
    }

    /// Turns `app`'s banner off (once per app until the next restore).
    pub fn hide(&mut self, app: &str) {
        if !self.checked.insert(app.to_ascii_lowercase()) {
            return;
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
                } else {
                    self.ledger.remove(app);
                }
            }
            Hide::Rewrite => {
                let _ = write(&key, BANNER, 0);
            }
        }
    }

    /// Every recorded banner back as it was; the state file ends empty (removed).
    pub fn restore_all(&mut self) {
        self.checked.clear();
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
        for app in [absent, one, off, nested, missing] {
            h.hide(app);
        }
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
        assert!(again.has_hidden());
        again.restore_all();
        assert_eq!(read(&k_absent, BANNER), None);
        assert_eq!(read(&k_one, BANNER), Some(1));
        assert_eq!(read(&k_nested, BANNER), None);
        assert_eq!(read(&k_off, BANNER), Some(0), "left as the user set it");
        assert!(!file.exists(), "an empty ledger leaves no file");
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
