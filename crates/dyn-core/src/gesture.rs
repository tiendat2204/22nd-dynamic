//! Gestures shared by the island front ends, as plain numbers:
//!
//! - the **swipe**: a horizontal two-finger swipe (or a tilt wheel) stretches
//!   the island with the finger, rubber-bands past the commit threshold and
//!   commits one action when the gesture ends ([`Swipe`], [`swipe_stretch`],
//!   [`rubber_band`]);
//! - the two-stage hover's **peek** bulge ([`PEEK_SCALE`]);
//! - **keyboard control** of a hotkey-opened island ([`NavKey`] →
//!   [`KeyCommand`], [`seek_target`], [`step_page`]);
//! - the **drag-approach zone**: a file drag within [`DRAG_NEAR_PT`] of the
//!   island opens the Shelf ([`in_drag_zone`], [`grow_rect`]).
//!
//! Units are the platform's points / DIPs; times are milliseconds from any
//! wrapping millisecond clock (Windows message time, a monotonic counter).

// ================================================================ rubber band

/// Apple's scroll-view rubber-band constant.
pub const RUBBER_C: f64 = 0.55;

/// Travel `x` past an edge as shown with a rubber band that never passes `d`:
/// `(1 − 1 / (|x|·c / d + 1)) · d`, signed like `x`. Starts at slope `c`.
pub fn rubber_band(x: f64, d: f64) -> f64 {
    if !x.is_finite() || d.is_nan() || d <= 0.0 || x == 0.0 {
        return 0.0;
    }
    ((1.0 - 1.0 / (x.abs() * RUBBER_C / d + 1.0)) * d).copysign(x)
}

// ===================================================================== swipe

/// Travel (points) a swipe needs to commit.
pub const SWIPE_COMMIT_PT: f64 = 60.0;
/// How much of the travel the island stretches by, up to the threshold.
pub const SWIPE_FOLLOW: f64 = 0.25;
/// Past the threshold the stretch rubber-bands towards this many more points.
pub const SWIPE_OVERSHOOT_PT: f64 = 8.0;
/// No event for this long ends the gesture (Windows has no gesture phases; a
/// touchpad's inertia keeps sending deltas until it stops, so this is also
/// "inertia ended").
pub const SWIPE_QUIET_MS: u32 = 140;

/// Which way a swipe went: `Forward` = next track / next page (positive
/// travel), `Back` = previous.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeDir {
    Back,
    Forward,
}

impl SwipeDir {
    /// +1 forward, −1 back.
    pub fn sign(self) -> i32 {
        match self {
            SwipeDir::Back => -1,
            SwipeDir::Forward => 1,
        }
    }
}

/// The island's stretch (points, signed like the travel) for swipe travel
/// `travel`: it follows the finger at [`SWIPE_FOLLOW`] up to the commit
/// threshold, then rubber-bands towards [`SWIPE_OVERSHOOT_PT`] more.
pub fn swipe_stretch(travel: f64) -> f64 {
    if !travel.is_finite() {
        return 0.0;
    }
    let t = travel.abs();
    let follow = t.min(SWIPE_COMMIT_PT) * SWIPE_FOLLOW;
    let over = rubber_band((t - SWIPE_COMMIT_PT).max(0.0) * SWIPE_FOLLOW, SWIPE_OVERSHOOT_PT);
    (follow + over).copysign(travel)
}

/// The action a gesture that ended with `travel` commits, if it went far enough.
pub fn swipe_commit(travel: f64) -> Option<SwipeDir> {
    if travel >= SWIPE_COMMIT_PT {
        Some(SwipeDir::Forward)
    } else if travel <= -SWIPE_COMMIT_PT {
        Some(SwipeDir::Back)
    } else {
        None
    }
}

/// What one swipe event means for the island.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwipeFeed {
    /// Stretch the island by this much now ([`swipe_stretch`]).
    pub stretch: f64,
    /// Travel is past the commit threshold: releasing now commits.
    pub armed: bool,
    /// This event crossed the threshold (either way): a haptic tick on macOS.
    pub crossed: bool,
}

/// One horizontal swipe at a time: feed every event's travel; when the
/// platform sees the gesture end (macOS: the phase / momentum end; Windows:
/// [`SWIPE_QUIET_MS`] without an event) call [`Swipe::end`], which commits
/// at most **one** action — a flick's inertia never skips twice.
#[derive(Debug, Default)]
pub struct Swipe {
    travel: f64,
    last_ms: Option<u32>,
}

impl Swipe {
    /// Travel so far in this gesture (points, + = forward).
    pub fn travel(&self) -> f64 {
        self.travel
    }

    /// A gesture is in progress (fed since the last [`end`](Self::end)).
    pub fn active(&self) -> bool {
        self.last_ms.is_some()
    }

    /// Feed `dx` points of travel at `now_ms`. A gap longer than
    /// [`SWIPE_QUIET_MS`] since the last event starts a new gesture (in case
    /// the end was missed).
    pub fn feed(&mut self, dx: f64, now_ms: u32) -> SwipeFeed {
        if self.last_ms.is_some_and(|t| now_ms.wrapping_sub(t) > SWIPE_QUIET_MS) {
            self.travel = 0.0;
        }
        self.last_ms = Some(now_ms);
        let was = swipe_commit(self.travel).is_some();
        if dx.is_finite() {
            self.travel += dx;
        }
        let armed = swipe_commit(self.travel).is_some();
        SwipeFeed { stretch: swipe_stretch(self.travel), armed, crossed: armed != was }
    }

    /// The gesture ended: the action to commit (if any). Resets.
    pub fn end(&mut self) -> Option<SwipeDir> {
        let dir = swipe_commit(self.travel);
        self.travel = 0.0;
        self.last_ms = None;
        dir
    }

    /// Drop the gesture without committing (the island changed under it).
    pub fn cancel(&mut self) {
        self.travel = 0.0;
        self.last_ms = None;
    }
}

// ====================================================================== hover

/// The two-stage hover's first stage: the pointer is over the resting island
/// (it has not opened yet) and it bulges to this scale about its centre on
/// the interactive spring; leaving springs it back, opening replaces it.
pub const PEEK_SCALE: f64 = 1.07;

// =================================================================== keyboard

/// Seek step of ← / → (seconds).
pub const KEY_SEEK_S: f64 = 10.0;

/// The keys a hotkey-opened island listens to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavKey {
    Left,
    Right,
    Space,
    /// Tab; `back` = with Shift.
    Tab { back: bool },
    Escape,
}

/// What a key does on the open island.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KeyCommand {
    /// Seek by this many seconds (← −10, → +10).
    Seek(f64),
    TogglePlay,
    /// Move this many pages (Tab +1, Shift+Tab −1), wrapping.
    Page(i32),
    /// Close the island and give the keyboard back.
    Close,
}

pub fn key_command(key: NavKey) -> KeyCommand {
    match key {
        NavKey::Left => KeyCommand::Seek(-KEY_SEEK_S),
        NavKey::Right => KeyCommand::Seek(KEY_SEEK_S),
        NavKey::Space => KeyCommand::TogglePlay,
        NavKey::Tab { back } => KeyCommand::Page(if back { -1 } else { 1 }),
        NavKey::Escape => KeyCommand::Close,
    }
}

/// Where a relative seek lands: `position + delta`, kept inside the track
/// (`None` without a known duration).
pub fn seek_target(position: f64, duration: f64, delta: f64) -> Option<f64> {
    (duration.is_finite() && duration > 0.0 && position.is_finite() && delta.is_finite())
        .then(|| (position + delta).clamp(0.0, duration))
}

/// Page `index` moved by `step` among `count` pages, wrapping both ways.
pub fn step_page(index: usize, count: usize, step: i32) -> usize {
    if count == 0 {
        return 0;
    }
    let n = count as i64;
    (index as i64 + i64::from(step)).rem_euclid(n) as usize
}

// ============================================================ drag approach

/// A file drag this close to the island (points, any side) opens the Shelf.
pub const DRAG_NEAR_PT: f64 = 40.0;

/// `(x, y, w, h)` grown by `by` on every side (negative shrinks, never below 0).
pub fn grow_rect((x, y, w, h): (f64, f64, f64, f64), by: f64) -> (f64, f64, f64, f64) {
    let w2 = (w + 2.0 * by).max(0.0);
    let h2 = (h + 2.0 * by).max(0.0);
    (x - (w2 - w) / 2.0, y - (h2 - h) / 2.0, w2, h2)
}

/// Point `p` is within `margin` of the island rect `(x, y, w, h)`.
pub fn in_drag_zone(p: (f64, f64), island: (f64, f64, f64, f64), margin: f64) -> bool {
    let (x, y, w, h) = grow_rect(island, margin);
    p.0 >= x && p.0 < x + w && p.1 >= y && p.1 < y + h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn rubber_band_starts_at_slope_c_and_never_passes_the_limit() {
        assert_eq!(rubber_band(0.0, 10.0), 0.0);
        assert!((rubber_band(0.001, 10.0) / 0.001 - RUBBER_C).abs() < 1e-4);
        let mut last = 0.0;
        for x in [1.0, 5.0, 20.0, 100.0, 1e4, 1e9] {
            let r = rubber_band(x, 10.0);
            assert!(r > last && r < 10.0, "{x} -> {r}");
            last = r;
        }
        assert!(close(rubber_band(-20.0, 10.0), -rubber_band(20.0, 10.0)));
    }

    #[test]
    fn rubber_band_survives_bad_input() {
        assert_eq!(rubber_band(f64::NAN, 10.0), 0.0);
        assert_eq!(rubber_band(f64::INFINITY, 10.0), 0.0);
        assert_eq!(rubber_band(5.0, 0.0), 0.0);
        assert_eq!(rubber_band(5.0, f64::NAN), 0.0);
    }

    #[test]
    fn stretch_follows_the_finger_then_rubber_bands() {
        assert_eq!(swipe_stretch(0.0), 0.0);
        assert!(close(swipe_stretch(20.0), 20.0 * SWIPE_FOLLOW));
        assert!(close(swipe_stretch(-40.0), -40.0 * SWIPE_FOLLOW));
        let at = SWIPE_COMMIT_PT * SWIPE_FOLLOW;
        assert!(close(swipe_stretch(SWIPE_COMMIT_PT), at));
        // Past the threshold: slower, bounded.
        let a = swipe_stretch(SWIPE_COMMIT_PT + 40.0) - at;
        assert!(a > 0.0 && a < 40.0 * SWIPE_FOLLOW, "{a}");
        assert!(swipe_stretch(1e6) < at + SWIPE_OVERSHOOT_PT);
        assert!(swipe_stretch(-1e6) > -(at + SWIPE_OVERSHOOT_PT));
        assert_eq!(swipe_stretch(f64::NAN), 0.0);
    }

    #[test]
    fn a_short_swipe_springs_back_a_long_one_commits_once() {
        let mut s = Swipe::default();
        for i in 0..5 {
            s.feed(10.0, i * 10);
        }
        assert!(s.active());
        assert_eq!(s.end(), None, "50 pt is short of the threshold");
        assert!(!s.active());
        let mut crossings = 0;
        for i in 0..30 {
            let f = s.feed(10.0, 1000 + i * 10);
            crossings += usize::from(f.crossed);
        }
        assert_eq!(crossings, 1);
        assert_eq!(s.end(), Some(SwipeDir::Forward), "one commit for the whole flick");
        assert_eq!(s.end(), None);
    }

    #[test]
    fn swiping_back_disarms() {
        let mut s = Swipe::default();
        assert!(s.feed(-70.0, 0).armed);
        let f = s.feed(30.0, 10);
        assert!(!f.armed && f.crossed);
        assert_eq!(s.end(), None);
        s.feed(-61.0, 20);
        assert_eq!(s.end(), Some(SwipeDir::Back));
    }

    #[test]
    fn a_pause_starts_a_new_gesture_and_time_wraps() {
        let mut s = Swipe::default();
        s.feed(50.0, 0);
        s.feed(50.0, SWIPE_QUIET_MS + 1);
        assert!(close(s.travel(), 50.0));
        let mut s = Swipe::default();
        s.feed(40.0, u32::MAX - 5);
        s.feed(40.0, 4);
        assert!(close(s.travel(), 80.0), "10 ms across the wrap");
        s.cancel();
        assert_eq!(s.end(), None);
    }

    #[test]
    fn keys_map_to_commands() {
        assert_eq!(key_command(NavKey::Left), KeyCommand::Seek(-10.0));
        assert_eq!(key_command(NavKey::Right), KeyCommand::Seek(10.0));
        assert_eq!(key_command(NavKey::Space), KeyCommand::TogglePlay);
        assert_eq!(key_command(NavKey::Tab { back: false }), KeyCommand::Page(1));
        assert_eq!(key_command(NavKey::Tab { back: true }), KeyCommand::Page(-1));
        assert_eq!(key_command(NavKey::Escape), KeyCommand::Close);
        assert_eq!(SwipeDir::Forward.sign(), 1);
        assert_eq!(SwipeDir::Back.sign(), -1);
    }

    #[test]
    fn seeks_stay_inside_the_track() {
        assert_eq!(seek_target(30.0, 240.0, 10.0), Some(40.0));
        assert_eq!(seek_target(5.0, 240.0, -10.0), Some(0.0));
        assert_eq!(seek_target(235.0, 240.0, 10.0), Some(240.0));
        assert_eq!(seek_target(5.0, 0.0, 10.0), None);
        assert_eq!(seek_target(f64::NAN, 240.0, 10.0), None);
    }

    #[test]
    fn pages_wrap_both_ways() {
        assert_eq!(step_page(0, 4, 1), 1);
        assert_eq!(step_page(3, 4, 1), 0);
        assert_eq!(step_page(0, 4, -1), 3);
        assert_eq!(step_page(2, 4, -6), 0);
        assert_eq!(step_page(0, 0, 1), 0);
    }

    #[test]
    fn the_drag_zone_reaches_past_the_island_on_every_side() {
        let island = (100.0, 0.0, 200.0, 36.0);
        assert_eq!(grow_rect(island, 40.0), (60.0, -40.0, 280.0, 116.0));
        assert!(in_drag_zone((150.0, 20.0), island, DRAG_NEAR_PT));
        assert!(in_drag_zone((61.0, 70.0), island, DRAG_NEAR_PT), "below-left corner band");
        assert!(in_drag_zone((339.0, 75.0), island, DRAG_NEAR_PT));
        assert!(!in_drag_zone((341.0, 20.0), island, DRAG_NEAR_PT));
        assert!(!in_drag_zone((150.0, 77.0), island, DRAG_NEAR_PT));
        // Shrinking never goes below nothing (and then nothing is inside).
        assert_eq!(grow_rect(island, -200.0).2, 0.0);
        assert!(!in_drag_zone((200.0, 18.0), island, -200.0));
    }
}
