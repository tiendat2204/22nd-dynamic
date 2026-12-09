//! The YouTube video id of the browser tab behind a media session: the
//! browser window showing the track (its title names YouTube and the track,
//! so it is the active tab) is read over UI Automation — only its address
//! bar's value, walking the browser chrome and never the page (`Document`)
//! content; nothing is clicked or focused.

use crate::activate::{enumerate_windows, exe_candidates};
use crate::names::is_browser_aumid;
use crate::winrt::init_mta;
use dyn_media::youtube::{tab_shows_track, video_id_from_url};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTreeWalker, IUIAutomationValuePattern,
    UIA_ControlTypePropertyId, UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_ValuePatternId,
};

/// How far the chrome walk goes (depth, elements, children per element).
const MAX_DEPTH: u8 = 12;
const MAX_VISITED: u32 = 200;
const MAX_CHILDREN: u32 = 24;

/// The video id of the YouTube tab playing `title` in the browser with
/// this AUMID, if a window of it shows that tab. Blocking (UI Automation
/// calls into the browser); call from a helper thread.
pub fn video_id(aumid: &str, title: &str) -> Option<String> {
    if !is_browser_aumid(aumid) {
        return None;
    }
    init_mta();
    let stems = exe_candidates(aumid);
    let windows: Vec<isize> = enumerate_windows()
        .into_iter()
        .filter(|w| {
            let ours = w.aumid.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(aumid))
                || w.exe.as_deref().is_some_and(|e| stems.iter().any(|s| s == e));
            ours && tab_shows_track(&w.title, title)
        })
        .map(|w| w.hwnd)
        .collect();
    if windows.is_empty() {
        return None;
    }
    unsafe {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let doc = uia
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_DocumentControlTypeId.0))
            .ok()?;
        let walker = uia.CreateTreeWalker(&uia.CreateNotCondition(&doc).ok()?).ok()?;
        windows.into_iter().find_map(|hwnd| {
            let root = uia.ElementFromHandle(HWND(hwnd as *mut _)).ok()?;
            address_bar_id(&walker, &root)
        })
    }
}

/// Depth-first over the chrome (bounded): the first edit field whose value
/// is a YouTube video URL.
unsafe fn address_bar_id(walker: &IUIAutomationTreeWalker, root: &IUIAutomationElement) -> Option<String> {
    let mut stack: Vec<(IUIAutomationElement, u8)> = vec![(root.clone(), 0)];
    let mut visited = 0u32;
    while let Some((el, depth)) = stack.pop() {
        visited += 1;
        if visited > MAX_VISITED {
            break;
        }
        unsafe {
            if depth > 0 && el.CurrentControlType().ok() == Some(UIA_EditControlTypeId) {
                let value = el
                    .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    .and_then(|p| p.CurrentValue())
                    .map(|v| v.to_string());
                if let Some(id) = value.ok().and_then(|v| video_id_from_url(&v)) {
                    return Some(id);
                }
            }
            if depth >= MAX_DEPTH {
                continue;
            }
            let Ok(mut child) = walker.GetFirstChildElement(&el) else { continue };
            let mut kids = Vec::new();
            loop {
                if (kids.len() as u32) < MAX_CHILDREN {
                    kids.push((child.clone(), depth + 1));
                }
                match walker.GetNextSiblingElement(&child) {
                    Ok(next) => child = next,
                    Err(_) => break,
                }
            }
            // Visit the first child first (the toolbar comes before the page).
            stack.extend(kids.into_iter().rev());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_browser_sessions_are_looked_up() {
        assert_eq!(video_id("Spotify.exe", "Some Song"), None);
        assert_eq!(video_id("", ""), None);
    }

    /// Manual: with a YouTube tab playing, `DYN_YT_AUMID` (e.g. `Chrome`,
    /// `MSEdge`) and `DYN_YT_TITLE` (the track title) set:
    /// `cargo test -p dyn-win-media -- --ignored youtube --nocapture`.
    #[test]
    #[ignore]
    fn reads_the_playing_tab() {
        let aumid = std::env::var("DYN_YT_AUMID").unwrap_or_else(|_| "Chrome".into());
        let title = std::env::var("DYN_YT_TITLE").unwrap_or_default();
        println!("video id: {:?}", video_id(&aumid, &title));
    }
}
