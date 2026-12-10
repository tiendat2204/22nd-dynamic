//! The Shelf, Focus timer and System Monitor pages of the expanded island.
//!
//! ```text
//! Pages (one per island)
//! ├── ShelfPage / ShelfStore   file tiles, dashed drop zone, "Clear"   (shelf.rs)
//! ├── TimerPage / TimerEngine  ring, start / pause, chips, countdown   (timer.rs)
//! ├── SystemPage               CPU / RAM / battery rows with bars        (sys.rs)
//! ├── OLE drop target + drag source on the island's hit window          (dnd.rs)
//! └── a window subclass on the hit window: mouse, wheel, cursor and one-shot timers
//! ```
//!
//! # Integration
//!
//! The island owns two page containers (`Views.expanded.shelf` / `.timer`, one
//! tab each). [`Pages::new`] builds both pages' visuals inside them.
//!
//! ```ignore
//! // Views::build: after the two page containers exist
//! let pages = Pages::new(r, &shelf_container, &timer_container)?;
//! // Island::apply (every mode or page change): which page is on screen
//! self.views.pages.show(self.page.get(), mode == Mode::Expanded)?;
//! // once the island window exists (main): input, drops, timers
//! pages.attach(panel.hit_hwnd())?;
//! pages.on_event(|e| match e { … });          // see [`PagesEvent`]
//! ```
//!
//! The controller handles the events: it expands the island to the Shelf while
//! a file drag hovers, feeds the compact island's countdown from
//! [`Pages::timer_compact_text`], and shows the "Focus complete" activity.
//!
//! Input needs no calls from the controller: [`Pages::attach`] subclasses the
//! hit window, so clicks, hover, the wheel and the cursor on the two pages are
//! handled here (the tab row and the media page stay with the island). Only
//! while a page is shown (`show`) are mouse messages looked at.
//!
//! # Threads and re-entrancy
//!
//! Everything runs on the UI thread. Events are emitted with no internal state
//! borrowed, so a handler may call back into `Pages` and the island.

mod dnd;
mod files;
mod layout;
mod png;
mod share;
mod shelf;
mod strings;
mod sys;
mod timer;
mod vis;

#[cfg(debug_assertions)]
mod dev;
#[cfg(debug_assertions)]
pub use self::dev::dev_flags;

/// The shell's icon for an app's executable `path`, `px` pixels square, as
/// PNG bytes (the mixer's app rows).
pub fn app_icon_png(path: &std::path::Path, px: u32) -> Option<std::rc::Rc<[u8]>> {
    files::icon_png(path, px).map(std::rc::Rc::from)
}

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use dyn_settings::Language;
use dyn_widgets::timer::{CUSTOM_CHOICES, PRESETS};
use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    KillTimer, LoadCursorW, SetCoalescableTimer, SetCursor, HTCLIENT, IDC_HAND, MB_OK, TIMERV_NO_COALESCING,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_RBUTTONUP, WM_SETCURSOR,
    WM_TIMER,
};

use self::dnd::DropSink;
use self::layout::{shelf as shelf_lay, timer as timer_lay};
use self::shelf::{ShelfPage, ShelfStore};
use self::sys::SystemPage;
use self::timer::{TimerEngine, TimerPage};
use crate::island::Activity;
use crate::layout::Page;
use crate::render::Renderer;
use crate::menu::{popup_menu, Item, Place};
use windows::UI::Composition::ContainerVisual;

/// Glyphs of Segoe Fluent Icons (Segoe MDL2 Assets has the same code points)
/// the pages need beyond `crate::icons`.
mod glyph {
    use super::timer::ToggleGlyph;

    pub const CLOSE: &str = "\u{E711}"; // Cancel
    pub const RESET: &str = "\u{E7A7}"; // Undo: the counter-clockwise arrow
    pub const DROP: &str = "\u{E896}"; // Download
    pub const FILE: &str = "\u{E8A5}"; // Page (a file with no icon)
    const PLAY: &str = "\u{F5B0}";
    const PAUSE: &str = "\u{F8AE}";
    const RESTART: &str = "\u{E72C}"; // Refresh

    pub fn toggle(g: ToggleGlyph) -> &'static str {
        match g {
            ToggleGlyph::Play => PLAY,
            ToggleGlyph::Pause => PAUSE,
            ToggleGlyph::Restart => RESTART,
        }
    }
}

/// The System page's rows and the accent its bars take.
type MonitorRows = (Vec<dyn_style::sysmon::Row>, Option<(f64, f64, f64)>);

/// The event handler (shared so it can be called without holding a borrow).
type Handler = Rc<dyn Fn(PagesEvent)>;

/// Something the island or controller has to act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PagesEvent {
    /// A file drag entered (`true`) or left without dropping (`false`) the
    /// island: expand to the Shelf page while it hovers (macOS `drag_hover`).
    DragHover(bool),
    /// Files were dropped and stored.
    Dropped,
    /// The timer changed state or the displayed second changed: refresh
    /// `Display.timer` from [`Pages::timer_compact_text`].
    TimerChanged,
    /// A run reached zero. The sound has already played; show the
    /// "Focus complete" activity ([`focus_done_activity`]) for 3 s.
    TimerFinished,
    /// The shelf went from empty to holding items or back: its page height
    /// changed ([`Pages::shelf_count`]), re-size the expanded island.
    ShelfEmptied,
}

/// The "Focus complete" activity (macOS: check circle, orange, 3 s). `id` is
/// the controller's to assign.
pub fn focus_done_activity(lang: Language, id: u64) -> Activity {
    Activity {
        icon: "checkmark.circle.fill".into(),
        text: strings::focus_done(lang).into(),
        level: None,
        tint: dyn_style::look::SYSTEM_ORANGE,
        command: None,
        id,
    }
}

// ------------------------------------------------------------------ pages

const WM_MOUSELEAVE: u32 = 0x02A3;

/// One-shot timers on the hit window (`SetTimer` ids).
const TIMER_TICK: usize = 0x2201;
/// Dev (`--selftest-drop`): run a real OLE file drag onto the island.
#[cfg(debug_assertions)]
const TIMER_SELFTEST: usize = 0x2203;
const SUBCLASS_ID: usize = 0x2201;
/// Pointer travel (device pixels) before a pressed tile becomes a drag.
const DRAG_START_PX: f32 = 4.0;
/// Scroll per wheel notch, DIPs.
const WHEEL_DIPS: f32 = 60.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Shelf(shelf_lay::Hit),
    Timer(timer_lay::Hit),
}

#[derive(Clone, Copy, Debug)]
struct Press {
    target: Target,
    at: (i32, i32),
    /// False for the second press of a double click: it arms a drag but its
    /// release is not a click (the first press of the pair already acted).
    click: bool,
}

impl Press {
    /// Whether releasing over `now` is a click on the pressed control.
    fn clicks_on(&self, now: Option<Target>) -> bool {
        self.click && now == Some(self.target)
    }
}

#[derive(Default)]
struct Input {
    hover: Option<Target>,
    press: Option<Press>,
    /// A `WM_MOUSELEAVE` is pending.
    tracking: bool,
}

#[derive(Clone, Copy)]
struct Attached {
    hwnd: HWND,
    /// Leaked `Weak<Inner>` passed to the subclass; freed on detach.
    data: *mut Weak<Inner>,
}

struct Inner {
    r: Renderer,
    shelf: ShelfPage,
    timer: TimerPage,
    system: SystemPage,
    /// What the System page shows (set whether or not it is on screen).
    monitor: RefCell<MonitorRows>,
    store: RefCell<ShelfStore>,
    engine: RefCell<TimerEngine>,
    lang: Cell<Language>,
    /// The page on screen: `None` unless the island is expanded on Shelf / Timer.
    visible: Cell<Option<Page>>,
    handler: RefCell<Option<Handler>>,
    input: RefCell<Input>,
    /// A tile is being dragged out (our own drop target ignores it).
    drag_out: Cell<bool>,
    /// The file `--selftest-drop` drags onto the island.
    #[cfg(debug_assertions)]
    selftest: RefCell<Option<PathBuf>>,
    attached: Cell<Option<Attached>>,
    /// When the pending one-shot wake was armed, and for how many ms: a wake
    /// that comes much later than that means the PC slept or the thread stalled.
    armed: Cell<Option<(Instant, u32)>>,
}

/// The Shelf and Timer pages. Drop it before the renderer and the windows.
pub struct Pages {
    inner: Rc<Inner>,
}

impl Pages {
    /// Build the pages' visuals inside the island's page containers and open
    /// the shelf (`%APPDATA%\22nd Dynamic\shelf.json`).
    pub fn new(r: &Renderer, shelf: &ContainerVisual, timer: &ContainerVisual, system: &ContainerVisual) -> Result<Pages> {
        let inner = Rc::new(Inner {
            r: r.clone(),
            shelf: ShelfPage::new(r, shelf)?,
            timer: TimerPage::new(r, timer)?,
            system: SystemPage::new(r, system)?,
            monitor: RefCell::new((Vec::new(), None)),
            store: RefCell::new(ShelfStore::open_default()),
            engine: RefCell::new(TimerEngine::default()),
            lang: Cell::new(Language::default()),
            visible: Cell::new(None),
            handler: RefCell::new(None),
            input: RefCell::new(Input::default()),
            drag_out: Cell::new(false),
            #[cfg(debug_assertions)]
            selftest: RefCell::new(None),
            attached: Cell::new(None),
            armed: Cell::new(None),
        });
        Ok(Pages { inner })
    }

    /// Take over input on the island's hit window: mouse, wheel, cursor, the
    /// one-shot timers and the OLE drop target. Call once the window exists.
    pub fn attach(&self, hit: HWND) -> Result<()> {
        let weak = Rc::downgrade(&self.inner);
        let data = Box::into_raw(Box::new(weak.clone()));
        unsafe {
            if !SetWindowSubclass(hit, Some(subclass_proc), SUBCLASS_ID, data as usize).as_bool() {
                drop(Box::from_raw(data));
                return Err(windows::core::Error::from_thread());
            }
        }
        self.inner.attached.set(Some(Attached { hwnd: hit, data }));
        let sink: Weak<dyn DropSink> = weak;
        if let Err(e) = dnd::register(hit, sink) {
            // Without a drop target the shelf still works (menu, clicks); say so.
            eprintln!("22nd Dynamic: file drops unavailable: {e}");
        }
        self.inner.rearm();
        Ok(())
    }

    /// Route events to `f` (one handler).
    pub fn on_event(&self, f: impl Fn(PagesEvent) + 'static) {
        *self.inner.handler.borrow_mut() = Some(Rc::new(f));
    }

    /// Which page is on screen: call whenever the island's mode or page
    /// changes. Pages are only live while the island is `expanded` on them.
    pub fn show(&self, page: Page, expanded: bool) -> Result<()> {
        self.inner.show(page, expanded)
    }

    /// Hover reveal of the shelf's Clear pill (`crate::reveal`): the pointer
    /// is in the shelf header band; never dimmed under High Contrast.
    pub fn set_reveal(&self, revealed: bool, high_contrast: bool, animate: bool) -> Result<()> {
        // The island calls this on every High Contrast change too: the timer's
        // track and fills follow it here (no-op when unchanged).
        self.inner.timer.set_high_contrast(high_contrast)?;
        self.inner.system.set_high_contrast(high_contrast)?;
        self.inner.shelf.set_reveal(revealed, high_contrast, animate)
    }

    /// The shelf's Clear pill, page-local DIPs (its reveal band).
    pub fn clear_rect() -> crate::layout::Rect {
        shelf_lay::CLEAR
    }

    /// The Studio's language changed: re-label whatever is on screen.
    pub fn set_language(&self, lang: Language) -> Result<()> {
        if self.inner.lang.replace(lang) == lang {
            return Ok(());
        }
        self.inner.refresh_visible()
    }

    /// What the System page shows: the latest CPU / RAM sample and battery
    /// (`Display.monitor`) and the AI usage rows (`Display.quota_rows`), with
    /// the accent its bars take. Cheap when nothing changed; drawn only while
    /// the page is on screen.
    pub fn set_system(&self, reading: &dyn_style::sysmon::Reading, quota: &[dyn_style::sysmon::Row], accent: Option<(f64, f64, f64)>) -> Result<()> {
        let mut rows = dyn_style::sysmon::rows(reading);
        rows.extend(quota.iter().cloned());
        *self.inner.monitor.borrow_mut() = (rows, accent);
        if self.inner.visible.get() == Some(Page::System) {
            self.inner.sync_system()?;
        }
        Ok(())
    }

    /// Items on the shelf (the Shelf page's height follows it).
    pub fn shelf_count(&self) -> usize {
        self.inner.store.borrow().len()
    }

    /// Countdown for the compact island (`Display.timer`): "24:59" while the
    /// timer runs or is paused, `None` otherwise.
    pub fn timer_compact_text(&self) -> Option<String> {
        self.inner.engine.borrow().compact_text(Instant::now())
    }

    /// The paired island's timer ring: (remaining s, total s, running) while active.
    pub fn timer_ring(&self) -> Option<(f64, f64, bool)> {
        let e = self.inner.engine.borrow();
        let (t, now) = (e.timer(), Instant::now());
        t.is_active().then(|| (t.remaining(now).as_secs_f64(), t.duration().as_secs_f64(), t.is_running()))
    }

    /// Use `path` as the shelf file (`None`: keep the shelf in memory only).
    /// Dev flags and tests; the app uses the default location.
    #[cfg(debug_assertions)]
    pub fn set_store_path(&self, path: Option<PathBuf>) -> Result<()> {
        *self.inner.store.borrow_mut() = ShelfStore::open(path);
        self.inner.refresh_visible()
    }

    /// Dev: show the "a file drag is over the island" highlight.
    #[cfg(debug_assertions)]
    pub fn set_drag_hot(&self, hot: bool) -> Result<()> {
        self.inner.shelf.set_hot(hot)
    }

    /// Dev: put files on the shelf (as if dropped).
    #[cfg(debug_assertions)]
    pub fn add_files(&self, paths: Vec<PathBuf>) -> Result<()> {
        self.inner.dropped(paths);
        Ok(())
    }

    /// Dev (`share:<path>`): the Share sheet for `path`, as the tile menu's Share… does.
    #[cfg(debug_assertions)]
    pub fn dev_share(&self, path: PathBuf) {
        let Some(a) = self.inner.attached.get() else { return };
        let title = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        if let Err(e) = share::share(a.hwnd, &[path], &title) {
            eprintln!("22nd Dynamic: share: {e}");
        }
    }

    /// Dev: `ms` from now, drag `path` onto the island through real OLE (see
    /// [`Inner::selftest`]), for `--selftest-drop=<file>`.
    #[cfg(debug_assertions)]
    pub fn selftest_drop(&self, path: PathBuf, ms: u32) {
        let Some(h) = self.inner.hwnd() else { return };
        *self.inner.selftest.borrow_mut() = Some(path);
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(h), TIMER_SELFTEST, ms, None);
        }
    }

    /// Dev: start a `minutes` run and move it `skip` forward (a part-used ring).
    #[cfg(debug_assertions)]
    pub fn demo_timer(&self, minutes: u32, skip: Duration) -> Result<()> {
        let now = Instant::now();
        {
            let mut e = self.inner.engine.borrow_mut();
            e.set_minutes(minutes, now);
            e.toggle(now);
            e.skip(skip, now);
        }
        self.inner.timer_changed(false)
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        if let Some(a) = self.inner.attached.take() {
            dnd::revoke(a.hwnd);
            unsafe {
                let _ = KillTimer(Some(a.hwnd), TIMER_TICK);
                let _ = RemoveWindowSubclass(a.hwnd, Some(subclass_proc), SUBCLASS_ID);
                drop(Box::from_raw(a.data));
            }
        }
    }
}

fn log(what: &str, r: Result<()>) {
    if let Err(e) = r {
        eprintln!("22nd Dynamic: pages: {what}: {e}");
    }
}

impl Inner {
    fn emit(&self, e: PagesEvent) {
        // Clone the handler out so it may call back into us.
        let h = self.handler.borrow().clone();
        if let Some(h) = h {
            h(e);
        }
    }

    fn hwnd(&self) -> Option<HWND> {
        self.attached.get().map(|a| a.hwnd)
    }

    // ---------------------------------------------------------------- visibility

    fn show(&self, page: Page, expanded: bool) -> Result<()> {
        let target = (expanded && page != Page::Media).then_some(page);
        let prev = self.visible.replace(target);
        if prev == target {
            return Ok(());
        }
        {
            let mut input = self.input.borrow_mut();
            input.hover = None;
            input.press = None;
        }
        match prev {
            Some(Page::Shelf) => self.shelf.leave()?,
            Some(Page::Timer) => {
                self.timer.suspend()?;
                self.timer.set_hover(None)?;
            }
            _ => {}
        }
        match target {
            Some(Page::Shelf) => {
                // Like macOS `viewDidUnhide`: drop vanished files, redraw.
                self.store.borrow_mut().reload();
                self.sync_shelf()
            }
            Some(Page::Timer) => self.sync_timer_full(),
            Some(Page::System) => self.sync_system(),
            _ => Ok(()),
        }
    }

    /// Redraw whatever page is on screen (language or store change).
    fn refresh_visible(&self) -> Result<()> {
        match self.visible.get() {
            Some(Page::Shelf) => self.sync_shelf(),
            Some(Page::Timer) => self.sync_timer_full(),
            Some(Page::System) => self.sync_system(),
            _ => Ok(()),
        }
    }

    fn sync_system(&self) -> Result<()> {
        let m = self.monitor.borrow();
        self.system.apply(&m.0, m.1, self.lang.get())
    }

    fn sync_shelf(&self) -> Result<()> {
        let items = self.store.borrow().items().to_vec();
        self.shelf.sync(&items, self.lang.get())
    }

    fn sync_timer_full(&self) -> Result<()> {
        let vm = timer::view_model(self.engine.borrow().timer(), Instant::now());
        self.timer.apply(&vm, self.lang.get())
    }

    // ---------------------------------------------------------------- timer

    /// After any change to the timer: finish handling, visuals, the next
    /// one-shot wake, and a note for the compact island.
    fn timer_changed(&self, finished: bool) -> Result<()> {
        if finished {
            self.finish();
        }
        if self.visible.get() == Some(Page::Timer) {
            self.sync_timer_full()?;
        }
        self.rearm();
        self.emit(PagesEvent::TimerChanged);
        Ok(())
    }

    /// A run reached zero: sound, then the activity.
    fn finish(&self) {
        play_finish_sound();
        self.emit(PagesEvent::TimerFinished);
    }

    /// Arm the single one-shot wake for the next displayed second (nothing
    /// while the timer does not run).
    fn rearm(&self) {
        let Some(h) = self.hwnd() else { return };
        let now = Instant::now();
        let ms = self.engine.borrow().next_wake_ms(now);
        self.armed.set(ms.map(|ms| (now, ms)));
        unsafe {
            let _ = KillTimer(Some(h), TIMER_TICK);
            if let Some(ms) = ms {
                // Not coalesced: the countdown flips on the second.
                SetCoalescableTimer(Some(h), TIMER_TICK, ms, None, TIMERV_NO_COALESCING);
            }
        }
    }

    /// The one-shot wake fired.
    fn on_tick(&self) {
        if let Some(h) = self.hwnd() {
            unsafe {
                let _ = KillTimer(Some(h), TIMER_TICK);
            }
        }
        let now = Instant::now();
        let finished = self.engine.borrow_mut().sync(now);
        // A wake that is much later than it was armed for: the PC slept or the
        // thread stalled, and the compositor's ring animation may be behind.
        let late = self
            .armed
            .take()
            .is_some_and(|(at, ms)| now.saturating_duration_since(at) > Duration::from_millis(u64::from(ms) + 1500));
        if finished {
            self.finish();
        }
        if self.visible.get() == Some(Page::Timer) {
            let vm = timer::view_model(self.engine.borrow().timer(), now);
            if finished || late {
                log("timer", self.sync_timer_full());
            } else {
                log("timer", self.timer.tick(&vm.digits));
            }
        }
        self.rearm();
        self.emit(PagesEvent::TimerChanged);
    }

    // ---------------------------------------------------------------- input

    fn scale(&self) -> f32 {
        self.r.scale()
    }

    /// Client pixels of the hit window → page DIPs (`None` outside the page).
    /// The input layer knows where the island sits in the hit window (Size,
    /// auto-hide); before the first placement the window is the island.
    fn page_point(&self, px: (i32, i32)) -> Option<(f32, f32)> {
        let island = crate::input::island_point(px.0, px.1).unwrap_or_else(|| layout::px_to_dips(px, self.scale()));
        let p = layout::to_page(island);
        // Off screen the pages take nothing anyway; keep the full height.
        let page_h = self.visible.get().map_or(crate::layout::EXPANDED.1, |page| layout::page_h(page, self.store.borrow().len()));
        layout::inside_page(p, page_h).then_some(p)
    }

    fn target_at(&self, p: (f32, f32)) -> Option<Target> {
        match self.visible.get()? {
            Page::Shelf => {
                let st = self.store.borrow();
                shelf_lay::hit(p, st.len(), self.shelf.scroll(), self.shelf.more_w()).map(Target::Shelf)
            }
            Page::Timer => timer_lay::hit(p, PRESETS.len(), !self.timer.chips_shown()).map(Target::Timer),
            // Read-only pages have no controls; the Dev page is not drawn here yet.
            Page::Media | Page::System | Page::Dev => None,
        }
    }

    fn set_hover(&self, target: Option<Target>) {
        let changed = {
            let mut input = self.input.borrow_mut();
            let changed = input.hover != target;
            input.hover = target;
            changed
        };
        if !changed {
            return;
        }
        match self.visible.get() {
            Some(Page::Shelf) => {
                log("hover", self.shelf.set_hover(target.and_then(|t| if let Target::Shelf(h) = t { Some(h) } else { None })))
            }
            Some(Page::Timer) => {
                log("hover", self.timer.set_hover(target.and_then(|t| if let Target::Timer(h) = t { Some(h) } else { None })))
            }
            _ => {}
        }
    }

    fn track_leave(&self, hwnd: HWND) {
        if std::mem::replace(&mut self.input.borrow_mut().tracking, true) {
            return;
        }
        let mut e = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        unsafe {
            let _ = TrackMouseEvent(&mut e);
        }
    }

    fn on_move(&self, hwnd: HWND, px: (i32, i32), left_down: bool) {
        if self.visible.get().is_none() {
            return;
        }
        self.track_leave(hwnd);
        let target = self.page_point(px).and_then(|p| self.target_at(p));
        self.set_hover(target);

        // A pressed tile that the pointer drags away becomes a file drag.
        let press = self.input.borrow().press;
        if let Some(press) = press {
            if !left_down {
                self.input.borrow_mut().press = None;
            } else if let Target::Shelf(shelf_lay::Hit::Tile(i)) = press.target {
                let far = (px.0 - press.at.0) as f32;
                let far = far.hypot((px.1 - press.at.1) as f32);
                if far >= DRAG_START_PX {
                    self.input.borrow_mut().press = None;
                    self.start_drag(i);
                }
            }
        }
    }

    fn on_leave(&self) {
        {
            let mut input = self.input.borrow_mut();
            input.tracking = false;
        }
        self.set_hover(None);
    }

    /// Left button down on a control: remember it (the click happens on release,
    /// when `click`).
    fn on_down(&self, px: (i32, i32), click: bool) -> bool {
        let Some(target) = self.page_point(px).and_then(|p| self.target_at(p)) else { return false };
        self.input.borrow_mut().press = Some(Press { target, at: px, click });
        true
    }

    /// `WM_LBUTTONDBLCLK`: true when the pages took it (see [`DoubleClick`]).
    fn on_double_down(&self, px: (i32, i32)) -> bool {
        let page = self.page_point(px);
        let on_control = page.and_then(|p| self.target_at(p)).is_some();
        match double_click_route(self.visible.get().is_some(), page.is_some(), on_control) {
            DoubleClick::DragOnly => self.on_down(px, false),
            DoubleClick::Swallow => true,
            DoubleClick::Pass => false,
        }
    }

    /// Left button up: a click if still over the control that was pressed.
    fn on_up(&self, hwnd: HWND, px: (i32, i32)) -> bool {
        let Some(press) = self.input.borrow_mut().press.take() else { return false };
        let now = self.page_point(px).and_then(|p| self.target_at(p));
        if press.clicks_on(now) {
            self.activate(hwnd, press.target);
        }
        true
    }

    /// Wheel over the shelf scrolls the row sideways (macOS maps the plain wheel too).
    fn on_wheel(&self, delta: i16) -> bool {
        if self.visible.get() != Some(Page::Shelf) {
            return false;
        }
        let notches = -f32::from(delta) / 120.0;
        log("scroll", self.shelf.scroll_by(notches * WHEEL_DIPS).map(drop));
        // On the shelf the wheel belongs to the row, even when it cannot move
        // (it must not change the volume underneath).
        true
    }

    fn wants_hand(&self) -> bool {
        self.input.borrow().hover.is_some()
    }

    fn activate(&self, hwnd: HWND, target: Target) {
        match target {
            Target::Shelf(hit) => self.activate_shelf(hit),
            Target::Timer(hit) => self.activate_timer(hwnd, hit),
        }
    }

    fn activate_shelf(&self, hit: shelf_lay::Hit) {
        match hit {
            shelf_lay::Hit::Tile(i) => {
                let path = self.store.borrow().items().get(i).cloned();
                if let Some(path) = path {
                    files::open(&path);
                }
            }
            shelf_lay::Hit::Remove(i) => {
                let removed = self.store.borrow_mut().remove_at(i).is_some();
                if removed {
                    self.shelf_changed(None);
                }
            }
            shelf_lay::Hit::Clear => {
                let cleared = self.store.borrow_mut().clear();
                if cleared {
                    self.shelf_changed(None);
                }
            }
            shelf_lay::Hit::More => log("scroll", self.shelf.scroll_page().map(drop)),
        }
    }

    /// The list changed: redraw; `reveal` scrolls a tile into view.
    fn shelf_changed(&self, reveal: Option<usize>) {
        if self.visible.get() != Some(Page::Shelf) {
            return;
        }
        let before = self.shelf.count();
        log("shelf", self.sync_shelf());
        if layout::emptiness_flipped(before, self.shelf.count()) {
            self.emit(PagesEvent::ShelfEmptied);
        }
        // The pointer may now be over a different tile.
        self.set_hover(None);
        if let Some(i) = reveal {
            log("shelf", self.shelf.reveal(i));
        }
    }

    fn activate_timer(&self, hwnd: HWND, hit: timer_lay::Hit) {
        let finished = match hit {
            timer_lay::Hit::Toggle => self.engine.borrow_mut().toggle(Instant::now()),
            timer_lay::Hit::Reset => self.engine.borrow_mut().reset(Instant::now()),
            timer_lay::Hit::Preset(i) => match PRESETS.get(i) {
                Some(&m) => self.engine.borrow_mut().set_minutes(m, Instant::now()),
                None => return,
            },
            timer_lay::Hit::Custom => {
                let Some(m) = self.choose_minutes(hwnd) else { return };
                self.engine.borrow_mut().set_minutes(m, Instant::now())
            }
        };
        log("timer", self.timer_changed(finished));
    }

    /// The "custom length" menu under the chip.
    fn choose_minutes(&self, hwnd: HWND) -> Option<u32> {
        let current = self.engine.borrow().timer().minutes();
        let lang = self.lang.get();
        let items: Vec<Item> =
            CUSTOM_CHOICES.iter().map(|&m| Item::new(m, strings::minutes_item(lang, m), m == current)).collect();
        let chip = timer_lay::custom_chip(PRESETS.len());
        // Just below the chip, in screen pixels.
        let (ox, oy) = layout::ORIGIN;
        let k = self.scale();
        let mut at = POINT { x: ((ox + chip.x) * k) as i32, y: ((oy + chip.bottom() + 4.0) * k) as i32 };
        unsafe {
            let _ = ClientToScreen(hwnd, &mut at);
        }
        // No borrow is held across the menu's own message loop.
        popup_menu(hwnd, &items, at, Place::Below)
    }

    /// Right click on a shelf tile: Share… / Show in folder. True when a
    /// tile took it (the island's own right click does nothing then).
    fn on_right(&self, hwnd: HWND, px: (i32, i32)) -> bool {
        let Some(Target::Shelf(shelf_lay::Hit::Tile(i))) = self.page_point(px).and_then(|p| self.target_at(p)) else {
            return false;
        };
        let Some(path) = self.store.borrow().items().get(i).cloned() else { return false };
        let mut at = POINT { x: px.0, y: px.1 };
        unsafe {
            let _ = ClientToScreen(hwnd, &mut at);
        }
        self.set_hover(None);
        // No borrow is held across the menu's own message loop.
        match share::choice(popup_menu(hwnd, &share::menu(self.lang.get()), at, Place::Below)) {
            Some(share::Choice::Share) => {
                let title = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
                if let Err(e) = share::share(hwnd, std::slice::from_ref(&path), &title) {
                    eprintln!("22nd Dynamic: share {}: {e}", path.display());
                }
            }
            Some(share::Choice::ShowInFolder) => {
                if let Err(e) = share::show_in_folder(&path) {
                    eprintln!("22nd Dynamic: show in folder {}: {e}", path.display());
                }
            }
            None => {}
        }
        true
    }

    /// Drag the tile out of the island (copy only).
    fn start_drag(&self, i: usize) {
        let path = self.store.borrow().items().get(i).cloned();
        let Some(path) = path else { return };
        self.set_hover(None);
        self.drag_out.set(true);
        let result = dnd::drag_out(&path);
        self.drag_out.set(false);
        if let Err(e) = result {
            eprintln!("22nd Dynamic: pages: drag out failed: {e}");
        }
    }

    // ---------------------------------------------------------------- drops

    #[cfg(debug_assertions)]
    /// Dev self-test of the whole drop path with no mouse button and no other
    /// app involved: park the pointer over the island, check it is really
    /// *our* window under it (a drop on anything else would hand that app the
    /// file), run a complete OLE drag (the released button ends it at once),
    /// put the pointer back.
    fn selftest(&self, hit: HWND) {
        use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect, SetCursorPos, WindowFromPoint};
        let Some(path) = self.selftest.borrow_mut().take() else { return };
        let mut rect = windows::Win32::Foundation::RECT::default();
        let mut before = POINT::default();
        unsafe {
            if GetWindowRect(hit, &mut rect).is_err() || GetCursorPos(&mut before).is_err() {
                return;
            }
            let over = POINT { x: (rect.left + rect.right) / 2, y: (rect.top + rect.bottom) / 2 };
            let _ = SetCursorPos(over.x, over.y);
            let result = if WindowFromPoint(over) == hit {
                dnd::drag_out(&path)
            } else {
                eprintln!("22nd Dynamic: selftest-drop: the island is not under the pointer; nothing was dragged");
                Ok(false)
            };
            let _ = SetCursorPos(before.x, before.y);
            eprintln!("22nd Dynamic: selftest-drop: {result:?}");
        }
    }

    /// Files arrived (a drop): store, show newest first.
    fn dropped(&self, paths: Vec<PathBuf>) {
        let changed = self.store.borrow_mut().add_dropped(paths);
        log("drop", self.shelf.set_hot(false));
        if changed {
            self.shelf_changed(Some(0));
        }
        self.emit(PagesEvent::Dropped);
    }
}

impl DropSink for Inner {
    fn enter(&self) -> bool {
        // The shelf's own tiles dragged back over the island are not new files.
        if self.drag_out.get() {
            return false;
        }
        log("drop", self.shelf.set_hot(true));
        self.emit(PagesEvent::DragHover(true));
        true
    }

    fn leave(&self) {
        log("drop", self.shelf.set_hot(false));
        self.emit(PagesEvent::DragHover(false));
    }

    fn dropped(&self, paths: Vec<PathBuf>) {
        Inner::dropped(self, paths);
    }
}

/// The finish sound: the Windows notification sound, falling back to the
/// asterisk and finally a plain beep (macOS plays "Glass").
fn play_finish_sound() {
    unsafe {
        let flags = SND_ALIAS | SND_ASYNC | SND_NODEFAULT;
        if !PlaySoundW(w!("Notification.Default"), None, flags).as_bool()
            && !PlaySoundW(w!("SystemAsterisk"), None, flags).as_bool()
        {
            let _ = MessageBeep(MB_OK);
        }
    }
}

fn point_of(lparam: LPARAM) -> (i32, i32) {
    (i32::from(lparam.0 as i16), i32::from((lparam.0 >> 16) as i16))
}

/// What the pages do with `WM_LBUTTONDBLCLK`, the second press of a quick pair.
#[derive(Debug, PartialEq, Eq)]
enum DoubleClick {
    /// On a control: the first press of the pair already clicked, so this one is
    /// not a second click (the release does nothing). It still arms a tile drag.
    DragOnly,
    /// On the page, off any control: swallowed. Left to the input layer it would be
    /// the island's double click, "activate the source app".
    Swallow,
    /// Not ours: the input layer decides (tab row, page hidden).
    Pass,
}

/// Where a double click goes. `on_page`: over the page area; `on_control`: over a
/// shelf or timer control.
fn double_click_route(page_shown: bool, on_page: bool, on_control: bool) -> DoubleClick {
    match (page_shown, on_page, on_control) {
        (false, ..) | (_, false, _) => DoubleClick::Pass,
        (true, true, true) => DoubleClick::DragOnly,
        (true, true, false) => DoubleClick::Swallow,
    }
}

/// The window procedure layered over the hit window's own.
unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    let weak = &*(data as *const Weak<Inner>);
    let Some(inner) = weak.upgrade() else { return DefSubclassProc(hwnd, msg, wparam, lparam) };
    match msg {
        WM_MOUSEMOVE => {
            const MK_LBUTTON: usize = 1;
            inner.on_move(hwnd, point_of(lparam), wparam.0 & MK_LBUTTON != 0);
        }
        WM_MOUSELEAVE => inner.on_leave(),
        WM_LBUTTONDOWN => {
            if inner.on_down(point_of(lparam), true) {
                return LRESULT(0);
            }
        }
        // The second press of a fast pair on a control is not a second click (it would
        // open a tile / press a button twice); anywhere else on the page it must not
        // fall through to the island's double click (activate source).
        WM_LBUTTONDBLCLK => {
            if inner.on_double_down(point_of(lparam)) {
                return LRESULT(0);
            }
        }
        WM_LBUTTONUP => {
            if inner.on_up(hwnd, point_of(lparam)) {
                return LRESULT(0);
            }
        }
        WM_RBUTTONUP => {
            if inner.on_right(hwnd, point_of(lparam)) {
                return LRESULT(0);
            }
        }
        WM_MOUSEWHEEL => {
            // The position is in screen coordinates; the wheel acts anywhere on the page.
            let mut p = POINT { x: i32::from(lparam.0 as i16), y: i32::from((lparam.0 >> 16) as i16) };
            let _ = ScreenToClient(hwnd, &mut p);
            if inner.page_point((p.x, p.y)).is_some() && inner.on_wheel((wparam.0 >> 16) as i16) {
                return LRESULT(0);
            }
        }
        WM_SETCURSOR => {
            if (lparam.0 as u32 & 0xFFFF) == HTCLIENT && inner.wants_hand() {
                if let Ok(hand) = LoadCursorW(None, IDC_HAND) {
                    SetCursor(Some(hand));
                    return LRESULT(1);
                }
            }
        }
        WM_TIMER => match wparam.0 {
            TIMER_TICK => {
                inner.on_tick();
                return LRESULT(0);
            }
            #[cfg(debug_assertions)]
            TIMER_SELFTEST => {
                let _ = KillTimer(Some(hwnd), TIMER_SELFTEST);
                inner.selftest(hwnd);
                return LRESULT(0);
            }
            _ => {}
        },
        WM_NCDESTROY => {
            // The window is going away before `Pages`: let go of it.
            if let Some(a) = inner.attached.take() {
                dnd::revoke(a.hwnd);
                share::unregister();
                let _ = RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID);
                drop(inner);
                drop(Box::from_raw(a.data));
                return DefSubclassProc(hwnd, msg, wparam, lparam);
            }
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_click_on_a_control_is_not_a_second_click() {
        // One double click acts once: the first press of the pair already did.
        assert_eq!(double_click_route(true, true, true), DoubleClick::DragOnly);
    }

    #[test]
    fn only_a_release_over_the_pressed_control_of_a_real_click_clicks() {
        let toggle = Target::Timer(timer_lay::Hit::Toggle);
        let reset = Target::Timer(timer_lay::Hit::Reset);
        let click = Press { target: toggle, at: (0, 0), click: true };
        assert!(click.clicks_on(Some(toggle)));
        assert!(!click.clicks_on(Some(reset)));
        assert!(!click.clicks_on(None));
        // The second press of a double click never clicks, even released in place.
        let second = Press { click: false, ..click };
        assert!(!second.clicks_on(Some(toggle)));
    }

    #[test]
    fn double_click_on_the_page_never_reaches_activate_source() {
        assert_eq!(double_click_route(true, true, false), DoubleClick::Swallow);
    }

    #[test]
    fn double_click_elsewhere_is_the_input_layers() {
        // Tab row / top pad, and every double click while no page is shown.
        assert_eq!(double_click_route(true, false, false), DoubleClick::Pass);
        assert_eq!(double_click_route(false, false, false), DoubleClick::Pass);
        assert_eq!(double_click_route(false, true, true), DoubleClick::Pass);
    }
}
