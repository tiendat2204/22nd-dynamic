//! Karaoke fill math (the `Karaoke` lyric transition): how far the current
//! line is lit over time, word by word when the source has word timing
//! (NetEase YRC, word-timed TTML, enhanced LRC), else as one sweep across the
//! line's time span.
//!
//! Platform-free: the apps turn the [`FillKey`]s into widths with their own
//! text measuring (`upto` is a byte index into the line's text, so a key's
//! width is the width of `&text[..upto]`), then [`sweep`] makes a keyframe
//! schedule from "now" that runs on the compositor (Windows) or Core
//! Animation (macOS) — no per-frame CPU.

use crate::LyricLine;

/// The lit part of a line at a moment: `&text[..upto]` is lit at track
/// second `at` (lyric time, before the lyric offset). Between two keys the lit
/// width moves linearly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillKey {
    pub at: f64,
    pub upto: usize,
}

/// Without a next line, a line-timed sweep lasts this long (s).
pub const LAST_LINE_SPAN: f64 = 4.0;
/// A line-timed sweep lasts the line's span, within these bounds (s).
pub const SPAN_RANGE: (f64, f64) = (1.0, 12.0);

/// The karaoke fill of the line on screen, as the controller hands it to
/// the island: the line's text and keys, and the lyric clock at `at`.
#[derive(Clone, Debug, PartialEq)]
pub struct LineFill {
    pub text: String,
    pub keys: Vec<FillKey>,
    /// Lyric time (track position minus the lyric offset) at `at`.
    pub t: f64,
    pub at: std::time::Instant,
    /// Playback rate (> 0) while playing; 0 while paused.
    pub rate: f64,
}

impl LineFill {
    /// The fill of `lines[idx]` at track position `pos` (lyric `offset`
    /// applied) at `at`; `None` for a blank line. `rate` 0 / unset counts
    /// as 1 while playing.
    pub fn new(lines: &[LyricLine], idx: usize, pos: f64, offset: f64, playing: bool, rate: f64, at: std::time::Instant) -> Option<LineFill> {
        let keys = fill_keys(lines, idx);
        if keys.is_empty() {
            return None;
        }
        let rate = match (playing, rate.is_finite() && rate > 0.0) {
            (false, _) => 0.0,
            (true, true) => rate,
            (true, false) => 1.0,
        };
        Some(LineFill { text: lines[idx].text.clone(), keys, t: pos - offset, at, rate })
    }

    /// Lyric time at `now`.
    pub fn t_at(&self, now: std::time::Instant) -> f64 {
        self.t + now.saturating_duration_since(self.at).as_secs_f64() * self.rate
    }

    /// The fill from `now` on, with each key's lit width from `width_of`
    /// (the width of `&text[..upto]`, plus any leading inset).
    pub fn sweep(&self, now: std::time::Instant, width_of: impl Fn(usize) -> f32) -> Sweep {
        let points: Vec<(f64, f32)> = self.keys.iter().map(|k| (k.at, width_of(k.upto))).collect();
        sweep(&points, self.t_at(now), self.rate, self.rate > 0.0)
    }
}

/// Fill keys of `lines[idx]`: per word (each word lights from its start to
/// its end, the fill holds in between) when the words map onto the text,
/// else one sweep over the line's span (to the next non-empty line, at most
/// 12 s, at least 1 s; 4 s for the last line). Empty for an empty line or a
/// bad index.
pub fn fill_keys(lines: &[LyricLine], idx: usize) -> Vec<FillKey> {
    let Some(line) = lines.get(idx) else { return Vec::new() };
    if line.text.trim().is_empty() {
        return Vec::new();
    }
    if let Some(keys) = word_keys(line) {
        return keys;
    }
    let next = lines.iter().skip(idx + 1).find(|l| !l.text.trim().is_empty()).map(|l| l.start);
    let span = next.map_or(LAST_LINE_SPAN, |n| (n - line.start).clamp(SPAN_RANGE.0, SPAN_RANGE.1));
    vec![FillKey { at: line.start, upto: 0 }, FillKey { at: line.start + span, upto: line.text.len() }]
}

/// Byte boundaries of the words in `text` (the end of each word's visible
/// characters), or `None` when the words don't spell the text (whitespace
/// aside).
pub fn word_bounds(text: &str, words: &[crate::LyricWord]) -> Option<Vec<usize>> {
    let mut chars = text.char_indices().peekable();
    let mut out = Vec::with_capacity(words.len());
    let mut end = 0;
    for w in words {
        for wc in w.text.chars().filter(|c| !c.is_whitespace()) {
            // Whitespace in the text between word characters is skipped.
            while chars.peek().is_some_and(|(_, c)| c.is_whitespace()) {
                chars.next();
            }
            let (i, c) = chars.next()?;
            if c != wc {
                return None;
            }
            end = i + c.len_utf8();
        }
        out.push(end);
    }
    // Nothing visible may be left over.
    chars.all(|(_, c)| c.is_whitespace()).then_some(out)
}

fn word_keys(line: &LyricLine) -> Option<Vec<FillKey>> {
    if line.words.is_empty() {
        return None;
    }
    let bounds = word_bounds(&line.text, &line.words)?;
    let mut keys: Vec<FillKey> = Vec::with_capacity(line.words.len() * 2);
    let mut lit = 0;
    let mut push = |at: f64, upto: usize| {
        // Never back in time: a word starting before the previous ended
        // starts when that one ends.
        let at = keys.last().map_or(at, |k: &FillKey| at.max(k.at));
        if keys.last().is_some_and(|k| k.at == at && k.upto == upto) {
            return;
        }
        keys.push(FillKey { at, upto });
    };
    for (w, b) in line.words.iter().zip(bounds) {
        push(w.start, lit);
        push(w.end.max(w.start), b);
        lit = b;
    }
    Some(keys)
}

/// Value (lit width) at lyric time `t` of a piecewise-linear `points`
/// timeline (`(time, width)`, times non-decreasing): the first width
/// before it starts, the last after it ends.
pub fn value_at(points: &[(f64, f32)], t: f64) -> f32 {
    let Some(first) = points.first() else { return 0.0 };
    if t <= first.0 {
        return first.1;
    }
    for pair in points.windows(2) {
        let ((t0, v0), (t1, v1)) = (pair[0], pair[1]);
        if t < t1 {
            if t1 <= t0 {
                return v1;
            }
            let f = ((t - t0) / (t1 - t0)) as f32;
            return v0 + (v1 - v0) * f;
        }
    }
    points[points.len() - 1].1
}

/// A fill animation from now: start at `from`, then reach each width at
/// its time (seconds from now), linearly. No keys: hold at `from`.
#[derive(Clone, Debug, PartialEq)]
pub struct Sweep {
    pub from: f32,
    pub keys: Vec<(f64, f32)>,
}

impl Sweep {
    /// Length of the animation (s), 0 when it holds.
    pub fn duration(&self) -> f64 {
        self.keys.last().map_or(0.0, |k| k.0)
    }

    /// Keyframes normalised to the duration: `(progress 0..=1, width)`, the
    /// first at 0 (`from`). Empty when the sweep holds.
    pub fn normalized(&self) -> Vec<(f32, f32)> {
        let d = self.duration();
        if d <= 0.0 {
            return Vec::new();
        }
        let mut out = vec![(0.0, self.from)];
        out.extend(self.keys.iter().map(|&(s, v)| ((s / d).clamp(0.0, 1.0) as f32, v)));
        out
    }
}

/// The fill from lyric time `t` on: where it is now, and the remaining
/// points in real seconds at playback `rate` (only while `playing`).
pub fn sweep(points: &[(f64, f32)], t: f64, rate: f64, playing: bool) -> Sweep {
    let from = value_at(points, t);
    if !playing || !(rate.is_finite() && rate > 0.0) {
        return Sweep { from, keys: Vec::new() };
    }
    let keys = points.iter().filter(|p| p.0 > t).map(|&(at, v)| ((at - t) / rate, v)).collect();
    Sweep { from, keys }
}

/// Lit share (0..=1) of `lines[idx]` at lyric time `t`, by characters —
/// for a quick check or a renderer that can't measure.
pub fn line_progress(lines: &[LyricLine], idx: usize, t: f64) -> f64 {
    let keys = fill_keys(lines, idx);
    let Some(line) = lines.get(idx) else { return 0.0 };
    let total = line.text.chars().count().max(1) as f32;
    let points: Vec<(f64, f32)> =
        keys.iter().map(|k| (k.at, line.text[..k.upto].chars().count() as f32 / total)).collect();
    if points.is_empty() {
        return 0.0;
    }
    f64::from(value_at(&points, t)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LyricWord;

    fn line(start: f64, text: &str) -> LyricLine {
        LyricLine { start, text: text.into(), ..Default::default() }
    }

    fn word(start: f64, end: f64, text: &str) -> LyricWord {
        LyricWord { start, end, text: text.into() }
    }

    #[test]
    fn line_timing_sweeps_to_the_next_line() {
        let lines = vec![line(10.0, "Hello world"), line(14.0, "Next")];
        let keys = fill_keys(&lines, 0);
        assert_eq!(keys, vec![FillKey { at: 10.0, upto: 0 }, FillKey { at: 14.0, upto: 11 }]);
    }

    #[test]
    fn line_span_is_bounded_and_skips_blank_lines() {
        let lines = vec![line(0.0, "a"), line(0.2, " "), line(0.5, "b"), line(60.0, "c")];
        assert_eq!(fill_keys(&lines, 0)[1].at, 1.0, "at least a second");
        assert_eq!(fill_keys(&lines, 2)[1].at, 0.5 + 12.0, "at most 12 s");
        assert_eq!(fill_keys(&lines, 3)[1].at, 60.0 + LAST_LINE_SPAN);
        assert!(fill_keys(&lines, 1).is_empty(), "blank line");
        assert!(fill_keys(&lines, 9).is_empty());
    }

    #[test]
    fn words_light_one_by_one_and_hold_between() {
        let mut l = line(1.0, "Hi there");
        l.words = vec![word(1.0, 1.5, "Hi "), word(2.0, 3.0, "there")];
        let keys = fill_keys(&[l], 0);
        let k = |at, upto| FillKey { at, upto };
        assert_eq!(keys, vec![k(1.0, 0), k(1.5, 2), k(2.0, 2), k(3.0, 8)]);
    }

    #[test]
    fn overlapping_words_never_go_back_in_time() {
        let mut l = line(0.0, "ab");
        l.words = vec![word(0.0, 1.0, "a"), word(0.5, 2.0, "b")];
        let keys = fill_keys(&[l], 0);
        assert!(keys.windows(2).all(|w| w[0].at <= w[1].at));
        assert_eq!(keys.last().unwrap().upto, 2);
    }

    #[test]
    fn words_that_do_not_spell_the_text_fall_back_to_line_timing() {
        let mut l = line(0.0, "Hello");
        l.words = vec![word(0.0, 1.0, "Bye")];
        assert_eq!(fill_keys(&[l], 0).len(), 2);
    }

    #[test]
    fn word_bounds_handle_collapsed_whitespace_and_multibyte_text() {
        let words = vec![word(0.0, 1.0, "Tôi  "), word(1.0, 2.0, "yêu"), word(2.0, 3.0, " em")];
        assert_eq!(word_bounds("Tôi yêu em", &words), Some(vec![4, 9, 12]));
        assert_eq!(word_bounds("Tôi yêu em nữa", &words), None, "text left over");
        // CJK syllables without spaces.
        let words = vec![word(0.0, 1.0, "我"), word(1.0, 2.0, "爱")];
        assert_eq!(word_bounds("我爱", &words), Some(vec![3, 6]));
    }

    #[test]
    fn value_interpolates_and_clamps() {
        let p = [(1.0, 0.0), (2.0, 10.0), (3.0, 10.0), (4.0, 30.0)];
        assert_eq!(value_at(&p, 0.0), 0.0);
        assert_eq!(value_at(&p, 1.5), 5.0);
        assert_eq!(value_at(&p, 2.5), 10.0);
        assert_eq!(value_at(&p, 3.5), 20.0);
        assert_eq!(value_at(&p, 9.0), 30.0);
        assert_eq!(value_at(&[], 1.0), 0.0);
    }

    #[test]
    fn sweep_runs_from_now_at_the_playback_rate() {
        let p = [(1.0, 0.0), (2.0, 10.0), (4.0, 30.0)];
        let s = sweep(&p, 1.5, 2.0, true);
        assert_eq!(s.from, 5.0);
        assert_eq!(s.keys, vec![(0.25, 10.0), (1.25, 30.0)]);
        assert_eq!(s.duration(), 1.25);
        assert_eq!(s.normalized(), vec![(0.0, 5.0), (0.2, 10.0), (1.0, 30.0)]);
    }

    #[test]
    fn paused_or_finished_sweeps_hold() {
        let p = [(1.0, 0.0), (2.0, 10.0)];
        let paused = sweep(&p, 1.5, 1.0, false);
        assert_eq!((paused.from, paused.keys.len(), paused.duration()), (5.0, 0, 0.0));
        assert!(paused.normalized().is_empty());
        let done = sweep(&p, 5.0, 1.0, true);
        assert_eq!((done.from, done.keys.len()), (10.0, 0));
        assert!(sweep(&p, 1.5, 0.0, true).keys.is_empty(), "rate 0 holds");
    }

    #[test]
    fn line_fill_follows_the_clock() {
        let t0 = std::time::Instant::now();
        let lines = vec![line(10.0, "abcd"), line(14.0, "e")];
        let f = LineFill::new(&lines, 0, 11.5, 0.5, true, 0.0, t0).unwrap();
        assert_eq!((f.t, f.rate), (11.0, 1.0), "offset applied, unset rate = 1");
        let later = t0 + std::time::Duration::from_millis(500);
        assert!((f.t_at(later) - 11.5).abs() < 1e-9);
        let s = f.sweep(t0, |upto| upto as f32 * 10.0);
        assert_eq!(s.from, 10.0);
        assert_eq!(s.keys, vec![(3.0, 40.0)]);
        let paused = LineFill::new(&lines, 0, 11.5, 0.5, false, 1.0, t0).unwrap();
        assert_eq!(paused.t_at(later), 11.0);
        assert!(paused.sweep(later, |u| u as f32).keys.is_empty());
        assert!(LineFill::new(&[line(0.0, " ")], 0, 1.0, 0.0, true, 1.0, t0).is_none());
    }

    #[test]
    fn line_progress_by_words_and_by_line() {
        let mut l = line(0.0, "ab cd");
        l.words = vec![word(0.0, 1.0, "ab "), word(2.0, 3.0, "cd")];
        let lines = vec![l, line(10.0, "x")];
        assert_eq!(line_progress(&lines, 0, -1.0), 0.0);
        assert!((line_progress(&lines, 0, 1.5) - 0.4).abs() < 1e-6);
        assert_eq!(line_progress(&lines, 0, 9.0), 1.0);
        assert!((line_progress(&lines, 1, 11.0) - 0.25).abs() < 1e-6, "line-timed: 1 s of 4");
    }
}
