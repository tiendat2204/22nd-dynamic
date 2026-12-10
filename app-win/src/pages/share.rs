//! A shelf item's right-click menu: the Windows Share sheet
//! (`IDataTransferManagerInterop::ShowShareUIForWindow`, the files as
//! storage items) and "Show in folder" (Explorer with the item selected).

use std::cell::{Cell, RefCell};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use dyn_core::hold::{SheetWatch, SHEET_APPEAR_S, SHEET_MAX_S};
use dyn_settings::Language;
use windows::core::{Interface, Ref, Result, HSTRING, PCWSTR};
use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
use windows::Foundation::TypedEventHandler;
use windows::Storage::{IStorageItem, StorageFile, StorageFolder};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{IDataTransferManagerInterop, SHOpenFolderAndSelectItems, SHParseDisplayName};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetWindowThreadProcessId, SetForegroundWindow, CHILDID_SELF, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE,
    EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, GA_ROOTOWNER, OBJID_WINDOW, WINEVENT_OUTOFCONTEXT,
};
use windows_collections::IIterable;

use super::strings;
use crate::menu::Item;
use crate::ui::OneShot;

/// Menu ids of the tile menu.
pub const SHARE: u32 = 1;
pub const SHOW_IN_FOLDER: u32 = 2;

/// What a shelf tile's menu offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Share,
    ShowInFolder,
}

/// The tile menu's rows.
pub fn menu(lang: Language) -> Vec<Item> {
    vec![Item::new(SHARE, strings::share(lang), false), Item::new(SHOW_IN_FOLDER, strings::show_in_folder(lang), false)]
}

/// The row the menu returned.
pub fn choice(id: Option<u32>) -> Option<Choice> {
    match id? {
        SHARE => Some(Choice::Share),
        SHOW_IN_FOLDER => Some(Choice::ShowInFolder),
        _ => None,
    }
}

/// `path` as a WinRT storage item (a file or a folder). Waits for the lookup
/// (a local path resolves at once).
pub fn storage_item(path: &Path) -> Result<IStorageItem> {
    let name = HSTRING::from(path.as_os_str());
    if path.is_dir() {
        StorageFolder::GetFolderFromPathAsync(&name)?.join()?.cast()
    } else {
        StorageFile::GetFileFromPathAsync(&name)?.join()?.cast()
    }
}

thread_local! {
    /// The window's manager and our `DataRequested` registration (replaced
    /// by the next share, removed at shutdown).
    static REGISTERED: RefCell<Option<(DataTransferManager, i64)>> = const { RefCell::new(None) };
}

/// Open the Share sheet for `paths` from `hwnd` (a top-level window of this
/// thread). The items are resolved first: a missing file fails here, not
/// inside the sheet.
pub fn share(hwnd: HWND, paths: &[PathBuf], title: &str) -> Result<()> {
    let items = paths.iter().map(|p| storage_item(p).map(Some)).collect::<Result<Vec<_>>>()?;
    // The sheet may ask from another thread: hand the list over agile.
    let items = windows::core::AgileReference::new(&IIterable::<IStorageItem>::from(items))?;
    let interop = windows::core::factory::<DataTransferManager, IDataTransferManagerInterop>()?;
    // SAFETY: `hwnd` is our own window.
    let manager: DataTransferManager = unsafe { interop.GetForWindow(hwnd)? };
    unregister();
    let title = HSTRING::from(title);
    let token = manager.DataRequested(&TypedEventHandler::new(
        move |_: Ref<DataTransferManager>, args: Ref<DataRequestedEventArgs>| {
            let Some(args) = args.as_ref() else { return Ok(()) };
            if cfg!(debug_assertions) {
                eprintln!("22nd Dynamic: share: the sheet asked for the data");
            }
            let fill = || -> Result<()> {
                let data = args.Request()?.Data()?;
                data.Properties()?.SetTitle(&title)?;
                data.SetStorageItems(&items.resolve()?, true)
            };
            let r = fill();
            if let Err(e) = &r {
                eprintln!("22nd Dynamic: share: filling the sheet failed: {e}");
            }
            r
        },
    ))?;
    REGISTERED.with(|r| *r.borrow_mut() = Some((manager, token)));
    // The sheet takes the keyboard and the pointer: hold the island open
    // (a hotkey-opened one included) until it is gone.
    watch_sheet(hwnd);
    // The sheet opens for the active window: the menu just handed the focus
    // back, so take it again (the right click was ours, so Windows allows it).
    // SAFETY: as above.
    let r = unsafe {
        let fg = SetForegroundWindow(hwnd).as_bool();
        let r = interop.ShowShareUIForWindow(hwnd);
        if cfg!(debug_assertions) {
            eprintln!("22nd Dynamic: share: foreground {fg}, sheet {r:?}");
        }
        r
    };
    if r.is_err() {
        end_sheet();
    }
    r
}

/// The Share sheet's lifetime, as far as Windows tells it
/// (`dyn_core::hold::SheetWatch`): a foreground WinEvent hook, plus — once the
/// sheet's window is known — a hide / destroy hook on that window's thread.
/// Both live only while the sheet is up.
#[derive(Clone, Copy)]
struct Sheet {
    hook: HWINEVENTHOOK,
    /// Hide / destroy events of the sheet's thread (once it showed).
    gone_hook: Option<HWINEVENTHOOK>,
    /// The island's hit window (the sheet's owner).
    hit: HWND,
    watch: SheetWatch,
}

thread_local! {
    static SHEET: Cell<Option<Sheet>> = const { Cell::new(None) };
    /// Gives up on a sheet that never took the foreground.
    static SHEET_TIMEOUT: OneShot = const { OneShot::new() };
    /// Ends the hold whatever happened (`SHEET_MAX_S`).
    static SHEET_MAX: OneShot = const { OneShot::new() };
}

fn sheet() -> Option<Sheet> {
    SHEET.with(Cell::get)
}

fn id(hwnd: HWND) -> isize {
    hwnd.0 as isize
}

/// Hold the island while the sheet for `hit` is up (`crate::keys::hold`).
fn watch_sheet(hit: HWND) {
    end_sheet();
    // SAFETY: an out-of-context hook; the callback runs on this (UI) thread.
    let hook =
        unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT) };
    if hook.is_invalid() {
        // No way to see the sheet end: no hold (the island behaves as before).
        return;
    }
    crate::keys::hold();
    SHEET.with(|s| s.set(Some(Sheet { hook, gone_hook: None, hit, watch: SheetWatch::default() })));
    SHEET_TIMEOUT.with(|t| t.schedule(SHEET_APPEAR_S, || if sheet().is_some_and(|x| x.watch.timed_out()) { end_sheet() }));
    SHEET_MAX.with(|t| t.schedule(SHEET_MAX_S, end_sheet));
}

unsafe extern "system" fn on_foreground(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    // A switch passes through "no foreground window" now and then.
    if hwnd.is_invalid() {
        return;
    }
    let Some(mut x) = sheet() else { return };
    let known = x.watch.sheet().is_some();
    // SAFETY: a plain window query.
    let root = unsafe { GetAncestor(hwnd, GA_ROOTOWNER) };
    let root = if root.is_invalid() { hwnd } else { root };
    let over = x.watch.foreground(hwnd == x.hit, id(hwnd), id(root));
    SHEET.with(|s| s.set(Some(x)));
    if over {
        // Not from inside the hook's own callback.
        crate::ui::post(end_sheet);
    } else if !known && x.watch.sheet().is_some() {
        crate::ui::post(move || watch_gone(hwnd));
    }
}

/// The sheet showed as `window`: also end when it is hidden or destroyed
/// (dismissed without the foreground moving anywhere we would notice).
fn watch_gone(window: HWND) {
    let Some(mut x) = sheet() else { return };
    if x.gone_hook.is_some() || x.watch.sheet() != Some(id(window)) {
        return;
    }
    let mut pid = 0u32;
    // SAFETY: a plain query with a valid out-parameter; an out-of-context hook
    // scoped to the sheet's own thread.
    let hook = unsafe {
        let thread = GetWindowThreadProcessId(window, Some(&mut pid));
        SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, None, Some(on_gone), pid, thread, WINEVENT_OUTOFCONTEXT)
    };
    if !hook.is_invalid() {
        x.gone_hook = Some(hook);
        SHEET.with(|s| s.set(Some(x)));
    }
}

unsafe extern "system" fn on_gone(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    // DESTROY..HIDE includes SHOW; only the window itself counts.
    if event == EVENT_OBJECT_SHOW || object != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 {
        return;
    }
    if sheet().is_some_and(|x| x.watch.gone(id(hwnd))) {
        crate::ui::post(end_sheet);
    }
}

/// The sheet is gone (or never came, or `SHEET_MAX_S` passed): stop
/// watching, release the hold.
fn end_sheet() {
    SHEET_TIMEOUT.with(OneShot::cancel);
    SHEET_MAX.with(OneShot::cancel);
    if let Some(sheet) = SHEET.with(Cell::take) {
        // SAFETY: our own hooks.
        unsafe {
            let _ = UnhookWinEvent(sheet.hook);
            if let Some(h) = sheet.gone_hook {
                let _ = UnhookWinEvent(h);
            }
        }
        crate::keys::unhold();
    }
}

/// Drop the `DataRequested` registration (shutdown, or before the next share)
/// and the sheet's hold.
pub fn unregister() {
    end_sheet();
    if let Some((m, token)) = REGISTERED.with(|r| r.borrow_mut().take()) {
        let _ = m.RemoveDataRequested(token);
    }
}

/// Open the item's folder in Explorer with the item selected.
pub fn show_in_folder(path: &Path) -> Result<()> {
    let name: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: a NUL-terminated path; the id list is ours to free.
    unsafe {
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        SHParseDisplayName(PCWSTR(name.as_ptr()), None::<&IBindCtx>, &mut pidl, 0, None)?;
        let r = SHOpenFolderAndSelectItems(pidl, None, 0);
        CoTaskMemFree(Some(pidl as *const _));
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tile_menu_offers_share_and_show_in_folder() {
        let m = menu(Language::En);
        assert_eq!(m.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(), ["Share…", "Show in folder"]);
        assert_eq!(choice(Some(m[0].id)), Some(Choice::Share));
        assert_eq!(choice(Some(m[1].id)), Some(Choice::ShowInFolder));
        assert_eq!(choice(None), None, "dismissed");
        assert_eq!(choice(Some(99)), None);
        assert_eq!(menu(Language::Vi)[1].text, "Hiện trong thư mục");
    }

    #[test]
    fn files_and_folders_become_storage_items() {
        use windows::Storage::StorageItemTypes;
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let dir = std::env::temp_dir().join(format!("22nd-share-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("note.txt");
        std::fs::write(&file, b"x").unwrap();
        let f = storage_item(&file).unwrap();
        assert!(f.IsOfType(StorageItemTypes::File).unwrap());
        assert_eq!(f.Name().unwrap().to_string(), "note.txt");
        let d = storage_item(&dir).unwrap();
        assert!(d.IsOfType(StorageItemTypes::Folder).unwrap());
        assert!(storage_item(&dir.join("missing.txt")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
