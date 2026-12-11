//! Settings export / import: a copy of `config.json` the user keeps, moves to
//! another machine or shares.
//!
//! * [`export_json`] writes the settings minus what only means something on
//!   this machine ([`MACHINE_ONLY`]: window and monitor positions, saved
//!   per-app volume levels, update and first-run memory), with a stamp naming
//!   the app version. The config holds no tokens or passwords.
//! * [`import`] reads such a file back leniently over the current settings
//!   (a bad value costs only that value, a missing one keeps the current
//!   value), keeps the machine-only values, and lists what changes.
//! * [`backup_path`]: where the app keeps the settings an import replaced.
//! * [`is_same_file`]: an export must not overwrite the live `config.json`.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::config::{lenient, migrate, Config, CONFIG_VERSION};

/// The stamp an export carries (`"22nd Dynamic 0.4.0"`); ignored on import.
pub const STAMP_KEY: &str = "exported_by";

/// Settings that describe this machine, not the user's taste: never exported,
/// and an import keeps the current values.
pub const MACHINE_ONLY: &[&[&str]] = &[
    &["welcome"],
    &["updates", "announced"],
    &["updates", "skipped"],
    &["position", "custom"],
    &["position", "monitor"],
    &["media", "app_levels"],
];

/// The file name an export suggests.
pub const EXPORT_FILE_NAME: &str = "22nd Dynamic settings.json";

/// Pretty JSON of `c` for a settings file: [`MACHINE_ONLY`] values removed,
/// stamped with the app version.
pub fn export_json(c: &Config) -> String {
    let mut v = serde_json::to_value(c).unwrap_or(Value::Null);
    for path in MACHINE_ONLY {
        remove_at(&mut v, path);
    }
    if let Value::Object(m) = &mut v {
        m.insert(STAMP_KEY.to_string(), Value::String(format!("22nd Dynamic {}", env!("CARGO_PKG_VERSION"))));
    }
    serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
}

/// Why a file cannot be imported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportError {
    /// Not JSON (or empty).
    NotJson,
    /// JSON, but nothing in it is a 22nd Dynamic setting.
    NotSettings,
}

/// One setting an import changes: its dotted path and both values, shortened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    pub from: String,
    pub to: String,
}

impl Change {
    /// "glass.dim: 0.3 → 0.5".
    pub fn line(&self) -> String {
        format!("{}: {} \u{2192} {}", self.path, self.from, self.to)
    }
}

/// What importing a file would do.
#[derive(Clone, Debug, PartialEq)]
pub struct Import {
    /// The settings after the import (clamped).
    pub config: Config,
    /// What differs from the current settings, in file order.
    pub changes: Vec<Change>,
}

/// Read a settings file over `current`. Values the file lacks or gets wrong
/// keep their current value; [`MACHINE_ONLY`] values always do.
pub fn import(current: &Config, text: &str) -> Result<Import, ImportError> {
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{FEFF}')).map_err(|_| ImportError::NotJson)?;
    let Value::Object(mut input) = value else { return Err(ImportError::NotSettings) };
    let base = serde_json::to_value(current).unwrap_or(Value::Null);
    let known = |k: &str| k != "version" && base.get(k).is_some();
    if !input.keys().any(|k| known(k)) {
        return Err(ImportError::NotSettings);
    }
    input.remove(STAMP_KEY);
    let from_version = input.get("version").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).unwrap_or(CONFIG_VERSION);
    let mut input = Value::Object(input);
    for path in MACHINE_ONLY {
        remove_at(&mut input, path);
    }
    let mut config: Config = lenient(current, &input);
    migrate(&mut config, from_version);
    config.clamp();
    let after = serde_json::to_value(&config).unwrap_or(Value::Null);
    let mut changes = Vec::new();
    diff(&base, &after, &mut Vec::new(), &mut changes);
    Ok(Import { config, changes })
}

/// The previous settings an import replaced: `config.before-import.json` next to `config`.
pub fn backup_path(config: &Path) -> PathBuf {
    config.with_file_name("config.before-import.json")
}

/// Whether `dest` names the file `config` (through `..`, a link, or another
/// letter case where the file system ignores case), so an export there would
/// overwrite the live settings. Files that do not exist yet are compared by
/// their folder and name.
pub fn is_same_file(dest: &Path, config: &Path) -> bool {
    match (resolve(dest), resolve(config)) {
        (Some(a), Some(b)) => fold(&a) == fold(&b),
        _ => false,
    }
}

/// The real path of `p`, or of its folder plus its name when `p` does not exist.
fn resolve(p: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(p).ok().or_else(|| {
        let name = p.file_name()?;
        let parent = p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        Some(std::fs::canonicalize(parent).ok()?.join(name))
    })
}

/// A path for comparison: Windows and macOS file systems ignore letter case.
fn fold(p: &Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(any(windows, target_os = "macos")) {
        s.to_lowercase()
    } else {
        s.into_owned()
    }
}

/// The first `limit` changes, one per line, then `more` (with `{n}` = how
/// many were left out) when there are more.
pub fn summary(changes: &[Change], limit: usize, more: &str) -> String {
    let mut lines: Vec<String> = changes.iter().take(limit).map(Change::line).collect();
    if changes.len() > limit {
        lines.push(more.replace("{n}", &(changes.len() - limit).to_string()));
    }
    lines.join("\n")
}

fn remove_at(v: &mut Value, path: &[&str]) {
    let Some((last, parents)) = path.split_last() else { return };
    let mut cur = v;
    for k in parents {
        match cur.get_mut(*k) {
            Some(next) => cur = next,
            None => return,
        }
    }
    if let Value::Object(m) = cur {
        m.remove(*last);
    }
}

/// Leaf-by-leaf differences (objects recurse; anything else compares whole).
fn diff(a: &Value, b: &Value, path: &mut Vec<String>, out: &mut Vec<Change>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let empty = Value::Object(Map::new());
            for (k, bv) in y {
                path.push(k.clone());
                let av = x.get(k).unwrap_or(&Value::Null);
                if av.is_object() || bv.is_object() {
                    diff(if av.is_object() { av } else { &empty }, bv, path, out);
                } else if av != bv {
                    out.push(Change { path: path.join("."), from: show(av), to: show(bv) });
                }
                path.pop();
            }
        }
        _ if a != b => out.push(Change { path: path.join("."), from: show(a), to: show(b) }),
        _ => {}
    }
}

/// A value as a short line: text without quotes, numbers as written, long values cut.
fn show(v: &Value) -> String {
    const MAX: usize = 32;
    let s = match v {
        Value::String(s) if s.is_empty() => "\u{2014}".to_string(),
        Value::String(s) => s.clone(),
        Value::Null => "\u{2014}".to_string(),
        other => other.to_string(),
    };
    if s.chars().count() > MAX {
        format!("{}\u{2026}", s.chars().take(MAX - 1).collect::<String>())
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Accent, Language, MultiActivity};

    fn custom() -> Config {
        let mut c = Config::default();
        c.glass.dim = 0.3;
        c.accent = Accent::Green;
        c.island.multi_activity = MultiActivity::Bubble;
        c.system.language = Language::Vi;
        c.weather.city = "Hanoi".into();
        c.lyrics.per_track_offsets.insert("m83 — midnight city".into(), 0.4);
        // Machine-only state.
        c.position.custom = Some([10.0, 20.0]);
        c.position.monitor = Some([1920, 1080]);
        c.updates.skipped = "0.9.0".into();
        c.welcome.onboarded = true;
        c
    }

    #[test]
    fn an_old_import_never_turns_launch_at_login_back_on() {
        let mut current = Config::default();
        current.system.launch_at_login = false;
        let got = import(&current, r#"{"version":2,"accent":"red"}"#).unwrap();
        assert!(!got.config.system.launch_at_login);
    }

    #[test]
    fn an_export_leaves_out_this_machines_state_and_is_stamped() {
        let text = export_json(&custom());
        let v: Value = serde_json::from_str(&text).unwrap();
        assert!(v.get("welcome").is_none());
        assert!(v["position"].get("custom").is_none());
        assert!(v["position"].get("monitor").is_none());
        assert!(v["updates"].get("skipped").is_none());
        assert!(v["updates"].get("announced").is_none());
        assert!(v["media"].get("app_levels").is_none());
        assert_eq!(v[STAMP_KEY], format!("22nd Dynamic {}", env!("CARGO_PKG_VERSION")));
        // The user's settings are all there.
        assert_eq!(v["glass"]["dim"], 0.3);
        assert_eq!(v["island"]["multi_activity"], "bubble");
        assert_eq!(v["weather"]["city"], "Hanoi");
        assert!(text.ends_with('\n'));
    }

    #[test]
    fn export_then_import_on_another_machine_brings_the_settings_and_keeps_its_state() {
        let text = export_json(&custom());
        let mut other = Config::default();
        other.position.monitor = Some([2560, 1440]);
        other.welcome.onboarded = false;
        other.updates.announced = "1.0.0".into();
        let got = import(&other, &text).unwrap();
        let c = &got.config;
        assert_eq!(c.glass.dim, 0.3);
        assert_eq!(c.accent, Accent::Green);
        assert_eq!(c.island.multi_activity, MultiActivity::Bubble);
        assert_eq!(c.system.language, Language::Vi);
        assert_eq!(c.lyrics.per_track_offsets.get("m83 — midnight city"), Some(&0.4));
        // This machine's state stays.
        assert_eq!(c.position.monitor, Some([2560, 1440]));
        assert_eq!(c.position.custom, None);
        assert!(!c.welcome.onboarded);
        assert_eq!(c.updates.announced, "1.0.0");
        let paths: Vec<&str> = got.changes.iter().map(|c| c.path.as_str()).collect();
        assert!(paths.contains(&"glass.dim"));
        assert!(paths.contains(&"island.multi_activity"));
        assert!(paths.iter().all(|p| !p.starts_with("welcome") && !p.starts_with("position.monitor")), "{paths:?}");
    }

    #[test]
    fn importing_the_same_settings_changes_nothing() {
        let c = custom();
        let got = import(&c, &export_json(&c)).unwrap();
        assert_eq!(got.config, c);
        assert!(got.changes.is_empty(), "{:?}", got.changes);
    }

    #[test]
    fn changes_read_old_and_new_values() {
        let got = import(&Config::default(), r#"{"glass": {"dim": 0.3}, "island": {"multi_activity": "bubble"}}"#).unwrap();
        let lines: Vec<String> = got.changes.iter().map(Change::line).collect();
        assert!(lines.contains(&format!("glass.dim: {} \u{2192} 0.3", Config::default().glass.dim)), "{lines:?}");
        assert!(lines.contains(&"island.multi_activity: pair \u{2192} bubble".to_string()), "{lines:?}");
        assert_eq!(got.changes.len(), 2);
    }

    #[test]
    fn a_partial_file_keeps_everything_it_does_not_mention() {
        let current = custom();
        let got = import(&current, r#"{"accent": "red"}"#).unwrap();
        assert_eq!(got.config.accent, Accent::Red);
        assert_eq!(got.config.glass.dim, 0.3);
        assert_eq!(got.config.weather.city, "Hanoi");
        assert_eq!(got.changes.len(), 1);
    }

    #[test]
    fn bad_values_cost_only_themselves_and_are_clamped() {
        let current = Config::default();
        let got = import(&current, r#"{"glass": {"dim": "very", "rim_light": false}, "island": {"scale": 9.0}}"#).unwrap();
        assert_eq!(got.config.glass.dim, current.glass.dim);
        assert!(!got.config.glass.rim_light);
        assert_eq!(got.config.island.scale, Config::SCALE_RANGE.1);
    }

    #[test]
    fn files_that_are_not_settings_are_refused() {
        let c = Config::default();
        assert_eq!(import(&c, "").unwrap_err(), ImportError::NotJson);
        assert_eq!(import(&c, "not json").unwrap_err(), ImportError::NotJson);
        assert_eq!(import(&c, "[1, 2]").unwrap_err(), ImportError::NotSettings);
        assert_eq!(import(&c, r#"{"name": "package", "version": 3}"#).unwrap_err(), ImportError::NotSettings);
        assert_eq!(import(&c, r#"{"exported_by": "22nd Dynamic"}"#).unwrap_err(), ImportError::NotSettings);
        // A byte-order mark (Notepad) is fine.
        assert!(import(&c, "\u{FEFF}{\"accent\": \"red\"}").is_ok());
    }

    #[test]
    fn the_backup_sits_next_to_the_config() {
        let p = Path::new("/data/22nd Dynamic/config.json");
        assert_eq!(backup_path(p), Path::new("/data/22nd Dynamic/config.before-import.json"));
    }

    #[test]
    fn the_summary_lists_a_few_then_counts_the_rest() {
        let ch = |p: &str| Change { path: p.into(), from: "a".into(), to: "b".into() };
        let all = vec![ch("x"), ch("y"), ch("z")];
        assert_eq!(summary(&all, 5, "+{n}"), "x: a \u{2192} b\ny: a \u{2192} b\nz: a \u{2192} b");
        assert_eq!(summary(&all, 2, "…and {n} more"), "x: a \u{2192} b\ny: a \u{2192} b\n…and 1 more");
    }

    /// A fresh directory under the system temp dir, removed by the caller.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("22nd-dynamic-portable-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        dir
    }

    #[test]
    fn an_export_may_not_land_on_the_live_config() {
        let dir = scratch("same");
        let config = dir.join("config.json");
        std::fs::write(&config, "{}").unwrap();
        assert!(is_same_file(&config, &config));
        // Another spelling of the same path.
        assert!(is_same_file(&dir.join("sub").join("..").join("config.json"), &config));
        assert!(is_same_file(&dir.join(".").join("config.json"), &config));
        // Other files are fine, existing or not.
        assert!(!is_same_file(&dir.join("sub").join("config.json"), &config));
        assert!(!is_same_file(&dir.join(EXPORT_FILE_NAME), &config));
        // A config not written yet is still the config.
        let unborn = dir.join("sub").join("config.json");
        assert!(is_same_file(&dir.join("sub").join(".").join("config.json"), &unborn));
        // A folder that does not exist: not the config.
        assert!(!is_same_file(&dir.join("nope").join("config.json"), &config));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn a_case_variant_of_the_config_is_the_config() {
        let dir = scratch("case");
        let config = dir.join("config.json");
        std::fs::write(&config, "{}").unwrap();
        assert!(is_same_file(&dir.join("CONFIG.JSON"), &config));
        let upper = PathBuf::from(dir.to_string_lossy().to_uppercase()).join("Config.Json");
        assert!(is_same_file(&upper, &config));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_link_to_the_config_is_the_config() {
        let dir = scratch("link");
        let config = dir.join("config.json");
        std::fs::write(&config, "{}").unwrap();
        let link = dir.join("sub").join("link.json");
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&config, &link).is_ok();
        // Symbolic links need Developer Mode or admin on Windows.
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&config, &link).is_ok();
        if made {
            assert!(is_same_file(&link, &config));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_import_confirmed_late_keeps_what_changed_meanwhile() {
        let text = r#"{"glass": {"dim": 0.5}, "position": {"custom": [1.0, 2.0]}}"#;
        let before = Config::default();
        let shown = import(&before, text).unwrap().changes;
        // While the question was open the island was dragged and a switch flipped.
        let mut live = before.clone();
        live.position.custom = Some([300.0, 40.0]);
        live.position.monitor = Some([2560, 1440]);
        live.accent = Accent::Red;
        let again = import(&live, text).unwrap();
        assert_eq!(again.changes, shown, "same question: no need to ask again");
        assert_eq!(again.config.position.custom, Some([300.0, 40.0]));
        assert_eq!(again.config.position.monitor, Some([2560, 1440]));
        assert_eq!(again.config.accent, Accent::Red);
        assert_eq!(again.config.glass.dim, 0.5);
        // A setting the file changes moved meanwhile: the question differs.
        live.glass.dim = 0.2;
        assert_ne!(import(&live, text).unwrap().changes, shown);
    }

    #[test]
    fn long_values_are_shortened() {
        assert_eq!(show(&Value::String("x".repeat(40))).chars().count(), 32);
        assert_eq!(show(&Value::String(String::new())), "\u{2014}");
        assert_eq!(show(&serde_json::json!(true)), "true");
    }
}
