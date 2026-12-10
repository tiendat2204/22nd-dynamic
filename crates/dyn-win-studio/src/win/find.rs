//! Studio search: the field at the top of the navigation strip.
//!
//! Typing replaces the section list with the matching rows ("Title" over
//! "Page › Group", [`dyn_settings::search`]); picking one opens its page and
//! rings the row for a moment (`pane::flash_row`). An empty field brings the
//! sections back. The index is built on the first keystroke and only while
//! the window is open; nothing runs between keystrokes.

use dyn_settings::config::Language;
use dyn_settings::search::Index;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Controls::{SetWindowTheme, EM_SETCUEBANNER, EM_SETLIMITTEXT};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::edit;
use super::util::{send, wide};
use super::Studio;
use crate::model::{search_index, Target};

/// Most rows a search lists.
const MAX_HITS: usize = 40;

pub struct Hit {
    pub target: Target,
    pub title: String,
    /// "Island › Show".
    pub path: String,
}

#[derive(Default)]
pub struct Find {
    pub query: String,
    pub hits: Vec<Hit>,
    index: Option<(Language, Index<Target>)>,
}

impl Find {
    /// The list shows search results (the field holds more than spaces).
    pub fn active(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// Search again (new text, or the same text in a new language).
    fn run(&mut self, lang: Language) {
        self.hits.clear();
        if !self.active() {
            return;
        }
        if self.index.as_ref().is_none_or(|(l, _)| *l != lang) {
            self.index = Some((lang, search_index(lang)));
        }
        if let Some((_, index)) = &self.index {
            self.hits = index
                .search(&self.query, MAX_HITS)
                .into_iter()
                .map(|e| Hit { target: e.target, title: e.title.clone(), path: e.path() })
                .collect();
        }
    }
}

/// The search field (a child of the main window, created before the list so
/// Tab reaches it first).
pub fn create(s: &Studio, parent: HWND, hinstance: windows::Win32::Foundation::HINSTANCE) {
    let h = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32),
            0,
            0,
            10,
            10,
            Some(parent),
            None,
            Some(hinstance),
            None,
        )
        .unwrap_or_default()
    };
    if h.0.is_null() {
        return;
    }
    unsafe {
        let _ = SetWindowTheme(h, w!("DarkMode_CFD"), PCWSTR::null());
    }
    send(h, EM_SETLIMITTEXT, 60, 0);
    s.search.set(h);
    relabel(s);
}

/// Font and placeholder for the current language / DPI.
pub fn relabel(s: &Studio) {
    let h = s.search.get();
    if h.0.is_null() {
        return;
    }
    let fonts = s.fonts.borrow().clone();
    send(h, WM_SETFONT, fonts.nav.0 as usize, 1);
    let cue = wide(dyn_settings::i18n::t_in(s.lang.get(), "studio.search"));
    // Keep the placeholder while the field has focus (it is empty then too).
    send(h, EM_SETCUEBANNER, 1, cue.as_ptr() as isize);
}

/// The field's text changed: search, and show the results (or the sections).
pub fn on_change(s: &Studio) {
    let q = edit::text(s.search.get());
    let lang = s.lang.get();
    {
        let mut f = s.find.borrow_mut();
        if f.query == q {
            return;
        }
        f.query = q;
        f.run(lang);
    }
    super::window::fill_nav(s);
}

/// Search again in the current language (after a language change).
pub fn rerun(s: &Studio) {
    let lang = s.lang.get();
    s.find.borrow_mut().run(lang);
}

pub fn active(s: &Studio) -> bool {
    s.find.borrow().active()
}

/// Empty the field (the sections come back) and keep the keyboard in it.
pub fn clear(s: &Studio) {
    let h = s.search.get();
    if h.0.is_null() {
        return;
    }
    edit::set_text(h, "");
    on_change(s);
    unsafe {
        let _ = SetFocus(Some(h));
    }
}

/// Put the keyboard in the field, its text selected (Ctrl+F).
pub fn focus(s: &Studio) {
    let h = s.search.get();
    if h.0.is_null() {
        return;
    }
    unsafe {
        let _ = SetFocus(Some(h));
    }
    send(h, windows::Win32::UI::Controls::EM_SETSEL, 0, -1);
}

/// Where hit `i` leads, if there is one.
pub fn target(s: &Studio, i: usize) -> Option<Target> {
    s.find.borrow().hits.get(i).map(|h| h.target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::Section;

    #[test]
    fn a_query_lists_rows_and_an_empty_one_lists_nothing() {
        let mut f = Find { query: "second activity".into(), ..Default::default() };
        f.run(Language::En);
        assert!(f.active());
        assert_eq!(f.hits[0].title, "Second activity");
        assert_eq!(f.hits[0].target.section, Section::Island);
        assert!(f.hits[0].path.starts_with("Island"));
        f.query = "  ".into();
        f.run(Language::En);
        assert!(!f.active());
        assert!(f.hits.is_empty());
    }

    #[test]
    fn the_same_query_follows_a_language_change() {
        let mut f = Find { query: "a".into(), ..Default::default() };
        f.run(Language::En);
        f.query = "kinh".into();
        f.run(Language::Vi);
        assert!(f.hits.iter().any(|h| h.target.section == Section::Glass), "Kính is Glass");
        assert!(f.hits.len() <= MAX_HITS);
    }
}
