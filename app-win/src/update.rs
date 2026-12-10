//! In-app updates on Windows (`dyn_update`): the same check, schedule and
//! card as macOS (`app/src/update.rs`), and the install in place.
//!
//! The card is a banner (`Banner::update`: an "Update" button and the ×).
//! Update ([`install`]):
//!
//! 1. Download `22nd-Dynamic-windows-x64-<ver>.zip` and its `.minisig` to
//!    `%LOCALAPPDATA%\22nd Dynamic\updates\<ver>\` (streamed, size-capped,
//!    progress on the download pill), and verify the signature with the
//!    compiled-in key; the signed comment must name that exact file.
//! 2. The running exe must be the packaged `22nd Dynamic.exe` in a folder
//!    holding only the package's files, and that folder and its parent must
//!    be writable; otherwise (Program Files, `cargo run`) the verified zip's
//!    folder opens in Explorer (or the release page) and Studio says what to do.
//! 3. Extract (`dyn_update::archive`, the defensive reader) beside the
//!    install as `<install>.new-<pid>`; the exe's version resource must be
//!    the release's version.
//! 4. Copy this exe into the updates folder and start it with
//!    `--apply-update <staged> <install> <pid>` (`CreateProcessW`, one
//!    quoted argument vector, no shell), then quit. That helper
//!    ([`apply_main`]) runs `dyn_update::win::apply`: wait for this process,
//!    swap the folders by rename, start the new exe, roll back if it does
//!    not start, and only then remove the old folder's own files.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use dyn_core::activity::Kind;
use dyn_core::{Banner, BannerTarget};
use dyn_update::archive::{self, ArchiveError};
use dyn_update::net::{Checked, Client, NetError};
use dyn_update::release::{self, Platform};
use dyn_update::{state, verify, win, Endpoint, Outcome, Phase, Release, Trigger, Updater};

use crate::island::Activity;
use crate::settings;
use crate::ui;

/// The banner's target hint (its clicks are ours while it shows).
const HINT: &str = "update:";
/// The longest wait before the wall-clock schedule is looked at again (a
/// timer runs late across sleep; the wall clock doesn't). Only while
/// automatic checks are on: off, nothing is armed.
const TICK_SECS: f64 = 30.0 * 60.0;

#[derive(Default)]
struct State {
    updater: Updater,
    etag: Option<String>,
    latest: Option<Release>,
    /// Unix seconds the next automatic check is due (0: not scheduled).
    due: f64,
    /// Studio's status after a fallback (the release page, the zip's
    /// folder), keyed + version.
    note: Option<(&'static str, String)>,
    /// The download pill's shown percent (ticks only redraw on a change).
    shown_pct: Option<u32>,
    demo: bool,
}

thread_local! {
    static S: RefCell<State> = RefCell::new(State::default());
    /// The schedule's next look ([`arm`]); unarmed while automatic checks are off.
    static TICK: ui::OneShot = const { ui::OneShot::new() };
}

/// What the install thread ended with.
enum Done {
    /// The helper waits for this process to quit, then swaps and relaunches.
    Relaunch,
    /// The install folder cannot be replaced in place: the verified zip is
    /// in this folder (opened in Explorer).
    Folder(PathBuf),
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn t(key: &'static str) -> &'static str {
    dyn_settings::i18n::t_in(settings::language(), key)
}

/// Launch: schedule the first automatic check. The schedule is looked at
/// only while automatic checks are on (switching them on or off re-arms).
pub fn start() {
    S.with(|s| s.borrow_mut().due = now() + state::launch_delay(state::seed()));
    let on = Cell::new(settings::read(|c| c.updates.auto_check));
    arm(on.get());
    settings::subscribe(Box::new(move |c| {
        if on.replace(c.updates.auto_check) != c.updates.auto_check {
            arm(c.updates.auto_check);
        }
    }));
}

/// Seconds until the schedule is looked at again: `None` while automatic
/// checks are off (no timer at all); else at the due time (`due`, Unix
/// seconds; 0 = none), never sooner than a second nor later than
/// [`TICK_SECS`].
fn tick_after(on: bool, due: f64, now: f64) -> Option<f64> {
    on.then(|| if due > 0.0 { (due - now).clamp(1.0, TICK_SECS) } else { TICK_SECS })
}

/// (Re-)arm the schedule's next look, or drop it (`on` false).
fn arm(on: bool) {
    let due = S.with(|s| s.borrow().due);
    TICK.with(|t| match tick_after(on, due, now()) {
        Some(secs) => t.schedule(secs, tick),
        None => t.cancel(),
    });
}

fn tick() {
    let on = settings::read(|c| c.updates.auto_check);
    let due = S.with(|s| s.borrow().due);
    if on && due > 0.0 && now() >= due {
        S.with(|s| s.borrow_mut().due = now() + state::next_delay(state::seed()));
        check(Trigger::Auto);
    }
    arm(on);
}

/// Ask GitHub now; one at a time. The answer comes back to the UI thread
/// as a posted message (no polling while it is out).
pub fn check(trigger: Trigger) {
    let etag = S.with(|s| {
        let mut s = s.borrow_mut();
        if s.demo || !s.updater.begin_check(trigger) {
            return None;
        }
        s.note = None;
        Some(s.etag.clone())
    });
    let Some(etag) = etag else { return };
    crate::controller::publish_live();
    std::thread::spawn(move || {
        let result = Client::new(Endpoint::from_env()).check(etag.as_deref());
        ui::post_from_any(move || checked(result));
    });
}

fn checked(result: Result<Checked, NetError>) {
    let (announced, skipped) = settings::read(|c| (c.updates.announced.clone(), c.updates.skipped.clone()));
    let outcome = S.with(|s| {
        let mut s = s.borrow_mut();
        let latest = match result {
            Ok(Checked::NotModified) => s.latest.clone(),
            Ok(Checked::Latest { release, etag }) => {
                s.etag = etag;
                s.latest = release.clone();
                release
            }
            Err(e) => {
                eprintln!("22nd Dynamic: update check failed ({e:?})");
                s.updater.failed(e.key());
                return None;
            }
        };
        Some(s.updater.checked(latest, &dyn_update::current_version(), &announced, &skipped))
    });
    // A newer release: keep its notes for What's New (no network after the update).
    if let Some(r) = S.with(|s| s.borrow().updater.release().cloned()) {
        crate::onboarding::cache(&r);
    }
    if let Some(Outcome::Announce(r)) = outcome {
        let v = r.version.to_string();
        settings::update(|c| c.updates.announced = v);
        show_card(&r);
    }
    crate::controller::publish_live();
}

/// The update card as a banner: "22nd DYNAMIC · now", the title, the notes'
/// first line, Update and ×.
fn show_card(r: &Release) {
    let texts = dyn_style::update::texts(settings::language(), &r.version.to_string(), &r.note);
    let (cr, cg, cb, _) = dyn_style::update::CARD_STATUS.tint();
    let c = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = Banner {
        id: u64::MAX / 4,
        app: t("app.name").to_string(),
        title: texts.title,
        body: texts.subtitle,
        icon: None,
        accent: (c(cr) << 16) | (c(cg) << 8) | c(cb),
        badge: badge(),
        unread: 0,
        target: BannerTarget { window: 0, hint: format!("{HINT}{}", r.version) },
        otp: None,
        join: None,
        update: true,
    };
    crate::controller::with_system(|sys| (sys.offer_card(b, dyn_style::update::CARD_SECS), ()));
}

fn badge() -> &'static str {
    static BADGE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    BADGE.get_or_init(|| Box::leak(crate::icons::glyph_str(dyn_style::update::GLYPH).into_boxed_str()))
}

/// The island shows the update card (its clicks are ours).
pub fn card_shown() -> bool {
    crate::controller::with_system(|sys| (crate::system::Reaction::default(), sys.banner().is_some_and(|b| b.update && b.target.hint.starts_with(HINT))))
}

fn take_card() {
    if card_shown() {
        crate::controller::with_system(|sys| (sys.dismiss_banner(), ()));
    }
}

/// `update-install`, `update-later`, `update-check`, `update-skip` (and the
/// debug `update-demo`); `true` when `name` was one.
pub fn action(name: &str) -> bool {
    match name {
        "update-install" => {
            take_card();
            install();
        }
        "update-later" => take_card(),
        "update-check" => check(Trigger::Manual),
        "update-skip" => {
            let v = S.with(|s| s.borrow().updater.release().map(|r| r.version.to_string()));
            if let Some(v) = v {
                settings::update(|c| c.updates.skipped = v);
                take_card();
            }
            crate::controller::publish_live();
        }
        "update-demo" => demo(),
        _ => return false,
    }
    true
}

// ---------------------------------------------------------------- install

/// The download pill ("Updating to 0.3.0 · 46%"): only redrawn when the
/// whole percent changes.
fn show_progress(version: &str, fraction: Option<f32>) {
    let pct = fraction.map(|f| (f.clamp(0.0, 1.0) * 100.0) as u32);
    let changed = S.with(|s| {
        let mut s = s.borrow_mut();
        let changed = s.shown_pct != pct || pct.is_none();
        s.shown_pct = pct;
        changed
    });
    if !changed {
        return;
    }
    let (text, _) = dyn_style::update::progress_texts(settings::language(), version, fraction);
    crate::controller::with_system(|sys| (sys.show_update_progress(text, fraction), ()));
}

fn take_pill() {
    S.with(|s| s.borrow_mut().shown_pct = None);
    crate::controller::with_system(|sys| (sys.end_update_progress(), ()));
}

/// A short notice on the island (the failure, the folder fallback).
fn notice(icon: &str, text: &str, tint: (f64, f64, f64)) {
    let a = Activity { icon: icon.into(), text: text.into(), level: None, tint, command: None, id: 0 };
    crate::controller::with_system(|sys| (sys.push(Kind::Notice, a), ()));
}

/// Update: download, verify, stage, hand over to the helper (or a fallback).
fn install() {
    let (release, demo) = S.with(|s| {
        let mut s = s.borrow_mut();
        s.note = None;
        (s.updater.begin_install(), s.demo)
    });
    let Some(release) = release else { return };
    let version = release.version.to_string();
    crate::controller::publish_live();
    if demo {
        return demo_install(version, 0);
    }
    crate::onboarding::cache(&release);
    // Not the packaged app (`cargo run`): the release page only.
    let install_dir = std::env::current_exe().ok().and_then(|e| win::install_dir_of(&e));
    let Some(install_dir) = install_dir else {
        open_release(&release);
        finish_fallback("update.status.page", &version);
        return;
    };
    let Some(download) = release.download(Platform::Windows, Endpoint::from_env().allow) else {
        // No signed zip in this release: nothing is installed from it.
        fail("update.error.unsigned");
        open_release(&release);
        return;
    };
    show_progress(&version, Some(0.0));
    // The thread posts its progress (each new whole percent) and its end
    // to the UI thread: nothing polls while it runs.
    std::thread::spawn(move || {
        let mut posted: Option<u64> = None;
        let result = fetch_and_stage(&release, &download, &install_dir, &mut |got, total| {
            let step = progress_step(got, total);
            if posted.replace(step) != Some(step) {
                let v = version.clone();
                ui::post_from_any(move || install_progress(&v, got, total));
            }
        });
        ui::post_from_any(move || installed(result, &version));
    });
}

/// What the download pill shows changes with: the whole percent, or each
/// MiB while the size is unknown.
fn progress_step(got: u64, total: u64) -> u64 {
    got.saturating_mul(100).checked_div(total).unwrap_or(got >> 20)
}

/// The install thread's progress (UI thread).
fn install_progress(version: &str, got: u64, total: u64) {
    S.with(|s| s.borrow_mut().updater.progress(got, total));
    show_progress(version, (total > 0).then(|| got as f32 / total as f32));
    crate::controller::publish_live();
}

/// The background half: everything that touches the network or the disk.
fn fetch_and_stage(release: &Release, download: &release::Download, install: &Path, progress: &mut dyn FnMut(u64, u64)) -> Result<Done, &'static str> {
    let client = Client::new(Endpoint::from_env());
    let version = release.version.to_string();
    let lad = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p| p.is_absolute()).ok_or("update.error.disk")?;
    let updates = win::updates_dir(&lad);
    clean_updates(&updates);
    let dir = updates.join(&version);
    std::fs::create_dir_all(&dir).map_err(|_| "update.error.disk")?;
    let sig = client.fetch_text(&download.sig.url, verify::MAX_SIG).map_err(|e| e.key())?;
    let zip = dir.join(&download.asset.name);
    client.download(&download.asset.url, &zip, download.asset.size, Platform::Windows.max_bytes(), progress).map_err(|e| e.key())?;
    if let Err(e) = verify::verify_file(&zip, &sig, &download.asset.name, dyn_update::PUBLIC_KEY) {
        eprintln!("22nd Dynamic: update signature refused ({e:?})");
        let _ = std::fs::remove_file(&zip);
        return Err("update.error.signature");
    }
    if !install_ready(install) {
        return Ok(Done::Folder(dir));
    }
    let pid = std::process::id();
    let staged = win::staged_dir(install, pid).ok_or("update.error.install")?;
    match archive::extract(&zip, &staged, win::TOP_DIR, &archive::LIMITS) {
        Ok(_) => {}
        // Could not even create the folder beside the install: unzip by hand.
        Err(ArchiveError::Io) if staged.symlink_metadata().is_err() => return Ok(Done::Folder(dir)),
        Err(ArchiveError::Exists) => return Err("update.error.install"),
        Err(e) => {
            eprintln!("22nd Dynamic: update package refused ({e:?})");
            return Err("update.error.package");
        }
    }
    // From here `staged` is ours (created by the extractor): removed on failure.
    let fail = |key: &'static str| -> Result<Done, &'static str> {
        let _ = std::fs::remove_dir_all(&staged);
        Err(key)
    };
    if !staged_exe_ok(&staged, &release.version) {
        eprintln!("22nd Dynamic: the update's exe is missing or not version {version}");
        return fail("update.error.package");
    }
    let Ok(me) = std::env::current_exe() else { return fail("update.error.install") };
    let helper = dir.join(win::helper_name(pid));
    if helper.symlink_metadata().is_ok() || std::fs::copy(&me, &helper).is_err() {
        return fail("update.error.install");
    }
    let Some(args) = win::apply_args(&staged, install, pid) else { return fail("update.error.install") };
    if !spawn(&helper, &args, &dir, true).is_some_and(|p| p.close()) {
        return fail("update.error.install");
    }
    Ok(Done::Relaunch)
}

/// Remove earlier versions' folders from our updates folder (only names
/// that are versions: ours).
fn clean_updates(updates: &Path) {
    let Ok(entries) = std::fs::read_dir(updates) else { return };
    for e in entries.flatten() {
        let ours = e.file_name().to_str().and_then(dyn_update::Version::parse).is_some();
        if ours && e.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

fn is_reparse(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// The install folder can be swapped in place: a real folder (not a link)
/// holding only the package's files, and both it and its parent writable.
fn install_ready(install: &Path) -> bool {
    let Ok(meta) = install.symlink_metadata() else { return false };
    if !meta.is_dir() || is_reparse(&meta) {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(install) else { return false };
    let mut names = Vec::new();
    for e in entries {
        let Ok(e) = e else { return false };
        // Only plain files: a folder or link inside means it is not just ours.
        if !e.path().symlink_metadata().is_ok_and(|m| m.is_file() && !is_reparse(&m)) {
            return false;
        }
        names.push(e.file_name().to_string_lossy().into_owned());
    }
    if !win::is_package_dir(&names) {
        eprintln!("22nd Dynamic: the app's folder holds other files; not updating it in place");
        return false;
    }
    let probe = |dir: &Path| {
        let p = dir.join(format!(".22nd-dynamic-update-probe-{}", std::process::id()));
        let ok = std::fs::OpenOptions::new().write(true).create_new(true).open(&p).is_ok();
        if ok {
            let _ = std::fs::remove_file(&p);
        }
        ok
    };
    probe(install) && install.parent().is_some_and(probe)
}

/// The staged exe is a real file whose version resource is `v`.
fn staged_exe_ok(staged: &Path, v: &dyn_update::Version) -> bool {
    let exe = staged.join(win::EXE_NAME);
    if !exe.symlink_metadata().is_ok_and(|m| m.is_file() && !is_reparse(&m)) {
        return false;
    }
    exe_version(&exe).is_some_and(|(ms, ls, s)| win::exe_version_matches(ms, ls, &s, v))
}

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain(Some(0)).collect()
}

/// An exe's fixed product version (MS, LS) and its `ProductVersion` string.
fn exe_version(exe: &Path) -> Option<(u32, u32, String)> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO};
    let path = wide(exe.as_os_str());
    // SAFETY: NUL-terminated buffers that outlive each call; VerQueryValueW
    // returns pointers into `data`, read only while it lives and within the
    // length it reports.
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(path.as_ptr()), None);
        if size == 0 || size > 1024 * 1024 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(path.as_ptr()), None, size, data.as_mut_ptr().cast()).ok()?;
        let query = |sub: &str| -> Option<(*const u8, u32)> {
            let sub: Vec<u16> = sub.encode_utf16().chain(Some(0)).collect();
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            VerQueryValueW(data.as_ptr().cast(), PCWSTR(sub.as_ptr()), &mut ptr, &mut len).as_bool().then_some((ptr as *const u8, len))
        };
        let (fixed, len) = query("\\")?;
        if fixed.is_null() || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>() {
            return None;
        }
        let fixed = std::ptr::read_unaligned(fixed.cast::<VS_FIXEDFILEINFO>());
        if fixed.dwSignature != 0xFEEF_04BD {
            return None;
        }
        let (tr, tr_len) = query("\\VarFileInfo\\Translation")?;
        if tr.is_null() || tr_len < 4 {
            return None;
        }
        let lang = std::ptr::read_unaligned(tr.cast::<u16>());
        let cp = std::ptr::read_unaligned(tr.add(2).cast::<u16>());
        let (s, chars) = query(&format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\ProductVersion"))?;
        if s.is_null() || chars == 0 || chars > 64 {
            return None;
        }
        let units: Vec<u16> = (0..chars as usize).map(|i| std::ptr::read_unaligned(s.cast::<u16>().add(i))).collect();
        let text = String::from_utf16_lossy(&units).trim_end_matches('\0').to_string();
        Some((fixed.dwProductVersionMS, fixed.dwProductVersionLS, text))
    }
}

/// A started process's handles.
struct Spawned {
    process: windows::Win32::Foundation::HANDLE,
    thread: windows::Win32::Foundation::HANDLE,
}

impl Spawned {
    /// Close the handles (the process runs on); `true`.
    fn close(self) -> bool {
        use windows::Win32::Foundation::CloseHandle;
        // SAFETY: handles from CreateProcessW, closed once.
        unsafe {
            let _ = CloseHandle(self.thread);
            let _ = CloseHandle(self.process);
        }
        true
    }

    /// Still running after `ms`, or exited with 0 within it.
    fn started(self, ms: u32) -> bool {
        use windows::Win32::Foundation::WAIT_TIMEOUT;
        use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
        // SAFETY: a live process handle, closed by `close` below.
        let ok = unsafe {
            if WaitForSingleObject(self.process, ms) == WAIT_TIMEOUT {
                true
            } else {
                let mut code = 1u32;
                GetExitCodeProcess(self.process, &mut code).is_ok() && code == 0
            }
        };
        self.close();
        ok
    }
}

/// Start `exe` with `args` (after the program) in `cwd`: `CreateProcessW`
/// with the exe's full path as the application (no search path), the
/// command line built by Windows quoting, no inherited handles, no shell.
/// `detached`: no console (the helper).
fn spawn<S: AsRef<str>>(exe: &Path, args: &[S], cwd: &Path, detached: bool) -> Option<Spawned> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::System::Threading::{CreateProcessW, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW};
    let mut all: Vec<&str> = vec![exe.to_str()?];
    all.extend(args.iter().map(AsRef::as_ref));
    let line = win::command_line(&all)?;
    let mut line: Vec<u16> = line.encode_utf16().chain(Some(0)).collect();
    let app = wide(exe.as_os_str());
    let dir = wide(cwd.as_os_str());
    let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut pi = PROCESS_INFORMATION::default();
    let flags = if detached { DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP } else { PROCESS_CREATION_FLAGS(0) };
    // SAFETY: NUL-terminated buffers that outlive the call; the command
    // line buffer is writable, as CreateProcessW requires.
    unsafe {
        CreateProcessW(PCWSTR(app.as_ptr()), Some(PWSTR(line.as_mut_ptr())), None, None, false, flags, None, PCWSTR(dir.as_ptr()), &si, &mut pi).ok()?;
    }
    Some(Spawned { process: pi.hProcess, thread: pi.hThread })
}

/// The install thread finished (UI thread).
fn installed(result: Result<Done, &'static str>, version: &str) {
    take_pill();
    match result {
        Ok(Done::Relaunch) => {
            S.with(|s| s.borrow_mut().updater.installing());
            crate::controller::publish_live();
            // The helper waits for this process; `run` flushes the settings
            // on the way out.
            // SAFETY: plain message-loop call on the UI thread.
            unsafe { windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0) };
        }
        Ok(Done::Folder(dir)) => {
            open(dir.as_os_str());
            let (r, g, b, _) = dyn_style::update::CARD_STATUS.tint();
            notice("folder", t("update.card.folder"), (r, g, b));
            finish_fallback("update.status.folder", version);
        }
        Err(key) => fail(key),
    }
}

fn finish_fallback(key: &'static str, version: &str) {
    S.with(|s| {
        let mut s = s.borrow_mut();
        s.updater.settle();
        s.note = Some((key, version.to_string()));
    });
    crate::controller::publish_live();
}

fn fail(key: &'static str) {
    eprintln!("22nd Dynamic: update failed ({key})");
    take_pill();
    S.with(|s| s.borrow_mut().updater.failed(key));
    let (r, g, b, _) = dyn_style::status::Status::Error.tint();
    notice(dyn_style::status::Status::Error.symbol(), t("update.card.failed"), (r, g, b));
    crate::controller::publish_live();
}

/// The release's page (this repository's only).
fn open_release(r: &Release) {
    let page = if r.page.starts_with(&dyn_update::releases_page()) { r.page.clone() } else { dyn_update::releases_page() };
    open(std::ffi::OsStr::new(&page));
}

/// Open a URL or a folder with the shell (a folder: Explorer).
fn open(target: &std::ffi::OsStr) {
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    if std::env::var_os("DYN_OPEN_DRY_RUN").is_some() {
        eprintln!("22nd Dynamic: (dry run) would open {}", target.to_string_lossy());
        return;
    }
    let wide = wide(target);
    // SAFETY: a NUL-terminated string that outlives the call.
    unsafe { ShellExecuteW(None, w!("open"), PCWSTR(wide.as_ptr()), None, None, SW_SHOWNORMAL) };
}

// ---------------------------------------------------------------- helper

/// `--apply-update <staged> <install> <pid>` (`args`: the process's
/// arguments after the program): the swap, logged to
/// `%LOCALAPPDATA%\22nd Dynamic\logs\update.log`. Exit code 0 when updated.
pub fn apply_main(args: &[String]) -> i32 {
    let mut ops = WinOps { log: open_log() };
    let Some(plan) = win::parse_apply_args(args) else {
        ops.line("refused: bad --apply-update arguments");
        return 2;
    };
    ops.line(&format!("apply {} -> {} (pid {})", plan.staged.display(), plan.install.display(), plan.pid));
    let outcome = win::apply(&plan, &mut ops);
    ops.line(&format!("outcome: {outcome:?}"));
    match outcome {
        win::ApplyOutcome::Updated { .. } => 0,
        _ => 1,
    }
}

fn open_log() -> Option<std::fs::File> {
    let lad = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p| p.is_absolute())?;
    let dir = crate::log::log_dir(&lad);
    std::fs::create_dir_all(&dir).ok()?;
    std::fs::OpenOptions::new().create(true).append(true).open(dir.join("update.log")).ok()
}

/// `dyn_update::win::Ops` on Win32.
struct WinOps {
    log: Option<std::fs::File>,
}

impl WinOps {
    fn line(&mut self, s: &str) {
        use std::io::Write;
        if let Some(f) = &mut self.log {
            let _ = writeln!(f, "{:.0} {s}", now());
        }
    }
}

impl win::Ops for WinOps {
    fn wait_exit(&mut self, pid: u32) -> bool {
        use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
        // SAFETY: the handle is closed once; a failed open means it is gone.
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return true };
            let done = WaitForSingleObject(h, win::WAIT_EXIT_MS) == WAIT_OBJECT_0;
            let _ = CloseHandle(h);
            done
        }
    }

    fn exists(&mut self, p: &Path) -> bool {
        p.symlink_metadata().is_ok()
    }

    fn rename(&mut self, from: &Path, to: &Path) -> bool {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS};
        let (a, b) = (wide(from.as_os_str()), wide(to.as_os_str()));
        // No MOVEFILE_REPLACE_EXISTING: an existing `to` is never replaced.
        // SAFETY: NUL-terminated buffers that outlive the call.
        unsafe { MoveFileExW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr()), MOVE_FILE_FLAGS(0)).is_ok() }
    }

    fn launch(&mut self, exe: &Path) -> bool {
        let Some(dir) = exe.parent() else { return false };
        let ok = spawn::<&str>(exe, &[], dir, false).is_some_and(|p| p.started(win::START_GRACE_MS));
        self.line(&format!("launch {} -> {ok}", exe.display()));
        ok
    }

    fn remove_file(&mut self, p: &Path) -> bool {
        std::fs::remove_file(p).is_ok()
    }

    fn remove_dir(&mut self, p: &Path) -> bool {
        std::fs::remove_dir(p).is_ok()
    }

    fn pause(&mut self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }

    fn log(&mut self, line: &str) {
        self.line(line);
    }
}

// ---------------------------------------------------------------- Studio

/// Studio › About › Software Update: the status line.
pub fn status_line(lang: dyn_settings::Language) -> String {
    let tr = |k: &'static str| dyn_settings::i18n::t_in(lang, k);
    S.with(|s| {
        let s = s.borrow();
        if let Some((key, v)) = &s.note {
            return tr(key).replace("{n}", v);
        }
        let skipped = settings::read(|c| c.updates.skipped.clone());
        match s.updater.phase() {
            Phase::Idle => tr("update.status.idle").to_string(),
            Phase::Checking => tr("update.status.checking").to_string(),
            Phase::UpToDate => tr("update.status.up_to_date").to_string(),
            Phase::Available(r) => {
                let v = r.version.to_string();
                tr(if v == skipped { "update.status.skipped" } else { "update.status.available" }).replace("{n}", &v)
            }
            Phase::Downloading { release, .. } => {
                let base = tr("update.status.downloading").replace("{n}", &release.version.to_string());
                match s.updater.fraction() {
                    Some(f) => format!("{base} {}%", (f * 100.0) as u32),
                    None => base,
                }
            }
            Phase::Installing(r) => tr("update.status.installing").replace("{n}", &r.version.to_string()),
            Phase::Failed { key, .. } => tr(key).to_string(),
        }
    })
}

/// A newer version is known (Studio's Update / Skip buttons).
pub fn available() -> bool {
    S.with(|s| {
        let s = s.borrow();
        !s.updater.busy() && s.updater.release().is_some()
    })
}

// ---------------------------------------------------------------- demo

/// `--demo-update` / the `update-demo` action: a made-up 0.3.0, no network.
pub fn demo() {
    let r = Release::demo(dyn_update::Version::parse("0.3.0").expect("demo version"), "Faster lyrics, a new update card, and smoother springs.");
    S.with(|s| {
        let mut s = s.borrow_mut();
        s.demo = true;
        s.updater.demo(r.clone());
    });
    show_card(&r);
    crate::controller::publish_live();
}

/// Update in the demo: the pill fills, nothing is downloaded or opened.
fn demo_install(version: String, step: u32) {
    if step > 10 {
        take_pill();
        finish_fallback("update.status.page", &version);
        return;
    }
    S.with(|s| s.borrow_mut().updater.progress(u64::from(step), 10));
    show_progress(&version, Some(step as f32 / 10.0));
    crate::controller::publish_live();
    ui::dispatch_after(0.4, move || demo_install(version, step + 1));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_armed_while_automatic_checks_are_off() {
        assert_eq!(tick_after(false, 1_000.0, 0.0), None);
        assert_eq!(tick_after(false, 0.0, 0.0), None);
    }

    #[test]
    fn the_schedule_is_looked_at_when_due_at_most_half_hourly() {
        // Due in 25 s (launch): then.
        assert_eq!(tick_after(true, 125.0, 100.0), Some(25.0));
        // Due in a day: half an hour (the wall clock is read again).
        assert_eq!(tick_after(true, 100.0 + 86_400.0, 100.0), Some(TICK_SECS));
        // Overdue (switched back on): in a second, never a busy loop.
        assert_eq!(tick_after(true, 50.0, 100.0), Some(1.0));
        // Not scheduled.
        assert_eq!(tick_after(true, 0.0, 100.0), Some(TICK_SECS));
    }

    #[test]
    fn download_progress_posts_per_whole_percent() {
        assert_eq!(progress_step(0, 1000), 0);
        assert_eq!(progress_step(9, 1000), 0);
        assert_eq!(progress_step(10, 1000), 1);
        assert_eq!(progress_step(1000, 1000), 100);
        // Unknown size: per MiB.
        assert_eq!(progress_step((3 << 20) + 5, 0), 3);
    }
}
