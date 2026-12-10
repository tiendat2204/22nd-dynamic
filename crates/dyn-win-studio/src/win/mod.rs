//! The Win32 implementation of the Studio window.
//!
//! ```text
//! main window (WS_OVERLAPPEDWINDOW, dark title bar, Mica; left strip = glass)
//! ├─ search  EDIT above the list (typing lists matching rows instead of the sections)
//! ├─ nav     owner-drawn LISTBOX on the glass strip (Glass … About, or search results)
//! └─ pane    custom scrolling window, opaque dark
//!    ├─ cards / separators / glass preview painted by the pane (GDI+, double-buffered)
//!    └─ one native child control per element: STATIC labels, switches (native check
//!       boxes painted as Windows 11 toggles, see `toggle`), trackbars, combo boxes,
//!       push buttons, accent swatches
//! ```
//!
//! Cards are at most 720 DIP wide and centred; the pure layout rules live in
//! [`crate::layout`], the switch's geometry and colours in [`crate::switch`].
//!
//! The pages are described by [`crate::model`]; this module only turns that
//! description into controls and carries values both ways. Everything runs on
//! the caller's UI thread; state lives in a `thread_local!`.

mod controls;
mod edit;
mod find;
mod gfx;
mod keys;
mod pane;
mod port;
mod preview;
mod swatch;
mod toggle;
mod util;
mod window;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use dyn_settings::config::{Config, Language};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{DeleteObject, HBRUSH};
use windows::Win32::UI::WindowsAndMessaging::HHOOK;

use crate::spec::Section;
use crate::StudioHost;

pub use window::{hwnd, is_open, open, rebuild_page, refresh};

/// Everything the open window owns.
pub(crate) struct Studio {
    pub host: RefCell<Rc<StudioHost>>,
    pub hwnd: Cell<HWND>,
    pub nav: Cell<HWND>,
    /// The search field above `nav`.
    pub search: Cell<HWND>,
    /// What the search field holds and finds.
    pub find: RefCell<find::Find>,
    pub pane: Cell<HWND>,
    pub section: Cell<Section>,
    pub lang: Cell<Language>,
    pub dpi: Cell<u32>,
    /// The settings as of the last `sync`.
    pub cfg: RefCell<Config>,
    pub fonts: RefCell<Rc<util::Fonts>>,
    pub brushes: Brushes,
    pub ui: RefCell<pane::PaneUi>,
    /// GDI+ session; shut down when the window goes away.
    pub _gdiplus: Option<gfx::GdiPlus>,
    pub hook: Cell<HHOOK>,
    pub syncing: Cell<bool>,
    pub rebuild_pending: Cell<bool>,
    pub laying_out: Cell<bool>,
    pub layout_again: Cell<bool>,
}

impl Studio {
    /// State for a window that does not exist yet, reading the settings from `host`.
    pub(crate) fn new(host: Rc<StudioHost>, section: Section, dpi: u32) -> Studio {
        let cfg = (host.current)();
        Studio {
            host: RefCell::new(host),
            hwnd: Cell::new(HWND::default()),
            nav: Cell::new(HWND::default()),
            search: Cell::new(HWND::default()),
            find: RefCell::new(find::Find::default()),
            pane: Cell::new(HWND::default()),
            section: Cell::new(section),
            lang: Cell::new(cfg.system.language),
            dpi: Cell::new(dpi),
            cfg: RefCell::new(cfg),
            fonts: RefCell::new(Rc::new(util::Fonts::new(dpi))),
            brushes: Brushes::new(),
            ui: RefCell::new(pane::PaneUi::default()),
            _gdiplus: gfx::GdiPlus::start(),
            hook: Cell::new(HHOOK::default()),
            syncing: Cell::new(false),
            rebuild_pending: Cell::new(false),
            laying_out: Cell::new(false),
            layout_again: Cell::new(false),
        }
    }
}

impl Drop for Studio {
    /// Never leave the thread-wide message hook behind, however the window went away
    /// (`WM_DESTROY` removes it too; removing twice is harmless).
    fn drop(&mut self) {
        keys::remove(self);
    }
}

pub(crate) struct Brushes {
    pub pane: HBRUSH,
    pub card: HBRUSH,
    /// The search field's box.
    pub search: HBRUSH,
}

impl Brushes {
    fn new() -> Brushes {
        Brushes {
            pane: util::solid_brush(util::pal::PANE_BG),
            card: util::solid_brush(util::pal::CARD),
            search: util::solid_brush(util::pal::SEARCH_BG),
        }
    }
}

impl Drop for Brushes {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.pane.into());
            let _ = DeleteObject(self.card.into());
            let _ = DeleteObject(self.search.into());
        }
    }
}

thread_local! {
    static STUDIO: RefCell<Option<Rc<Studio>>> = const { RefCell::new(None) };
}

/// The open Studio, if any.
pub(crate) fn studio() -> Option<Rc<Studio>> {
    STUDIO.with(|s| s.try_borrow().ok().and_then(|s| s.clone()))
}

fn set_studio(s: Option<Rc<Studio>>) -> Option<Rc<Studio>> {
    STUDIO.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::UnhookWindowsHookEx;

    fn host() -> Rc<StudioHost> {
        Rc::new(StudioHost { current: Box::new(Config::default), update: Box::new(|_| {}), action: Box::new(|_| {}) })
    }

    #[test]
    fn dropping_the_studio_removes_the_message_hook() {
        let studio = Studio::new(host(), Section::Glass, 96);
        keys::install(&studio);
        let hook = studio.hook.get();
        assert!(!hook.is_invalid(), "the hook installs on this thread");
        drop(studio);
        // The hook is gone: unhooking it again fails.
        assert!(unsafe { UnhookWindowsHookEx(hook) }.is_err());
    }

    #[test]
    fn removing_the_hook_twice_is_harmless() {
        let studio = Studio::new(host(), Section::Glass, 96);
        keys::install(&studio);
        keys::remove(&studio);
        assert!(studio.hook.get().is_invalid());
        keys::remove(&studio);
        // Dropping removes nothing a second time.
    }
}
