//! Per-digit numeric roll (SwiftUI `numericText`): only the digits that
//! change move; each changed slot's old glyph leaves and the new one enters
//! vertically (up while the value rises), with a short stagger from the
//! least significant digit. Monospaced digits keep the row still. Used for
//! the clock, timer, volume / brightness / battery %, elapsed / remaining and
//! System Monitor values. The old whole-value push is `timing::ROLL`.

use crate::spring::{Spring, Springs};

/// Which way the digits travel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollDir {
    /// Value rising: old digit leaves upwards, new one comes up from below.
    Up,
    /// Value falling (a countdown): old digit leaves downwards, new one drops in.
    Down,
}

impl RollDir {
    /// Where the incoming glyph starts, as a y offset from its rest (DIPs,
    /// down positive — macOS flips it) for a line `line_h` high.
    pub fn incoming_from(self, line_h: f32) -> f32 {
        let d = DIGIT_ROLL.travel as f32 * line_h;
        match self {
            Self::Up => d,
            Self::Down => -d,
        }
    }

    /// Where the outgoing glyph ends (y offset, down positive).
    pub fn outgoing_to(self, line_h: f32) -> f32 {
        -self.incoming_from(line_h)
    }
}

/// Look and timing of a digit roll.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DigitRoll {
    /// Travel, × the line height.
    pub travel: f64,
    /// Scale and opacity 0 at the travel's ends.
    pub scale: f64,
    /// Blur radius at the ends (macOS only).
    pub blur: f64,
    /// Delay between consecutive changed digits, from the right.
    pub stagger: f64,
    /// Upper bound of the roll spring's duration.
    pub max_duration: f64,
    /// At most one roll per this many seconds (like `timing::ROLL`).
    pub coalesce: f64,
}

pub const DIGIT_ROLL: DigitRoll =
    DigitRoll { travel: 0.55, scale: 0.8, blur: 3.0, stagger: 0.025, max_duration: 0.4, coalesce: 0.05 };

/// The roll's spring for a motion style: `expand`'s bounce, 70 % of its
/// duration capped at [`DigitRoll::max_duration`] (Natural: 0.35 s / 0.15).
/// On the fade path the changed digits only cross-fade.
pub fn roll_spring(springs: &Springs) -> Spring {
    Spring {
        duration: (springs.expand.duration * 0.7).min(DIGIT_ROLL.max_duration),
        bounce: springs.expand.bounce,
    }
}

/// One character position of the displayed value, right-aligned so units
/// line up ("9" → "10" puts the 9 under the 0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    /// Glyph shown before (`None`: the value was shorter).
    pub old: Option<char>,
    /// Glyph shown after (`None`: the value got shorter; it only leaves).
    pub new: Option<char>,
    /// The glyph differs: this slot rolls.
    pub changed: bool,
    /// Seconds after the change this slot starts (stagger from the right).
    pub delay: f64,
}

/// The slots for a change from `old` to `new`, left to right.
pub fn slots(old: &str, new: &str) -> Vec<Slot> {
    let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let n = a.len().max(b.len());
    let at = |v: &[char], i: usize| (i + v.len()).checked_sub(n).map(|j| v[j]);
    let mut out: Vec<Slot> = (0..n)
        .map(|i| {
            let (o, w) = (at(&a, i), at(&b, i));
            Slot { old: o, new: w, changed: o != w, delay: 0.0 }
        })
        .collect();
    let mut rank = 0.0;
    for s in out.iter_mut().rev().filter(|s| s.changed) {
        s.delay = rank * DIGIT_ROLL.stagger;
        rank += 1.0;
    }
    out
}

/// Up when the digits of `new` read as a larger number than those of `old`,
/// Down when smaller (a countdown); Up when equal or not numbers. Callers
/// with a known sense (a clock always counts up) can ignore it.
pub fn direction(old: &str, new: &str) -> RollDir {
    let num = |s: &str| -> Option<u128> {
        let d: String = s.chars().filter(char::is_ascii_digit).collect();
        d.parse().ok()
    };
    match (num(old), num(new)) {
        (Some(a), Some(b)) if b < a => RollDir::Down,
        _ => RollDir::Up,
    }
}

/// Pen advance of each character of `text` from a whole-string text layout's
/// clusters (`(UTF-16 length, width)` each, as DirectWrite's cluster
/// metrics give them), so a row of per-character surfaces spaces exactly
/// like the text drawn in one piece (kerning, tracking, tabular figures).
/// A cluster of several characters gives its width to its first one.
/// `None` when the clusters don't cover `text` exactly. The Windows
/// `DigitRow` assumes one character per cluster (digits, ':', '%'): the
/// later characters of a multi-character cluster would stack on its first.
pub fn cluster_advances(text: &str, clusters: &[(u16, f32)]) -> Option<Vec<f32>> {
    let mut out = Vec::with_capacity(text.chars().count());
    let mut chars = text.chars();
    for &(len, width) in clusters {
        let mut left = len as usize;
        let mut first = true;
        while left > 0 {
            let ch = chars.next()?;
            left = left.checked_sub(ch.len_utf16())?;
            out.push(if first { width } else { 0.0 });
            first = false;
        }
        if first {
            return None;
        }
    }
    chars.next().is_none().then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spring::{springs_for, MotionStyle};

    fn changed(old: &str, new: &str) -> Vec<bool> {
        slots(old, new).iter().map(|s| s.changed).collect()
    }

    #[test]
    fn only_changed_digits_roll() {
        assert_eq!(changed("12:04", "12:05"), [false, false, false, false, true]);
        assert_eq!(changed("12:59", "13:00"), [false, true, false, true, true]);
        assert_eq!(changed("45%", "45%"), [false, false, false]);
        // Right-aligned: 9 → 10 puts the 9 under the 0.
        let s = slots("9", "10");
        assert_eq!((s[0].old, s[0].new, s[0].changed), (None, Some('1'), true));
        assert_eq!((s[1].old, s[1].new, s[1].changed), (Some('9'), Some('0'), true));
        // Getting shorter: the leading slot only leaves.
        let s = slots("100%", "99%");
        assert_eq!((s[0].old, s[0].new), (Some('1'), None));
        assert_eq!(slots("", "").len(), 0);
    }

    #[test]
    fn advances_come_from_the_whole_string_clusters() {
        // One cluster per character: the kerned widths as laid out.
        assert_eq!(cluster_advances("12:04", &[(1, 9.0), (1, 9.0), (1, 4.5), (1, 9.0), (1, 9.0)]), Some(vec![9.0, 9.0, 4.5, 9.0, 9.0]));
        // A two-character cluster: its width on the first, 0 on the second.
        assert_eq!(cluster_advances("e\u{301}1", &[(2, 7.0), (1, 9.0)]), Some(vec![7.0, 0.0, 9.0]));
        // A surrogate pair is one character of UTF-16 length 2.
        assert_eq!(cluster_advances("\u{1F600}", &[(2, 12.0)]), Some(vec![12.0]));
        // Clusters that don't cover the text exactly: no answer.
        assert_eq!(cluster_advances("12", &[(1, 9.0)]), None);
        assert_eq!(cluster_advances("1", &[(1, 9.0), (1, 9.0)]), None);
        assert_eq!(cluster_advances("\u{1F600}", &[(1, 6.0), (1, 6.0)]), None);
        assert_eq!(cluster_advances("", &[]), Some(vec![]));
    }

    #[test]
    fn stagger_runs_from_the_least_significant_digit() {
        let s = slots("12:59", "13:00");
        let delays: Vec<f64> = s.iter().map(|s| s.delay).collect();
        assert_eq!(delays, [0.0, 0.05, 0.0, 0.025, 0.0]);
        // Unchanged slots never wait.
        assert!(s.iter().filter(|s| !s.changed).all(|s| s.delay == 0.0));
    }

    #[test]
    fn direction_follows_the_value() {
        assert_eq!(direction("45%", "50%"), RollDir::Up);
        assert_eq!(direction("4:59", "4:58"), RollDir::Down);
        assert_eq!(direction("9", "10"), RollDir::Up);
        assert_eq!(direction("12:59", "13:00"), RollDir::Up);
        assert_eq!(direction("--", "5"), RollDir::Up);
        assert_eq!(direction("7", "7"), RollDir::Up);
        // Rising: new comes up from below (y down positive), old leaves upwards.
        assert_eq!(RollDir::Up.incoming_from(20.0), 11.0);
        assert_eq!(RollDir::Up.outgoing_to(20.0), -11.0);
        assert_eq!(RollDir::Down.incoming_from(20.0), -11.0);
    }

    #[test]
    fn roll_is_quick_and_bounded() {
        let n = roll_spring(&springs_for(MotionStyle::Natural, false, false));
        assert!((n.duration - 0.35).abs() < 1e-12 && n.bounce == 0.15, "{n:?}");
        let s = roll_spring(&springs_for(MotionStyle::Snappy, false, false));
        assert!(s.duration < n.duration && s.duration <= DIGIT_ROLL.max_duration);
        assert_eq!(roll_spring(&springs_for(MotionStyle::Natural, false, true)).bounce, 0.0);
        // A whole clock roll (5 changed slots) stays far under Apple's 2 s.
        const { assert!(DIGIT_ROLL.max_duration + 4.0 * DIGIT_ROLL.stagger < 2.0) };
        const { assert!(DIGIT_ROLL.coalesce < DIGIT_ROLL.max_duration) };
        assert_eq!(DIGIT_ROLL, DigitRoll { travel: 0.55, scale: 0.8, blur: 3.0, stagger: 0.025, max_duration: 0.4, coalesce: 0.05 });
    }
}
