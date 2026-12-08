//! Focus timer state machine (behaviour mirrors `app/src/widgets/timer.rs`).
//!
//! Remaining time is always `deadline - now` — there is no tick counting — so
//! it stays exact across a long gap with no redraws. The timer owns no clock
//! and no thread: the host injects an [`Instant`] into every call and uses
//! [`FocusTimer::next_wake`] to arm one one-shot timer for the next redraw.

use std::time::{Duration, Instant};

/// Preset lengths in minutes (the chips next to the ring).
pub const PRESETS: [u32; 4] = [5, 15, 25, 50];
/// Choices offered by the "custom" chip, in minutes.
pub const CUSTOM_CHOICES: [u32; 10] = [1, 2, 3, 10, 20, 30, 45, 60, 90, 120];
/// Shortest allowed length, in minutes.
pub const MIN_MINUTES: u32 = 1;
/// Longest allowed length, in minutes.
pub const MAX_MINUTES: u32 = 600;
/// Length of a fresh timer, in minutes.
pub const DEFAULT_MINUTES: u32 = 25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Set to the full duration, not started.
    Ready,
    /// Counting down to `deadline`.
    Running {
        deadline: Instant,
    },
    Paused {
        remaining: Duration,
    },
    /// Reached zero.
    Finished,
}

#[derive(Clone, Debug)]
pub struct FocusTimer {
    duration: Duration,
    phase: Phase,
}

impl Default for FocusTimer {
    fn default() -> Self {
        FocusTimer::new(DEFAULT_MINUTES)
    }
}

fn length(minutes: u32) -> Duration {
    Duration::from_secs(u64::from(minutes.clamp(MIN_MINUTES, MAX_MINUTES)) * 60)
}

impl FocusTimer {
    /// A ready timer of `minutes` (clamped to 1…600).
    pub fn new(minutes: u32) -> Self {
        FocusTimer {
            duration: length(minutes),
            phase: Phase::Ready,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Full length.
    pub fn duration(&self) -> Duration {
        self.duration
    }

    /// Full length in whole minutes.
    pub fn minutes(&self) -> u32 {
        (self.duration.as_secs() / 60) as u32
    }

    /// Change the length (clamped to 1…600 min). Resets to [`Phase::Ready`].
    pub fn set_minutes(&mut self, minutes: u32) {
        self.duration = length(minutes);
        self.phase = Phase::Ready;
    }

    /// Ready/Finished → run the full duration; Paused → resume; Running → no-op.
    pub fn start(&mut self, now: Instant) {
        self.phase = match self.phase {
            Phase::Ready | Phase::Finished => Phase::Running {
                deadline: now + self.duration,
            },
            Phase::Paused { remaining } => Phase::Running {
                deadline: now + remaining,
            },
            running @ Phase::Running { .. } => running,
        };
    }

    /// Pick a preset length and start it from the beginning.
    pub fn start_preset(&mut self, minutes: u32, now: Instant) {
        self.set_minutes(minutes);
        self.start(now);
    }

    /// Running → Paused (or Finished if the deadline has already passed).
    pub fn pause(&mut self, now: Instant) {
        if let Phase::Running { deadline } = self.phase {
            let remaining = deadline.saturating_duration_since(now);
            self.phase = if remaining > Duration::ZERO {
                Phase::Paused { remaining }
            } else {
                Phase::Finished
            };
        }
    }

    /// Paused → Running; anything else is a no-op.
    pub fn resume(&mut self, now: Instant) {
        if let Phase::Paused { .. } = self.phase {
            self.start(now);
        }
    }

    /// The start/pause button: Running → pause, anything else → start/resume.
    pub fn toggle(&mut self, now: Instant) {
        match self.phase {
            Phase::Running { .. } => self.pause(now),
            _ => self.start(now),
        }
    }

    pub fn reset(&mut self) {
        self.phase = Phase::Ready;
    }

    /// Time left (never negative).
    pub fn remaining(&self, now: Instant) -> Duration {
        match self.phase {
            Phase::Ready => self.duration,
            Phase::Running { deadline } => deadline.saturating_duration_since(now),
            Phase::Paused { remaining } => remaining,
            Phase::Finished => Duration::ZERO,
        }
    }

    /// Elapsed fraction, 0.0 (just started) … 1.0 (done).
    pub fn progress(&self, now: Instant) -> f64 {
        (1.0 - self.remaining(now).as_secs_f64() / self.duration.as_secs_f64()).clamp(0.0, 1.0)
    }

    pub fn is_running(&self) -> bool {
        matches!(self.phase, Phase::Running { .. })
    }

    /// Running or paused — what the island shows as a live activity.
    pub fn is_active(&self) -> bool {
        matches!(self.phase, Phase::Running { .. } | Phase::Paused { .. })
    }

    /// Whether the run has reached zero (already recorded, or due at `now`).
    pub fn finished(&self, now: Instant) -> bool {
        match self.phase {
            Phase::Finished => true,
            Phase::Running { deadline } => now >= deadline,
            Phase::Ready | Phase::Paused { .. } => false,
        }
    }

    /// Move Running → Finished once the deadline has passed. Returns `true`
    /// exactly once per run, on the transition — fire the finish sound and the
    /// "Focus complete" activity when it does.
    pub fn poll(&mut self, now: Instant) -> bool {
        if let Phase::Running { deadline } = self.phase {
            if now >= deadline {
                self.phase = Phase::Finished;
                return true;
            }
        }
        false
    }

    /// When the UI should next redraw: the instant the displayed second
    /// changes (the last wake of a run is the deadline itself). `None` unless
    /// the timer is running with time left.
    ///
    /// The text shows the remaining time rounded *up*, so it changes the moment
    /// the remaining time drops to a whole number of seconds. A host whose
    /// timer fires a hair early just gets a wake a hair later; it never skips
    /// or repeats a displayed second.
    pub fn next_wake(&self, now: Instant) -> Option<Instant> {
        let Phase::Running { deadline } = self.phase else {
            return None;
        };
        let remaining = deadline.saturating_duration_since(now);
        if remaining.is_zero() {
            return None;
        }
        // Whole seconds that must still be shown after the next change.
        let shown_after = ceil_secs(remaining) - 1;
        Some(
            deadline
                .checked_sub(Duration::from_secs(shown_after))
                .unwrap_or(now),
        )
    }

    /// "24:59" (or "1:05:00" for an hour or more); rounds up like
    /// [`format_clock`].
    pub fn compact_text(&self, now: Instant) -> String {
        format_clock(self.remaining(now))
    }

    /// Pretend `by` of a running countdown has already passed (dev previews, or
    /// compensating for time a monotonic clock did not count while asleep). A
    /// run with less than `by` left ends at `now`. Other phases are untouched.
    pub fn skip(&mut self, by: Duration, now: Instant) {
        if let Phase::Running { deadline } = self.phase {
            let remaining = deadline.saturating_duration_since(now);
            self.phase = Phase::Running {
                deadline: if remaining > by { deadline - by } else { now },
            };
        }
    }
}

/// Whole seconds in `d`, rounded up.
fn ceil_secs(d: Duration) -> u64 {
    d.as_secs() + u64::from(d.subsec_nanos() > 0)
}

/// Countdown text. Rounds *up*, so the display reads "00:01" until the very
/// end: "MM:SS", or "H:MM:SS" from one hour.
pub fn format_clock(remaining: Duration) -> String {
    let s = ceil_secs(remaining);
    let (h, m, s) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEC: Duration = Duration::from_secs(1);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn mins(n: u64) -> Duration {
        Duration::from_secs(n * 60)
    }

    /// A started timer and its start instant.
    fn started(minutes: u32) -> (FocusTimer, Instant) {
        let t0 = Instant::now();
        let mut t = FocusTimer::new(minutes);
        t.start(t0);
        (t, t0)
    }

    #[test]
    fn presets_and_limits_match_macos() {
        assert_eq!(PRESETS, [5, 15, 25, 50]);
        assert_eq!(CUSTOM_CHOICES, [1, 2, 3, 10, 20, 30, 45, 60, 90, 120]);
        assert_eq!((MIN_MINUTES, MAX_MINUTES, DEFAULT_MINUTES), (1, 600, 25));
        assert_eq!(FocusTimer::default().minutes(), 25);
    }

    #[test]
    fn new_timer_is_ready_with_full_duration() {
        let t0 = Instant::now();
        let t = FocusTimer::new(25);
        assert_eq!(t.phase(), Phase::Ready);
        assert_eq!(t.duration(), mins(25));
        assert_eq!(t.remaining(t0), mins(25));
        assert_eq!(t.compact_text(t0), "25:00");
        assert_eq!(t.progress(t0), 0.0);
        assert!(!t.is_running());
        assert!(!t.is_active());
        assert!(!t.finished(t0));
    }

    #[test]
    fn counts_down_from_a_deadline_and_rounds_up() {
        let (t, t0) = started(25);
        assert_eq!(
            t.phase(),
            Phase::Running {
                deadline: t0 + mins(25)
            }
        );
        assert!(t.is_running() && t.is_active());
        assert_eq!(t.compact_text(t0 + ms(400)), "25:00"); // rounds up
        assert_eq!(t.compact_text(t0 + SEC), "24:59");
        assert_eq!(t.remaining(t0 + mins(5)), mins(20));
        assert!((t.progress(t0 + mins(5)) - 0.2).abs() < 1e-9);
        assert!(!t.finished(t0 + mins(5)));
    }

    #[test]
    fn start_while_running_is_a_no_op() {
        let (mut t, t0) = started(5);
        let before = t.phase();
        t.start(t0 + mins(1));
        assert_eq!(t.phase(), before);
    }

    #[test]
    fn pause_freezes_and_resume_continues() {
        let (mut t, t0) = started(5);
        t.pause(t0 + mins(1));
        assert_eq!(t.phase(), Phase::Paused { remaining: mins(4) });
        assert!(t.is_active() && !t.is_running());
        // Time passes while paused: nothing moves.
        let later = t0 + mins(1) + Duration::from_secs(1_000);
        assert_eq!(t.remaining(later), mins(4));
        assert!(!t.finished(later));
        assert!(!t.poll(later));
        assert_eq!(t.next_wake(later), None);
        t.resume(later);
        assert!(t.is_running());
        assert_eq!(t.compact_text(later + Duration::from_secs(40)), "03:20");
    }

    #[test]
    fn repeated_pause_resume_accumulates_exactly() {
        let (mut t, t0) = started(10);
        let mut now = t0;
        for _ in 0..5 {
            now += Duration::from_secs(30);
            t.pause(now);
            now += Duration::from_secs(7); // paused gap, not counted
            t.resume(now);
        }
        // 5 x 30 s ran; 7 s gaps did not count.
        assert_eq!(t.remaining(now), mins(10) - Duration::from_secs(150));
    }

    #[test]
    fn resume_only_applies_to_a_paused_timer() {
        let t0 = Instant::now();
        let mut t = FocusTimer::new(5);
        t.resume(t0);
        assert_eq!(
            t.phase(),
            Phase::Ready,
            "resume must not start a ready timer"
        );
        t.start(t0);
        t.resume(t0 + SEC);
        assert_eq!(
            t.phase(),
            Phase::Running {
                deadline: t0 + mins(5)
            }
        );
    }

    #[test]
    fn pause_on_a_timer_that_is_not_running_is_a_no_op() {
        let t0 = Instant::now();
        let mut t = FocusTimer::new(5);
        t.pause(t0);
        assert_eq!(t.phase(), Phase::Ready);
    }

    #[test]
    fn toggle_flips_between_running_and_paused() {
        let t0 = Instant::now();
        let mut t = FocusTimer::new(5);
        t.toggle(t0); // ready -> running
        assert!(t.is_running());
        t.toggle(t0 + mins(1)); // running -> paused
        assert_eq!(t.phase(), Phase::Paused { remaining: mins(4) });
        t.toggle(t0 + mins(2)); // paused -> running
        assert_eq!(
            t.phase(),
            Phase::Running {
                deadline: t0 + mins(2) + mins(4)
            }
        );
    }

    #[test]
    fn finishes_exactly_at_zero_and_only_reports_once() {
        let (mut t, t0) = started(15);
        let deadline = t0 + mins(15);
        let just_before = deadline - Duration::from_nanos(1);
        assert!(!t.finished(just_before));
        assert!(!t.poll(just_before));
        assert_eq!(t.compact_text(just_before), "00:01");
        assert!(t.is_running());

        assert!(t.finished(deadline), "finished exactly at zero");
        assert!(t.poll(deadline));
        assert_eq!(t.phase(), Phase::Finished);
        assert!(!t.poll(deadline), "finish reported only once");
        assert!(t.finished(deadline + mins(10)), "stays finished");
        assert_eq!(t.remaining(deadline), Duration::ZERO);
        assert_eq!(t.compact_text(deadline), "00:00");
        assert_eq!(t.progress(deadline), 1.0);
        assert!(!t.is_active() && !t.is_running());
        assert_eq!(t.next_wake(deadline), None);
    }

    #[test]
    fn reset_restores_and_finished_start_runs_the_full_length_again() {
        let (mut t, t0) = started(15);
        let deadline = t0 + mins(15);
        assert!(t.poll(deadline));
        t.reset();
        assert_eq!(t.phase(), Phase::Ready);
        assert_eq!(t.remaining(deadline), mins(15));

        // Finished -> start (no reset in between) also restarts from full.
        t.start(deadline);
        assert!(t.poll(deadline + mins(15)));
        t.start(deadline + mins(20));
        assert_eq!(t.remaining(deadline + mins(20)), mins(15));
        assert!(t.is_running());
    }

    #[test]
    fn reset_from_running_and_paused() {
        let (mut t, t0) = started(25);
        t.reset();
        assert_eq!(t.phase(), Phase::Ready);
        t.start(t0);
        t.pause(t0 + mins(3));
        t.reset();
        assert_eq!(t.remaining(t0 + mins(3)), mins(25));
        assert_eq!(t.phase(), Phase::Ready);
    }

    #[test]
    fn deadline_survives_long_gaps_without_redraws() {
        let (mut t, t0) = started(50);
        assert_eq!(t.compact_text(t0 + mins(49)), "01:00");
        let far = t0 + mins(49) + Duration::from_secs(3600);
        assert_eq!(t.remaining(far), Duration::ZERO);
        assert!(t.finished(far));
        assert!(t.poll(far));
    }

    #[test]
    fn pause_after_the_deadline_finishes() {
        let (mut t, t0) = started(1);
        t.pause(t0 + Duration::from_secs(61));
        assert_eq!(t.phase(), Phase::Finished);
        // Pausing exactly at the deadline also finishes (nothing left to pause).
        let (mut t, t0) = started(1);
        t.pause(t0 + mins(1));
        assert_eq!(t.phase(), Phase::Finished);
    }

    #[test]
    fn set_minutes_clamps_and_resets() {
        let (mut t, t0) = started(25);
        t.set_minutes(0);
        assert_eq!(t.phase(), Phase::Ready);
        assert_eq!(t.minutes(), 1);
        t.set_minutes(10_000);
        assert_eq!(t.minutes(), MAX_MINUTES);
        assert_eq!(t.duration(), mins(600));
        t.set_minutes(45);
        assert_eq!(t.compact_text(t0), "45:00");
        assert_eq!(FocusTimer::new(0).minutes(), 1);
        assert_eq!(FocusTimer::new(u32::MAX).minutes(), MAX_MINUTES);
    }

    #[test]
    fn start_preset_sets_the_length_and_starts() {
        let t0 = Instant::now();
        let mut t = FocusTimer::default();
        t.start_preset(50, t0);
        assert_eq!(t.minutes(), 50);
        assert_eq!(
            t.phase(),
            Phase::Running {
                deadline: t0 + mins(50)
            }
        );
        // Picking another preset mid-run restarts from its full length.
        t.start_preset(5, t0 + mins(10));
        assert_eq!(t.remaining(t0 + mins(10)), mins(5));
    }

    #[test]
    fn skip_moves_a_running_deadline_only() {
        let (mut t, t0) = started(25);
        t.skip(mins(7) + Duration::from_secs(23), t0);
        assert_eq!(
            t.remaining(t0),
            mins(25) - mins(7) - Duration::from_secs(23)
        );
        let mut ready = FocusTimer::new(25);
        ready.skip(mins(5), t0);
        assert_eq!(ready.phase(), Phase::Ready);
        // Skipping past the end finishes the run at `now` (and polls once).
        t.skip(mins(60), t0);
        assert!(t.finished(t0));
        assert!(t.poll(t0));
        assert!(!t.poll(t0));
    }

    #[test]
    fn format_clock_edge_cases() {
        let f = |ms_total: u64| format_clock(Duration::from_millis(ms_total));
        assert_eq!(f(0), "00:00");
        assert_eq!(f(1), "00:01", "any sliver rounds up");
        assert_eq!(f(5_000), "00:05");
        assert_eq!(f(59_010), "01:00");
        assert_eq!(f(60_000), "01:00");
        assert_eq!(f(1_499_000), "24:59");
        assert_eq!(f(59 * 60_000 + 59_000), "59:59");
        assert_eq!(f(59 * 60_000 + 59_001), "1:00:00", "rolls over into hours");
        assert_eq!(f(3_600_000), "1:00:00");
        assert_eq!(f(3_900_000), "1:05:00");
        assert_eq!(f(10 * 3_600_000), "10:00:00");
    }

    #[test]
    fn hour_long_timer_text() {
        let (t, t0) = started(60);
        assert_eq!(t.compact_text(t0), "1:00:00");
        assert_eq!(t.compact_text(t0 + ms(999)), "1:00:00");
        assert_eq!(t.compact_text(t0 + SEC), "59:59");
        let (t, t0) = started(120);
        assert_eq!(t.compact_text(t0 + mins(55)), "1:05:00");
    }

    #[test]
    fn next_wake_is_none_unless_running_with_time_left() {
        let t0 = Instant::now();
        let mut t = FocusTimer::new(5);
        assert_eq!(t.next_wake(t0), None, "ready");
        t.start(t0);
        assert!(t.next_wake(t0).is_some(), "running");
        t.pause(t0 + SEC);
        assert_eq!(t.next_wake(t0 + SEC), None, "paused");
        t.resume(t0 + SEC);
        assert_eq!(t.next_wake(t0 + mins(5) + SEC), None, "past the deadline");
    }

    #[test]
    fn next_wake_is_the_next_whole_second_boundary() {
        let (t, t0) = started(25);
        // At the start the text is "25:00"; it flips to "24:59" one second in.
        assert_eq!(t.next_wake(t0), Some(t0 + SEC));
        // Mid-second: the same boundary, 600 ms away.
        assert_eq!(t.next_wake(t0 + ms(400)), Some(t0 + SEC));
        // Exactly on a boundary: the following one.
        assert_eq!(t.next_wake(t0 + SEC), Some(t0 + 2 * SEC));
        assert_eq!(t.next_wake(t0 + SEC + ms(1)), Some(t0 + 2 * SEC));
        // Alignment follows the deadline, not the wake-up instants.
        assert_eq!(
            t.next_wake(t0 + mins(24) + ms(250)),
            Some(t0 + mins(24) + SEC)
        );
    }

    #[test]
    fn last_wake_of_a_run_is_the_deadline() {
        let (t, t0) = started(1);
        let deadline = t0 + mins(1);
        assert_eq!(t.next_wake(deadline - ms(400)), Some(deadline));
        assert_eq!(t.next_wake(deadline - SEC), Some(deadline));
        assert_eq!(t.next_wake(deadline - SEC - ms(1)), Some(deadline - SEC));
        assert_eq!(t.next_wake(deadline), None);
    }

    #[test]
    fn next_wake_always_changes_the_text() {
        // At every sampled instant: just before the wake the text is unchanged,
        // at the wake it has moved on. So one timer per wake never skips or
        // repeats a displayed second.
        let (t, t0) = started(2);
        let mut off = Duration::ZERO;
        while off < mins(2) {
            let now = t0 + off;
            let wake = t.next_wake(now).expect("running");
            assert!(wake > now, "wake {wake:?} must be in the future of {off:?}");
            assert_eq!(
                t.compact_text(wake - Duration::from_nanos(1)),
                t.compact_text(now),
                "text changed before the wake (offset {off:?})"
            );
            assert_ne!(
                t.compact_text(wake),
                t.compact_text(now),
                "text did not change at the wake (offset {off:?})"
            );
            off += ms(137);
        }
    }

    #[test]
    fn next_wake_after_resume_aligns_to_the_new_deadline() {
        let (mut t, t0) = started(5);
        t.pause(t0 + Duration::from_secs(10) + ms(300));
        let resumed = t0 + Duration::from_secs(100);
        t.resume(resumed);
        // 4:49.7 left: text "04:50", flips 700 ms after resuming.
        assert_eq!(t.compact_text(resumed), "04:50");
        assert_eq!(t.next_wake(resumed), Some(resumed + ms(700)));
    }
}
