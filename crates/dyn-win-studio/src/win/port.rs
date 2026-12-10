//! About › Settings file: Export… and Import… (`dyn_settings::portable`).
//!
//! Export writes the settings (minus this PC's window positions and update
//! memory) to a file the user picks. Import reads one back leniently, lists
//! what would change and asks; on OK it reads the settings in use again
//! (asking again if the list changed meanwhile), keeps them as
//! `config.before-import.json` beside `config.json`, then applies the file's
//! values over them through the host (which saves them as usual). Export
//! never overwrites the live `config.json`.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use dyn_settings::i18n::t_in;
use dyn_settings::portable::{self, ImportError};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::util::wide;
use super::Studio;
use crate::model::{set_port_status, PortOp};

/// How many changes the confirm step lists before "…and N more".
const LIST: usize = 12;

/// Debug builds only: use this file instead of asking with a dialog (scripted checks).
fn scripted_file() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        std::env::var_os("DYN_STUDIO_PORT_FILE").map(PathBuf::from)
    } else {
        None
    }
}

/// Ask where to save (`save`) or what to open. `None`: cancelled.
fn pick(s: &Studio, save: bool) -> Option<PathBuf> {
    if let Some(p) = scripted_file() {
        return Some(p);
    }
    let mut buf = vec![0u16; 1024];
    if save {
        for (i, c) in portable::EXPORT_FILE_NAME.encode_utf16().enumerate() {
            buf[i] = c;
        }
    }
    let filter: Vec<u16> = "JSON (*.json)\0*.json\0*.*\0*.*\0\0".encode_utf16().collect();
    let ext = wide("json");
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: s.hwnd.get(),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        lpstrDefExt: PCWSTR(ext.as_ptr()),
        Flags: OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | if save { OFN_OVERWRITEPROMPT } else { OFN_FILEMUSTEXIST },
        ..Default::default()
    };
    let ok = unsafe { if save { GetSaveFileNameW(&mut ofn) } else { GetOpenFileNameW(&mut ofn) } }.as_bool();
    if !ok {
        return None;
    }
    let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn message(s: &Studio, text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let lang = s.lang.get();
    let caption = wide(t_in(lang, "port.group"));
    let text = wide(text);
    unsafe { MessageBoxW(Some(s.hwnd.get()), PCWSTR(text.as_ptr()), PCWSTR(caption.as_ptr()), style) }
}

/// Show `line` under the row and re-read the page.
fn report(s: &Rc<Studio>, op: PortOp, line: Option<String>) {
    set_port_status(op, line);
    super::window::sync(s);
}

pub fn export(s: &Rc<Studio>) {
    let Some(path) = pick(s, true) else { return };
    let lang = s.lang.get();
    // The copy leaves out this PC's state: never write it over the settings in use.
    if dyn_settings::config::default_path().is_some_and(|config| portable::is_same_file(&path, &config)) {
        message(s, t_in(lang, "port.export.live"), MB_OK | MB_ICONWARNING);
        return;
    }
    let host = s.host.borrow().clone();
    let text = portable::export_json(&(host.current)());
    let line = match std::fs::write(&path, text) {
        Ok(()) => t_in(lang, "port.exported").replace("{n}", &file_name(&path)),
        Err(e) => t_in(lang, "port.error").replace("{n}", &e.to_string()),
    };
    report(s, PortOp::Export, Some(line));
}

pub fn import(s: &Rc<Studio>) {
    let Some(path) = pick(s, false) else { return };
    let lang = s.lang.get();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => return report(s, PortOp::Import, Some(t_in(lang, "port.error").replace("{n}", &e.to_string()))),
    };
    let host = s.host.borrow().clone();
    // Ask about the settings as they are; once confirmed, read them again (the
    // island may have moved or a switch flipped while the question was open)
    // and ask again if the file would now change something else.
    let mut asked: Option<Vec<portable::Change>> = None;
    let (live, got) = loop {
        let live = (host.current)();
        let got = match portable::import(&live, &text) {
            Ok(got) => got,
            Err(ImportError::NotJson | ImportError::NotSettings) => {
                message(s, t_in(lang, "port.import.invalid"), MB_OK | MB_ICONWARNING);
                return;
            }
        };
        if got.changes.is_empty() {
            message(s, t_in(lang, "port.import.same"), MB_OK | MB_ICONINFORMATION);
            return;
        }
        if asked.as_ref() == Some(&got.changes) {
            break (live, got);
        }
        let question = format!(
            "{}\n\n{}",
            t_in(lang, "port.import.confirm").replace("{n}", &got.changes.len().to_string()),
            portable::summary(&got.changes, LIST, t_in(lang, "port.import.more")),
        );
        if message(s, &question, MB_OKCANCEL | MB_ICONQUESTION) != IDOK {
            return;
        }
        asked = Some(got.changes);
    };
    // Keep what is replaced: the settings in use now (the file may lag a pending save).
    let backup = dyn_settings::config::default_path().map(|config| {
        let to = portable::backup_path(&config);
        let saved = live.save_to(&to);
        (to, saved)
    });
    if let Some((_, Err(e))) = &backup {
        return report(s, PortOp::Import, Some(t_in(lang, "port.error").replace("{n}", &e.to_string())));
    }
    // The line in the language the import may have switched to.
    let lang = got.config.system.language;
    // Only the file's values, over the settings in use.
    (host.update)(Box::new(move |c| {
        if let Ok(got) = portable::import(c, &text) {
            *c = got.config;
        }
    }));
    let line = match backup {
        Some((to, _)) => t_in(lang, "port.imported").replace("{n}", &file_name(&to)),
        None => t_in(lang, "port.imported").replace("{n}", "\u{2014}"),
    };
    report(s, PortOp::Import, Some(line));
}
