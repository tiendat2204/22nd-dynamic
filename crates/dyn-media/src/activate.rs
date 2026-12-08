//! Bringing the now-playing source app (and, for browsers, the matching tab)
//! to the front.

use crate::applescript::osascript;
use std::process::{Command, Stdio};

const SAFARI: &str = r#"on run argv
  set q to item 1 of argv
  tell application id "com.apple.Safari"
    repeat with w in windows
      repeat with t in tabs of w
        if name of t contains q then
          set current tab of w to t
          set index of w to 1
          activate
          return "ok"
        end if
      end repeat
    end repeat
  end tell
  return "none"
end run"#;

fn chromium_script(bundle_id: &str) -> String {
    format!(
        r#"on run argv
  set q to item 1 of argv
  tell application id "{bundle_id}"
    repeat with w in windows
      set i to 0
      repeat with t in tabs of w
        set i to i + 1
        if title of t contains q then
          set active tab index of w to i
          set index of w to 1
          activate
          return "ok"
        end if
      end repeat
    end repeat
  end tell
  return "none"
end run"#
    )
}

const ARC: &str = r#"on run argv
  set q to item 1 of argv
  tell application id "company.thebrowser.Browser"
    repeat with w in windows
      repeat with t in tabs of w
        if title of t contains q then
          tell t to select
          activate
          return "ok"
        end if
      end repeat
    end repeat
  end tell
  return "none"
end run"#;

/// Tab-selection AppleScript for supported browsers (takes the title as argv 1).
pub fn tab_script(bundle_id: &str) -> Option<String> {
    match bundle_id {
        "com.apple.Safari" | "com.apple.SafariTechnologyPreview" => {
            Some(SAFARI.replace("com.apple.Safari", bundle_id))
        }
        "company.thebrowser.Browser" => Some(ARC.to_owned()),
        b if b.starts_with("com.google.Chrome")
            || b.starts_with("com.brave.Browser")
            || b.starts_with("com.microsoft.edgemac") =>
        {
            Some(chromium_script(b))
        }
        _ => None,
    }
}

/// Media played by WebKit's GPU helper without a parent id is almost always Safari.
pub fn normalize_bundle(bundle_id: &str) -> &str {
    if bundle_id.starts_with("com.apple.WebKit") {
        "com.apple.Safari"
    } else {
        bundle_id
    }
}

/// Blocking: selects the matching browser tab (best effort) and fronts the app.
pub fn activate(bundle_id: &str, title: &str) {
    let bundle_id = normalize_bundle(bundle_id);
    if bundle_id.is_empty() {
        return;
    }
    if !title.trim().is_empty() {
        if let Some(script) = tab_script(bundle_id) {
            if osascript(&script, &[title.trim()]).is_some_and(|o| o.trim() == "ok") {
                return;
            }
        }
    }
    let _ = Command::new("/usr/bin/open")
        .args(["-b", bundle_id])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_scripts() {
        assert!(tab_script("com.apple.Safari").unwrap().contains("current tab"));
        assert!(tab_script("com.google.Chrome").unwrap().contains("active tab index"));
        assert!(tab_script("com.brave.Browser").unwrap().contains("com.brave.Browser"));
        assert!(tab_script("com.microsoft.edgemac").is_some());
        assert!(tab_script("company.thebrowser.Browser").unwrap().contains("select"));
        assert!(tab_script("com.spotify.client").is_none());
        assert_eq!(normalize_bundle("com.apple.WebKit.GPU"), "com.apple.Safari");
    }
}
