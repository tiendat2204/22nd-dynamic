//! The Win32 implementation of the Studio window.
//!
//! ```text
//! main window (WS_OVERLAPPEDWINDOW, dark title bar, Mica; left strip = glass)
//! ├─ nav     owner-drawn LISTBOX on the glass strip (Glass … About)
//! └─ pane    custom scrolling window, opaque dark
//!    ├─ cards / separators / glass preview painted by the pane (GDI+, double-buffered)
//!    └─ one native child control per element: STATIC labels, check boxes,
//!       trackbars, combo boxes, push buttons, accent swatches
//! ```
//!
//! The pages are described by [`crate::model`]; this module only turns that
//! description into controls and carries values both ways. Everything runs on
//! the caller's UI thread; state lives in a `thread_local!`.

mod gfx;
mod keys;
mod pane;
mod preview;
mod swatch;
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

pub use window::{hwnd, is_open, open, refresh};

/// Everything the open window owns.
pub(crate) struct Studio {
    pub host: RefCell<Rc<StudioHost>>,
    pub hwnd: Cell<HWND>,
    pub nav: Cell<HWND>,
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

pub(crate) struct Brushes {
    pub pane: HBRUSH,
    pub card: HBRUSH,
}

impl Brushes {
    fn new() -> Brushes {
        Brushes { pane: util::solid_brush(util::pal::PANE_BG), card: util::solid_brush(util::pal::CARD) }
    }
}

impl Drop for Brushes {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.pane.into());
            let _ = DeleteObject(self.card.into());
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
