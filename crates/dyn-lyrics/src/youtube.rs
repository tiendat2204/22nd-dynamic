//! YouTube-specific lyric sources and timing fixes, used when the player
//! reports a YouTube video id:
//!
//! - [`Unison`]: community synced lyrics keyed by video id (LRC or word-timed TTML)
//! - SponsorBlock MV alignment: studio-timed lyrics are shifted past non-music
//!   intros / mid-song skits of a music video ([`apply_sponsorblock_mv_shift`])

use crate::lrc::{collapse, finish, parse_lrc, push_trailing_break, Raw};
use crate::matching::Query;
use crate::providers::{Found, Net, Provider, ProviderError};
use crate::clean::is_credit_or_notice_line;
use dyn_core::{LyricLine, LyricWord};
use serde::Deserialize;

/// 11 chars of `[A-Za-z0-9_-]`.
pub fn is_valid_video_id(s: &str) -> bool {
    s.len() == 11 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

// ------------------------------------------------------------------ Unison

const UNISON_URL: &str = "https://unison.betterlyrics.org/lyrics";

/// [Unison](https://unison.betterlyrics.org) lookup by YouTube video id. Only
/// answers when the query carries a video id; the server matches on the id
/// (plus title / artist / duration), so a hit is timed for that exact video.
pub struct Unison {
    net: Net,
    url: String,
}

impl Unison {
    pub fn new(net: Net) -> Self {
        Unison { net, url: UNISON_URL.to_string() }
    }
}

#[derive(Debug, Deserialize)]
struct UnisonResp {
    #[serde(default)]
    data: Option<UnisonData>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnisonData {
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    lyrics: Option<String>,
    #[serde(default)]
    video_id: Option<String>,
}

impl Provider for Unison {
    fn name(&self) -> &'static str {
        "unison"
    }

    fn fetch(&self, q: &Query) -> Result<Option<Found>, ProviderError> {
        let Some(vid) = q.video_id.as_deref().filter(|v| is_valid_video_id(v)) else {
            return Ok(None);
        };
        let dur = q.duration.filter(|d| *d >= 15.0).map(|d| format!("{}", d.round() as i64));
        let (song, artist) = unison_song_artist(q);
        let mut params: Vec<(&str, &str)> = vec![("v", vid)];
        if !song.is_empty() {
            params.push(("song", song.as_str()));
        }
        if !artist.is_empty() {
            params.push(("artist", artist.as_str()));
        }
        if let Some(d) = &dur {
            params.push(("duration", d.as_str()));
        }
        let Some(resp) = self.net.get_json::<UnisonResp>(&self.url, &params, &[("Accept", "application/json")])?
        else {
            return Ok(None);
        };
        let Some(data) = resp.data else { return Ok(None) };
        let text = data.lyrics.unwrap_or_default();
        let song = q.duration.filter(|d| *d >= 15.0);
        let lines = match data.format.as_deref() {
            Some("lrc") => parse_lrc(&text),
            Some("ttml") => parse_ttml(&text, song),
            _ => Vec::new(),
        };
        if lines.is_empty() {
            return Ok(None);
        }
        Ok(Some(Found { lines, duration: q.duration, video_timed: data.video_id.as_deref() == Some(vid) }))
    }
}

/// Song and artist sent to Unison. Without a performer (an uploader channel
/// was dropped) a dashed "Artist - Song" title is split the YouTube way, so
/// the server's title / artist match gets real names instead of the whole
/// upload title. Only one reading is sent: the lookup is keyed by the video
/// id (the names are hints), there is no candidate list to score client
/// side, and a second request per miss would double Unison traffic; a wrong
/// guess costs nothing over sending the raw title, and LRCLIB / NetEase
/// still score both readings.
fn unison_song_artist(q: &Query) -> (String, String) {
    if q.primary_artist.is_empty() {
        if let [_, artist_first] = q.title_pair_variants().as_slice() {
            return (artist_first.title.clone(), artist_first.primary_artist.clone());
        }
    }
    (q.title.clone(), q.primary_artist.clone())
}

// ------------------------------------------------------------------ TTML

/// Decode the five XML entities and numeric character references.
pub fn decode_xml_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';').filter(|i| *i <= 10) else {
            out.push('&');
            rest = after;
            continue;
        };
        let ent = &after[..semi];
        let decoded = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
            }
            _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match decoded {
            Some(c) => out.push(c),
            None => {
                out.push('&');
                out.push_str(ent);
                out.push(';');
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// `12.5s`, `250ms`, `ss.f`, `mm:ss.f`, `hh:mm:ss.f` → seconds.
fn parse_ttml_clock(raw: &str) -> Option<f64> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(ms) = t.strip_suffix("ms") {
        return ms.trim().parse::<f64>().ok().map(|v| v / 1000.0);
    }
    if let Some(s) = t.strip_suffix('s') {
        return s.trim().parse::<f64>().ok();
    }
    let mut total = 0.0;
    let parts: Vec<&str> = t.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    for p in parts {
        total = total * 60.0 + p.trim().parse::<f64>().ok()?;
    }
    Some(total).filter(|v| v.is_finite() && *v >= 0.0)
}

/// Value of attribute `name` (whole-word match, either quote style).
fn xml_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(rel) = attrs[from..].find(name) {
        let pos = from + rel;
        let after = pos + name.len();
        from = after;
        let boundary = pos == 0 || attrs.as_bytes()[pos - 1].is_ascii_whitespace();
        if !boundary {
            continue;
        }
        let Some(rest) = attrs[after..].trim_start().strip_prefix('=') else { continue };
        let rest = rest.trim_start();
        let quote = rest.chars().next()?;
        if quote == '"' || quote == '\'' {
            let inner = &rest[1..];
            return inner.find(quote).map(|end| &inner[..end]);
        }
    }
    None
}

/// Parse TTML `<p begin end>` lines; timed `<span begin end>` children become
/// [`LyricWord`]s (text between spans, like spaces, joins the previous word).
pub fn parse_ttml(xml: &str, song_secs: Option<f64>) -> Vec<LyricLine> {
    let mut raw: Vec<Raw> = Vec::new();
    let mut rest = xml;
    while let Some(open) = rest.find("<p") {
        let after_p = &rest[open + 2..];
        if !after_p.starts_with(|c: char| c.is_whitespace() || c == '>') {
            rest = after_p;
            continue;
        }
        let Some(tag_end) = after_p.find('>') else { break };
        let attrs = &after_p[..tag_end];
        let body = &after_p[tag_end + 1..];
        let Some(close) = body.find("</p>") else { break };
        let inner = &body[..close];
        rest = &body[close + 4..];

        let Some(begin) = xml_attr(attrs, "begin").and_then(parse_ttml_clock) else { continue };
        let end = xml_attr(attrs, "end").and_then(parse_ttml_clock).filter(|e| *e > begin);
        let (full, mut words) = ttml_inline(inner);
        let text = collapse(&full);
        if !text.chars().any(char::is_alphanumeric) || is_credit_or_notice_line(&text) {
            continue;
        }
        words.retain(|w| !w.text.trim().is_empty());
        words.sort_by(|a, b| a.start.total_cmp(&b.start));
        raw.push(Raw::new(begin, end, text, words));
        if raw.len() >= 2000 {
            break;
        }
    }
    if raw.is_empty() {
        return Vec::new();
    }
    push_trailing_break(&mut raw, song_secs);
    finish(raw)
}

/// Text and timed words of a `<p>` body.
fn ttml_inline(inner: &str) -> (String, Vec<LyricWord>) {
    let mut full = String::new();
    let mut words: Vec<LyricWord> = Vec::new();
    let mut rest = inner;
    loop {
        let (text, tag) = match rest.find('<') {
            Some(i) => (&rest[..i], Some(i)),
            None => (rest, None),
        };
        if !text.is_empty() {
            let t = decode_xml_entities(text);
            full.push_str(&t);
            if let Some(w) = words.last_mut() {
                w.text.push_str(&t);
            }
        }
        let Some(i) = tag else { break };
        let Some(close) = rest[i..].find('>') else { break };
        let tag = &rest[i + 1..i + close];
        rest = &rest[i + close + 1..];
        if let Some(attrs) = tag.strip_prefix("span").filter(|a| a.is_empty() || a.starts_with(char::is_whitespace)) {
            let self_closing = attrs.trim_end().ends_with('/');
            let timed = xml_attr(attrs, "begin").and_then(parse_ttml_clock);
            if let (Some(start), false) = (timed, self_closing) {
                let end = xml_attr(attrs, "end").and_then(parse_ttml_clock).unwrap_or(start).max(start);
                words.push(LyricWord { start, end, text: String::new() });
            }
        } else if tag.starts_with("br") {
            full.push(' ');
            if let Some(w) = words.last_mut() {
                w.text.push(' ');
            }
        }
    }
    (full, words)
}

// ------------------------------------------------------------------ SponsorBlock

const SPONSORBLOCK_URL: &str = "https://sponsor.ajay.app/api/skipSegments";

/// A non-music stretch of a video (seconds).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OfftopicSegment {
    pub start: f64,
    pub end: f64,
    pub video_duration: f64,
}

#[derive(Debug, Deserialize)]
struct SbVideo {
    #[serde(rename = "videoID")]
    video_id: String,
    #[serde(default)]
    segments: Vec<SbSegment>,
}

#[derive(Debug, Deserialize)]
struct SbSegment {
    segment: [f64; 2],
    #[serde(rename = "actionType", default)]
    action_type: String,
    #[serde(rename = "videoDuration", default)]
    video_duration: f64,
}

/// Non-music / intro skip segments for `video_id`, queried by k-anonymity
/// (only the first 4 hex chars of SHA-256(video id) are sent). `Ok(empty)` when
/// the video has none; `Err` on network trouble.
pub fn fetch_sponsorblock_segments(
    net: &Net,
    video_id: &str,
    duration: f64,
) -> Result<Vec<OfftopicSegment>, ProviderError> {
    if !is_valid_video_id(video_id) {
        return Ok(Vec::new());
    }
    let url = format!("{SPONSORBLOCK_URL}/{}", sha256_prefix_hex4(video_id));
    let params = [("categories", r#"["music_offtopic","intro"]"#), ("actionType", "skip")];
    let videos: Vec<SbVideo> =
        net.get_json(&url, &params, &[("Accept", "application/json")])?.unwrap_or_default();
    let mut out = Vec::new();
    for v in videos.into_iter().filter(|v| v.video_id == video_id) {
        for s in v.segments {
            if s.action_type != "skip" || s.segment[1] <= s.segment[0] + 0.5 {
                continue;
            }
            let fits = s.video_duration <= 0.0 || duration <= 0.0 || (s.video_duration - duration).abs() <= 4.0;
            if fits {
                out.push(OfftopicSegment {
                    start: s.segment[0].max(0.0),
                    end: s.segment[1],
                    video_duration: s.video_duration,
                });
            }
        }
    }
    Ok(out)
}

/// Whether studio-timed `lines` likely miss a music-video intro: the matched
/// recording is clearly shorter than the video, or the lyrics end well before it.
pub fn needs_mv_alignment(lines: &[LyricLine], matched_duration: Option<f64>, duration: f64) -> bool {
    if lines.is_empty() || duration < 45.0 {
        return false;
    }
    let last_sung = lines.iter().filter(|l| !l.text.is_empty()).map(|l| l.start).reduce(f64::max).unwrap_or(0.0);
    matched_duration.is_some_and(|d| d + 4.0 < duration) || last_sung + 10.0 < duration
}

/// Shift studio-timed lyrics onto a music-video timeline using SponsorBlock
/// intro / mid-song skit segments; a break is inserted where a mid-song skit
/// starts. Guards against double-shifting lyrics that are already MV-timed and
/// against over-shifting when a segment also covers the song's own musical intro.
/// Returns whether anything moved.
pub fn apply_sponsorblock_mv_shift(
    lines: &mut Vec<LyricLine>,
    segments: &[OfftopicSegment],
    duration: f64,
    matched_duration: Option<f64>,
) -> bool {
    if lines.is_empty() || segments.is_empty() || duration < 45.0 {
        return false;
    }

    // Sort and merge overlapping skip segments.
    let mut sorted: Vec<(f64, f64)> = segments
        .iter()
        .filter(|s| s.end > s.start + 0.5 && s.start < duration)
        .map(|s| (s.start.max(0.0), s.end.min(duration)))
        .collect();
    if sorted.is_empty() {
        return false;
    }
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::with_capacity(sorted.len());
    for (s, e) in sorted {
        if let Some(last) = merged.last_mut() {
            if s <= last.1 + 0.3 {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }

    // A trailing non-music outro marks the real end of the song audio.
    let mut music_end = duration;
    if let Some(&(s, e)) = merged.last() {
        if e >= duration - 3.0 && s >= duration * 0.65 {
            music_end = s;
            merged.pop();
        }
    }

    let mut interior: Vec<(f64, f64)> =
        merged.into_iter().filter(|&(s, e)| s < music_end - 2.0 && e - s >= 1.5).collect();
    if interior.is_empty() {
        return false;
    }
    let mut total_skip: f64 = interior.iter().map(|&(s, e)| e - s).sum();
    if !(1.5..=120.0).contains(&total_skip) {
        return false;
    }

    // A leading segment that also skips the song's own musical intro would push
    // lyrics too late: clamp it to the video's extra length over the recording.
    // Exception: lyrics tagged with the video's duration but still studio-timed
    // (lots of trailing slack before the music ends) may be shifted in full.
    if let Some(md) = matched_duration.filter(|&d| d >= 45.0) {
        let extra = music_end - md;
        if total_skip > extra + 3.5 {
            if extra < 1.5 {
                let last_any = lines.iter().map(|l| l.start).reduce(f64::max).unwrap_or(0.0);
                let unshifted_upload =
                    lines.len() >= 2 && last_any >= music_end * 0.55 && last_any + total_skip <= music_end - 4.0;
                if !unshifted_upload {
                    return false;
                }
            } else if let Some((seg_start, seg_end)) = interior.first_mut() {
                if *seg_start <= 2.5 {
                    let overshoot = total_skip - extra;
                    let trimmed_end = (*seg_end - overshoot).max(*seg_start);
                    if trimmed_end - *seg_start >= 1.5 {
                        *seg_end = trimmed_end;
                    } else {
                        interior.remove(0);
                    }
                    total_skip = interior.iter().map(|&(s, e)| e - s).sum();
                    if !(1.5..=120.0).contains(&total_skip) {
                        return false;
                    }
                }
            }
        }
    }

    // Already MV-timed: shifting would push the last sung line past the music.
    let Some(last_sung) = lines.iter().filter(|l| !l.text.is_empty()).map(|l| l.start).reduce(f64::max) else {
        return false;
    };
    if last_sung + total_skip > music_end + 4.5 {
        return false;
    }

    for line in lines.iter_mut() {
        // Segments are on the video timeline: compare against the already-shifted time.
        let mut t = line.start;
        for &(s, e) in &interior {
            if s <= t + 0.5 {
                t += e - s;
            }
        }
        let shift = t - line.start;
        line.start = t.max(0.0);
        for w in &mut line.words {
            w.start = (w.start + shift).max(0.0);
            w.end = (w.end + shift).max(0.0);
        }
    }
    for &(s, _) in interior.iter().filter(|(s, _)| *s > 2.5) {
        lines.push(LyricLine { start: s, ..Default::default() });
    }
    lines.sort_by(|a, b| a.start.total_cmp(&b.start));
    true
}

/// First 4 lowercase hex chars of SHA-256(`input`) (FIPS 180-4, no extra crates).
pub fn sha256_prefix_hex4(input: &str) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] =
        [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let bytes = input.as_bytes();
    let bit_len = (bytes.len() as u64) * 8;
    let mut msg = Vec::with_capacity((bytes.len() + 9).div_ceil(64) * 64);
    msg.extend_from_slice(bytes);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, b) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*b);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (x, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(v);
        }
    }
    format!("{:04x}", h[0] >> 16)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::fake::{ok, status, FakeHttp};
    use std::sync::Arc;

    fn net(http: FakeHttp) -> Net {
        Net { http: Arc::new(http), sleep: Arc::new(|_| {}) }
    }

    fn line(start: f64, text: &str) -> LyricLine {
        LyricLine { start, text: text.into(), ..Default::default() }
    }

    fn seg(start: f64, end: f64, video_duration: f64) -> OfftopicSegment {
        OfftopicSegment { start, end, video_duration }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.02
    }

    #[test]
    fn video_id_validation() {
        assert!(is_valid_video_id("dQw4w9WgXcQ"));
        assert!(is_valid_video_id("a-b_c-d_e-f"));
        assert!(!is_valid_video_id("short"));
        assert!(!is_valid_video_id("dQw4w9WgXc!"));
        assert!(!is_valid_video_id("dQw4w9WgXcQQ"));
    }

    #[test]
    fn sha256_prefix() {
        assert_eq!(sha256_prefix_hex4("abc"), "ba78");
        assert_eq!(sha256_prefix_hex4(""), "e3b0");
        // Two-block message (> 55 bytes).
        assert_eq!(sha256_prefix_hex4(&"a".repeat(64)), "ffe0");
    }

    #[test]
    fn xml_entities() {
        assert_eq!(decode_xml_entities("a &amp; b &lt;c&gt; &quot;d&quot; &apos;e&apos;"), "a & b <c> \"d\" 'e'");
        assert_eq!(decode_xml_entities("&#233;&#x1F600;"), "é😀");
        assert_eq!(decode_xml_entities("AT&T &unknown; & x"), "AT&T &unknown; & x");
    }

    #[test]
    fn ttml_lines_and_entities() {
        let xml = r#"<tt><body><div>
            <p begin="00:12.500" end="00:16.000"><span>Hello</span> <span>world &amp; friends</span></p>
            <p begin="1:05.25" end="1:09.00">Second &quot;line&quot;</p>
        </div></body></tt>"#;
        let l = parse_ttml(xml, Some(180.0));
        let sung: Vec<&LyricLine> = l.iter().filter(|l| !l.text.is_empty()).collect();
        assert_eq!(sung.len(), 2);
        assert!(close(sung[0].start, 12.5));
        assert_eq!(sung[0].text, "Hello world & friends");
        assert!(sung[0].words.is_empty(), "untimed spans are not words");
        assert!(close(sung[1].start, 65.25));
        assert_eq!(sung[1].text, "Second \"line\"");
        // Closing break after the last line (song continues for minutes).
        assert_eq!(l.last().unwrap().text, "");
        assert!(close(l.last().unwrap().start, 69.0));

        let tricky = r#"<p append="99:99.0" prebegin="99:00.0" begin="00:10.0" end="00:15.0">Clean line</p>"#;
        let l = parse_ttml(tricky, None);
        assert_eq!(l.len(), 1);
        assert!(close(l[0].start, 10.0));
    }

    #[test]
    fn ttml_word_spans() {
        // Shape of the Unison "richsync" TTML.
        let xml = r#"<tt><head><metadata><ttm:title>X</ttm:title></metadata></head><body dur="3:53.721"><div>
<p begin="0:09.777" end="0:12.151" itunes:key="L1" ttm:agent="v1"><span begin="0:09.777" end="0:09.973" xml:id="p1w1">The</span> <span begin="0:09.973" end="0:10.330">club</span> <span begin="0:10.330" end="0:10.616">isn't</span></p>
<p begin="0:12.151" end="0:14.109"><span begin="0:12.151" end="0:12.356">Hel</span><span begin="0:12.356" end="0:12.474">lo</span><span ttm:role="x-bg"> <span begin="0:13.000" end="0:14.000">(ooh)</span></span></p>
</div></body></tt>"#;
        let l = parse_ttml(xml, None);
        assert_eq!(l[0].text, "The club isn't");
        let w: Vec<(f64, f64, &str)> = l[0].words.iter().map(|w| (w.start, w.end, w.text.as_str())).collect();
        assert_eq!(w.len(), 3);
        assert_eq!(w[0].2, "The ");
        assert!(close(w[0].0, 9.777) && close(w[0].1, 9.973));
        assert_eq!(w[2].2, "isn't");
        assert_eq!(l[1].text, "Hello (ooh)");
        let texts: Vec<&str> = l[1].words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, ["Hel", "lo ", "(ooh)"]);
    }

    #[test]
    fn ttml_clock_formats() {
        assert_eq!(parse_ttml_clock("12.5s"), Some(12.5));
        assert_eq!(parse_ttml_clock("250ms"), Some(0.25));
        assert_eq!(parse_ttml_clock("1:02:03.5"), Some(3723.5));
        assert_eq!(parse_ttml_clock("7.25"), Some(7.25));
        assert_eq!(parse_ttml_clock("x"), None);
        assert_eq!(parse_ttml_clock("1:2:3:4"), None);
    }

    #[test]
    fn mv_shift_intro_and_outro() {
        // 274 s MV with an 11.79 s non-music intro and a 5.56 s outro vs studio lyrics.
        let segs = [seg(0.0, 11.79, 274.121), seg(268.557, 274.121, 274.121)];
        let mut l = vec![line(13.49, "first"), line(254.0, "last")];
        l[0].words = vec![LyricWord { start: 13.49, end: 14.0, text: "first".into() }];
        assert!(apply_sponsorblock_mv_shift(&mut l, &segs, 274.0, Some(256.8)));
        assert!(close(l[0].start, 25.28));
        assert!(close(l[0].words[0].start, 25.28) && close(l[0].words[0].end, 25.79));
        assert!(close(l[1].start, 265.79));
        // Already MV-timed: never shifted twice.
        assert!(!apply_sponsorblock_mv_shift(&mut l, &segs, 274.0, Some(256.8)));
        assert!(close(l[0].start, 25.28));
    }

    #[test]
    fn mv_shift_mid_song_skit_inserts_break() {
        let segs = [seg(0.0, 8.0, 243.0), seg(120.0, 145.0, 243.0)];
        let mut l = vec![line(10.0, "Verse 1"), line(115.0, "Verse 2"), line(205.0, "Final")];
        assert!(apply_sponsorblock_mv_shift(&mut l, &segs, 243.0, Some(210.0)));
        let got: Vec<(f64, &str)> = l.iter().map(|l| (l.start, l.text.as_str())).collect();
        assert_eq!(got.len(), 4);
        assert!(close(got[0].0, 18.0));
        assert_eq!(got[1].1, "");
        assert!(close(got[1].0, 120.0));
        assert!(close(got[2].0, 148.0));
        assert!(close(got[3].0, 238.0));
    }

    #[test]
    fn mv_shift_clamps_intro_overshoot() {
        // Live session: 211 s video vs 201 s recording; segment [0, 25] also covers the guitar intro.
        let segs = [seg(0.0, 25.0, 211.0)];
        let mut l = vec![line(15.65, "a"), line(175.58, "b")];
        assert!(apply_sponsorblock_mv_shift(&mut l, &segs, 211.0, Some(201.0)));
        assert!(close(l[0].start, 25.65));
        assert!(close(l[1].start, 185.58));
        // Same length as the recording: no extra intro, never shift.
        let mut same = vec![line(15.65, "a")];
        assert!(!apply_sponsorblock_mv_shift(&mut same, &segs, 201.0, Some(201.0)));
        assert!(close(same[0].start, 15.65));
    }

    #[test]
    fn mv_shift_unshifted_upload_with_video_duration() {
        let segs = [seg(0.675, 9.0, 301.781)];
        let mut l = vec![line(21.22, "a"), line(273.57, "b"), line(282.81, "")];
        assert!(apply_sponsorblock_mv_shift(&mut l, &segs, 302.0, Some(302.0)));
        assert!(close(l[0].start, 29.545));
        assert!(close(l[1].start, 281.895));
        assert!(!apply_sponsorblock_mv_shift(&mut l, &segs, 302.0, Some(302.0)));
    }

    #[test]
    fn mv_alignment_gate() {
        let l = vec![line(10.0, "a"), line(195.0, "b")];
        assert!(!needs_mv_alignment(&l, Some(200.0), 201.0), "durations agree");
        assert!(needs_mv_alignment(&l, Some(200.0), 230.0), "video much longer");
        assert!(needs_mv_alignment(&l, None, 230.0), "lyrics end long before the video");
        assert!(!needs_mv_alignment(&l, None, 30.0), "too short");
        assert!(!needs_mv_alignment(&[], None, 230.0));
    }

    #[test]
    fn sponsorblock_fetch_filters() {
        let http = FakeHttp::new(|url, q| {
            assert!(url.ends_with(&format!("/{}", sha256_prefix_hex4("dQw4w9WgXcQ"))));
            assert!(q.contains(&("actionType", "skip")));
            ok(r#"[
                {"videoID":"otherVideo1","segments":[{"segment":[0,30],"actionType":"skip","videoDuration":212}]},
                {"videoID":"dQw4w9WgXcQ","segments":[
                    {"segment":[0,10],"actionType":"skip","videoDuration":212.1},
                    {"segment":[50,50.2],"actionType":"skip","videoDuration":212.1},
                    {"segment":[60,70],"actionType":"mute","videoDuration":212.1},
                    {"segment":[80,90],"actionType":"skip","videoDuration":300}
                ]}]"#)
        });
        let segs = fetch_sponsorblock_segments(&net(http), "dQw4w9WgXcQ", 212.0).unwrap();
        assert_eq!(segs, [seg(0.0, 10.0, 212.1)]);

        let none = FakeHttp::new(|_, _| status(404));
        assert_eq!(fetch_sponsorblock_segments(&net(none), "dQw4w9WgXcQ", 212.0).unwrap(), []);
        let down = FakeHttp::new(|_, _| status(500));
        assert!(fetch_sponsorblock_segments(&net(down), "dQw4w9WgXcQ", 212.0).is_err());
        let never = FakeHttp::new(|_, _| panic!("invalid id must not hit the network"));
        assert_eq!(fetch_sponsorblock_segments(&net(never), "bad", 212.0).unwrap(), []);
    }

    fn q(vid: Option<&str>) -> Query {
        Query::new("Shape of You (Official Video)", "Ed Sheeran", "", 234.0).with_video_id(vid)
    }

    #[test]
    fn unison_by_video_id() {
        let http = FakeHttp::new(|url, q| {
            assert_eq!(url, UNISON_URL);
            assert!(q.contains(&("v", "xTvyyoF_LZY")));
            assert!(q.contains(&("song", "Shape of You")));
            assert!(q.contains(&("artist", "Ed Sheeran")));
            assert!(q.contains(&("duration", "234")));
            ok(r#"{"success":true,"data":{"videoId":"xTvyyoF_LZY","format":"ttml","lyrics":"<tt><body><div><p begin=\"0:09.777\" end=\"0:12.151\"><span begin=\"0:09.777\" end=\"0:09.973\">The</span> <span begin=\"0:09.973\" end=\"0:12.151\">club</span></p></div></body></tt>"}}"#)
        });
        let f = Unison::new(net(http)).fetch(&q(Some("xTvyyoF_LZY"))).unwrap().unwrap();
        assert!(f.video_timed);
        assert_eq!(f.lines[0].text, "The club");
        assert_eq!(f.lines[0].words.len(), 2);
    }

    #[test]
    fn unison_lrc_other_video_and_misses() {
        let http = FakeHttp::new(|_, _| {
            ok(r#"{"success":true,"data":{"videoId":"zzzzzzzzzzz","format":"lrc","lyrics":"[00:01.00]a\n[00:02.00]b"}}"#)
        });
        let f = Unison::new(net(http)).fetch(&q(Some("xTvyyoF_LZY"))).unwrap().unwrap();
        assert!(!f.video_timed);
        assert_eq!(f.lines.len(), 2);

        let never = || FakeHttp::new(|_, _| panic!("no video id: no request"));
        assert_eq!(Unison::new(net(never())).fetch(&q(None)).unwrap(), None);
        assert_eq!(Unison::new(net(never())).fetch(&q(Some("not-an-id"))).unwrap(), None);
        let missing = FakeHttp::new(|_, _| status(404));
        assert_eq!(Unison::new(net(missing)).fetch(&q(Some("xTvyyoF_LZY"))).unwrap(), None);
        let down = FakeHttp::new(|_, _| status(503));
        assert!(Unison::new(net(down)).fetch(&q(Some("xTvyyoF_LZY"))).is_err());
    }

    #[test]
    fn unison_gets_names_not_the_upload_title() {
        let q = Query::for_video("Phương Ly - Mặt Mộc | Official MV", "Kiều Entertainment", "", 240.0);
        assert_eq!(unison_song_artist(&q), ("Mặt Mộc".into(), "Phương Ly".into()));
        let q = Query::for_video("Hello (Official Video)", "Adele", "", 295.0);
        assert_eq!(unison_song_artist(&q), ("Hello".into(), "Adele".into()));
        let http = FakeHttp::new(|_, q| {
            assert!(q.contains(&("song", "Mặt Mộc")) && q.contains(&("artist", "Phương Ly")), "{q:?}");
            status(404)
        });
        let q = Query::for_video("Phương Ly - Mặt Mộc | Official MV", "Kiều Entertainment", "", 240.0)
            .with_video_id(Some("xTvyyoF_LZY"));
        assert_eq!(Unison::new(net(http)).fetch(&q).unwrap(), None);
    }

    /// Manual: `cargo test -p dyn-lyrics -- --ignored live_`
    #[test]
    #[ignore = "network"]
    fn live_unison_and_sponsorblock() {
        let n = Net { http: Arc::new(crate::http::UreqHttp::new()), sleep: Arc::new(std::thread::sleep) };
        let q = Query::new("Shape of You", "Ed Sheeran", "", 234.0).with_video_id(Some("xTvyyoF_LZY"));
        let f = Unison::new(n.clone()).fetch(&q).unwrap().expect("unison hit");
        assert!(f.video_timed);
        assert!(f.lines.len() > 20);
        assert!(f.lines.iter().any(|l| !l.words.is_empty()), "word timings");
        // Any answer (possibly empty) proves the request shape is accepted.
        fetch_sponsorblock_segments(&n, "dQw4w9WgXcQ", 212.0).unwrap();
    }
}
