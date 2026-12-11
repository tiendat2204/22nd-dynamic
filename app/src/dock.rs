//! Where the floating island docks and dragging it elsewhere — the AppKit half
//! of `dyn_style::position` (the maths lives there, in top-left DIPs; AppKit's
//! frames are bottom-left, so every rect is flipped against the screen frame).
//!
//! A notch display keeps the island merged with the notch: no presets, no drag.

use std::cell::Cell;

use objc2_app_kit::NSEvent;
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};

use dyn_style::layout::Rect;
use dyn_style::position::{self, Anchor, SNAP_DISTANCE};

use crate::screen::{self, Geometry};

/// The panel frame for the position setting on `geo`'s screen (`panel`: the
/// panel's size), and how the island is pinned in it. A notch screen: centred
/// at the top, as always.
pub fn frame(geo: &Geometry, panel: NSSize) -> (NSRect, Anchor) {
    let sf = geo.frame;
    crate::input::set_hangs_from_top(geo.has_notch());
    if geo.has_notch() {
        let origin = NSPoint::new(sf.origin.x + (sf.size.width - panel.width) / 2.0, sf.origin.y + sf.size.height - panel.height);
        return (NSRect::new(origin, panel), Anchor::default());
    }
    let (pos, user) = crate::settings::read(|c| (c.position, c.island.scale as f32));
    let area = (sf.size.width as f32, sf.size.height as f32);
    let (point, anchor) = position::resolve(&pos, area, user);
    let (ox, oy) = position::panel_origin((0, 0), point, &anchor, 1.0, user);
    let origin = NSPoint::new(sf.origin.x + f64::from(ox), sf.origin.y + sf.size.height - f64::from(oy) - panel.height);
    (NSRect::new(origin, panel), anchor)
}

#[derive(Clone, Copy)]
struct Drag {
    /// The pointer at the press (global, bottom-left origin).
    mouse: NSPoint,
    /// The panel's origin at the press.
    origin: NSPoint,
    /// The island on screen at the press.
    island: NSRect,
    /// Past the slop: the panel follows the pointer.
    active: bool,
}

thread_local! {
    static DRAG: Cell<Option<Drag>> = const { Cell::new(None) };
}

/// A press on the island that no control took: arm a drag unless the position
/// is locked. `island` is the island's rect on screen, `origin` the panel's.
pub fn begin(island: NSRect, origin: NSPoint) -> bool {
    if crate::settings::read(|c| c.position.lock) {
        return false;
    }
    DRAG.set(Some(Drag { mouse: NSEvent::mouseLocation(), origin, island, active: false }));
    true
}

/// Disarm a press (it opened the island instead): the rest of the gesture
/// neither moves the panel nor counts as a click.
pub fn cancel() {
    DRAG.set(None);
}

/// The screen under `r`'s centre, and `r` in its area DIPs (top-left origin),
/// snapped unless `free`; the preset the snap caught.
fn on_screen(r: NSRect, free: bool) -> Option<(NSRect, Rect, Option<dyn_settings::Dock>)> {
    let mtm = MainThreadMarker::new()?;
    let f = screen::frame_near(mtm, r.origin.x + r.size.width / 2.0, r.origin.y + r.size.height / 2.0)?;
    let top = f.origin.y + f.size.height;
    let rect = Rect::new((r.origin.x - f.origin.x) as f32, (top - r.origin.y - r.size.height) as f32, r.size.width as f32, r.size.height as f32);
    let (pos, user) = crate::settings::read(|c| (c.position, c.island.scale as f32));
    if free || !pos.magnetic_snap {
        return Some((f, rect, None));
    }
    let area = (f.size.width as f32, f.size.height as f32);
    let s = position::snap(rect, area, position::preset_top(&pos, user), SNAP_DISTANCE);
    Some((f, Rect::new(s.left, s.top, rect.w, rect.h), s.preset))
}

/// What a pointer move did to an armed press.
pub enum Moved {
    /// Nothing armed: not ours.
    NotArmed,
    /// Still within the slop.
    Slop,
    /// Move the panel's origin here.
    To(NSPoint),
}

/// The pointer moved; `free` = Shift held (no snapping).
pub fn moved(free: bool) -> Moved {
    let Some(mut d) = DRAG.get() else { return Moved::NotArmed };
    let m = NSEvent::mouseLocation();
    let (dx, dy) = (m.x - d.mouse.x, m.y - d.mouse.y);
    d.active |= position::past_slop(dx.round() as i32, dy.round() as i32);
    DRAG.set(Some(d));
    if !d.active {
        return Moved::Slop;
    }
    let mut r = d.island;
    r.origin.x += dx;
    r.origin.y += dy;
    if let Some((f, s, _)) = on_screen(r, free) {
        r.origin.x = f.origin.x + f64::from(s.x);
        r.origin.y = f.origin.y + f.size.height - f64::from(s.y) - r.size.height;
    }
    Moved::To(NSPoint::new(d.origin.x + r.origin.x - d.island.origin.x, d.origin.y + r.origin.y - d.island.origin.y))
}

/// The button was released with the panel's origin now at `origin`. `None`:
/// nothing armed; `Some(false)`: a plain click; `Some(true)`: a drop, whose
/// position is saved (the caller re-docks).
pub fn end(origin: NSPoint, free: bool) -> Option<bool> {
    let d = DRAG.take()?;
    if !d.active {
        return Some(false);
    }
    let mut r = d.island;
    r.origin.x += origin.x - d.origin.x;
    r.origin.y += origin.y - d.origin.y;
    if let Some((f, rect, preset)) = on_screen(r, free) {
        let id = [(f.origin.x + f.size.width / 2.0).round() as i32, (f.origin.y + f.size.height / 2.0).round() as i32];
        let area = (f.size.width as f32, f.size.height as f32);
        let prev = crate::settings::read(|c| c.position);
        let next = position::drop_at(&prev, rect, area, preset, id);
        crate::settings::update(|c| c.position = next);
    }
    Some(true)
}
