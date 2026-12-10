//! Pointer gestures on the island, shared by both apps: the two-finger horizontal swipe
//! (axis lock, rubber-band stretch, commit threshold), the hover bulge, haptic pacing and
//! the "a file drag nears the island" watch. Pure: the apps feed deltas and positions.

/// Travel (points) before a two-finger gesture picks its axis.
pub const AXIS_LOCK_PT: f64 = 8.0;
/// Horizontal finger travel (points) that commits a swipe on lift-off.
pub const COMMIT_PT: f64 = 56.0;
/// The most the island moves sideways under a swipe (the rubber band's limit).
pub const STRETCH_PT: f64 = 22.0;
/// Rubber-band stiffness (UIScrollView's 0.55).
pub const RUBBER_K: f64 = 0.55;
/// The resting island grows this much while the pointer is over it, before it opens
/// (NotchDrop's "popping" state).
pub const HOVER_BULGE: f64 = 1.06;
/// The shortest hover-open delay (ms) over a resting island a swipe acts on (the compact
/// media pill, an activity): time to land two fingers before it opens, so a swipe there
/// skips / dismisses instead of becoming an expanded page swipe. A delay of 0 (open at
/// once) is the user's explicit choice and stays 0.
pub const SWIPE_HOVER_FLOOR_MS: u32 = 300;
/// Shortest gap (seconds) between two hover haptics (NotchDrop throttles at 0.5 s).
pub const HAPTIC_GAP: f64 = 0.5;
/// A file drag this close (points) to the island opens the Shelf.
pub const DRAG_NEAR_PT: f64 = 64.0;

/// `travel` points of finger travel as an on-screen offset that approaches `limit` but never
/// passes it (iOS rubber band). Signed like `travel`.
pub fn rubber_band(travel: f64, limit: f64) -> f64 {
    if !travel.is_finite() || limit <= 0.0 {
        return 0.0;
    }
    let x = travel.abs();
    travel.signum() * limit * (1.0 - 1.0 / (x * RUBBER_K / limit + 1.0))
}

/// The direction the fingers moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeDir {
    Left,
    Right,
}

/// What one gesture event means.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SwipeStep {
    /// Too little travel to tell the axis yet.
    Pending,
    /// A vertical gesture (or no gesture: a mouse wheel): feed this much `dy` to the scroll
    /// (volume). On the event that locks the axis it carries the travel held while pending.
    Vertical(f64),
    /// Horizontal: show the island moved sideways by this many points (rubber-banded).
    Stretch(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    Horizontal,
    Vertical,
}

/// One two-finger trackpad gesture: [`Swipe::begin`] on the scroll's `Began` phase,
/// [`Swipe::update`] per event, [`Swipe::end`] on `Ended` (or [`Swipe::cancel`]).
/// `dx` is finger travel (+ = right), whatever the scroll direction setting.
#[derive(Clone, Copy, Debug, Default)]
pub struct Swipe {
    active: bool,
    axis: Option<Axis>,
    dx: f64,
    dy: f64,
}

impl Swipe {
    pub fn begin(&mut self) {
        *self = Swipe { active: true, ..Swipe::default() };
    }

    pub fn update(&mut self, dx: f64, dy: f64) -> SwipeStep {
        let (dx, dy) = (finite(dx), finite(dy));
        if !self.active {
            return SwipeStep::Vertical(dy);
        }
        self.dx += dx;
        self.dy += dy;
        match self.axis {
            Some(Axis::Vertical) => SwipeStep::Vertical(dy),
            Some(Axis::Horizontal) => SwipeStep::Stretch(rubber_band(self.dx, STRETCH_PT)),
            None if self.dx.abs().max(self.dy.abs()) < AXIS_LOCK_PT => SwipeStep::Pending,
            None if self.dx.abs() > self.dy.abs() => {
                self.axis = Some(Axis::Horizontal);
                SwipeStep::Stretch(rubber_band(self.dx, STRETCH_PT))
            }
            None => {
                self.axis = Some(Axis::Vertical);
                SwipeStep::Vertical(self.dy)
            }
        }
    }

    /// The vertical travel held while the axis is still undecided (nothing once it locked):
    /// a gesture ending before it locks hands this to the volume.
    pub fn pending_dy(&self) -> f64 {
        if self.active && self.axis.is_none() {
            self.dy
        } else {
            0.0
        }
    }

    /// A horizontal gesture is under way (the island is stretched).
    pub fn horizontal(&self) -> bool {
        self.active && self.axis == Some(Axis::Horizontal)
    }

    /// The fingers lifted: the committed direction, if the travel passed [`COMMIT_PT`].
    pub fn end(&mut self) -> Option<SwipeDir> {
        let commit = (self.horizontal() && self.dx.abs() >= COMMIT_PT)
            .then_some(if self.dx < 0.0 { SwipeDir::Left } else { SwipeDir::Right });
        *self = Swipe::default();
        commit
    }

    pub fn cancel(&mut self) {
        *self = Swipe::default();
    }
}

/// Windows has no gesture phases: this long without an event ends a
/// [`WheelSwipe`] (a touchpad's inertia keeps sending deltas until it stops,
/// so this is also "inertia ended").
pub const QUIET_MS: u32 = 140;

/// A horizontal swipe from a horizontal wheel (`WM_MOUSEHWHEEL`: a precision
/// touchpad or a tilt wheel), which has no `Began` / `Ended` phases: feed
/// every event's finger travel ([`WheelSwipe::feed`]); when [`QUIET_MS`]
/// pass without one, [`WheelSwipe::end`] commits at most **one** action — a
/// flick's inertia never skips twice. Times are a wrapping ms clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct WheelSwipe {
    dx: f64,
    last_ms: Option<u32>,
}

impl WheelSwipe {
    /// `dx` points of finger travel (+ = right) at `now_ms`: how far the
    /// island moves with it, rubber-banded to [`STRETCH_PT`]. A gap longer
    /// than [`QUIET_MS`] starts a new gesture (in case the end was missed).
    pub fn feed(&mut self, dx: f64, now_ms: u32) -> f64 {
        if self.last_ms.is_some_and(|t| now_ms.wrapping_sub(t) > QUIET_MS) {
            self.dx = 0.0;
        }
        self.last_ms = Some(now_ms);
        self.dx += finite(dx);
        rubber_band(self.dx, STRETCH_PT)
    }

    /// Fed since the last [`end`](Self::end).
    pub fn active(&self) -> bool {
        self.last_ms.is_some()
    }

    /// The gesture went quiet: the committed direction, if the travel passed
    /// [`COMMIT_PT`]. Resets.
    pub fn end(&mut self) -> Option<SwipeDir> {
        let commit = (self.dx.abs() >= COMMIT_PT).then_some(if self.dx < 0.0 { SwipeDir::Left } else { SwipeDir::Right });
        *self = WheelSwipe::default();
        commit
    }
}

fn finite(v: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

/// A haptic may play now: none yet, or the last one [`HAPTIC_GAP`] or more ago.
pub fn haptic_due(last: Option<f64>, now: f64) -> bool {
    last.is_none_or(|t| now - t >= HAPTIC_GAP || now < t)
}

/// `p` lies within `margin` points of the rectangle `(x, y, w, h)` (any y direction).
pub fn near(p: (f64, f64), r: (f64, f64, f64, f64), margin: f64) -> bool {
    let (x, y, w, h) = r;
    p.0 >= x - margin && p.0 <= x + w + margin && p.1 >= y - margin && p.1 <= y + h + margin
}

/// What a drop zone that reaches out for a nearing drag (Windows: the hit
/// window, grown by [`DRAG_NEAR_PT`]) grows from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NearBase {
    /// The island on screen.
    Island,
    /// Auto-hide's reveal band at the top edge: the pill is tucked away, yet a
    /// file drag brought to the top centre still opens the Shelf (and so
    /// reveals the island), as the pointer alone would.
    RevealBand,
    /// No zone: the island is hidden for a fullscreen app (or from the tray).
    /// A drag over a fullscreen app belongs to that app, and the hidden
    /// windows take no input anyway.
    Nothing,
}

/// Where the drag-near zone grows from: `island` (the island takes the
/// pointer, i.e. it is not tucked), `band` (auto-hide watches a reveal band),
/// `hidden` (hidden for a fullscreen app or from the tray).
pub fn near_base(island: bool, band: bool, hidden: bool) -> NearBase {
    if hidden {
        NearBase::Nothing
    } else if island {
        NearBase::Island
    } else if band {
        NearBase::RevealBand
    } else {
        NearBase::Nothing
    }
}

/// A drag crossed the zone's edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragEdge {
    Entered,
    Left,
}

/// Watches system-wide drags for files nearing the island (boring.notch's DragDetector):
/// a mouse-down notes the drag pasteboard's change count; a drag that changes it with file
/// content is a file drag, and its moves in / out of the zone are reported.
#[derive(Clone, Copy, Debug, Default)]
pub struct DragWatch {
    /// The drag pasteboard's change count at mouse-down (`None`: no button down).
    count: Option<i64>,
    files: bool,
    inside: bool,
}

impl DragWatch {
    pub fn mouse_down(&mut self, change_count: i64) {
        *self = DragWatch { count: Some(change_count), ..DragWatch::default() };
    }

    /// A drag moved. `has_files` is asked once, when the pasteboard first changes; `inside`
    /// (the pointer is in the zone) only once the drag carries files, so ordinary drags cost
    /// no geometry.
    pub fn dragged(&mut self, change_count: i64, has_files: impl FnOnce() -> bool, inside: impl FnOnce() -> bool) -> Option<DragEdge> {
        let start = self.count?;
        if !self.files && change_count != start && has_files() {
            self.files = true;
        }
        if !self.files {
            return None;
        }
        let inside = inside();
        if inside == self.inside {
            return None;
        }
        self.inside = inside;
        Some(if inside { DragEdge::Entered } else { DragEdge::Left })
    }

    /// The button went up: whether the drag was inside the zone (the island may settle).
    pub fn mouse_up(&mut self) -> bool {
        let was = self.inside;
        *self = DragWatch::default();
        was
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drag_zone_grows_from_the_island_or_the_reveal_band() {
        assert_eq!(near_base(true, false, false), NearBase::Island);
        assert_eq!(near_base(true, true, false), NearBase::Island, "auto-hide on, revealed");
        assert_eq!(near_base(false, true, false), NearBase::RevealBand, "tucked away");
        assert_eq!(near_base(false, false, false), NearBase::Nothing);
        for (island, band) in [(true, false), (false, true), (true, true)] {
            assert_eq!(near_base(island, band, true), NearBase::Nothing, "hidden for a fullscreen app");
        }
    }

    #[test]
    fn rubber_band_is_signed_monotonic_and_bounded() {
        assert_eq!(rubber_band(0.0, STRETCH_PT), 0.0);
        let a = rubber_band(20.0, STRETCH_PT);
        let b = rubber_band(80.0, STRETCH_PT);
        let c = rubber_band(10_000.0, STRETCH_PT);
        assert!(0.0 < a && a < b && b < c && c < STRETCH_PT, "{a} {b} {c}");
        assert_eq!(rubber_band(-80.0, STRETCH_PT), -b);
        // Small travel follows the finger at about RUBBER_K.
        assert!((rubber_band(1.0, STRETCH_PT) - RUBBER_K).abs() < 0.02);
        assert_eq!(rubber_band(f64::NAN, STRETCH_PT), 0.0);
        assert_eq!(rubber_band(10.0, 0.0), 0.0);
    }

    #[test]
    fn horizontal_swipe_stretches_and_commits_past_threshold() {
        let mut s = Swipe::default();
        s.begin();
        assert_eq!(s.update(-3.0, 0.5), SwipeStep::Pending);
        let SwipeStep::Stretch(o) = s.update(-6.0, 0.5) else { panic!() };
        assert!(o < 0.0);
        assert!(s.horizontal());
        for _ in 0..10 {
            s.update(-6.0, 3.0);
        }
        assert_eq!(s.end(), Some(SwipeDir::Left));
        assert!(!s.horizontal());
    }

    #[test]
    fn short_swipe_springs_back_without_commit() {
        let mut s = Swipe::default();
        s.begin();
        s.update(30.0, 0.0);
        assert!(s.horizontal());
        assert_eq!(s.end(), None);
        s.begin();
        s.update(60.0, 0.0);
        assert_eq!(s.end(), Some(SwipeDir::Right));
    }

    #[test]
    fn vertical_gesture_hands_all_travel_to_the_volume() {
        let mut s = Swipe::default();
        s.begin();
        assert_eq!(s.update(1.0, 5.0), SwipeStep::Pending);
        assert_eq!(s.update(0.0, 4.0), SwipeStep::Vertical(9.0));
        // Locked: sideways drift later never stretches.
        assert_eq!(s.update(30.0, 2.0), SwipeStep::Vertical(2.0));
        assert_eq!(s.pending_dy(), 0.0, "flushed when the axis locked");
        assert_eq!(s.end(), None);
    }

    #[test]
    fn undecided_gesture_still_holds_its_vertical_travel() {
        let mut s = Swipe::default();
        s.begin();
        assert_eq!(s.update(1.0, 2.0), SwipeStep::Pending);
        assert_eq!(s.update(-1.0, 1.5), SwipeStep::Pending);
        // Lifted before the axis locked: this much is still owed to the volume.
        assert_eq!(s.pending_dy(), 3.5);
        s.end();
        assert_eq!(s.pending_dy(), 0.0);
        s.begin();
        s.update(30.0, 1.0);
        assert_eq!(s.pending_dy(), 0.0, "horizontal: nothing for the volume");
    }

    #[test]
    fn no_gesture_is_a_wheel_and_scrolls() {
        let mut s = Swipe::default();
        assert_eq!(s.update(40.0, -1.0), SwipeStep::Vertical(-1.0));
        s.begin();
        s.update(20.0, 0.0);
        s.cancel();
        assert!(!s.horizontal());
        assert_eq!(s.end(), None);
    }

    #[test]
    fn a_wheel_swipe_commits_once_when_it_goes_quiet() {
        let mut s = WheelSwipe::default();
        // A nudge springs back.
        for i in 0..5 {
            s.feed(-8.0, i * 10);
        }
        assert!(s.active());
        assert_eq!(s.end(), None);
        assert!(!s.active());
        // A flick with inertia: one commit, the stretch rubber-banded.
        let mut last = 0.0;
        for i in 0..40 {
            last = s.feed(-6.0, 1000 + i * 8);
        }
        assert!(last < 0.0 && last > -STRETCH_PT, "{last}");
        assert_eq!(s.end(), Some(SwipeDir::Left));
        assert_eq!(s.end(), None);
        s.feed(COMMIT_PT, 5000);
        assert_eq!(s.end(), Some(SwipeDir::Right));
    }

    #[test]
    fn a_pause_starts_a_new_wheel_swipe_and_time_wraps() {
        let mut s = WheelSwipe::default();
        s.feed(40.0, 0);
        s.feed(40.0, QUIET_MS + 1);
        assert_eq!(s.end(), None, "two short swipes, not one long one");
        s.feed(30.0, u32::MAX - 5);
        s.feed(30.0, 4);
        assert_eq!(s.end(), Some(SwipeDir::Right), "10 ms across the wrap");
        assert_eq!(s.feed(f64::NAN, 9), 0.0);
    }

    #[test]
    fn haptics_are_paced() {
        assert!(haptic_due(None, 3.0));
        assert!(!haptic_due(Some(3.0), 3.2));
        assert!(haptic_due(Some(3.0), 3.5));
        // A clock that went backwards never blocks.
        assert!(haptic_due(Some(9.0), 3.0));
    }

    #[test]
    fn near_grows_the_rect_by_the_margin() {
        let r = (100.0, 10.0, 200.0, 40.0);
        assert!(near((150.0, 20.0), r, 0.0));
        assert!(!near((90.0, 20.0), r, 0.0));
        assert!(near((90.0, 20.0), r, DRAG_NEAR_PT));
        assert!(near((150.0, 10.0 + 40.0 + DRAG_NEAR_PT), r, DRAG_NEAR_PT));
        assert!(!near((150.0, 10.0 + 40.0 + DRAG_NEAR_PT + 1.0), r, DRAG_NEAR_PT));
    }

    #[test]
    fn drag_watch_reports_file_drags_entering_and_leaving() {
        let mut w = DragWatch::default();
        // No button down: nothing.
        assert_eq!(w.dragged(5, || true, || true), None);
        w.mouse_down(5);
        // A selection drag (pasteboard unchanged) is not a file drag: no geometry asked.
        assert_eq!(w.dragged(5, || panic!("not asked"), || panic!("no geometry")), None);
        assert_eq!(w.dragged(6, || true, || false), None);
        assert_eq!(w.dragged(6, || panic!("asked once"), || true), Some(DragEdge::Entered));
        assert_eq!(w.dragged(6, || true, || true), None);
        assert_eq!(w.dragged(6, || true, || false), Some(DragEdge::Left));
        assert_eq!(w.dragged(6, || true, || true), Some(DragEdge::Entered));
        assert!(w.mouse_up());
        assert!(!w.mouse_up());
    }

    #[test]
    fn drag_without_files_is_ignored() {
        let mut w = DragWatch::default();
        w.mouse_down(1);
        assert_eq!(w.dragged(2, || false, || panic!("no geometry")), None);
        assert!(!w.mouse_up());
    }

    #[test]
    fn bulge_is_a_small_swell() {
        const { assert!(HOVER_BULGE >= 1.06 && HOVER_BULGE <= 1.08) };
        const { assert!(COMMIT_PT > STRETCH_PT && STRETCH_PT > AXIS_LOCK_PT) };
    }
}
