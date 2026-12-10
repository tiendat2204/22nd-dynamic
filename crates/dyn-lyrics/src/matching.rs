//! Title / artist cleanup and candidate matching.

use std::collections::HashSet;

/// Minimum title word overlap for a candidate to be accepted.
pub const MIN_TITLE_OVERLAP: f64 = 0.6;
/// Maximum |duration difference| (seconds) when both durations are known.
pub const MAX_DURATION_DIFF: f64 = 25.0;
/// The same for a music video played in a browser (YouTube): intros, outros
/// and skits make the video longer than the studio recording.
pub const MAX_VIDEO_DURATION_DIFF: f64 = 60.0;
/// With only an uploader channel to go on (no performer, undashed title):
/// the title must match exactly and the duration this closely.
pub const CHANNEL_ONLY_DURATION_DIFF: f64 = 10.0;

/// Search query derived from what is playing.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    /// Cleaned title.
    pub title: String,
    /// Cleaned artist string (may list several artists).
    pub artist: String,
    /// First artist only (better for fuzzy search).
    pub primary_artist: String,
    pub album: String,
    /// Duration of the playing track, if known.
    pub duration: Option<f64>,
    /// Slowed / sped-up / nightcore edit: original duration will differ.
    pub speed_edit: Option<SpeedEdit>,
    /// YouTube video id of the playing item, if the player exposes one.
    pub video_id: Option<String>,
    /// A video playing in a browser (YouTube), id known or not: uploader
    /// channels don't count as the artist.
    pub video: bool,
    /// The uploader channel dropped from `artist` ([`Query::for_video`]): a
    /// soft artist hint, scored when it matches, never required.
    pub channel: String,
    /// The video's title reads like a music video ("A - B", "Official
    /// Video", "MV"): its length may differ by [`MAX_VIDEO_DURATION_DIFF`].
    pub music_video_title: bool,
}

/// Direction of a speed edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeedEdit {
    /// Slowed / daycore: longer than the original.
    Slowed,
    /// Sped up / nightcore: shorter than the original.
    SpedUp,
}

impl SpeedEdit {
    fn from_marker(marker: &str) -> Option<Self> {
        let norm = normalize_ws(&fold_text(&marker.replace('-', " ")).to_lowercase());
        let base = norm.split_once('+').filter(|(_, rest)| rest.trim() == "reverb").map_or(norm.as_str(), |(s, _)| s);
        match base.trim() {
            "slowed down" | "slowed" | "super slowed" | "daycore" | "slowed and reverb" | "slowed & reverb" => {
                Some(Self::Slowed)
            }
            "sped up" | "speed up" | "nightcore" => Some(Self::SpedUp),
            _ => None,
        }
    }

    /// `played / original` when it fits this direction (slowed 1.02–2.0,
    /// sped up 0.5–0.98), else `None`.
    pub fn ratio(self, played: f64, original: f64) -> Option<f64> {
        if !(played > 0.0 && original > 0.0) {
            return None;
        }
        let r = played / original;
        let range = match self {
            Self::Slowed => 1.02..=2.0,
            Self::SpedUp => 0.5..=0.98,
        };
        range.contains(&r).then_some(r)
    }
}

/// Speed-edit marker in brackets or at either end of a dashed title:
/// `"After Dark (Slowed + Reverb)"` → `("After Dark", Slowed)`.
pub fn extract_speed_edit_original(title: &str) -> Option<(String, SpeedEdit)> {
    const BRACKETS: &[(char, char)] = &[
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('<', '>'),
        ('（', '）'),
        ('［', '］'),
        ('｛', '｝'),
        ('＜', '＞'),
        ('【', '】'),
        ('「', '」'),
        ('『', '』'),
    ];
    for (i, c) in title.char_indices() {
        let Some((_, close)) = BRACKETS.iter().find(|(open, _)| *open == c) else { continue };
        let Some((marker, after)) = title[i + c.len_utf8()..].split_once(*close) else { continue };
        if let Some(edit) = SpeedEdit::from_marker(marker) {
            let original =
                [title[..i].trim(), after.trim()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
            if !original.is_empty() {
                return Some((original, edit));
            }
        }
    }
    for (i, dash) in title.match_indices(['-', '\u{2013}', '\u{2014}']) {
        let (lead, tail) = (title[..i].trim(), title[i + dash.len()..].trim());
        if lead.is_empty() || tail.is_empty() {
            continue;
        }
        if let Some(edit) = SpeedEdit::from_marker(lead) {
            return Some((tail.to_owned(), edit));
        }
        if let Some(edit) = SpeedEdit::from_marker(tail) {
            return Some((lead.to_owned(), edit));
        }
    }
    None
}

/// Kind of speed edit a title announces, if any.
pub fn speed_edit_kind(title: &str) -> Option<SpeedEdit> {
    if let Some((_, edit)) = extract_speed_edit_original(title) {
        return Some(edit);
    }
    let t = title.to_lowercase();
    if ["slowed", "daycore"].iter().any(|k| t.contains(k)) {
        Some(SpeedEdit::Slowed)
    } else if ["sped up", "speed up", "nightcore"].iter().any(|k| t.contains(k)) {
        Some(SpeedEdit::SpedUp)
    } else {
        None
    }
}

/// A search result from a provider.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub title: String,
    pub artist: String,
    pub duration: Option<f64>,
    pub instrumental: bool,
}

impl Query {
    pub fn new(title: &str, artist: &str, album: &str, duration: f64) -> Self {
        let speed_edit = speed_edit_kind(title);
        let (title, artist) = clean_title_artist(title, artist);
        let primary_artist = primary_artist(&artist);
        Query {
            title,
            artist,
            primary_artist,
            album: clean_album(album),
            duration: (duration.is_finite() && duration > 0.0).then_some(duration),
            speed_edit,
            video_id: None,
            video: false,
            channel: String::new(),
            music_video_title: false,
        }
    }

    /// Query for a video playing in a browser (YouTube / YouTube Music tab),
    /// whose "artist" is often the uploader channel. The text-search fallback
    /// when the tab's video id can't be read: an uploader channel that isn't
    /// named in the title becomes a soft hint ([`channel`](Self::channel);
    /// the dashed title's [`title_pair_variants`](Self::title_pair_variants)
    /// supply the artist), and a music video's length may differ by up to
    /// [`MAX_VIDEO_DURATION_DIFF`] (a YouTube Music tab plays studio audio
    /// and keeps [`MAX_DURATION_DIFF`]).
    pub fn for_video(title: &str, artist: &str, album: &str, duration: f64) -> Self {
        let mut q = Query::new(title, artist, album, duration);
        q.video = true;
        q.music_video_title = looks_like_music_video(title);
        if is_uploader_channel(&q.artist, &q.title) {
            q.channel = std::mem::take(&mut q.artist);
            q.primary_artist.clear();
        }
        q
    }

    /// Only an uploader channel to go on: no performer, undashed title.
    fn channel_only(&self) -> bool {
        self.artist.is_empty() && !self.channel.is_empty() && split_dash(&self.title).is_none()
    }

    /// Largest accepted |duration difference| for this query: wide for a
    /// music video (dashed / MV-tagged title, or a dropped channel with the
    /// video id known), tight otherwise.
    pub fn max_duration_diff(&self) -> f64 {
        let dropped_with_id = !self.channel.is_empty() && self.video_id.is_some();
        if self.video && (self.music_video_title || dropped_with_id) {
            MAX_VIDEO_DURATION_DIFF
        } else {
            MAX_DURATION_DIFF
        }
    }

    /// Best score of `c` against this query and its dashed-title readings.
    pub fn score_any(&self, c: &Candidate) -> Option<f64> {
        std::iter::once(self.clone())
            .chain(self.title_pair_variants())
            .filter_map(|v| v.score(c))
            .max_by(f64::total_cmp)
    }

    /// Attach the playing item's YouTube video id (ignored unless valid).
    pub fn with_video_id(mut self, video_id: Option<&str>) -> Self {
        self.video_id =
            video_id.map(str::trim).filter(|v| crate::youtube::is_valid_video_id(v)).map(str::to_string);
        self
    }

    /// For a YouTube-style `"Part A - Part B"` title (artist unknown or just the
    /// uploader channel), both readings: (title A, artist B) and (title B, artist A).
    pub fn title_pair_variants(&self) -> Vec<Query> {
        let Some((l, r)) = split_dash(&self.title) else { return Vec::new() };
        let (l, r) = (tidy(l), tidy(r));
        if l.chars().count() < 2 || r.chars().count() < 2 {
            return Vec::new();
        }
        [(l.clone(), r.clone()), (r, l)]
            .into_iter()
            .map(|(title, artist)| Query {
                primary_artist: primary_artist(&artist),
                title,
                artist,
                album: String::new(),
                ..self.clone()
            })
            .collect()
    }

    /// Score a candidate; `None` = rejected. Higher is better.
    pub fn score(&self, c: &Candidate) -> Option<f64> {
        if c.instrumental {
            return None;
        }
        let (ct, _) = clean_title_artist(&c.title, &c.artist);
        let title_overlap = word_overlap(&self.title, &ct);
        if title_overlap < MIN_TITLE_OVERLAP {
            return None;
        }
        let diff = match (self.duration, c.duration) {
            (Some(a), Some(b)) if b > 0.0 => Some((a - b).abs()),
            _ => None,
        };
        let speed_edit = self.speed_edit.is_some();
        let max_diff = self.max_duration_diff();
        if !speed_edit && diff.is_some_and(|d| d > max_diff) {
            return None;
        }
        if self.channel_only()
            && !(title_overlap >= 1.0 && diff.is_some_and(|d| d <= CHANNEL_ONLY_DURATION_DIFF))
        {
            return None;
        }
        let artist_overlap = if self.artist.is_empty() && !self.channel.is_empty() {
            // Soft: a matching channel helps, a missing one costs the 0.5 an
            // unknown artist gets, but never rejects.
            if c.artist.is_empty() {
                0.0
            } else {
                word_overlap(&self.channel, &clean_artist(&c.artist))
            }
        } else if self.artist.is_empty() || c.artist.is_empty() {
            0.5
        } else {
            let ca = clean_artist(&c.artist);
            word_overlap(&self.primary_artist, &ca)
                .max(word_overlap(&self.artist, &ca))
                .max(contains_words(&ca, &self.primary_artist))
        };
        // A wrong artist is only tolerated for an exact title with a tight duration.
        if artist_overlap == 0.0
            && self.channel.is_empty()
            && !(title_overlap >= 1.0 && diff.is_some_and(|d| d <= 3.0) && !speed_edit)
        {
            return None;
        }
        let duration_score = match diff {
            Some(d) if !speed_edit => 1.0 - d / max_diff,
            _ => 0.5,
        };
        Some(title_overlap * 2.0 + artist_overlap + duration_score)
    }
}

/// Words that mark a bracket group / dash segment / pipe segment as noise.
const NOISE_WORDS: &[&str] = &[
    "official", "video", "audio", "lyric", "lyrics", "mv", "visualizer", "visualiser",
    "remaster", "remastered", "hd", "hq", "4k", "explicit", "feat", "ft", "featuring", "prod",
    "slowed", "sped", "nightcore", "daycore", "reverb", "vietsub", "engsub", "performance",
    "karaoke",
];

/// Phrases removed anywhere in a title (case-insensitive, word-bounded).
const SPEED_PHRASES: &[&str] = &[
    "slowed and reverb", "slowed + reverb", "slowed & reverb", "slowed down", "slowed",
    "sped up", "speed up", "nightcore", "daycore", "+ reverb", "reverb",
];

/// Trailing phrases removed from a title (case-insensitive).
const TRAILING_NOISE: &[&str] = &[
    "official music video", "official lyric video", "official video", "official audio",
    "lyric video", "lyrics video", "music video", "lyrics", "lyric", "audio", "mv", "m/v", "hd",
];

/// True if the title looks like a slowed / sped-up / nightcore edit.
#[cfg(test)]
fn is_speed_edit(title: &str) -> bool {
    speed_edit_kind(title).is_some()
}

/// Phrases that mark a non-first dash segment as a release tag:
/// "Song - Radio Edit", "Song - Live at X", "Song - 2011 Version".
const DASH_SUFFIX_PHRASES: &[&str] =
    &["radio edit", "single version", "album version", "live", "mono", "stereo", "re recorded", "rerecorded"];

fn is_dash_suffix_noise(seg: &str) -> bool {
    let n = normalize(seg);
    let padded = format!(" {n} ");
    DASH_SUFFIX_PHRASES.iter().any(|p| padded.contains(&format!(" {p} ")))
        || (n.split(' ').next().is_some_and(|w| w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit()))
            && n.contains("version"))
}

/// Channel names that say nothing about the artist.
fn is_generic_artist(a: &str) -> bool {
    ["youtube", "youtube browser tab", "youtube music"].contains(&a.trim().to_lowercase().as_str())
}

/// Words that mark an uploader channel rather than a performer.
const CHANNEL_WORDS: &[&str] = &[
    "entertainment", "ent", "records", "recordings", "music", "channel", "tv", "studio", "studios",
    "media", "official", "label", "productions", "production", "network", "lyrics", "company",
];

/// The session's (cleaned) artist is the uploader channel of a video rather
/// than its performer: it isn't named in the cleaned `title`, and either the
/// title still carries its own "A - B" pair or the name ends like a channel
/// ("… Entertainment", "… Records", "… TV"; a leading word doesn't count:
/// "TV Girl", "Studio Killers" are bands). " - Topic" / VEVO channels are the
/// artist's own and were already cut to the name by [`clean_artist`].
fn is_uploader_channel(artist: &str, title: &str) -> bool {
    let n = normalize(artist);
    if n.is_empty() || contains_words(title, artist) >= 1.0 {
        return false;
    }
    let words: Vec<&str> = n.split(' ').collect();
    let channel_name = words.len() >= 2 && words.last().is_some_and(|w| CHANNEL_WORDS.contains(w));
    split_dash(title).is_some() || channel_name
}

/// A raw video title that announces a music video: "A - B", "Official
/// Video", "Music Video", "MV", "M/V".
fn looks_like_music_video(title: &str) -> bool {
    let folded = fold_text(title);
    let padded = format!(" {} ", normalize(&folded));
    split_dash(&folded).is_some()
        || folded.to_lowercase().contains("m/v")
        || [" mv ", " official video ", " music video "].iter().any(|m| padded.contains(m))
}

/// Fold Latin diacritics (Vietnamese tones, đ, accents) on lowercase text,
/// so "Mot Bai Hat" typed in a video title matches "Một Bài Hát".
///
/// This merges distinct Vietnamese words (má / mà / mả / ma all become
/// "ma"). Acceptable here: folding only feeds word overlap between a title
/// and a search result for the same query, which must also clear the title
/// overlap threshold, the artist check and the duration window, so a
/// tone-only collision across a whole title is unlikely; never used to
/// display or store text.
fn fold_diacritics(c: char) -> char {
    const MAP: &[(&str, char)] = &[
        ("àáâãäåāăąạảấầẩẫậắằẳẵặǎ", 'a'),
        ("èéêëēĕėęěẹẻẽếềểễệ", 'e'),
        ("ìíîïĩīĭįịỉǐ", 'i'),
        ("òóôõöøōŏőơọỏốồổỗộớờởỡợǒ", 'o'),
        ("ùúûüũūŭůűųưụủứừửữựǔ", 'u'),
        ("ýÿŷỳỵỷỹ", 'y'),
        ("çćĉċč", 'c'),
        ("ďđ", 'd'),
        ("ñńņňŉ", 'n'),
        ("śŝşš", 's'),
        ("źżž", 'z'),
        ("ğĝġģ", 'g'),
        ("ľĺļłŀ", 'l'),
        ("ŕřŗ", 'r'),
        ("ťţ", 't'),
    ];
    if c.is_ascii() {
        return c;
    }
    MAP.iter().find(|(set, _)| set.contains(c)).map_or(c, |(_, base)| *base)
}

/// Drop zero-width / BOM characters (keeps ZWJ / ZWNJ) and fold fullwidth ASCII.
fn fold_text(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(*c, '\u{200B}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}'))
        .map(|c| match c {
            '\u{3000}' => ' ',
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            _ => c,
        })
        .collect()
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Clean a (title, artist) pair for searching and matching.
pub fn clean_title_artist(title: &str, artist: &str) -> (String, String) {
    let mut artist = clean_artist(artist);
    let folded = fold_text(title);
    let original = folded.trim();
    let mut title = original.to_string();

    // "Artist | Title | Official Performance"
    if title.contains('|') || title.contains('｜') {
        let segs: Vec<&str> = title
            .split(['|', '｜'])
            .map(str::trim)
            .filter(|s| !s.is_empty() && !has_noise_word(s))
            .collect();
        let not_artist: Vec<&str> = segs
            .iter()
            .copied()
            .filter(|s| artist.is_empty() || normalize(s) != normalize(&artist))
            .collect();
        title = match (artist.is_empty(), not_artist.as_slice()) {
            (true, [a, t, ..]) => {
                artist = clean_artist(a);
                t.to_string()
            }
            (_, [t, ..]) => t.to_string(),
            _ => segs.first().map(|s| s.to_string()).unwrap_or(title),
        };
    }

    title = remove_noise_brackets(&title);

    // Japanese-style quoted title: "YOASOBI「夜に駆ける」Official Music Video".
    if let Some((inner, outside)) = quoted_title(&title, &artist) {
        if artist.is_empty() {
            artist = clean_artist(&outside);
        }
        title = inner;
    }

    // Leading "Artist - Title".
    if let Some((left, right)) = split_dash(&title) {
        let l = normalize(left);
        let matches_artist = if artist.is_empty() {
            !has_noise_word(left)
        } else {
            l == normalize(&artist) || contains_words(left, &artist) >= 1.0
        };
        if matches_artist && !l.is_empty() && !right.is_empty() && !has_noise_word(right) {
            if artist.is_empty() {
                artist = clean_artist(left);
            }
            title = right.to_string();
        } else if has_noise_word(left) && !right.is_empty() && !has_noise_word(right) {
            // "Nightcore - Song"
            title = right.to_string();
        }
    }

    title = cut_feat(&title);
    for p in SPEED_PHRASES {
        title = remove_phrase_ci(&title, p);
    }

    // Noise dash segments: "Song - Remastered 2011", "Song - Official Video".
    let segs: Vec<&str> = split_all_dashes(&title);
    if segs.len() > 1 {
        let kept: Vec<&str> = segs
            .iter()
            .enumerate()
            .filter(|&(i, s)| !has_noise_word(s) && !(i > 0 && is_dash_suffix_noise(s)))
            .map(|(_, s)| *s)
            .collect();
        if !kept.is_empty() {
            title = kept.join(" - ");
        }
    }

    title = strip_trailing_noise(&title);
    title = tidy(&title);
    if title.is_empty() {
        // Over-cleaned (e.g. a track literally named "Lyrics"): use the raw title.
        title = tidy(original);
    }
    (title, artist)
}

/// Clean an artist string: drop " - Topic", "VEVO", "feat. X".
pub fn clean_artist(artist: &str) -> String {
    let folded = fold_text(artist);
    if is_generic_artist(&folded) {
        return String::new();
    }
    let mut a = folded.trim().to_string();
    // Apple Music (Windows) "Artist — Album"; channel tags "Artist | PERFORMANCE".
    for sep in [" \u{2014} ", " \u{2013} ", " | ", " // ", " || "] {
        if let Some((first, _)) = a.split_once(sep) {
            if !first.trim().is_empty() {
                a = first.trim().to_string();
            }
        }
    }
    for suffix in [" - Topic", "VEVO", " Official", " official"] {
        if let Some(s) = a.strip_suffix(suffix) {
            a = s.to_string();
        }
    }
    tidy(&cut_feat(&remove_noise_brackets(&a)))
}

fn clean_album(album: &str) -> String {
    tidy(&remove_noise_brackets(album))
}

/// First artist of a multi-artist string.
pub fn primary_artist(artist: &str) -> String {
    let mut a = artist;
    for sep in [", ", " & ", " x ", " X ", " and ", " / ", "、", ";", " vs. ", " with "] {
        if let Some((first, _)) = a.split_once(sep) {
            a = first;
        }
    }
    a.trim().to_string()
}

/// Lowercase, fold Latin diacritics, keep alphanumerics (any script),
/// everything else becomes a space.
pub fn normalize(s: &str) -> String {
    let mapped: String = s
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_alphanumeric() { fold_diacritics(c) } else { ' ' })
        .collect();
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn words(s: &str) -> HashSet<String> {
    normalize(s).split(' ').filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// Shared words / max(word count). 1.0 = same word set.
pub fn word_overlap(a: &str, b: &str) -> f64 {
    let (wa, wb) = (words(a), words(b));
    let denom = wa.len().max(wb.len());
    if denom == 0 {
        return 0.0;
    }
    wa.intersection(&wb).count() as f64 / denom as f64
}

/// Fraction of `needle`'s words present in `hay`.
fn contains_words(hay: &str, needle: &str) -> f64 {
    let (wh, wn) = (words(hay), words(needle));
    if wn.is_empty() {
        return 0.0;
    }
    wn.iter().filter(|w| wh.contains(*w)).count() as f64 / wn.len() as f64
}

fn has_noise_word(s: &str) -> bool {
    let lower = s.to_lowercase();
    lower.contains("m/v") || normalize(s).split(' ').any(|w| NOISE_WORDS.contains(&w))
}

const DASHES: [&str; 3] = [" - ", " – ", " — "];

fn split_dash(s: &str) -> Option<(&str, &str)> {
    DASHES
        .iter()
        .filter_map(|d| s.find(d).map(|i| (i, d.len())))
        .min_by_key(|(i, _)| *i)
        .map(|(i, n)| (s[..i].trim(), s[i + n..].trim()))
}

fn split_all_dashes(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some((l, r)) = split_dash(rest) {
        out.push(l);
        rest = r;
    }
    out.push(rest.trim());
    out.retain(|x| !x.is_empty());
    out
}

/// `「Title」` / `『Title』` / `【Title】` with only the artist (or nothing but
/// noise) around it: `(title, text around it)`. 【】 also tags releases, so it
/// counts only when the text around it names the known artist.
fn quoted_title(title: &str, artist: &str) -> Option<(String, String)> {
    for (open, close) in [('「', '」'), ('『', '』'), ('【', '】')] {
        let Some(i) = title.find(open) else { continue };
        let body = &title[i + open.len_utf8()..];
        let Some(end) = body.find(close) else { continue };
        let inner = tidy(&body[..end]);
        if inner.is_empty() || has_noise_word(&inner) {
            continue;
        }
        let outside = format!("{} {}", &title[..i], &body[end + close.len_utf8()..]);
        let outside = tidy(&strip_trailing_noise(&remove_phrase_ci(&outside, "official")));
        let names_artist = !artist.is_empty() && contains_words(&outside, artist) >= 1.0;
        let fits = names_artist
            || (open != '【' && (outside.is_empty() || (artist.is_empty() && !has_noise_word(&outside))));
        if fits {
            return Some((inner, outside));
        }
    }
    None
}

/// Remove `(...)`, `[...]`, `【...】`, `（...）` groups that contain noise words.
fn remove_noise_brackets(s: &str) -> String {
    const PAIRS: [(char, char); 4] = [('(', ')'), ('[', ']'), ('【', '】'), ('（', '）')];
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    'outer: while !rest.is_empty() {
        for (open, close) in PAIRS {
            if let Some(body) = rest.strip_prefix(open) {
                if let Some(end) = body.find(close) {
                    let inner = &body[..end];
                    let lower = inner.trim().to_lowercase();
                    if has_noise_word(inner) || lower.starts_with("with ") {
                        rest = &body[end + close.len_utf8()..];
                        out.push(' ');
                    } else {
                        out.push(open);
                        out.push_str(inner);
                        out.push(close);
                        rest = &body[end + close.len_utf8()..];
                    }
                    continue 'outer;
                }
            }
        }
        let c = rest.chars().next().expect("non-empty");
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Truncate at an unbracketed "feat." / "ft." / "featuring".
fn cut_feat(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let mut cut = s.len();
    for m in [" feat. ", " feat ", " ft. ", " ft ", " featuring "] {
        if let Some(i) = lower.find(m) {
            cut = cut.min(i);
        }
    }
    s[..cut].to_string()
}

/// Remove `phrase` (ASCII case-insensitive) where it appears as whole words.
fn remove_phrase_ci(s: &str, phrase: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    let mut from = 0;
    while let Some(rel) = lower[from..].find(phrase) {
        let i = from + rel;
        let j = i + phrase.len();
        let before_ok = i == 0 || !lower[..i].chars().next_back().is_some_and(char::is_alphanumeric);
        let after_ok = !lower[j..].chars().next().is_some_and(char::is_alphanumeric);
        if before_ok && after_ok {
            out.push_str(&s[last..i]);
            out.push(' ');
            last = j;
        }
        from = j;
    }
    out.push_str(&s[last..]);
    out
}

fn strip_trailing_noise(s: &str) -> String {
    let mut t = s.trim().to_string();
    loop {
        let trimmed = t.trim_end_matches([' ', '-', '–', '—', '|', ',', '+', '&']).to_string();
        let lower = trimmed.to_ascii_lowercase();
        let hit = TRAILING_NOISE.iter().find(|p| {
            lower.ends_with(*p) && {
                let k = lower.len() - p.len();
                k > 0 && !lower[..k].chars().next_back().is_some_and(char::is_alphanumeric)
            }
        });
        match hit {
            Some(p) => t = trimmed[..trimmed.len() - p.len()].to_string(),
            None => return trimmed,
        }
    }
}

/// Collapse whitespace, drop empty brackets and dangling separators.
fn tidy(s: &str) -> String {
    let mut t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    for empty in ["()", "[]", "( )", "[ ]", "【】", "（）"] {
        t = t.replace(empty, "");
    }
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    t.trim_matches([' ', '-', '–', '—', '|', ',', '+', '&', ':', '~'])
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ct(title: &str, artist: &str) -> (String, String) {
        clean_title_artist(title, artist)
    }

    #[test]
    fn strips_bracketed_noise() {
        assert_eq!(ct("Bad Guy (Official Video)", "Billie Eilish").0, "Bad Guy");
        assert_eq!(ct("Ditto [MV]", "NewJeans").0, "Ditto");
        assert_eq!(ct("Ditto 【M/V】", "NewJeans").0, "Ditto");
        assert_eq!(ct("Song (Lyrics)", "A").0, "Song");
        assert_eq!(ct("Song [Official Lyric Video] [4K]", "A").0, "Song");
        assert_eq!(ct("Song (feat. Someone)", "A").0, "Song");
        assert_eq!(ct("Song (with Someone)", "A").0, "Song");
    }

    #[test]
    fn keeps_meaningful_brackets() {
        assert_eq!(ct("Love Story (Taylor's Version)", "Taylor Swift").0, "Love Story (Taylor's Version)");
        assert_eq!(ct("Song (Acoustic)", "A").0, "Song (Acoustic)");
    }

    #[test]
    fn strips_remaster_dash_suffix() {
        assert_eq!(ct("Here Comes the Sun - Remastered 2009", "The Beatles").0, "Here Comes the Sun");
        assert_eq!(ct("Heroes - 2017 Remaster", "David Bowie").0, "Heroes");
        assert_eq!(ct("Song - Official Video", "A").0, "Song");
    }

    #[test]
    fn strips_unbracketed_feat_and_trailing_lyrics() {
        assert_eq!(ct("Song feat. Other Person", "A").0, "Song");
        assert_eq!(ct("Song ft. X", "A").0, "Song");
        assert_eq!(ct("Song Lyrics", "A").0, "Song");
        assert_eq!(ct("Song - Lyrics", "A").0, "Song");
        assert_eq!(ct("Song Official Music Video", "A").0, "Song");
        // "Lyrics" inside a word is untouched.
        assert_eq!(ct("Mylyrics", "A").0, "Mylyrics");
    }

    #[test]
    fn strips_leading_artist() {
        assert_eq!(ct("Adele - Hello", "Adele"), ("Hello".into(), "Adele".into()));
        assert_eq!(ct("ADELE - Hello (Official Music Video)", "Adele").0, "Hello");
        // Different artist on the left: keep the title as is.
        assert_eq!(ct("Hello - Goodbye", "Adele").0, "Hello - Goodbye");
        // YouTube Topic / VEVO channels.
        assert_eq!(ct("Hello", "Adele - Topic"), ("Hello".into(), "Adele".into()));
        assert_eq!(ct("Hello", "AdeleVEVO").1, "Adele");
    }

    #[test]
    fn artist_from_title_when_unknown() {
        assert_eq!(ct("Adele - Hello (Official Video)", ""), ("Hello".into(), "Adele".into()));
    }

    #[test]
    fn pipe_separated_titles() {
        assert_eq!(ct("Artist | Title | Official Performance", "Artist").0, "Title");
        assert_eq!(ct("Title | Artist", "Artist").0, "Title");
        assert_eq!(ct("Den Vau | Mot Bai Hat | Official MV", ""), ("Mot Bai Hat".into(), "Den Vau".into()));
        assert_eq!(ct("Song | Lyrics", "A").0, "Song");
    }

    #[test]
    fn speed_edit_detection_and_stripping() {
        assert!(is_speed_edit("Song (Slowed + Reverb)"));
        assert!(is_speed_edit("song sped up"));
        assert!(is_speed_edit("Song - Nightcore"));
        assert!(is_speed_edit("Song [daycore]"));
        assert!(!is_speed_edit("Song (Acoustic)"));
        assert_eq!(ct("Song (Slowed + Reverb)", "A").0, "Song");
        assert_eq!(ct("Song - slowed + reverb", "A").0, "Song");
        assert_eq!(ct("Song sped up", "A").0, "Song");
        assert_eq!(ct("Nightcore - Song", "").0, "Song");
    }

    #[test]
    fn unicode_titles() {
        assert_eq!(ct("夜に駆ける (Official Video)", "YOASOBI").0, "夜に駆ける");
        assert_eq!(ct("Chúng Ta Của Hiện Tại | Official MV", "Sơn Tùng M-TP").0, "Chúng Ta Của Hiện Tại");
        assert_eq!(normalize("Ánh Nắng, Của Anh!"), "anh nang cua anh");
    }

    #[test]
    fn youtube_and_apple_music_quirks() {
        // Generic browser-tab "artist": the real one is in the title.
        assert_eq!(
            ct("Vũ. - Không Yêu Em Thì Yêu Ai? (feat. Low G) [Official MV]", "YouTube Browser Tab"),
            ("Không Yêu Em Thì Yêu Ai?".into(), "Vũ.".into())
        );
        // Apple Music (Windows) "Artist — Album".
        assert_eq!(
            ct("Chúng Ta Của Hiện Tại", "Sơn Tùng M-TP \u{2014} Chúng Ta Của Hiện Tại - Single"),
            ("Chúng Ta Của Hiện Tại".into(), "Sơn Tùng M-TP".into())
        );
        // Channel tag after a pipe in the artist.
        assert_eq!(ct("chờ chút...", "TINH HÀ \"SAY HI\" | PERFORMANCE").1, "TINH HÀ \"SAY HI\"");
        assert_eq!(ct("Dua Lipa - Levitating (feat. DaBaby) (Official Music Video)", "Dua Lipa").0, "Levitating");
        assert_eq!(ct("TRÚC NHÂN ft. RHYMASTIC | VỀ ĐI EM | OFFICIAL PERFORMANCE", "Trúc Nhân").0, "VỀ ĐI EM");
        assert_eq!(
            ct("NGƯỜI NHƯ ANH | MAI TIẾN DŨNG | OFFICIAL MV", "MAI TIẾN DŨNG [OFFICIAL CHANNEL]"),
            ("NGƯỜI NHƯ ANH".into(), "MAI TIẾN DŨNG".into())
        );
        // Third-party uploader: title keeps both halves, variants try each reading.
        let q = Query::new("Thành Đô - GUrbane | Official MV Lyrics", "ZuongZero Entertainment", "", 200.0);
        assert_eq!(q.title, "Thành Đô - GUrbane");
        let v: Vec<(String, String)> = q.title_pair_variants().into_iter().map(|q| (q.title, q.artist)).collect();
        assert_eq!(v, [("Thành Đô".into(), "GUrbane".into()), ("GUrbane".into(), "Thành Đô".into())]);
        assert!(Query::new("Song", "A", "", 1.0).title_pair_variants().is_empty());
        // Zero-width and fullwidth characters.
        assert_eq!(ct("Ｈｅｌｌｏ\u{200B}", "Ａｄｅｌｅ"), ("Hello".into(), "Adele".into()));
    }

    #[test]
    fn dash_release_suffixes() {
        assert_eq!(ct("Song - Radio Edit", "A").0, "Song");
        assert_eq!(ct("Song - Single Version", "A").0, "Song");
        assert_eq!(ct("Song - Live at Wembley", "A").0, "Song");
        assert_eq!(ct("Song - 2011 Version", "A").0, "Song");
        assert_eq!(ct("Song - Mono", "A").0, "Song");
        // Only after the first segment, and only whole words.
        assert_eq!(ct("Live Forever", "Oasis").0, "Live Forever");
        assert_eq!(ct("Hello - Goodbye", "Adele").0, "Hello - Goodbye");
        assert_eq!(ct("Song - Lively", "A").0, "Song - Lively");
    }

    #[test]
    fn speed_edit_kinds_and_ratio() {
        assert_eq!(
            extract_speed_edit_original("After Dark (Slowed + Reverb)"),
            Some(("After Dark".into(), SpeedEdit::Slowed))
        );
        assert_eq!(
            extract_speed_edit_original("Nightcore - Rockefeller Street"),
            Some(("Rockefeller Street".into(), SpeedEdit::SpedUp))
        );
        assert_eq!(extract_speed_edit_original("Apple Vines [Sped Up]"), Some(("Apple Vines".into(), SpeedEdit::SpedUp)));
        assert_eq!(extract_speed_edit_original("Normal Song (Live)"), None);
        assert_eq!(speed_edit_kind("song sped up"), Some(SpeedEdit::SpedUp));
        assert_eq!(speed_edit_kind("Song [daycore]"), Some(SpeedEdit::Slowed));
        assert_eq!(speed_edit_kind("Song (super slowed)"), Some(SpeedEdit::Slowed));
        assert_eq!(speed_edit_kind("Song"), None);
        assert_eq!(SpeedEdit::Slowed.ratio(250.0, 200.0), Some(1.25));
        assert_eq!(SpeedEdit::Slowed.ratio(180.0, 200.0), None, "slowed can't be shorter");
        assert_eq!(SpeedEdit::Slowed.ratio(201.0, 200.0), None, "already the edit's timing");
        assert_eq!(SpeedEdit::SpedUp.ratio(160.0, 200.0), Some(0.8));
        assert_eq!(SpeedEdit::SpedUp.ratio(250.0, 200.0), None);
        assert_eq!(SpeedEdit::SpedUp.ratio(90.0, 200.0), None, "beyond 2x");
        assert_eq!(SpeedEdit::SpedUp.ratio(100.0, 0.0), None);
    }

    #[test]
    fn video_id_is_validated() {
        let q = Query::new("Song", "A", "", 200.0);
        assert_eq!(q.clone().with_video_id(Some(" dQw4w9WgXcQ ")).video_id.as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(q.clone().with_video_id(Some("nope")).video_id, None);
        assert_eq!(q.with_video_id(None).video_id, None);
    }

    #[test]
    fn primary_artist_split() {
        assert_eq!(primary_artist("A, B & C"), "A");
        assert_eq!(primary_artist("A x B"), "A");
        assert_eq!(primary_artist("Simon & Garfunkel"), "Simon");
        assert_eq!(primary_artist("Solo"), "Solo");
    }

    #[test]
    fn overlap() {
        assert_eq!(word_overlap("Shape of You", "shape of you"), 1.0);
        assert_eq!(word_overlap("Shape of You", "Shape of You Acoustic"), 0.75);
        assert!(word_overlap("Hello", "Hello From The Other Side") < MIN_TITLE_OVERLAP);
        assert_eq!(word_overlap("", ""), 0.0);
    }

    fn cand(title: &str, artist: &str, duration: Option<f64>) -> Candidate {
        Candidate { title: title.into(), artist: artist.into(), duration, instrumental: false }
    }

    #[test]
    fn accepts_good_match() {
        let q = Query::new("Bad Guy (Official Video)", "Billie Eilish", "", 194.0);
        assert!(q.score(&cand("bad guy", "Billie Eilish", Some(194.0))).is_some());
        assert!(q.score(&cand("Bad Guy", "Billie Eilish", Some(215.0))).is_some());
        assert!(q.score(&cand("Bad Guy", "Billie Eilish", None)).is_some());
    }

    #[test]
    fn rejects_by_title_duration_instrumental_artist() {
        let q = Query::new("Bad Guy", "Billie Eilish", "", 194.0);
        assert!(q.score(&cand("Ocean Eyes", "Billie Eilish", Some(194.0))).is_none());
        assert!(q.score(&cand("Bad Guy", "Billie Eilish", Some(230.0))).is_none());
        let mut c = cand("Bad Guy", "Billie Eilish", Some(194.0));
        c.instrumental = true;
        assert!(q.score(&c).is_none());
        assert!(q.score(&cand("Bad Guy", "Someone Else", Some(170.0))).is_none());
        // Exact title + tight duration tolerates an artist mismatch (e.g. romanized names).
        assert!(q.score(&cand("Bad Guy", "比莉", Some(195.0))).is_some());
    }

    #[test]
    fn prefers_closer_duration() {
        let q = Query::new("Song", "A", "", 200.0);
        let near = q.score(&cand("Song", "A", Some(201.0))).unwrap();
        let far = q.score(&cand("Song", "A", Some(220.0))).unwrap();
        assert!(near > far);
    }

    #[test]
    fn speed_edit_ignores_duration_limit() {
        let q = Query::new("Song (Slowed + Reverb)", "A", "", 260.0);
        assert_eq!(q.speed_edit, Some(SpeedEdit::Slowed));
        assert_eq!(q.title, "Song");
        assert!(q.score(&cand("Song", "A", Some(200.0))).is_some());
    }

    #[test]
    fn vietnamese_without_tones_matches() {
        // Uploads often drop the tones; LRCLIB / NetEase keep them.
        let q = Query::new("Mot Bai Hat Khong Vui May (Official MV)", "Duc Phuc", "", 230.0);
        assert!(q.score(&cand("Một Bài Hát Không Vui Mấy", "Đức Phúc", Some(231.0))).is_some());
        assert_eq!(normalize("Đen Vâu"), "den vau");
        assert_eq!(word_overlap("Lạ Lùng", "La Lung"), 1.0);
    }

    #[test]
    fn japanese_quoted_titles() {
        assert_eq!(ct("YOASOBI「夜に駆ける」Official Music Video", "YOASOBI"), ("夜に駆ける".into(), "YOASOBI".into()));
        assert_eq!(ct("米津玄師『Lemon』", ""), ("Lemon".into(), "米津玄師".into()));
        assert_eq!(ct("「怪物」", "YOASOBI").0, "怪物");
        assert_eq!(ct("周杰倫 Jay Chou【告白氣球 Love Confession】Official MV", "周杰倫").0, "告白氣球 Love Confession");
        // 【】 with no artist named around it is a tag, not the title.
        assert_eq!(ct("Song 【Live Session】", "Someone").0, "Song 【Live Session】");
        // Noise inside the quotes is still noise.
        assert_eq!(ct("Ditto 【M/V】", "NewJeans").0, "Ditto");
    }

    #[test]
    fn remix_and_feat_variants() {
        let q = Query::new("Song (XYZ Remix) [Official Audio]", "A ft. B", "", 200.0);
        assert_eq!((q.title.as_str(), q.artist.as_str()), ("Song (XYZ Remix)", "A"));
        let remix = q.score(&cand("Song - XYZ Remix", "A, B", Some(201.0)));
        assert!(remix.is_some(), "dash vs bracket remix tag");
        assert!(q.score(&cand("Song", "A", Some(200.0))).is_none(), "the original isn't the remix");
        let q = Query::new("Levitating (feat. DaBaby)", "Dua Lipa", "", 203.0);
        assert!(q.score(&cand("Levitating (feat. DaBaby)", "Dua Lipa, DaBaby", Some(203.0))).is_some());
        assert!(q.score(&cand("Levitating", "Dua Lipa", Some(204.0))).is_some());
    }

    #[test]
    fn video_drops_uploader_channel() {
        // Third-party uploader: artist comes from the dashed title instead.
        let q = Query::for_video("Thành Đô - GUrbane | Official MV Lyrics", "ZuongZero Entertainment", "", 215.0);
        assert!(q.video);
        assert_eq!((q.title.as_str(), q.artist.as_str()), ("Thành Đô - GUrbane", ""));
        assert!(q.score_any(&cand("GUrbane", "Thành Đô", Some(200.0))).is_some());
        assert!(q.score(&cand("GUrbane", "Thành Đô", Some(200.0))).is_none(), "plain reading alone misses");
        // A channel-looking name with no dash in the title: kept as a soft hint.
        let q = Query::for_video("Chúng Ta Của Hiện Tại", "Kiều Records", "", 300.0);
        assert_eq!((q.artist.as_str(), q.channel.as_str()), ("", "Kiều Records"));
        // Bands whose name starts with a channel word stay the artist.
        assert_eq!(Query::for_video("Lovers Rock", "TV Girl", "", 213.0).artist, "TV Girl");
        assert_eq!(Query::for_video("Eat Me Up", "Studio Killers", "", 200.0).artist, "Studio Killers");
        // The artist's own channels stay.
        let q = Query::for_video("Hello", "Adele - Topic", "", 295.0);
        assert_eq!(q.artist, "Adele");
        let q = Query::for_video("Sơn Tùng M-TP | CHÚNG TA CỦA HIỆN TẠI | OFFICIAL MUSIC VIDEO", "Sơn Tùng M-TP Official", "", 300.0);
        assert_eq!((q.title.as_str(), q.artist.as_str()), ("CHÚNG TA CỦA HIỆN TẠI", "Sơn Tùng M-TP"));
        let q = Query::for_video("Hello", "Adele", "", 295.0);
        assert_eq!(q.artist, "Adele");
        // Not a video: the channel is kept as before.
        assert_eq!(Query::new("Chúng Ta Của Hiện Tại", "Kiều Records", "", 300.0).artist, "Kiều Records");
    }

    #[test]
    fn channel_only_is_strict() {
        // Only a channel to go on: a same-named song by someone else 40 s off
        // must not be taken (it would be cached as this video's lyrics).
        let q = Query::for_video("Hello", "XYZ Music", "", 240.0);
        assert!(q.score(&cand("Hello", "Lionel Richie", Some(200.0))).is_none());
        assert!(q.score_any(&cand("Hello", "Lionel Richie", Some(200.0))).is_none());
        assert!(q.score(&cand("Hello", "Lionel Richie", None)).is_none(), "duration unknown");
        assert!(q.score(&cand("Hello World", "Someone", Some(240.0))).is_none(), "title must be exact");
        let near = q.score(&cand("Hello", "Someone", Some(236.0))).unwrap();
        let ours = q.score(&cand("Hello", "XYZ", Some(236.0))).unwrap();
        assert!(ours > near, "a matching channel is a soft plus");
        // Even with the video id known.
        let q = q.with_video_id(Some("xTvyyoF_LZY"));
        assert!(q.score(&cand("Hello", "Lionel Richie", Some(200.0))).is_none());
    }

    #[test]
    fn video_duration_tolerance() {
        // A music video runs ~40 s past the studio cut.
        let q = Query::for_video("Bad Guy (Official Music Video)", "Billie Eilish", "", 234.0);
        assert!(q.music_video_title);
        assert!(q.score(&cand("Bad Guy", "Billie Eilish", Some(194.0))).is_some());
        assert!(q.score(&cand("Bad Guy", "Billie Eilish", Some(160.0))).is_none(), "beyond a minute");
        let near = q.score(&cand("Bad Guy", "Billie Eilish", Some(230.0))).unwrap();
        let far = q.score(&cand("Bad Guy", "Billie Eilish", Some(194.0))).unwrap();
        assert!(near > far);
        // Audio players and YouTube Music tabs (studio audio) keep the tight limit.
        let q = Query::new("Bad Guy", "Billie Eilish", "", 234.0);
        assert!(q.score(&cand("Bad Guy", "Billie Eilish", Some(194.0))).is_none());
        let q = Query::for_video("Bad Guy", "Billie Eilish", "", 234.0);
        assert!(!q.music_video_title);
        assert!(q.score(&cand("Bad Guy", "Billie Eilish", Some(194.0))).is_none());
        assert!(looks_like_music_video("Ditto 【M/V】") && looks_like_music_video("Song [MV]"));
        assert!(!looks_like_music_video("Mvula") && !looks_like_music_video("Hello (Live)"));
    }

    #[test]
    fn unknown_duration() {
        let q = Query::new("Song", "A", "", 0.0);
        assert_eq!(q.duration, None);
        assert!(q.score(&cand("Song", "A", Some(999.0))).is_some());
    }
}
