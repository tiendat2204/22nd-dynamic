//! OLE drag and drop for the Shelf.
//!
//! * **In**: an `IDropTarget` registered on the island's hit window accepts
//!   file drags (`CF_HDROP`). The sink hears when a drag enters and leaves (the
//!   island expands to the Shelf while one hovers) and gets the dropped paths.
//! * **Out**: a tile can be dragged out of the island with `DoDragDrop`; the
//!   data object comes from the shell (`SHCreateDataObject`), so it carries
//!   `CF_HDROP` and the shell id list every drop target understands. Copy only:
//!   the shelf never moves or deletes a file.

use std::cell::Cell;
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::rc::Weak;

use windows::core::{implement, Ref, Result, BOOL, PCWSTR};
use windows::Win32::Foundation::{
    DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, E_OUTOFMEMORY, HWND, POINTL, S_OK,
};
use windows::Win32::System::Com::{
    CoTaskMemFree, IBindCtx, IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL,
};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, IDropTarget, IDropTarget_Impl, OleInitialize, RegisterDragDrop,
    ReleaseStgMedium, RevokeDragDrop, CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    DragQueryFileW, ILClone, ILFindLastID, ILFree, ILRemoveLastID, SHCreateDataObject, SHParseDisplayName, HDROP,
};

/// Who hears about file drags over the island.
pub trait DropSink {
    /// A file drag entered. Return whether to take it (the shelf's own tiles
    /// dragged back over the island are not).
    fn enter(&self) -> bool;
    /// The drag left without dropping.
    fn leave(&self);
    /// Files were dropped.
    fn dropped(&self, paths: Vec<PathBuf>);
}

fn hdrop_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

/// The data object offers a list of files.
pub fn has_files(data: &IDataObject) -> bool {
    unsafe { data.QueryGetData(&hdrop_format()) == S_OK }
}

/// The file paths in a `CF_HDROP` data object (empty if it has none).
pub fn dropped_paths(data: &IDataObject) -> Vec<PathBuf> {
    unsafe {
        let Ok(mut medium) = data.GetData(&hdrop_format()) else { return Vec::new() };
        let hdrop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(hdrop, u32::MAX, None);
        let mut paths = Vec::with_capacity(count as usize);
        for i in 0..count {
            let len = DragQueryFileW(hdrop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            let got = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
            paths.push(PathBuf::from(OsString::from_wide(&buf[..got.min(len)])));
        }
        ReleaseStgMedium(&mut medium);
        paths
    }
}

// ------------------------------------------------------------------ drop target

#[implement(IDropTarget)]
struct DropTarget {
    sink: Weak<dyn DropSink>,
    /// The drag in flight is taken (set on enter).
    accepting: Cell<bool>,
}

impl DropTarget {
    /// Answer the drag's allowed effects (in `*out`): a copy when we take it and
    /// the source allows copying, else none.
    fn effect(&self, out: *mut DROPEFFECT) {
        if !out.is_null() {
            unsafe {
                let copy_allowed = (*out).0 & DROPEFFECT_COPY.0 != 0;
                *out = if self.accepting.get() && copy_allowed { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
            }
        }
    }
}

impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let files = data.as_ref().is_some_and(has_files);
        let copy_allowed = !effect.is_null() && unsafe { (*effect).0 & DROPEFFECT_COPY.0 != 0 };
        let take = files && copy_allowed && self.sink.upgrade().is_some_and(|s| s.enter());
        self.accepting.set(take);
        self.effect(effect);
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.effect(effect);
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if self.accepting.replace(false) {
            if let Some(s) = self.sink.upgrade() {
                s.leave();
            }
        }
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let taking = self.accepting.replace(false);
        let paths = if taking { data.as_ref().map(dropped_paths).unwrap_or_default() } else { Vec::new() };
        unsafe {
            if !effect.is_null() {
                *effect = if paths.is_empty() { DROPEFFECT_NONE } else { DROPEFFECT_COPY };
            }
        }
        if let Some(s) = self.sink.upgrade() {
            if paths.is_empty() {
                if taking {
                    s.leave();
                }
            } else {
                s.dropped(paths);
            }
        }
        Ok(())
    }
}

/// Make `hwnd` a drop target for file drags, reporting to `sink`.
/// Call on the UI thread (the one that pumps messages).
pub fn register(hwnd: HWND, sink: Weak<dyn DropSink>) -> Result<()> {
    unsafe {
        // The Composition dispatcher may have set COM up as an STA already;
        // OLE needs the same apartment, so this only adds the OLE layer.
        let _ = OleInitialize(None);
        let target: IDropTarget = DropTarget { sink, accepting: Cell::new(false) }.into();
        RegisterDragDrop(hwnd, &target)
    }
}

pub fn revoke(hwnd: HWND) {
    unsafe {
        let _ = RevokeDragDrop(hwnd);
    }
}

// ------------------------------------------------------------------ drag source

#[implement(IDropSource)]
struct DragSource;

impl IDropSource_Impl for DragSource_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> windows::core::HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys & MK_LBUTTON == MODIFIERKEYS_FLAGS(0) {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _effect: DROPEFFECT) -> windows::core::HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// A shell data object for `path`: `CF_HDROP` plus the shell id list.
pub fn file_data_object(path: &Path) -> Result<IDataObject> {
    let name: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    unsafe {
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        SHParseDisplayName(PCWSTR(name.as_ptr()), None::<&IBindCtx>, &mut pidl, 0, None)?;
        // The data object wants the parent folder and the single-level child
        // (`SHParseDisplayName` gives the whole absolute list).
        let child = ILFindLastID(pidl);
        let parent = ILClone(pidl);
        let data = if parent.is_null() {
            Err(windows::core::Error::from_hresult(E_OUTOFMEMORY))
        } else {
            let _ = ILRemoveLastID(Some(parent));
            SHCreateDataObject::<_, IDataObject>(Some(parent as *const ITEMIDLIST), Some(&[child as *const ITEMIDLIST]), None::<&IDataObject>)
        };
        ILFree(Some(parent as *const ITEMIDLIST));
        CoTaskMemFree(Some(pidl as *const c_void));
        data
    }
}

/// Drag `path` out of the island (copy only). Blocks until the drop or cancel;
/// returns whether a target took the file.
pub fn drag_out(path: &Path) -> Result<bool> {
    let data = file_data_object(path)?;
    let source: IDropSource = DragSource.into();
    let mut effect = DROPEFFECT_NONE;
    let hr = unsafe { DoDragDrop(&data, &source, DROPEFFECT_COPY, &mut effect) };
    if hr == DRAGDROP_S_DROP {
        Ok(effect != DROPEFFECT_NONE)
    } else if hr == DRAGDROP_S_CANCEL {
        Ok(false)
    } else {
        hr.ok()?;
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

    fn init() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let _ = OleInitialize(None);
        }
    }

    fn temp_file(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("22nd-dnd-{tag}-{}.txt", std::process::id()));
        std::fs::write(&p, b"x").unwrap();
        p
    }

    #[test]
    fn a_shell_data_object_carries_the_file_as_hdrop() {
        init();
        let f = temp_file("hdrop");
        let data = file_data_object(&f).unwrap();
        assert!(has_files(&data));
        let paths = dropped_paths(&data);
        assert_eq!(paths.len(), 1);
        // The shell may hand back the long form of a short (8.3) temp path
        // (CI runners' `RUNNER~1`): compare the resolved files.
        let same = |p: &Path| std::fs::canonicalize(p).unwrap().to_string_lossy().to_lowercase();
        assert_eq!(same(&paths[0]), same(&f));
        std::fs::remove_file(&f).unwrap();
    }

    #[test]
    fn a_missing_file_has_no_data_object() {
        init();
        assert!(file_data_object(Path::new("C:\\no\\such\\dir\\x.txt")).is_err());
    }

    #[derive(Default)]
    struct Log(std::cell::RefCell<Vec<String>>, Cell<bool>);

    impl DropSink for Log {
        fn enter(&self) -> bool {
            self.0.borrow_mut().push("enter".into());
            !self.1.get()
        }
        fn leave(&self) {
            self.0.borrow_mut().push("leave".into());
        }
        fn dropped(&self, paths: Vec<PathBuf>) {
            self.0.borrow_mut().push(format!("drop {}", paths.len()));
        }
    }

    fn target(sink: &std::rc::Rc<Log>) -> IDropTarget {
        let weak: Weak<dyn DropSink> = std::rc::Rc::downgrade(sink) as Weak<dyn DropSink>;
        DropTarget { sink: weak, accepting: Cell::new(false) }.into()
    }

    fn point() -> POINTL {
        POINTL { x: 0, y: 0 }
    }

    #[test]
    fn the_target_takes_a_file_drag_and_reports_the_drop() {
        init();
        let f = temp_file("target");
        let data = file_data_object(&f).unwrap();
        let sink = std::rc::Rc::new(Log::default());
        let t = target(&sink);
        unsafe {
            let mut effect = DROPEFFECT_COPY;
            t.DragEnter(&data, MODIFIERKEYS_FLAGS(0), point(), &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
            effect = DROPEFFECT_COPY;
            t.DragOver(MODIFIERKEYS_FLAGS(0), point(), &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
            // A source that does not allow copying gets no effect.
            effect = DROPEFFECT_NONE;
            t.DragOver(MODIFIERKEYS_FLAGS(0), point(), &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_NONE);
            t.Drop(&data, MODIFIERKEYS_FLAGS(0), point(), &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
        }
        assert_eq!(*sink.0.borrow(), ["enter", "drop 1"]);
        std::fs::remove_file(&f).unwrap();
    }

    #[test]
    fn leaving_reports_once_and_a_refused_drag_gets_no_effect() {
        init();
        let f = temp_file("leave");
        let data = file_data_object(&f).unwrap();
        let sink = std::rc::Rc::new(Log::default());
        let t = target(&sink);
        unsafe {
            let mut effect = DROPEFFECT_COPY;
            t.DragEnter(&data, MODIFIERKEYS_FLAGS(0), point(), &mut effect).unwrap();
            t.DragLeave().unwrap();
            t.DragLeave().unwrap(); // a second leave is not reported
            assert_eq!(*sink.0.borrow(), ["enter", "leave"]);

            // The sink refuses (the shelf's own drag): no copy effect, no events.
            sink.1.set(true);
            sink.0.borrow_mut().clear();
            effect = DROPEFFECT_COPY;
            t.DragEnter(&data, MODIFIERKEYS_FLAGS(0), point(), &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_NONE);
            t.DragLeave().unwrap();
            assert_eq!(*sink.0.borrow(), ["enter"]);
        }
        std::fs::remove_file(&f).unwrap();
    }

    /// Real OLE end to end on a window of the test's own: the file goes out
    /// through `drag_out` and in through the registered drop target, with no
    /// mouse button involved (the real, released button ends the drag at once).
    /// The pointer is parked over the test window for the drop and put back
    /// afterwards, so this is run by hand:
    /// `cargo test -p app-win real_ole -- --ignored`.
    #[test]
    #[ignore = "moves the mouse pointer for a moment"]
    fn real_ole_drag_and_drop_between_two_halves_of_the_app() {
        use windows::core::w;
        use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, RegisterClassW, SetCursorPos,
            WindowFromPoint, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
        };
        extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        init();
        let f = temp_file("real-ole");
        let sink = std::rc::Rc::new(Log::default());
        unsafe {
            // (A STATIC control is click-through, so it would never be "under the pointer".)
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: w!("22ndDnd.Test"), ..Default::default() });
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                w!("22ndDnd.Test"),
                w!("22nd dnd test"),
                WS_POPUP | WS_VISIBLE,
                300,
                300,
                240,
                160,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let weak: Weak<dyn DropSink> = std::rc::Rc::downgrade(&sink) as Weak<dyn DropSink>;
            register(hwnd, weak).unwrap();

            let mut before = POINT::default();
            GetCursorPos(&mut before).unwrap();
            let over = POINT { x: 400, y: 380 };
            SetCursorPos(over.x, over.y).unwrap();
            // Only go on if the test window is really what is under the pointer:
            // a drop on any other window would hand it the file.
            let safe = WindowFromPoint(over) == hwnd;
            let outcome = if safe { drag_out(&f) } else { Ok(false) };
            SetCursorPos(before.x, before.y).unwrap();
            revoke(hwnd);
            let _ = DestroyWindow(hwnd);

            assert!(safe, "the test window was not under the pointer; nothing was dragged");
            assert!(outcome.unwrap(), "drag_out reported no drop");
        }
        assert_eq!(*sink.0.borrow(), ["enter", "drop 1"]);
        std::fs::remove_file(&f).unwrap();
    }
}
