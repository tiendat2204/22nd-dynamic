//! Social-tab scanner: unread counts from browser window titles and, via UI Automation,
//! from background tabs (`"(3) Instagram"`). Read-only: it only reads tab names.
//!
//! UIA traffic is kept small: only real browser processes are inspected (Electron apps
//! share Chromium's window class), the tab strip is found once per window with a walker
//! that never enters the web page's document, names come back in one cached batch, and
//! the focused browser window is skipped (its title is read with `GetWindowTextW`).

use crate::text::{contains_ascii_ci, parse_social_tab_unread, sanitize};
use crate::track::TabUnread;
use std::collections::{HashMap, HashSet};
use windows::core::{Interface, BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest,
    IUIAutomationCondition, IUIAutomationElement,
    IUIAutomationInvokePattern, IUIAutomationLegacyIAccessiblePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTreeWalker, TreeScope_Descendants,
    TreeScope_Element, UIA_ControlTypePropertyId, UIA_DocumentControlTypeId, UIA_InvokePatternId,
    UIA_LegacyIAccessiblePatternId, UIA_NamePropertyId, UIA_SelectionItemPatternId,
    UIA_TabControlTypeId, UIA_TabItemControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
};

/// Lowercase exe file name of the process owning `hwnd`.
pub(crate) fn window_exe_name(hwnd: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 300];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        Some(path.rsplit('\\').next().unwrap_or(&path).to_ascii_lowercase())
    }
}

/// A real web browser, not an Electron app that borrows Chromium's window class.
fn is_browser_exe(exe: &str) -> bool {
    matches!(
        exe,
        "chrome.exe"
            | "msedge.exe"
            | "browser.exe"
            | "coccoc.exe"
            | "brave.exe"
            | "opera.exe"
            | "vivaldi.exe"
            | "firefox.exe"
            | "zen.exe"
            | "arc.exe"
            | "floorp.exe"
            | "waterfox.exe"
    )
}

/// Chromium's or Firefox's top-level window class (Electron apps share Chromium's).
pub(crate) fn has_browser_class(hwnd: HWND) -> bool {
    let mut cls = [0u16; 48];
    let len = unsafe { GetClassNameW(hwnd, &mut cls) };
    let cls = &cls[..len.max(0) as usize];
    let is = |name: &str| cls.len() == name.len() && cls.iter().zip(name.bytes()).all(|(&a, b)| a == u16::from(b));
    is("Chrome_WidgetWin_1") || is("MozillaWindowClass")
}

/// A visible, titled top-level window of a real browser process. `cache` remembers per
/// window whether its process is a browser, so repeat calls make no process queries.
pub(crate) fn is_browser_window(hwnd: HWND, cache: &mut HashMap<isize, bool>) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || GetWindowTextLengthW(hwnd) <= 0 {
            return false;
        }
    }
    has_browser_class(hwnd)
        && *cache.entry(hwnd.0 as isize).or_insert_with(|| window_exe_name(hwnd).is_some_and(|e| is_browser_exe(&e)))
}

/// Visible, titled top-level Chromium / Firefox browser windows. `cache` remembers per
/// window whether its process is a browser, so repeat calls make no process queries.
pub(crate) fn collect_browser_windows(out: &mut Vec<HWND>, cache: &mut HashMap<isize, bool>) {
    out.clear();
    struct Ctx<'a> {
        wins: &'a mut Vec<HWND>,
        cache: &'a mut HashMap<isize, bool>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut Ctx<'_>) };
        if is_browser_window(hwnd, ctx.cache) {
            ctx.wins.push(hwnd);
        }
        BOOL(1)
    }
    let mut ctx = Ctx { wins: out, cache };
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut ctx as *mut _ as isize));
    }
    if cache.len() > 64 {
        cache.retain(|&h, _| unsafe { IsWindow(Some(HWND(h as *mut _))).as_bool() });
    }
}

/// UIA objects built once, plus a per-window cache of the tab strip (`None` = the window
/// has none, e.g. a popup or an installed web app).
pub(crate) struct UiaTabScanner {
    uia: IUIAutomation,
    tab_item_cond: IUIAutomationCondition,
    no_doc_walker: Option<IUIAutomationTreeWalker>,
    name_cache_req: Option<IUIAutomationCacheRequest>,
    tab_strip_cache: HashMap<isize, Option<IUIAutomationElement>>,
}

impl UiaTabScanner {
    /// Needs COM initialised on the calling thread.
    pub fn new() -> Option<Self> {
        unsafe {
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
                .ok()?;
            // A busy browser UI thread must not stall the scan for seconds.
            if let Ok(uia2) = uia.cast::<IUIAutomation2>() {
                let _ = uia2.SetConnectionTimeout(250);
                let _ = uia2.SetTransactionTimeout(400);
            }
            let tab_item_cond = uia
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_TabItemControlTypeId.0))
                .ok()?;
            // Walks the browser chrome only, never the web page's document.
            let no_doc_walker = (|| {
                let doc = uia
                    .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_DocumentControlTypeId.0))
                    .ok()?;
                let not_doc = uia.CreateNotCondition(&doc).ok()?;
                uia.CreateTreeWalker(&not_doc).ok()
            })();
            // Fetches every tab's name in one cross-process call.
            let name_cache_req = (|| {
                let req = uia.CreateCacheRequest().ok()?;
                req.AddProperty(UIA_NamePropertyId).ok()?;
                req.SetTreeScope(TreeScope_Element).ok()?;
                Some(req)
            })();
            Some(Self { uia, tab_item_cond, no_doc_walker, name_cache_req, tab_strip_cache: HashMap::new() })
        }
    }

    /// The tab items under a tab-strip container, with their names. `FindAll` (names in
    /// one cached batch) first; Chromium sometimes answers it with nothing for a strip whose
    /// tabs the tree walker does see (seen live on Edge), so walk the strip as a fallback.
    fn tabs_of(&self, strip: &IUIAutomationElement) -> Vec<(IUIAutomationElement, String)> {
        let found = unsafe {
            match &self.name_cache_req {
                Some(req) => strip.FindAllBuildCache(TreeScope_Descendants, &self.tab_item_cond, req).ok().map(|a| (a, true)),
                None => strip.FindAll(TreeScope_Descendants, &self.tab_item_cond).ok().map(|a| (a, false)),
            }
        };
        let mut out = Vec::new();
        if let Some((arr, cached)) = found {
            unsafe {
                for i in 0..arr.Length().unwrap_or(0) {
                    let Ok(el) = arr.GetElement(i) else { continue };
                    let name = if cached { el.CachedName() } else { el.CurrentName() };
                    if let Ok(name) = name {
                        out.push((el, name.to_string()));
                    }
                }
            }
        }
        if out.is_empty() {
            self.walk_tabs(strip, &mut out);
        }
        out
    }

    /// Tab items among the strip's descendants (3 levels, bounded), via the tree walker.
    fn walk_tabs(&self, strip: &IUIAutomationElement, out: &mut Vec<(IUIAutomationElement, String)>) {
        let Some(walker) = self.no_doc_walker.as_ref() else { return };
        let mut stack = vec![(strip.clone(), 0u8)];
        let mut visited = 0u32;
        unsafe {
            while let Some((el, depth)) = stack.pop() {
                let Ok(mut child) = walker.GetFirstChildElement(&el) else { continue };
                loop {
                    visited += 1;
                    if visited > 256 {
                        return;
                    }
                    if child.CurrentControlType().ok() == Some(UIA_TabItemControlTypeId) {
                        if let Ok(name) = child.CurrentName() {
                            out.push((child.clone(), name.to_string()));
                        }
                    } else if depth < 2 {
                        stack.push((child.clone(), depth + 1));
                    }
                    match walker.GetNextSiblingElement(&child) {
                        Ok(next) => child = next,
                        Err(_) => break,
                    }
                }
            }
        }
    }

    /// The window's tab strip and its tabs: Edge has several tab-bar containers, some
    /// empty or nesting the real one, so up to 4 are tried.
    fn find_tabs(&self, hwnd: HWND) -> Option<(IUIAutomationElement, Vec<(IUIAutomationElement, String)>)> {
        let root = unsafe { self.uia.ElementFromHandle(hwnd) }.ok()?;
        let mut tabs = Vec::new();
        let strip = self.find_tab_strip(&root, 112, 4, |el| {
            tabs = self.tabs_of(el);
            !tabs.is_empty()
        })?;
        Some((strip, tabs))
    }

    /// Bounded shallow search of the browser chrome for tab-strip containers. `accept`
    /// returns true to stop at a container; at most `max_strips` are offered.
    fn find_tab_strip(
        &self,
        root: &IUIAutomationElement,
        max_visit: u32,
        max_strips: u8,
        mut accept: impl FnMut(&IUIAutomationElement) -> bool,
    ) -> Option<IUIAutomationElement> {
        let walker = self.no_doc_walker.as_ref()?;
        let mut stack: Vec<(IUIAutomationElement, u8)> = vec![(root.clone(), 0)];
        let (mut visited, mut strips) = (0u32, 0u8);
        unsafe {
            while let Some((el, depth)) = stack.pop() {
                visited += 1;
                if visited > max_visit {
                    break;
                }
                if depth > 0 && el.CurrentControlType().ok() == Some(UIA_TabControlTypeId) {
                    if accept(&el) {
                        return Some(el);
                    }
                    strips += 1;
                    if strips >= max_strips {
                        break;
                    }
                    // A strip without tabs may hold the real one (Edge nests them).
                }
                if depth >= 10 {
                    continue;
                }
                let Ok(mut child) = walker.GetFirstChildElement(&el) else { continue };
                let mut siblings = 0u32;
                loop {
                    siblings += 1;
                    if siblings <= 16 {
                        stack.push((child.clone(), depth + 1));
                    }
                    match walker.GetNextSiblingElement(&child) {
                        Ok(next) => child = next,
                        Err(_) => break,
                    }
                }
            }
        }
        None
    }

    fn scan_window_tabs(&mut self, hwnd: HWND, seen: &mut HashSet<(isize, &'static str)>, found: &mut Vec<TabUnread>) {
        let h = hwnd.0 as isize;
        let names = match self.tab_strip_cache.get(&h) {
            Some(None) => return,
            Some(Some(strip)) => self.tabs_of(strip),
            None => {
                // `None` is cached too: popups and installed web apps have no strip.
                let (strip, tabs) = self.find_tabs(hwnd).unzip();
                self.tab_strip_cache.insert(h, strip);
                let Some(tabs) = tabs else { return };
                tabs
            }
        };
        if names.is_empty() {
            // A stale strip (the browser rebuilt its UI): find it again next time.
            self.tab_strip_cache.remove(&h);
            return;
        }
        for (_, name) in names {
            if !name.starts_with('(') {
                continue;
            }
            if let Some(u) = parse_social_tab_unread(&name) {
                if seen.insert((h, u.brand)) {
                    found.push(TabUnread { window: h, brand: u.brand, count: u.count, title: sanitize(&u.title, 120) });
                }
            }
        }
    }

    /// Raw tab names of a window (live diagnostics).
    #[cfg(test)]
    pub fn debug_tab_names(&self, hwnd: HWND) -> Vec<String> {
        self.find_tabs(hwnd).map(|(_, t)| t.into_iter().map(|(_, n)| n).collect()).unwrap_or_default()
    }

    fn prune_closed_windows(&mut self, live: &[HWND]) {
        self.tab_strip_cache.retain(|&h, _| live.iter().any(|w| w.0 as isize == h));
    }

    /// Selects the first tab whose name contains `hint` (Select, else Invoke, else the
    /// legacy default action). True when one was activated.
    pub fn select_tab(&self, hwnd: HWND, hint: &str) -> bool {
        if hint.is_empty() {
            return false;
        }
        let Some((_, tabs)) = self.find_tabs(hwnd) else { return false };
        tabs.iter().any(|(el, name)| contains_ascii_ci(name, hint) && unsafe { activate_tab(el) })
    }
}

unsafe fn activate_tab(tab: &IUIAutomationElement) -> bool {
    unsafe {
        if let Ok(p) = tab.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
            if p.Select().is_ok() {
                return true;
            }
        }
        if let Ok(p) = tab.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
            if p.Invoke().is_ok() {
                return true;
            }
        }
        if let Ok(p) = tab.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId) {
            if p.DoDefaultAction().is_ok() {
                return true;
            }
        }
    }
    false
}

/// Unread counts from every browser window's title, then (when a scanner is available)
/// from the background tabs of every browser window except the focused one.
pub(crate) fn scan_all_social_tabs(wins: &[HWND], scanner: Option<&mut UiaTabScanner>) -> Vec<TabUnread> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut buf = [0u16; 256];
    for &hwnd in wins {
        let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
        if len >= 6 && buf[0] == u16::from(b'(') {
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            if let Some(u) = parse_social_tab_unread(&title) {
                let h = hwnd.0 as isize;
                if seen.insert((h, u.brand)) {
                    found.push(TabUnread { window: h, brand: u.brand, count: u.count, title: sanitize(&u.title, 120) });
                }
            }
        }
    }
    if let Some(s) = scanner {
        s.prune_closed_windows(wins);
        let fg = unsafe { GetForegroundWindow() };
        for &hwnd in wins {
            // The focused window's active tab was read above; don't contend with its UI
            // thread. A minimized window can still be the foreground one: scan it.
            if hwnd != fg || unsafe { IsIconic(hwnd) }.as_bool() {
                s.scan_window_tabs(hwnd, &mut seen, &mut found);
            }
        }
    }
    found
}
