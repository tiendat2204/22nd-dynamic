//! Pointer input helpers shared by the island front ends.

/// Trackpad travel (points) per volume step.
pub const SCROLL_STEP_PT: f64 = 26.0;

/// Turns scroll events over the island into discrete volume steps.
///
/// Trackpads report many small precise deltas: they accumulate, one step per
/// [`SCROLL_STEP_PT`]. Momentum (the glide after lift-off) is ignored so a
/// flick never runs the volume away. A mouse wheel gives one step per notch.
#[derive(Debug, Default)]
pub struct ScrollAccumulator {
    acc: f64,
}

impl ScrollAccumulator {
    /// Feed one scroll event. Returns signed volume steps (+ = up).
    pub fn feed(&mut self, dy: f64, precise: bool, momentum: bool) -> i32 {
        if momentum || !dy.is_finite() {
            return 0;
        }
        if !precise {
            self.acc = 0.0;
            return if dy > 0.0 {
                1
            } else if dy < 0.0 {
                -1
            } else {
                0
            };
        }
        if self.acc != 0.0 && self.acc.signum() != dy.signum() {
            self.acc = 0.0;
        }
        self.acc += dy;
        let steps = (self.acc / SCROLL_STEP_PT).trunc();
        self.acc -= steps * SCROLL_STEP_PT;
        steps as i32
    }

    /// Forget any partial step (start of a new gesture).
    pub fn reset(&mut self) {
        self.acc = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trackpad_accumulates_26pt_per_step() {
        let mut a = ScrollAccumulator::default();
        assert_eq!(a.feed(10.0, true, false), 0);
        assert_eq!(a.feed(10.0, true, false), 0);
        assert_eq!(a.feed(10.0, true, false), 1);
        assert_eq!(a.feed(60.0, true, false), 2);
    }

    #[test]
    fn momentum_ignored() {
        let mut a = ScrollAccumulator::default();
        assert_eq!(a.feed(100.0, true, true), 0);
        assert_eq!(a.feed(20.0, true, false), 0);
    }

    #[test]
    fn wheel_steps_once_per_event() {
        let mut a = ScrollAccumulator::default();
        assert_eq!(a.feed(0.1, false, false), 1);
        assert_eq!(a.feed(-3.0, false, false), -1);
        assert_eq!(a.feed(0.0, false, false), 0);
    }

    #[test]
    fn reversal_drops_remainder() {
        let mut a = ScrollAccumulator::default();
        assert_eq!(a.feed(20.0, true, false), 0);
        assert_eq!(a.feed(-20.0, true, false), 0);
        assert_eq!(a.feed(-10.0, true, false), -1);
    }

    #[test]
    fn reset_clears() {
        let mut a = ScrollAccumulator::default();
        a.feed(25.0, true, false);
        a.reset();
        assert_eq!(a.feed(2.0, true, false), 0);
    }
}
