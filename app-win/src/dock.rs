//! Where the island docks and dragging it elsewhere — the Win32 half of
//! `dyn_style::position` (the maths lives there).
//!
//! - [`place`]: the panel's origin and scale for the position setting, on the
//!   monitor it names (its work area), the primary one by default or when that
//!   monitor is gone.
//! - A drag ([`begin`], [`moved`], [`end`]): the input layer reports the
//!   pointer's travel since the press; the panel (and the hit window with it)
//!   follows, magnetically snapped to the top centre, top corners, side edges
//!   and bottom of the monitor under the island. The drop persists a preset
//!   (snapped onto one) or a custom spot on that monitor, then re-docks.
//!   While a drag runs, display / DPI re-anchoring waits for the drop.

use std::cell::RefCell;

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

use dyn_settings::Position;
use dyn_style::layout::Rect;
use dyn_style::position::{self, Anchor, SNAP_DISTANCE};

use crate::island::Island;

/// A monitor: its full rect and work area (pixels) and DIP scale.
#[derive(Clone, Copy, Debug)]
pub struct Display {
    pub monitor: RECT,
    pub work: RECT,
    pub dpi: f32,
}

impl Display {
    /// The work area's size in DIPs.
    fn area(&self) -> (f32, f32) {
        ((self.work.right - self.work.left) as f32 / self.dpi, (self.work.bottom - self.work.top) as f32 / self.dpi)
    }

    /// The point that names this monitor in the settings (its centre).
    fn id(&self) -> [i32; 2] {
        [(self.monitor.left + self.monitor.right) / 2, (self.monitor.top + self.monitor.bottom) / 2]
    }
}

fn display(monitor: HMONITOR) -> Option<Display> {
    if monitor.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: plain queries with a valid out-parameter.
    unsafe {
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_err() {
            dx = 96;
        }
        Some(Display { monitor: info.rcMonitor, work: info.rcWork, dpi: dx as f32 / 96.0 })
    }
}

/// The monitor at `at` (`None`: no monitor there), or the nearest one.
fn display_at(at: POINT, nearest: bool) -> Option<Display> {
    let flags = if nearest { MONITOR_DEFAULTTONEAREST } else { MONITOR_DEFAULTTONULL };
    // SAFETY: a plain query.
    display(unsafe { MonitorFromPoint(at, flags) })
}

fn primary() -> Option<Display> {
    // SAFETY: a plain query.
    display(unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) })
}

/// Where the panel goes for a position setting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// DIP -> pixel factor of the monitor.
    pub scale: f32,
    /// The panel's top-left, pixels.
    pub origin: (i32, i32),
    pub anchor: Anchor,
}

/// The panel's spot for `pos` at Size `user` (`scale_override`: the
/// development DPI override). `None` without any monitor.
pub fn place(pos: &Position, user: f32, scale_override: Option<f32>) -> Option<Spot> {
    let named = pos.monitor.and_then(|[x, y]| display_at(POINT { x, y }, false));
    let mut d = named.or_else(primary)?;
    if let Some(s) = scale_override {
        d.dpi = s;
    }
    let (point, anchor) = position::resolve(pos, d.area(), user);
    let origin = position::panel_origin((d.work.left, d.work.top), point, &anchor, d.dpi, user);
    Some(Spot { scale: d.dpi, origin, anchor })
}

// ------------------------------------------------------------------ drag

struct Drag {
    /// The panel's top-left at the press, pixels.
    origin: POINT,
    /// The island's centre at the press, screen pixels.
    centre: (f32, f32),
    /// The island's size, design DIPs.
    size: (f32, f32),
    /// Past the slop: the panel follows the pointer.
    active: bool,
}

thread_local! {
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
}

/// A drag is moving the island (display changes wait for the drop).
pub fn dragging() -> bool {
    DRAG.with(|d| d.borrow().as_ref().is_some_and(|d| d.active))
}

/// The Size setting as the island uses it.
fn user() -> f32 {
    crate::placement::clamp_scale(crate::settings::read(|c| c.island.scale))
}

/// A press on the island that no control took: arm a drag unless the position
/// is locked. Returns whether it is armed (the click then waits for the release).
pub fn begin(island: &Island) -> bool {
    if crate::settings::read(|c| c.position.lock) {
        return false;
    }
    let Some(zone) = crate::input::zone() else { return false };
    let r = zone.island;
    if r.right <= r.left || r.bottom <= r.top {
        return false;
    }
    let origin = island.panel().origin();
    let centre = (origin.x as f32 + (r.left + r.right) as f32 / 2.0, origin.y as f32 + (r.top + r.bottom) as f32 / 2.0);
    let size = ((r.right - r.left) as f32 / zone.k, (r.bottom - r.top) as f32 / zone.k);
    DRAG.with(|d| *d.borrow_mut() = Some(Drag { origin, centre, size, active: false }));
    true
}

/// The island centred on `centre` (screen pixels), in the area DIPs of the
/// monitor under it, snapped unless `free`: the monitor, the rect and the
/// preset the snap caught.
fn on_monitor(centre: (f32, f32), size: (f32, f32), free: bool) -> Option<(Display, Rect, Option<dyn_settings::Dock>)> {
    let d = display_at(POINT { x: centre.0.round() as i32, y: centre.1.round() as i32 }, true)?;
    let user = user();
    let (w, h) = (size.0 * user, size.1 * user);
    let cx = (centre.0 - d.work.left as f32) / d.dpi;
    let cy = (centre.1 - d.work.top as f32) / d.dpi;
    let rect = Rect::new(cx - w / 2.0, cy - h / 2.0, w, h);
    let pos = crate::settings::read(|c| c.position);
    if free || !pos.magnetic_snap {
        return Some((d, rect, None));
    }
    let s = position::snap(rect, d.area(), position::preset_top(&pos, user), SNAP_DISTANCE);
    Some((d, Rect::new(s.left, s.top, w, h), s.preset))
}

/// The pointer moved (`dx`, `dy`) pixels from the press; `free` = Shift held
/// (no snapping). Past the slop the island follows.
pub fn moved(island: &Island, dx: i32, dy: i32, free: bool) {
    let Some((origin, c0, size)) = DRAG.with(|d| {
        let mut d = d.borrow_mut();
        let d = d.as_mut()?;
        d.active |= position::past_slop(dx, dy);
        d.active.then_some((d.origin, d.centre, d.size))
    }) else {
        return;
    };
    let mut centre = (c0.0 + dx as f32, c0.1 + dy as f32);
    if let Some((d, r, _)) = on_monitor(centre, size, free) {
        centre = (d.work.left as f32 + (r.x + r.w / 2.0) * d.dpi, d.work.top as f32 + (r.y + r.h / 2.0) * d.dpi);
    }
    let to = POINT { x: origin.x + (centre.0 - c0.0).round() as i32, y: origin.y + (centre.1 - c0.1).round() as i32 };
    island.panel().move_to(to);
}

/// The button was released (or the capture lost). After a real drag: persist
/// where the island was dropped and dock it there; returns whether it was a
/// drag (`false`: a plain click).
pub fn end(island: &Island, free: bool) -> bool {
    let Some(drag) = DRAG.with(|d| d.borrow_mut().take()) else { return false };
    if !drag.active {
        return false;
    }
    let now = island.panel().origin();
    let centre = (drag.centre.0 + (now.x - drag.origin.x) as f32, drag.centre.1 + (now.y - drag.origin.y) as f32);
    if let Some((d, rect, preset)) = on_monitor(centre, drag.size, free) {
        let prev = crate::settings::read(|c| c.position);
        let next = position::drop_at(&prev, rect, d.area(), preset, d.id());
        crate::settings::update(|c| c.position = next);
    }
    // Dock where the setting now says, also when it did not change (dropped back
    // onto the same preset): the panel is still where the pointer left it.
    if let Err(e) = island.relayout() {
        eprintln!("22nd Dynamic: drop: {e}");
    }
    true
}

