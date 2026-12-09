//! LRC / NetEase YRC parsing.
//!
//! Supported:
//! - one or more timestamps per line: `[01:02.30][02:10.00]text`
//!   (`mm:ss`, `mm:ss.x`, `mm:ss.xx`, `mm:ss.xxx`, and `mm:ss:xx`)
//! - `[offset:+/-ms]` (positive = lyrics shown earlier, per the LRC convention)
//! - metadata tags (`[ar:]`, `[ti:]`, `[by:]`, ...) are ignored
//! - enhanced word-timing tags `<mm:ss.xx>` become [`LyricWord`]s (single-stamp
//!   lines only) and are stripped from the text
//! - empty lines are kept as instrumental breaks only when the next line
//!   starts more than [`BREAK_MIN_GAP`] seconds later
//! - NetEase word-timed `yrc` (`[start,dur](start,dur,0)word...`), see [`parse_yrc`]
//!
//! Output is sorted by start time.

use dyn_core::{LyricLine, LyricWord};

use crate::clean::is_credit_or_notice_line;

/// Minimum gap (seconds) after an empty line for it to be kept as a break.
pub const BREAK_MIN_GAP: f64 = 5.0;

/// Tail added after the last word timestamp to estimate when a sung line ends.
pub const WORD_TAIL_SECS: f64 = 0.6;

/// Upper bound on parsed lines (defends against garbage input).
const MAX_LINES: usize = 2000;

/// A timed line before break insertion / filtering.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Raw {
    pub start: f64,
    /// When the sung line ends (word timings / YRC / TTML), if known.
    pub end: Option<f64>,
    pub text: String,
    pub words: Vec<LyricWord>,
}

impl Raw {
    pub fn new(start: f64, end: Option<f64>, text: String, words: Vec<LyricWord>) -> Self {
        Raw { start, end, text, words }
    }
}

/// Parse LRC text into sorted lyric lines. Lines without a timestamp are ignored.
pub fn parse_lrc(text: &str) -> Vec<LyricLine> {
    let mut offset_ms: f64 = 0.0;
    let mut raw: Vec<Raw> = Vec::new();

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
        let (text, words, last_word) = split_word_tags(rest, stamps[0]);
        if !text.is_empty() && is_credit_or_notice_line(&text) {
            continue;
        }
        // "♪", "...", "---": placeholders, treated as instrumental breaks.
        let sung = text.chars().any(char::is_alphanumeric);
        let text = if sung { text } else { String::new() };
        let single = stamps.len() == 1 && sung;
        let end = match last_word {
            Some(w) if single => Some((w + WORD_TAIL_SECS).max(stamps[0])),
            _ => None,
        };
        // Word tags are absolute times, so they only fit a single-stamp line.
        let words = if single { words } else { Vec::new() };
        for t in stamps {
            raw.push(Raw::new(t, end, text.clone(), words.clone()));
        }
    }

    let shift = offset_ms / 1000.0;
    for r in &mut raw {
        r.start = (r.start - shift).max(0.0);
        if let Some(e) = &mut r.end {
            *e = (*e - shift).max(0.0);
        }
        for w in &mut r.words {
            w.start = (w.start - shift).max(0.0);
            w.end = (w.end - shift).max(0.0);
        }
    }
    finish(raw)
}

/// Sort, insert word-timing breaks, drop redundant empty lines.
pub(crate) fn finish(mut raw: Vec<Raw>) -> Vec<LyricLine> {
    raw.truncate(MAX_LINES);
    // Stable sort keeps file order for identical stamps.
    raw.sort_by(|a, b| a.start.total_cmp(&b.start));
    let raw = insert_word_timing_breaks(raw);

    let mut out: Vec<LyricLine> = Vec::with_capacity(raw.len());
    for i in 0..raw.len() {
        let r = &raw[i];
        if r.text.is_empty() {
            let next = raw[i + 1..].iter().find(|n| !n.text.is_empty()).map(|n| n.start);
            let keep = match next {
                Some(n) => n - r.start > BREAK_MIN_GAP,
                None => true, // trailing break: end of the lyrics
            };
            let prev_empty = out.last().is_some_and(|l| l.text.is_empty());
            // Leading breaks carry no information (nothing is active yet).
            if !keep || prev_empty || out.is_empty() {
                continue;
            }
        }
        out.push(LyricLine { start: r.start, text: r.text.clone(), translation: None, words: r.words.clone() });
    }
    if out.iter().all(|l| l.text.is_empty()) {
        return Vec::new();
    }
    out
}

/// Append a closing break when the last sung line ends well before the song does.
pub(crate) fn push_trailing_break(raw: &mut Vec<Raw>, song_secs: Option<f64>) {
    let Some(song) = song_secs.filter(|d| d.is_finite() && *d > 0.0) else { return };
    let Some(last) = raw.iter().max_by(|a, b| a.start.total_cmp(&b.start)) else { return };
    if let (Some(e), false) = (last.end, last.text.is_empty()) {
        if e > last.start && song - e > BREAK_MIN_GAP {
            raw.push(Raw::new(e, None, String::new(), Vec::new()));
        }
    }
}

/// After a sung line whose word timings end well before the next line, insert
/// an empty break at the line's end so the island clears during the gap.
///
/// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/lyrics.rs
/// `insert_instrumental_breaks`, modified 2026-12-08.
fn insert_word_timing_breaks(raw: Vec<Raw>) -> Vec<Raw> {
    let mut out = Vec::with_capacity(raw.len() + 4);
    for i in 0..raw.len() {
        let r = &raw[i];
        out.push(r.clone());
        let (Some(e), false) = (r.end, r.text.is_empty()) else { continue };
        // Gap to the next *sung* line; an explicit break in between doesn't matter.
        let next_entry = raw.get(i + 1).map(|n| n.start);
        let next_sung = raw[i + 1..].iter().find(|n| !n.text.is_empty()).map(|n| n.start);
        if let (Some(ne), Some(ns)) = (next_entry, next_sung) {
            if e > r.start && ne > e && ns - e > BREAK_MIN_GAP {
                out.push(Raw::new(e, None, String::new(), Vec::new()));
            }
        }
    }
    out
}

/// Parse NetEase word-timed `yrc` (`[start,dur](start,dur,0)word...`, all in
/// milliseconds) into lines with [`LyricWord`]s. JSON credit lines
/// (`{"t":0,"c":[...]}`) and credit / notice text are skipped. With the song
/// duration known, a closing break is added after the last line.
pub fn parse_yrc(text: &str, song_secs: Option<f64>) -> Vec<LyricLine> {
    let mut raw: Vec<Raw> = Vec::new();
    for line in text.lines() {
        let Some((head, mut rest)) = line.trim().strip_prefix('[').and_then(|r| r.split_once(']')) else {
            continue;
        };
        let Some((Some(start_ms), Some(dur_ms))) = head.split_once(',').map(|(s, d)| (yrc_ms(s), yrc_ms(d)))
        else {
            continue;
        };
        let mut full = String::new();
        let mut words: Vec<LyricWord> = Vec::new();
        while let Some(c) = rest.chars().next() {
            if let Some((ws, wd, after)) = yrc_stamp(rest) {
                let start = f64::from(ws) / 1000.0;
                words.push(LyricWord { start, end: f64::from(ws + wd) / 1000.0, text: String::new() });
                rest = after;
            } else {
                full.push(c);
                if let Some(w) = words.last_mut() {
                    w.text.push(c);
                }
                rest = &rest[c.len_utf8()..];
            }
        }
        let text = collapse(&full);
        if !text.chars().any(char::is_alphanumeric) || is_credit_or_notice_line(&text) {
            continue;
        }
        words.retain(|w| !w.text.is_empty());
        let start = f64::from(start_ms) / 1000.0;
        let end = (dur_ms > 0).then(|| f64::from(start_ms + dur_ms) / 1000.0);
        raw.push(Raw::new(start, end, text, words));
        if raw.len() >= MAX_LINES {
            break;
        }
    }
    if raw.is_empty() {
        return Vec::new();
    }
    push_trailing_break(&mut raw, song_secs);
    finish(raw)
}

fn yrc_ms(s: &str) -> Option<i32> {
    s.trim().parse().ok().filter(|ms| (0..=86_400_000).contains(ms))
}

/// `(start,dur,flag)` at the beginning of `s` → `(start, dur, rest)`.
fn yrc_stamp(s: &str) -> Option<(i32, i32, &str)> {
    let (inner, after) = s.strip_prefix('(')?.split_once(')')?;
    let mut n = inner.split(',');
    let start = n.next().and_then(yrc_ms)?;
    let dur = n.next().and_then(yrc_ms)?;
    n.next()?.trim().parse::<i32>().ok()?;
    if n.next().is_some() {
        return None;
    }
    Some((start, dur, after))
}

/// Collapse runs of whitespace to one space and trim.
pub(crate) fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Copy translations from `from` onto `lines` whose text matches (ignoring
/// whitespace and case) and whose start is within `tolerance` seconds. Carries
/// NetEase translations (keyed by LRC stamps) onto YRC lines.
pub(crate) fn copy_translations(lines: &mut [LyricLine], from: &[LyricLine], tolerance: f64) {
    let key = |s: &str| -> String { s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect() };
    for line in lines.iter_mut().filter(|l| !l.text.is_empty()) {
        let k = key(&line.text);
        let best = from
            .iter()
            .filter(|f| f.translation.is_some() && (f.start - line.start).abs() <= tolerance && key(&f.text) == k)
            .min_by(|a, b| (a.start - line.start).abs().total_cmp(&(b.start - line.start).abs()));
        if let Some(f) = best {
            line.translation = f.translation.clone();
        }
    }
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

/// Multiply every start time (and word time) by `ratio` (slowed / sped-up edits).
pub fn rescale(lines: &mut [LyricLine], ratio: f64) {
    for l in lines {
        l.start *= ratio;
        for w in &mut l.words {
            w.start *= ratio;
            w.end *= ratio;
        }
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

/// Split `<mm:ss.xx>` word-timing tags out of a lyric: returns the clean text
/// (whitespace collapsed), the timed words, and the latest tag time. Text before
/// the first tag becomes a word starting at `line_start`. Tags are removed
/// without inserting spaces, so syllable timings (`<t>Hel<t>lo`) keep words whole.
fn split_word_tags(s: &str, line_start: f64) -> (String, Vec<LyricWord>, Option<f64>) {
    // (time of the tag opening this piece, piece text)
    let mut pieces: Vec<(Option<f64>, String)> = vec![(None, String::new())];
    let mut last: Option<f64> = None;
    let mut rest = s;
    while let Some(open) = rest.find('<') {
        let after = &rest[open + 1..];
        let piece = &mut pieces.last_mut().expect("non-empty").1;
        match after.find('>').and_then(|close| parse_timestamp(&after[..close]).map(|t| (close, t))) {
            Some((close, t)) => {
                last = Some(last.map_or(t, |l: f64| l.max(t)));
                piece.push_str(&rest[..open]);
                pieces.push((Some(t), String::new()));
                rest = &after[close + 1..];
            }
            _ => {
                piece.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    pieces.last_mut().expect("non-empty").1.push_str(rest);

    let full: String = pieces.iter().map(|(_, p)| p.as_str()).collect();
    let mut words: Vec<LyricWord> = Vec::new();
    if last.is_some() {
        for (i, (t, text)) in pieces.iter().enumerate() {
            if text.trim().is_empty() {
                // Whitespace between tags belongs to the previous word.
                if let Some(w) = words.last_mut() {
                    w.text.push_str(text);
                }
                continue;
            }
            let start = t.unwrap_or(line_start);
            let next = pieces[i + 1..].iter().find_map(|(t, _)| *t);
            let end = next.unwrap_or(start + WORD_TAIL_SECS).max(start);
            words.push(LyricWord { start, end, text: text.clone() });
        }
    }
    (collapse(&full), words, last)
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

    fn word_tuples(l: &LyricLine) -> Vec<(f64, f64, &str)> {
        l.words.iter().map(|w| (w.start, w.end, w.text.as_str())).collect()
    }

    #[test]
    fn enhanced_lrc_word_timings() {
        let l = parse_lrc("[00:01.00]<00:01.00>Hello <00:01.50>big <00:02.00>world\n[00:03.00]plain");
        assert_eq!(word_tuples(&l[0]), [(1.0, 1.5, "Hello "), (1.5, 2.0, "big "), (2.0, 2.6, "world")]);
        assert!(l[1].words.is_empty());
        // Syllables: tags don't split a word; a trailing end tag closes the last one.
        let l = parse_lrc("[00:01.00]<00:01.00>Hel<00:01.20>lo<00:01.80>");
        assert_eq!(l[0].text, "Hello");
        assert_eq!(word_tuples(&l[0]), [(1.0, 1.2, "Hel"), (1.2, 1.8, "lo")]);
        // Text before the first tag starts with the line.
        let l = parse_lrc("[00:01.00]Oh <00:02.00>yes");
        assert_eq!(word_tuples(&l[0]), [(1.0, 2.0, "Oh "), (2.0, 2.6, "yes")]);
        // Multi-stamp lines can't carry absolute word times.
        let l = parse_lrc("[00:01.00][00:30.00]<00:01.00>la <00:01.50>la");
        assert!(l.iter().all(|x| x.words.is_empty()));
    }

    #[test]
    fn offset_and_rescale_move_words() {
        let mut l = parse_lrc("[offset:+500]\n[00:10.00]<00:10.00>a <00:11.00>b");
        assert_eq!(word_tuples(&l[0]), [(9.5, 10.5, "a "), (10.5, 11.1, "b")]);
        rescale(&mut l, 2.0);
        assert_eq!(word_tuples(&l[0]), [(19.0, 21.0, "a "), (21.0, 22.2, "b")]);
    }

    #[test]
    fn yrc_lines_words_and_breaks() {
        let yrc = "{\"t\":0,\"c\":[{\"tx\":\"作词: \"},{\"tx\":\"Writer\"}]}\n\
                   [1000,2000](1000,800,0)Hello (1800,1200,0)world\n\
                   [12000,1500](12000,1500,0)Again\n";
        let l = parse_yrc(yrc, Some(20.0));
        assert_eq!(texts(&l), ["Hello world", "", "Again", ""]);
        assert_eq!(starts(&l), [1.0, 3.0, 12.0, 13.5]);
        assert_eq!(word_tuples(&l[0]), [(1.0, 1.8, "Hello "), (1.8, 3.0, "world")]);
        // Unknown song length: no closing break.
        assert_eq!(texts(&parse_yrc(yrc, None)), ["Hello world", "", "Again"]);
    }

    #[test]
    fn yrc_skips_credits_and_garbage() {
        let yrc = "[0,1000](0,500,0)作词 : (500,500,0)X\n[x,1](0,1,0)bad\n[2000,500](2000,500,0)ok";
        let l = parse_yrc(yrc, None);
        assert_eq!(texts(&l), ["ok"]);
        assert!(parse_yrc("", Some(10.0)).is_empty());
        assert!(parse_yrc("[0,100](0,100,0)♪", None).is_empty());
    }

    #[test]
    fn copy_translations_by_text_and_time() {
        let mut y = parse_yrc("[1000,500](1000,500,0)你好\n[5000,500](5000,500,0)世界", None);
        let mut lrc = parse_lrc("[00:01.01]你好\n[00:05.00]不同");
        lrc[0].translation = Some("hello".into());
        lrc[1].translation = Some("x".into());
        copy_translations(&mut y, &lrc, 0.6);
        assert_eq!(y[0].translation.as_deref(), Some("hello"));
        assert_eq!(y[1].translation, None, "text differs");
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
