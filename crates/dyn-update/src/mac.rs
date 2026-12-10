//! macOS install steps, run on a background thread after the DMG's
//! signature checked out:
//!
//! 1. [`Mounted::attach`]: `hdiutil attach -nobrowse -readonly -noautoopen
//!    -mountpoint <tmp> <dmg>`.
//! 2. [`check_bundle`]: `<mount>/22nd Dynamic.app` is a real folder (not a
//!    link) whose `CFBundleIdentifier` is [`crate::BUNDLE_ID`] and whose
//!    `CFBundleShortVersionString` is the release's version.
//! 3. [`stage`]: `ditto` it next to the running bundle as `<name>.app.new`.
//! 4. Detach (on drop).
//! 5. [`spawn_relaunch`]: a fixed `/bin/sh` script ([`RELAUNCH_SCRIPT`]),
//!    paths as positional arguments, waits for this process to exit, swaps
//!    the bundles (old → `.old`, new → the original path, `.old` removed;
//!    rolled back if the second rename fails), clears the quarantine flag on
//!    the new bundle only, and `open`s it. The app then quits.
//!
//! Every external tool is called by absolute path with separate arguments
//! (no shell string built from data).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::version::Version;

/// Why an install step failed (each an i18n key: [`InstallError::key`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallError {
    /// `hdiutil attach` failed.
    Mount,
    /// The DMG holds no (or a different) app.
    Bundle,
    /// The app's version is not the release's.
    Version,
    /// Copying next to the running app failed.
    Copy,
    /// The relaunch helper could not start.
    Relaunch,
}

impl InstallError {
    pub fn key(&self) -> &'static str {
        match self {
            InstallError::Mount => "update.error.mount",
            InstallError::Bundle | InstallError::Version => "update.error.bundle",
            InstallError::Copy | InstallError::Relaunch => "update.error.install",
        }
    }
}

/// `~/Library/Caches/<bundle id>/updates`.
pub fn cache_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Caches").join(crate::BUNDLE_ID).join("updates"))
}

/// The `.app` bundle `exe` runs from (`…/X.app/Contents/MacOS/exe`), if any.
pub fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    let is_app = macos.file_name()? == "MacOS" && contents.file_name()? == "Contents" && app.extension().is_some_and(|e| e == "app");
    is_app.then(|| app.to_path_buf())
}

/// The running app's bundle (`None` under `cargo run`).
pub fn running_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe = exe.canonicalize().unwrap_or(exe);
    bundle_of(&exe)
}

/// Whether the app may replace its own bundle: the folder holding it is
/// writable (a probe file is created and removed) and so is the bundle.
pub fn can_replace(bundle: &Path) -> bool {
    let Some(parent) = bundle.parent() else { return false };
    let probe = parent.join(format!(".22nd-dynamic-update-probe-{}", std::process::id()));
    let ok = std::fs::OpenOptions::new().write(true).create_new(true).open(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    let meta_ok = std::fs::metadata(bundle).is_ok_and(|m| !m.permissions().readonly());
    ok && meta_ok
}

/// A mounted DMG; detached on drop.
pub struct Mounted {
    point: PathBuf,
}

impl Mounted {
    /// Mount `dmg` read-only at `point` (created; must not exist or be empty).
    pub fn attach(dmg: &Path, point: &Path) -> Result<Mounted, InstallError> {
        std::fs::create_dir_all(point).map_err(|_| InstallError::Mount)?;
        let ok = Command::new("/usr/bin/hdiutil")
            .args(["attach", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint"])
            .arg(point)
            .arg(dmg)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            Ok(Mounted { point: point.to_path_buf() })
        } else {
            let _ = std::fs::remove_dir(point);
            Err(InstallError::Mount)
        }
    }

    pub fn path(&self) -> &Path {
        &self.point
    }
}

impl Drop for Mounted {
    fn drop(&mut self) {
        let detach = |force: bool| {
            let mut c = Command::new("/usr/bin/hdiutil");
            c.arg("detach").arg(&self.point);
            if force {
                c.arg("-force");
            }
            c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
        };
        if !detach(false) {
            detach(true);
        }
        let _ = std::fs::remove_dir(&self.point);
    }
}

/// One key of an `Info.plist` as text (`plutil -extract <key> raw`).
pub fn plist_value(plist: &Path, key: &str) -> Option<String> {
    let out = Command::new("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(plist)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8(out.stdout).ok()?.trim().to_string())
}

/// The app inside a mounted DMG, checked: a real bundle folder with our
/// identifier and exactly `version`.
pub fn check_bundle(mount: &Path, version: &Version) -> Result<PathBuf, InstallError> {
    let app = mount.join(crate::APP_NAME);
    let meta = std::fs::symlink_metadata(&app).map_err(|_| InstallError::Bundle)?;
    if !meta.is_dir() {
        return Err(InstallError::Bundle);
    }
    let plist = app.join("Contents/Info.plist");
    if plist_value(&plist, "CFBundleIdentifier").as_deref() != Some(crate::BUNDLE_ID) {
        return Err(InstallError::Bundle);
    }
    let shown = plist_value(&plist, "CFBundleShortVersionString").ok_or(InstallError::Version)?;
    if Version::parse(&shown).as_ref() != Some(version) {
        return Err(InstallError::Version);
    }
    Ok(app)
}

/// `<bundle>.new-<pid>` beside the running bundle: a name of this
/// process's own, so a user's `.app.new` is never touched.
pub fn staged_path(bundle: &Path) -> PathBuf {
    let mut s = bundle.as_os_str().to_owned();
    s.push(format!(".new-{}", std::process::id()));
    PathBuf::from(s)
}

/// `<bundle>.old-<pid>`, where the old bundle waits during the swap: a
/// name of this install's own, so nothing the user keeps beside the app
/// (a `.app.old` backup) is ever removed.
pub fn old_path(bundle: &Path) -> PathBuf {
    let mut s = bundle.as_os_str().to_owned();
    s.push(format!(".old-{}", std::process::id()));
    PathBuf::from(s)
}

/// Copy the checked app next to the running one (`ditto`, keeps signatures
/// and attributes). Refused when the name is already taken.
pub fn stage(app: &Path, bundle: &Path) -> Result<PathBuf, InstallError> {
    let new = staged_path(bundle);
    // Never remove something already there: it is not ours to delete.
    if new.symlink_metadata().is_ok() {
        return Err(InstallError::Copy);
    }
    let ok = Command::new("/usr/bin/ditto")
        .arg(app)
        .arg(&new)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if ok && new.join("Contents/Info.plist").is_file() {
        Ok(new)
    } else {
        let _ = std::fs::remove_dir_all(&new);
        Err(InstallError::Copy)
    }
}

/// The relaunch helper, run as `/bin/sh -c RELAUNCH_SCRIPT sh <pid> <app> <new> <old>`.
/// Fixed text: every path arrives as a positional argument, quoted.
pub const RELAUNCH_SCRIPT: &str = r#"pid="$1"; app="$2"; new="$3"; old="$4"
[ -n "$pid" ] && [ -n "$app" ] && [ -n "$new" ] && [ -n "$old" ] || exit 2
[ -d "$new" ] || exit 3
i=0
while kill -0 "$pid" 2>/dev/null; do
  i=$((i + 1))
  [ "$i" -gt 600 ] && exit 4
  sleep 0.1
done
[ -e "$old" ] && exit 8
mv "$app" "$old" || exit 5
if ! mv "$new" "$app"; then
  mv "$old" "$app"
  exit 6
fi
/usr/bin/xattr -dr com.apple.quarantine "$app" 2>/dev/null
# The old bundle stays until the new one launches; if it can't (wrong
# architecture, newer macOS needed, …) the old one comes back and opens.
if /usr/bin/open "$app"; then
  rm -rf "$old"
else
  rm -rf "$app"
  mv "$old" "$app"
  /usr/bin/open "$app"
  exit 7
fi
"#;

/// Start the relaunch helper for `bundle` (detached, in its own process
/// group so it outlives the app).
pub fn spawn_relaunch(bundle: &Path, new: &Path) -> Result<(), InstallError> {
    use std::os::unix::process::CommandExt;
    // End-to-end tests only (debug-assertion builds, `DYN_OPEN_DRY_RUN`):
    // swap the bundles but do not open the new one.
    let dry = cfg!(debug_assertions) && std::env::var_os("DYN_OPEN_DRY_RUN").is_some();
    let script = if dry { RELAUNCH_SCRIPT.replace("/usr/bin/open \"$app\"", "true") } else { RELAUNCH_SCRIPT.to_string() };
    Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .arg("sh")
        .arg(std::process::id().to_string())
        .arg(bundle)
        .arg(new)
        .arg(old_path(bundle))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(|_| ())
        .map_err(|_| InstallError::Relaunch)
}

/// Open a file or folder with its default app (`/usr/bin/open <path>`).
pub fn open_path(path: &Path) -> bool {
    Command::new("/usr/bin/open").arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dyn-update-mac-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn finds_the_bundle_of_an_exe() {
        assert_eq!(
            bundle_of(Path::new("/Applications/22nd Dynamic.app/Contents/MacOS/22nd-dynamic")),
            Some(PathBuf::from("/Applications/22nd Dynamic.app"))
        );
        assert_eq!(bundle_of(Path::new("/Users/x/repo/target/debug/22nd-dynamic")), None);
        assert_eq!(bundle_of(Path::new("/x/Foo.app/Contents/Resources/bin")), None);
        assert_eq!(bundle_of(Path::new("/x/Foo/Contents/MacOS/bin")), None);
    }

    #[test]
    fn staged_and_old_paths() {
        let b = Path::new("/Applications/22nd Dynamic.app");
        assert_eq!(staged_path(b), PathBuf::from(format!("/Applications/22nd Dynamic.app.new-{}", std::process::id())));
        assert_eq!(old_path(b), PathBuf::from(format!("/Applications/22nd Dynamic.app.old-{}", std::process::id())));
    }

    fn fake_app(dir: &Path, id: &str, version: &str) -> PathBuf {
        let app = dir.join(crate::APP_NAME);
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n<key>CFBundleIdentifier</key><string>{id}</string>\n<key>CFBundleShortVersionString</key><string>{version}</string>\n</dict></plist>\n"
        );
        std::fs::write(app.join("Contents/Info.plist"), plist).unwrap();
        std::fs::write(app.join("Contents/MacOS/22nd-dynamic"), b"#!/bin/sh\n").unwrap();
        app
    }

    #[test]
    fn checks_the_bundle_id_and_version() {
        let v = Version::parse("0.3.0").unwrap();
        let d = scratch("ok");
        fake_app(&d, crate::BUNDLE_ID, "0.3.0");
        assert_eq!(check_bundle(&d, &v), Ok(d.join(crate::APP_NAME)));

        let d = scratch("wrong-id");
        fake_app(&d, "com.example.other", "0.3.0");
        assert_eq!(check_bundle(&d, &v), Err(InstallError::Bundle));

        let d = scratch("wrong-version");
        fake_app(&d, crate::BUNDLE_ID, "0.2.0");
        assert_eq!(check_bundle(&d, &v), Err(InstallError::Version));

        let d = scratch("missing");
        assert_eq!(check_bundle(&d, &v), Err(InstallError::Bundle));

        // A symlink in place of the app is refused.
        let d = scratch("link");
        let real = scratch("link-target");
        let app = fake_app(&real, crate::BUNDLE_ID, "0.3.0");
        std::os::unix::fs::symlink(&app, d.join(crate::APP_NAME)).unwrap();
        assert_eq!(check_bundle(&d, &v), Err(InstallError::Bundle));
    }

    #[test]
    fn stages_with_ditto() {
        let src = scratch("stage-src");
        let app = fake_app(&src, crate::BUNDLE_ID, "0.3.0");
        let dst = scratch("stage-dst");
        let bundle = dst.join(crate::APP_NAME);
        let new = stage(&app, &bundle).unwrap();
        assert!(new.join("Contents/Info.plist").is_file());
        assert!(can_replace(&bundle) || !bundle.exists());
    }

    #[test]
    fn stage_never_removes_something_already_there() {
        let src = scratch("stage-keep-src");
        let app = fake_app(&src, crate::BUNDLE_ID, "0.3.0");
        let dst = scratch("stage-keep-dst");
        let bundle = dst.join(crate::APP_NAME);
        std::fs::create_dir_all(staged_path(&bundle).join("keep")).unwrap();
        assert_eq!(stage(&app, &bundle), Err(InstallError::Copy));
        assert!(staged_path(&bundle).join("keep").exists());
    }

    #[test]
    fn relaunch_script_swaps_bundles() {
        // Run the script for an already-exited pid with `open` failing
        // harmlessly on a fake bundle: the swap is what is checked.
        let d = scratch("swap");
        let old_app = fake_app(&d.join("cur"), crate::BUNDLE_ID, "0.2.0");
        let bundle = d.join(crate::APP_NAME);
        std::fs::rename(&old_app, &bundle).unwrap();
        let new_app = fake_app(&d.join("next"), crate::BUNDLE_ID, "0.3.0");
        let new = staged_path(&bundle);
        std::fs::rename(&new_app, &new).unwrap();
        let script = RELAUNCH_SCRIPT.replace("/usr/bin/open \"$app\"", "true");
        let st = Command::new("/bin/sh")
            .arg("-c")
            .arg(&script)
            .arg("sh")
            .arg("999999")
            .arg(&bundle)
            .arg(&new)
            .arg(old_path(&bundle))
            .status()
            .unwrap();
        assert!(st.success());
        assert_eq!(plist_value(&bundle.join("Contents/Info.plist"), "CFBundleShortVersionString").as_deref(), Some("0.3.0"));
        assert!(!new.exists());
        assert!(!old_path(&bundle).exists());
    }

    #[test]
    fn relaunch_script_restores_the_old_bundle_when_the_new_one_fails_to_open() {
        let d = scratch("rollback");
        let old_app = fake_app(&d.join("cur"), crate::BUNDLE_ID, "0.2.0");
        let bundle = d.join(crate::APP_NAME);
        std::fs::rename(&old_app, &bundle).unwrap();
        let new_app = fake_app(&d.join("next"), crate::BUNDLE_ID, "0.3.0");
        let new = staged_path(&bundle);
        std::fs::rename(&new_app, &new).unwrap();
        // The new bundle's `open` fails; reopening the old one succeeds.
        let script = RELAUNCH_SCRIPT.replacen("/usr/bin/open \"$app\"", "false", 1).replace("/usr/bin/open \"$app\"", "true");
        let st = Command::new("/bin/sh")
            .arg("-c")
            .arg(&script)
            .arg("sh")
            .arg("999999")
            .arg(&bundle)
            .arg(&new)
            .arg(old_path(&bundle))
            .status()
            .unwrap();
        assert_eq!(st.code(), Some(7));
        assert_eq!(plist_value(&bundle.join("Contents/Info.plist"), "CFBundleShortVersionString").as_deref(), Some("0.2.0"));
        assert!(!old_path(&bundle).exists());
    }

    #[test]
    fn relaunch_script_refuses_missing_arguments() {
        let st = Command::new("/bin/sh").arg("-c").arg(RELAUNCH_SCRIPT).arg("sh").arg("1").status().unwrap();
        assert_eq!(st.code(), Some(2));
    }

    #[test]
    fn cache_dir_is_under_library_caches() {
        let d = cache_dir().unwrap();
        assert!(d.ends_with(format!("Library/Caches/{}/updates", crate::BUNDLE_ID)));
    }
}
