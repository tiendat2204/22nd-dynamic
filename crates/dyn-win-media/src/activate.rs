//! Bringing the now-playing source's window to the front (best effort).
//!
//! An AUMID can't be turned into a window directly, so top-level windows are
//! matched two ways: the window's own `System.AppUserModel.ID` (set by UWP /
//! packaged apps, browsers, Firefox), else the owning process's exe name
//! against the AUMID's name parts (`Spotify.exe`, `...!Spotify`, `MSEdge`).
//! For browsers the window whose title contains the track title (the active
//! tab) wins, so a multi-window browser raises the right one.
//!
//! Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/notifications.rs, modified 2026-12-08

use crate::names::strip_exe;
use crate::winrt::init_mta;
use windows::core::{BOOL, GUID, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, PROPERTYKEY};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, EnumWindows, GetForegroundWindow, GetWindowLongW,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
    SetForegroundWindow, ShowWindow, SwitchToThisWindow, ASFW_ANY, GWL_EXSTYLE, SW_RESTORE,
    WS_EX_TOOLWINDOW,
};

/// What activation knows about one top-level window.
#[derive(Debug, Clone)]
pub(crate) struct WinInfo {
    pub hwnd: isize,
    /// The window's own AppUserModelID, when it sets one.
    pub aumid: Option<String>,
    /// Owning process exe name, lowercase, without `.exe`.
    pub exe: Option<String>,
    pub title: String,
}

/// Lowercase exe-name stems an AUMID plausibly corresponds to.
pub(crate) fn exe_candidates(aumid: &str) -> Vec<String> {
    // Some apps report an exe path instead of an AUMID: use the file name.
    let aumid = aumid.rsplit(['\\', '/']).next().unwrap_or_default();
    let (package, app) = match aumid.split_once('!') {
        Some((p, a)) => (p, Some(a)),
        None => (aumid, None),
    };
    // ASCII-lowercase, like `window_exe`, so both sides compare the same way.
    let strip = |s: &str| strip_exe(s.trim()).to_ascii_lowercase();
    // `Contoso.CoolPlayer_8wekyb3d8bbwe` -> `coolplayer`;
    // `MSEdge.edgeprofile.Default` -> `msedge`
    let package_name = strip(package.split('_').next().unwrap_or_default());
    let mut parts = package_name.split('.');
    let (first, last) = (parts.next().unwrap_or_default(), package_name.rsplit('.').next().unwrap_or_default());
    let mut out = vec![last.to_owned(), first.to_owned(), package_name.clone()];
    out.extend(app.map(strip));
    let mut seen = Vec::new();
    out.retain(|s| {
        let keep = !s.is_empty() && s != "app" && !seen.contains(s);
        seen.push(s.clone());
        keep
    });
    out
}

/// Picks the window to raise: the window's own AUMID beats an exe-name match;
/// among equals the one showing `title` wins, else the topmost (first).
pub(crate) fn pick_window(wins: &[WinInfo], aumid: &str, title: &str) -> Option<isize> {
    let stems = exe_candidates(aumid);
    let strong = |w: &WinInfo| w.aumid.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(aumid));
    let medium = |w: &WinInfo| w.exe.as_deref().is_some_and(|e| stems.iter().any(|s| s == e));
    let needle = title.trim().to_lowercase();
    let shows_title = |w: &WinInfo| needle.chars().count() >= 3 && w.title.to_lowercase().contains(&needle);

    let tiers: [&dyn Fn(&WinInfo) -> bool; 2] = [&strong, &medium];
    tiers.iter().find_map(|is_member| {
        let members: Vec<&WinInfo> = wins.iter().filter(|w| is_member(w)).collect();
        members.iter().find(|w| shows_title(w)).or(members.first()).map(|w| w.hwnd)
    })
}

/// Raises the window behind `aumid` (see module docs). Blocking; call from a
/// helper thread.
pub(crate) fn activate(aumid: &str, title: &str) {
    init_mta();
    let wins = enumerate_windows();
    if let Some(hwnd) = pick_window(&wins, aumid, title) {
        unsafe { bring_to_front(HWND(hwnd as *mut _)) };
    }
}

pub(crate) fn enumerate_windows() -> Vec<WinInfo> {
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let out = unsafe { &mut *(lparam.0 as *mut Vec<WinInfo>) };
        if let Some(info) = unsafe { describe(hwnd) } {
            out.push(info);
        }
        BOOL(1)
    }
    let mut out: Vec<WinInfo> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut out as *mut _ as isize));
    }
    out
}

/// Visible, titled, non-tool top-level windows only.
unsafe fn describe(hwnd: HWND) -> Option<WinInfo> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return None;
        }
        if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
            return None;
        }
        let mut buf = [0u16; 512];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len <= 0 {
            return None;
        }
        Some(WinInfo {
            hwnd: hwnd.0 as isize,
            aumid: window_aumid(hwnd),
            exe: window_exe(hwnd),
            title: String::from_utf16_lossy(&buf[..len as usize]),
        })
    }
}

/// `System.AppUserModel.ID` of the window.
fn window_aumid(hwnd: HWND) -> Option<String> {
    const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid: 5,
    };
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        let value = store.GetValue(&PKEY_APP_USER_MODEL_ID).ok()?;
        let s = value.to_string();
        (!s.is_empty()).then_some(s)
    }
}

/// Lowercase exe name (no `.exe`) of the process owning the window.
fn window_exe(hwnd: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            .is_ok();
        let _ = CloseHandle(process);
        if !ok || len == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let file = path.rsplit('\\').next().unwrap_or(&path).to_ascii_lowercase();
        Some(file.strip_suffix(".exe").unwrap_or(&file).to_owned())
    }
}

/// Restores and foregrounds `hwnd`, working around the foreground lock by
/// briefly attaching to the foreground thread's input queue.
unsafe fn bring_to_front(hwnd: HWND) {
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return;
        }
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        SwitchToThisWindow(hwnd, true);
        let fg = GetForegroundWindow();
        let fg_thread = if fg.is_invalid() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let this_thread = GetCurrentThreadId();
        let attached = fg_thread != 0
            && fg_thread != this_thread
            && AttachThreadInput(this_thread, fg_thread, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(this_thread, fg_thread, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(hwnd: isize, aumid: Option<&str>, exe: Option<&str>, title: &str) -> WinInfo {
        WinInfo { hwnd, aumid: aumid.map(Into::into), exe: exe.map(Into::into), title: title.into() }
    }

    #[test]
    fn edge_profile_window_matches_the_msedge_session() {
        // Seen on a real machine: GSMTC says `MSEdge`, the window's own AUMID
        // is profile-qualified.
        let wins = [win(7, Some("MSEdge.edgeprofile.Default"), Some("msedge"), "Song - YouTube - Microsoft Edge")];
        assert_eq!(pick_window(&wins, "MSEdge", "Song"), Some(7));
    }

    #[test]
    fn exe_candidates_from_aumids() {
        assert_eq!(exe_candidates("Spotify.exe"), ["spotify"]);
        assert_eq!(exe_candidates("Chrome"), ["chrome"]);
        assert_eq!(exe_candidates("MSEdge"), ["msedge"]);
        assert_eq!(exe_candidates("308046B0AF4A39CB"), ["308046b0af4a39cb"]);
        let spotify = exe_candidates("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify");
        assert!(spotify.contains(&"spotify".to_string()), "{spotify:?}");
        assert!(spotify.contains(&"spotifymusic".to_string()), "{spotify:?}");
        // the generic "App" entry point says nothing about the exe
        let apple = exe_candidates("AppleInc.AppleMusicWin_nzyj5cx40ttqa!App");
        assert!(apple.contains(&"applemusicwin".to_string()), "{apple:?}");
        assert!(!apple.contains(&"app".to_string()), "{apple:?}");
        // a profile-qualified browser AUMID still names the browser exe
        assert!(exe_candidates("MSEdge.edgeprofile.Default").contains(&"msedge".to_string()));
        assert!(exe_candidates("Chrome.Canary").contains(&"chrome".to_string()));
        assert!(exe_candidates("").is_empty());
        // an exe path names the exe
        assert_eq!(exe_candidates(r"C:\Users\Admin\AppData\Local\CocCoc\Browser\Application\browser.exe"), ["browser"]);
    }

    #[test]
    fn exe_candidates_survive_non_ascii_input() {
        // 3-byte chars put byte offsets len-4 mid-character; must not panic.
        assert_eq!(exe_candidates("日本語"), ["日本語"]);
        assert_eq!(exe_candidates("é"), ["é"]);
        assert_eq!(exe_candidates("Nhạc.Sĩ_x!Ứng"), ["sĩ", "nhạc", "nhạc.sĩ", "Ứng"]);
        assert_eq!(exe_candidates("Ünï.EXE"), ["Ünï"]);
        assert_eq!(strip_exe("日本.exe"), "日本");
        assert_eq!(strip_exe("exe"), "exe");
    }

    #[test]
    fn window_aumid_beats_exe_match() {
        let wins = [
            win(1, None, Some("chrome"), "Other - Google Chrome"),
            win(2, Some("Chrome"), Some("something"), "Song - Google Chrome"),
        ];
        assert_eq!(pick_window(&wins, "Chrome", ""), Some(2));
    }

    #[test]
    fn exe_name_matches_when_the_window_has_no_aumid() {
        let wins = [win(1, None, Some("notepad"), "x"), win(2, None, Some("spotify"), "Artist - Song")];
        assert_eq!(pick_window(&wins, "Spotify.exe", "Song"), Some(2));
        assert_eq!(pick_window(&wins, "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", ""), Some(2));
    }

    #[test]
    fn browser_window_showing_the_track_wins() {
        let wins = [
            win(1, None, Some("msedge"), "Inbox - Mail - Microsoft Edge"),
            win(2, None, Some("msedge"), "Bohemian Rhapsody - YouTube - Microsoft Edge"),
        ];
        assert_eq!(pick_window(&wins, "MSEdge", "Bohemian Rhapsody"), Some(2));
        // title not found: the topmost matching window
        assert_eq!(pick_window(&wins, "MSEdge", "Unrelated Song"), Some(1));
        // title is case-insensitive
        assert_eq!(pick_window(&wins, "MSEdge", "bohemian rhapsody"), Some(2));
    }

    #[test]
    fn short_titles_are_not_used_for_matching() {
        let wins = [win(1, None, Some("chrome"), "A - Chrome"), win(2, None, Some("chrome"), "B")];
        assert_eq!(pick_window(&wins, "Chrome", "B"), Some(1));
    }

    #[test]
    fn nothing_matches_nothing() {
        let wins = [win(1, None, Some("notepad"), "x")];
        assert_eq!(pick_window(&wins, "Spotify.exe", "Song"), None);
        assert_eq!(pick_window(&[], "Spotify.exe", "Song"), None);
    }
}
