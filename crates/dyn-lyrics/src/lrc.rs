//! LRC parsing.
//!
//! Supported:
//! - one or more timestamps per line: `[01:02.30][02:10.00]text`
//!   (`mm:ss`, `mm:ss.x`, `mm:ss.xx`, `mm:ss.xxx`, and `mm:ss:xx`)
//! - `[offset:+/-ms]` (positive = lyrics shown earlier, per the LRC convention)
//! - metadata tags (`[ar:]`, `[ti:]`, `[by:]`, ...) are ignored
//! - enhanced word-timing tags `<mm:ss.xx>` are stripped from the text
//! - empty lines are kept as instrumental breaks only when the next line
//!   starts more than [`BREAK_MIN_GAP`] seconds later
//!
//! Output is sorted by start time.

use dyn_core::LyricLine;

use crate::clean::is_credit_or_notice_line;

/// Minimum gap (seconds) after an empty line for it to be kept as a break.
pub const BREAK_MIN_GAP: f64 = 5.0;

/// Tail added after the last word timestamp to estimate when a sung line ends.
pub const WORD_TAIL_SECS: f64 = 0.6;

/// Parse LRC text into sorted lyric lines. Lines without a timestamp are ignored.
pub fn parse_lrc(text: &str) -> Vec<LyricLine> {
    let mut offset_ms: f64 = 0.0;
    // (start, sung-line end from word timings, text)
    let mut raw: Vec<(f64, Option<f64>, String)> = Vec::new();

    for line in text.lines() {
        let mut rest = line.trim_start_matches('\u{feff}').trim();
        let mut stamps: Vec<f64> = Vec::new();
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            let tag = &stripped[..end];
            if let Some(t) = parse_timestamp(tag) {
                stamps.push(t);
            } else if let Some(v) = tag_value(tag, "offset") {
                if let Ok(ms) = v.trim().trim_start_matches('+').parse::<f64>() {
                    offset_ms = ms;
                }
            } else if stamps.is_empty() {
                // Metadata tag (or garbage) at line start: ignore the whole line.
                rest = "";
                break;
            } else {
                // Bracketed text after timestamps belongs to the lyric itself.
                break;
            }
            rest = stripped[end + 1..].trim_start();
        }
        if stamps.is_empty() {
            continue;
        }
        let (text, last_word) = strip_word_tags(rest);
        if !text.is_empty() && is_credit_or_notice_line(&text) {
            continue;
        }
        // "♪", "...", "---": placeholders, treated as instrumental breaks.
        let text = if text.chars().any(char::is_alphanumeric) { text } else { String::new() };
        let end = match (stamps.len(), last_word) {
            (1, Some(w)) if !text.is_empty() => Some((w + WORD_TAIL_SECS).max(stamps[0])),
            _ => None,
        };
        for t in stamps {
            raw.push((t, end, text.clone()));
        }
    }

    let shift = offset_ms / 1000.0;
    for (t, end, _) in &mut raw {
        *t = (*t - shift).max(0.0);
        if let Some(e) = end {
            *e = (*e - shift).max(0.0);
        }
    }
    // Stable sort keeps file order for identical stamps.
    raw.sort_by(|a, b| a.0.total_cmp(&b.0));
    let raw = insert_word_timing_breaks(raw);

    let mut out: Vec<LyricLine> = Vec::with_capacity(raw.len());
    for i in 0..raw.len() {
        let (start, _, ref text) = raw[i];
        if text.is_empty() {
            let next = raw[i + 1..].iter().find(|(_, _, t)| !t.is_empty()).map(|(s, _, _)| *s);
            let keep = match next {
                Some(n) => n - start > BREAK_MIN_GAP,
                None => true, // trailing break: end of the lyrics
            };
            let prev_empty = out.last().is_some_and(|l| l.text.is_empty());
            // Leading breaks carry no information (nothing is active yet).
            if !keep || prev_empty || out.is_empty() {
                continue;
            }
        }
        out.push(LyricLine { start, text: text.clone(), translation: None });
    }
    if out.iter().all(|l| l.text.is_empty()) {
        return Vec::new();
    }
    out
}

/// After a sung line whose word timings end well before the next line, insert
/// an empty break at the line's end so the island clears during the gap.
///
/// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/lyrics.rs
/// `insert_instrumental_breaks`, modified 2026-12-08.
fn insert_word_timing_breaks(raw: Vec<(f64, Option<f64>, String)>) -> Vec<(f64, Option<f64>, String)> {
    let mut out = Vec::with_capacity(raw.len() + 4);
    for i in 0..raw.len() {
        let (start, end, ref text) = raw[i];
        out.push((start, end, text.clone()));
        let (Some(e), false) = (end, text.is_empty()) else { continue };
        // Gap to the next *sung* line; an explicit break in between doesn't matter.
        let next_entry = raw.get(i + 1).map(|(s, _, _)| *s);
        let next_sung = raw[i + 1..].iter().find(|(_, _, t)| !t.is_empty()).map(|(s, _, _)| *s);
        if let (Some(ne), Some(ns)) = (next_entry, next_sung) {
            if e > start && ne > e && ns - e > BREAK_MIN_GAP {
                out.push((e, None, String::new()));
            }
        }
    }
    out
}

/// Attach translation lines (parsed from a second LRC) to `lines` by matching
/// start times. Translations equal to the original text are skipped.
pub fn merge_translation(lines: &mut [LyricLine], translation: &[LyricLine]) {
    const TOLERANCE: f64 = 0.05;
    for line in lines.iter_mut() {
        if line.text.is_empty() {
            continue;
        }
        // `translation` is sorted; find the first candidate within tolerance.
        let i = translation.partition_point(|t| t.start < line.start - TOLERANCE);
        if let Some(t) = translation.get(i) {
            if (t.start - line.start).abs() <= TOLERANCE
                && !t.text.is_empty()
                && t.text != line.text
            {
                line.translation = Some(t.text.clone());
            }
        }
    }
}

/// Multiply every start time by `ratio` (used for slowed / sped-up edits).
pub fn rescale(lines: &mut [LyricLine], ratio: f64) {
    for l in lines {
        l.start *= ratio;
    }
}

fn tag_value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let (k, v) = tag.split_once(':')?;
    k.trim().eq_ignore_ascii_case(name).then_some(v)
}

/// Parse `mm:ss`, `mm:ss.f+`, or `mm:ss:ff` into seconds.
fn parse_timestamp(tag: &str) -> Option<f64> {
    let (min, rest) = tag.split_once(':')?;
    let min = min.trim();
    if min.is_empty() || !min.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (sec, frac) = match rest.split_once(['.', ':']) {
        Some((s, f)) => (s, Some(f)),
        None => (rest, None),
    };
    if sec.is_empty() || sec.len() > 2 || !sec.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut total = min.parse::<f64>().ok()? * 60.0 + sec.parse::<f64>().ok()?;
    if let Some(f) = frac {
        if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        total += format!("0.{f}").parse::<f64>().ok()?;
    }
    Some(total)
}

/// Remove `<mm:ss.xx>` word-timing tags and collapse whitespace. Also returns
/// the latest word timestamp, if any.
fn strip_word_tags(s: &str) -> (String, Option<f64>) {
    let mut out = String::with_capacity(s.len());
    let mut last: Option<f64> = None;
    let mut rest = s;
    while let Some(open) = rest.find('<') {
        let after = &rest[open + 1..];
        match after.find('>').and_then(|close| parse_timestamp(&after[..close]).map(|t| (close, t))) {
            Some((close, t)) => {
                last = Some(last.map_or(t, |l: f64| l.max(t)));
                out.push_str(&rest[..open]);
                out.push(' ');
                rest = &after[close + 1..];
            }
            _ => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    (out.split_whitespace().collect::<Vec<_>>().join(" "), last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_core::active_line;

    fn starts(lines: &[LyricLine]) -> Vec<f64> {
        lines.iter().map(|l| l.start).collect()
    }
    fn texts(lines: &[LyricLine]) -> Vec<&str> {
        lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn timestamp_formats() {
        assert_eq!(parse_timestamp("01:02"), Some(62.0));
        assert_eq!(parse_timestamp("01:02.5"), Some(62.5));
        assert_eq!(parse_timestamp("01:02.50"), Some(62.5));
        assert_eq!(parse_timestamp("01:02.500"), Some(62.5));
        assert_eq!(parse_timestamp("01:02:50"), Some(62.5));
        assert_eq!(parse_timestamp("100:00.00"), Some(6000.0));
        assert_eq!(parse_timestamp("ar:Someone"), None);
        assert_eq!(parse_timestamp("offset:+100"), None);
        assert_eq!(parse_timestamp("1:2:3:4"), None);
        assert_eq!(parse_timestamp(":12"), None);
        assert_eq!(parse_timestamp("00:123"), None);
    }

    #[test]
    fn basic_lines_sorted() {
        let l = parse_lrc("[00:10.00]second\n[00:05.00]first\n[00:20.00]third");
        assert_eq!(texts(&l), ["first", "second", "third"]);
        assert_eq!(starts(&l), [5.0, 10.0, 20.0]);
        assert!(l.iter().all(|x| x.translation.is_none()));
    }

    #[test]
    fn multiple_timestamps_per_line() {
        let l = parse_lrc("[00:01.00][00:30.00]chorus\n[00:10.00]verse");
        assert_eq!(texts(&l), ["chorus", "verse", "chorus"]);
        assert_eq!(starts(&l), [1.0, 10.0, 30.0]);
    }

    #[test]
    fn metadata_ignored_and_untimed_lines_dropped() {
        let src = "[ar:Artist]\n[ti:Title]\n[al:Album]\n[by:me]\n[length: 03:20]\nplain text\n\n[00:01.00]hello";
        let l = parse_lrc(src);
        assert_eq!(texts(&l), ["hello"]);
    }

    #[test]
    fn offset_positive_shifts_earlier() {
        let l = parse_lrc("[offset:+500]\n[00:10.00]a\n[00:20.00]b");
        assert_eq!(starts(&l), [9.5, 19.5]);
    }

    #[test]
    fn offset_negative_shifts_later_and_can_appear_anywhere() {
        let l = parse_lrc("[00:10.00]a\n[offset:-250]\n[00:20.00]b");
        assert_eq!(starts(&l), [10.25, 20.25]);
    }

    #[test]
    fn offset_clamps_at_zero() {
        let l = parse_lrc("[offset:2000]\n[00:01.00]a");
        assert_eq!(starts(&l), [0.0]);
    }

    #[test]
    fn enhanced_word_tags_stripped() {
        let l = parse_lrc("[00:01.00]<00:01.00>Hello <00:01.50>big <00:02.00>world");
        assert_eq!(texts(&l), ["Hello big world"]);
        // Non-timestamp angle brackets are preserved.
        let l = parse_lrc("[00:01.00]a <3 b <tag>");
        assert_eq!(texts(&l), ["a <3 b <tag>"]);
    }

    #[test]
    fn credits_dropped_for_any_provider() {
        let l = parse_lrc("[00:01.00]作词 : X\n[00:05.00]Hello");
        assert_eq!(texts(&l), ["Hello"]);
    }

    #[test]
    fn music_note_becomes_break() {
        let l = parse_lrc("[00:01.00]A\n[00:10.00]♪\n[00:20.00]B");
        assert_eq!(texts(&l), ["A", "", "B"]);
    }

    #[test]
    fn word_timing_gap_inserts_break() {
        let l = parse_lrc("[00:01.00]<00:01.00>Hello <00:02.00>world\n[00:20.00]Next");
        assert_eq!(texts(&l), ["Hello world", "", "Next"]);
        assert_eq!(starts(&l), [1.0, 2.6, 20.0]);
    }

    #[test]
    fn word_timing_gap_before_note_break() {
        let l = parse_lrc("[00:01.00]<00:01.00>Hello <00:02.00>world
[00:10.00]♪
[00:20.00]Next");
        assert_eq!(texts(&l), ["Hello world", "", "Next"]);
        assert_eq!(starts(&l), [1.0, 2.6, 20.0]);
    }

    #[test]
    fn only_credits_and_notes_is_empty() {
        assert!(parse_lrc("[00:01.00]作词 : X\n[00:02.00]♪\n").is_empty());
    }

    #[test]
    fn bracketed_text_after_timestamp_kept() {
        let l = parse_lrc("[00:01.00][Chorus] la la");
        assert_eq!(texts(&l), ["[Chorus] la la"]);
    }

    #[test]
    fn empty_line_kept_only_before_long_gap() {
        let src = "[00:01.00]a\n[00:02.00]\n[00:04.00]b\n[00:05.00]\n[00:20.00]c\n[00:30.00]";
        let l = parse_lrc(src);
        assert_eq!(texts(&l), ["a", "b", "", "c", ""]);
        assert_eq!(starts(&l), [1.0, 4.0, 5.0, 20.0, 30.0]);
    }

    #[test]
    fn consecutive_and_leading_zero_breaks_collapsed() {
        let src = "[00:00.00]\n[00:10.00]a\n[00:11.00]\n[00:12.00]\n[00:30.00]b";
        let l = parse_lrc(src);
        assert_eq!(texts(&l), ["a", "", "b"]);
        assert_eq!(starts(&l), [10.0, 11.0, 30.0]);
    }

    #[test]
    fn whitespace_bom_and_crlf() {
        let l = parse_lrc("\u{feff}[00:01.00]  a   b  \r\n[00:02.00]c\r\n");
        assert_eq!(texts(&l), ["a b", "c"]);
    }

    #[test]
    fn empty_input() {
        assert!(parse_lrc("").is_empty());
        assert!(parse_lrc("[ar:x]\nno timestamps").is_empty());
    }

    #[test]
    fn translation_merge() {
        let mut l = parse_lrc("[00:01.00]你好\n[00:05.00]世界\n[00:09.00]same");
        let t = parse_lrc("[00:01.01]hello\n[00:05.00]world\n[00:09.00]same");
        merge_translation(&mut l, &t);
        assert_eq!(l[0].translation.as_deref(), Some("hello"));
        assert_eq!(l[1].translation.as_deref(), Some("world"));
        assert_eq!(l[2].translation, None);
    }

    #[test]
    fn rescale_multiplies() {
        let mut l = parse_lrc("[00:10.00]a\n[00:20.00]b");
        rescale(&mut l, 1.25);
        assert_eq!(starts(&l), [12.5, 25.0]);
    }

    #[test]
    fn works_with_active_line() {
        let l = parse_lrc("[00:05.00]one\n[00:10.00]two\n[00:15.00]three\n[00:16.00]\n[00:40.00]four");
        assert_eq!(active_line(&l, 1.0, 0.0), None);
        assert_eq!(l[active_line(&l, 5.0, 0.0).unwrap()].text, "one");
        assert_eq!(l[active_line(&l, 12.0, 0.0).unwrap()].text, "two");
        assert_eq!(l[active_line(&l, 20.0, 0.0).unwrap()].text, "");
        assert_eq!(l[active_line(&l, 41.0, 0.0).unwrap()].text, "four");
        // Offset: lyrics appear 1s later.
        assert_eq!(l[active_line(&l, 10.5, 1.0).unwrap()].text, "one");
    }
}
