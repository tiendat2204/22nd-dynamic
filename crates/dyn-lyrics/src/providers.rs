//! Lyrics providers: LRCLIB (primary) and NetEase Cloud Music (fallback).

use crate::http::{get_with_retry, Http, TransportError};
use crate::lrc::{copy_translations, merge_translation, parse_lrc, parse_yrc};
use crate::matching::{Candidate, Query};
use dyn_core::LyricLine;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;

/// Synced lyrics found by a provider.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub lines: Vec<LyricLine>,
    /// Duration of the matched recording (seconds), if the provider reported it.
    pub duration: Option<f64>,
    /// Timed for the exact video being played (no MV alignment needed).
    pub video_timed: bool,
}

/// Transient failure: the caller should not cache a negative result.
#[derive(Debug, Clone, PartialEq)]
pub enum ProviderError {
    Transport(String),
    Status(u16),
    BadBody(String),
}

impl From<TransportError> for ProviderError {
    fn from(e: TransportError) -> Self {
        ProviderError::Transport(e.0)
    }
}

pub trait Provider: Send + Sync {
    fn name(&self) -> &'static str;
    /// `Ok(None)` = definitively not found (or instrumental).
    fn fetch(&self, q: &Query) -> Result<Option<Found>, ProviderError>;
}

pub type Sleep = Arc<dyn Fn(Duration) + Send + Sync>;

/// Shared HTTP plumbing for providers.
#[derive(Clone)]
pub struct Net {
    pub http: Arc<dyn Http>,
    pub sleep: Sleep,
}

impl Net {
    /// GET + JSON decode. 404 → `Ok(None)`; other non-2xx → error.
    pub(crate) fn get_json<T: DeserializeOwned>(
        &self,
        url: &str,
        query: &[(&str, &str)],
        headers: &[(&str, &str)],
    ) -> Result<Option<T>, ProviderError> {
        let resp = get_with_retry(self.http.as_ref(), self.sleep.as_ref(), url, query, headers)?;
        match resp.status {
            200..=299 => serde_json::from_str(&resp.body)
                .map(Some)
                .map_err(|e| ProviderError::BadBody(e.to_string())),
            404 => Ok(None),
            s => Err(ProviderError::Status(s)),
        }
    }
}

// ------------------------------------------------------------------ LRCLIB

const LRCLIB_BASE: &str = "https://lrclib.net/api";

pub struct Lrclib {
    net: Net,
    base: String,
}

impl Lrclib {
    pub fn new(net: Net) -> Self {
        Lrclib { net, base: LRCLIB_BASE.to_string() }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrclibRecord {
    #[serde(default)]
    track_name: Option<String>,
    #[serde(default)]
    artist_name: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    instrumental: bool,
    #[serde(default)]
    synced_lyrics: Option<String>,
}

impl LrclibRecord {
    fn candidate(&self) -> Candidate {
        Candidate {
            title: self.track_name.clone().unwrap_or_default(),
            artist: self.artist_name.clone().unwrap_or_default(),
            duration: self.duration,
            instrumental: self.instrumental,
        }
    }

    fn found(&self) -> Option<Found> {
        let lines = parse_lrc(self.synced_lyrics.as_deref()?);
        (!lines.is_empty()).then_some(Found { lines, duration: self.duration, video_timed: false })
    }
}

impl Provider for Lrclib {
    fn name(&self) -> &'static str {
        "lrclib"
    }

    fn fetch(&self, q: &Query) -> Result<Option<Found>, ProviderError> {
        if q.title.is_empty() {
            return Ok(None);
        }
        // 1. Exact lookup (needs the real duration; skipped for speed edits).
        if let (Some(d), false, false) = (q.duration, q.speed_edit.is_some(), q.artist.is_empty()) {
            let dur = format!("{}", d.round() as i64);
            let params = [
                ("track_name", q.title.as_str()),
                ("artist_name", q.artist.as_str()),
                ("album_name", q.album.as_str()),
                ("duration", dur.as_str()),
            ];
            let url = format!("{}/get", self.base);
            // A 4xx here (e.g. 400 for missing album) just means "use search".
            match self.net.get_json::<LrclibRecord>(&url, &params, &[]) {
                Ok(Some(rec)) if q.score(&rec.candidate()).is_some() => {
                    if let Some(f) = rec.found() {
                        return Ok(Some(f));
                    }
                }
                Ok(_) | Err(ProviderError::Status(400..=499)) | Err(ProviderError::BadBody(_)) => {}
                Err(e) => return Err(e),
            }
        }

        // 2. Fuzzy search.
        let url = format!("{}/search", self.base);
        let mut params: Vec<(&str, &str)> = vec![("track_name", q.title.as_str())];
        if !q.primary_artist.is_empty() {
            params.push(("artist_name", q.primary_artist.as_str()));
        }
        let mut results: Vec<LrclibRecord> =
            self.net.get_json(&url, &params, &[])?.unwrap_or_default();
        if results.is_empty() && !q.primary_artist.is_empty() {
            let text = format!("{} {}", q.primary_artist, q.title);
            results = self.net.get_json(&url, &[("q", text.as_str())], &[])?.unwrap_or_default();
        }
        if let Some(f) = pick(q, &results) {
            return Ok(Some(f));
        }

        // 3. YouTube "Song - Artist" / "Artist - Song" under an uploader channel.
        for v in q.title_pair_variants() {
            let params = [("track_name", v.title.as_str()), ("artist_name", v.primary_artist.as_str())];
            let results: Vec<LrclibRecord> = self.net.get_json(&url, &params, &[])?.unwrap_or_default();
            if let Some(f) = pick(&v, &results) {
                return Ok(Some(f));
            }
        }
        Ok(None)
    }
}

/// Best LRCLIB record for `q`; speed edits use [`pick_speed_edit_original`].
fn pick(q: &Query, results: &[LrclibRecord]) -> Option<Found> {
    if q.speed_edit.is_some() {
        if let Some(f) = pick_speed_edit_original(q, results) {
            return Some(f);
        }
    }
    best(q, results, |r| r.candidate(), |r| r.found())
}

/// For a slowed / sped-up edit: a record already timed for the edit (duration
/// within 2 s of the played one) wins; otherwise the original whose duration
/// most uploads agree on (±1 s), so a stray alternate cut can't skew the
/// retiming ratio. Only durations that fit the edit's direction count.
fn pick_speed_edit_original(q: &Query, results: &[LrclibRecord]) -> Option<Found> {
    let (Some(edit), Some(played)) = (q.speed_edit, q.duration) else { return None };
    let mut scored: Vec<(f64, f64, Found)> = results
        .iter()
        .filter_map(|r| {
            let score = q.score(&r.candidate())?;
            let found = r.found()?;
            let d = found.duration.filter(|d| *d >= 15.0)?;
            Some((score, d, found))
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    if let Some(i) = scored.iter().position(|(_, d, _)| (d - played).abs() <= 2.0) {
        return Some(scored.swap_remove(i).2);
    }
    let originals: Vec<&(f64, f64, Found)> =
        scored.iter().filter(|(_, d, _)| edit.ratio(played, *d).is_some()).collect();
    let near = |a: f64, b: f64| (a - b).abs() <= 1.0;
    let support = |d: f64| originals.iter().filter(|(_, o, _)| near(d, *o)).count();
    // `originals` is best-score first, so ties keep the better-scored cluster.
    let centre = originals.iter().map(|(_, d, _)| *d).fold(None, |acc: Option<f64>, d| match acc {
        Some(c) if support(c) >= support(d) => Some(c),
        _ => Some(d),
    })?;
    originals.into_iter().find(|(_, d, _)| near(centre, *d)).map(|(_, _, f)| f.clone())
}

/// Highest-scoring accepted candidate (against the query or a dashed-title
/// reading of it) that actually yields lyrics.
fn best<T>(
    q: &Query,
    items: &[T],
    cand: impl Fn(&T) -> Candidate,
    found: impl Fn(&T) -> Option<Found>,
) -> Option<Found> {
    let mut scored: Vec<(f64, &T)> =
        items.iter().filter_map(|it| q.score_any(&cand(it)).map(|s| (s, it))).collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.into_iter().find_map(|(_, it)| found(it))
}

// ------------------------------------------------------------------ NetEase

const NETEASE_SEARCH: &str = "https://music.163.com/api/search/get";
/// v1 also returns word-timed `yrc`.
const NETEASE_LYRIC: &str = "https://music.163.com/api/song/lyric/v1";
const NETEASE_HEADERS: &[(&str, &str)] = &[("Referer", "https://music.163.com/")];

pub struct Netease {
    net: Net,
}

impl Netease {
    pub fn new(net: Net) -> Self {
        Netease { net }
    }
}

#[derive(Debug, Deserialize)]
struct NeSearch {
    #[serde(default)]
    result: Option<NeResult>,
}
#[derive(Debug, Deserialize)]
struct NeResult {
    #[serde(default)]
    songs: Vec<NeSong>,
}
#[derive(Debug, Deserialize)]
struct NeSong {
    id: u64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    artists: Vec<NeArtist>,
    /// Milliseconds.
    #[serde(default)]
    duration: Option<f64>,
}
#[derive(Debug, Deserialize)]
struct NeArtist {
    #[serde(default)]
    name: String,
}
#[derive(Debug, Deserialize)]
struct NeLyric {
    #[serde(default)]
    lrc: Option<NeText>,
    #[serde(default)]
    tlyric: Option<NeText>,
    #[serde(default)]
    yrc: Option<NeText>,
    #[serde(default)]
    nolyric: bool,
}
#[derive(Debug, Deserialize)]
struct NeText {
    #[serde(default)]
    lyric: Option<String>,
}

impl NeSong {
    fn candidate(&self) -> Candidate {
        Candidate {
            title: self.name.clone(),
            artist: self.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "),
            duration: self.duration.filter(|d| *d > 0.0).map(|ms| ms / 1000.0),
            instrumental: false,
        }
    }
}

impl Netease {
    fn lyrics(&self, song: &NeSong) -> Result<Option<Found>, ProviderError> {
        let id = song.id.to_string();
        let params =
            [("id", id.as_str()), ("lv", "-1"), ("kv", "-1"), ("tv", "-1"), ("rv", "-1"), ("yv", "-1")];
        let Some(resp) = self.net.get_json::<NeLyric>(NETEASE_LYRIC, &params, NETEASE_HEADERS)? else {
            return Ok(None);
        };
        if resp.nolyric {
            return Ok(None);
        }
        let raw = resp.lrc.and_then(|l| l.lyric).unwrap_or_default();
        if raw.contains("纯音乐") {
            return Ok(None); // "pure music" marker = instrumental
        }
        let duration = song.candidate().duration;
        // Credit lines ("作词 : X") are dropped by `parse_lrc` for every provider.
        let mut lrc: Vec<LyricLine> = parse_lrc(&raw);
        if let Some(t) = resp.tlyric.and_then(|t| t.lyric).filter(|t| !t.trim().is_empty()) {
            let trans: Vec<LyricLine> = parse_lrc(&t);
            merge_translation(&mut lrc, &trans);
        }
        let yrc = resp.yrc.and_then(|y| y.lyric).map(|y| parse_yrc(&y, duration)).unwrap_or_default();
        let lines = if yrc.is_empty() {
            if !has_timing(&lrc) {
                return Ok(None);
            }
            lrc
        } else {
            // Word-timed YRC wins; translations are keyed by the LRC stamps.
            let mut yrc = yrc;
            copy_translations(&mut yrc, &lrc, 0.6);
            yrc
        };
        Ok(Some(Found { lines, duration, video_timed: false }))
    }
}

/// Sung lines exist and are actually timed (NetEase sometimes stamps every
/// line `[00:00.00]`).
fn has_timing(lines: &[LyricLine]) -> bool {
    let sung: Vec<f64> = lines.iter().filter(|l| !l.text.is_empty()).map(|l| l.start).collect();
    match sung.as_slice() {
        [] => false,
        [only] => *only > 0.0,
        _ => sung.windows(2).any(|w| (w[0] - w[1]).abs() > 0.01),
    }
}

impl Provider for Netease {
    fn name(&self) -> &'static str {
        "netease"
    }

    fn fetch(&self, q: &Query) -> Result<Option<Found>, ProviderError> {
        if q.title.is_empty() {
            return Ok(None);
        }
        let s = format!("{} {}", q.title, q.primary_artist).trim().to_string();
        let params = [("s", s.as_str()), ("type", "1"), ("offset", "0"), ("limit", "10")];
        let songs = self
            .net
            .get_json::<NeSearch>(NETEASE_SEARCH, &params, NETEASE_HEADERS)?
            .and_then(|r| r.result)
            .map(|r| r.songs)
            .unwrap_or_default();
        // A YouTube "A - B" title is scored under both readings too.
        let mut scored: Vec<(f64, &NeSong)> =
            songs.iter().filter_map(|s| q.score_any(&s.candidate()).map(|sc| (sc, s))).collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        // Try the top few accepted songs; the best match is sometimes lyric-less.
        for (_, song) in scored.into_iter().take(3) {
            if let Some(f) = self.lyrics(song)? {
                return Ok(Some(f));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::fake::{ok, status, FakeHttp};

    fn net(http: FakeHttp) -> Net {
        Net { http: Arc::new(http), sleep: Arc::new(|_| {}) }
    }

    const SYNCED: &str = "[00:01.00]hello\\n[00:05.00]world";

    #[test]
    fn lrclib_get_hit() {
        let http = FakeHttp::new(|url, q| {
            assert!(url.ends_with("/get"));
            assert!(q.contains(&("duration", "200")));
            ok(&format!(
                r#"{{"trackName":"Song","artistName":"A","albumName":"X","duration":200.0,"instrumental":false,"syncedLyrics":"{SYNCED}"}}"#
            ))
        });
        let q = Query::new("Song (Official Video)", "A", "X", 200.2);
        let f = Lrclib::new(net(http)).fetch(&q).unwrap().unwrap();
        assert_eq!(f.lines.len(), 2);
        assert_eq!(f.duration, Some(200.0));
    }

    #[test]
    fn lrclib_falls_back_to_search_and_rejects_bad_candidates() {
        let http = FakeHttp::new(|url, _| {
            if url.ends_with("/get") {
                return status(404);
            }
            ok(&format!(
                r#"[
                {{"trackName":"Song","artistName":"A","duration":200,"instrumental":true,"syncedLyrics":null}},
                {{"trackName":"Other","artistName":"A","duration":200,"instrumental":false,"syncedLyrics":"[00:09.00]no"}},
                {{"trackName":"Song","artistName":"A","duration":260,"instrumental":false,"syncedLyrics":"[00:09.00]far"}},
                {{"trackName":"Song","artistName":"A","duration":203,"instrumental":false,"syncedLyrics":"{SYNCED}"}}
                ]"#
            ))
        });
        let q = Query::new("Song", "A", "", 200.0);
        let f = Lrclib::new(net(http)).fetch(&q).unwrap().unwrap();
        assert_eq!(f.lines[0].text, "hello");
    }

    #[test]
    fn lrclib_not_found_vs_error() {
        let q = Query::new("Song", "A", "", 200.0);
        let http = FakeHttp::new(|url, _| if url.ends_with("/get") { status(404) } else { ok("[]") });
        assert_eq!(Lrclib::new(net(http)).fetch(&q).unwrap(), None);

        let http = FakeHttp::new(|_, _| status(500));
        assert_eq!(Lrclib::new(net(http)).fetch(&q), Err(ProviderError::Status(500)));
    }

    #[test]
    fn lrclib_speed_edit_skips_exact_get() {
        let http = FakeHttp::new(|url, _| {
            assert!(url.ends_with("/search"), "get must be skipped");
            ok(&format!(r#"[{{"trackName":"Song","artistName":"A","duration":200,"syncedLyrics":"{SYNCED}"}}]"#))
        });
        let q = Query::new("Song (slowed + reverb)", "A", "", 260.0);
        let f = Lrclib::new(net(http)).fetch(&q).unwrap().unwrap();
        assert_eq!(f.duration, Some(200.0));
    }

    #[test]
    fn netease_with_translation_and_credits() {
        let http = FakeHttp::new(|url, q| {
            if url == NETEASE_SEARCH {
                return ok(r#"{"result":{"songs":[
                    {"id":1,"name":"Wrong","artists":[{"name":"A"}],"duration":200000},
                    {"id":2,"name":"Song","artists":[{"name":"A"}],"duration":201000}
                ]},"code":200}"#);
            }
            assert_eq!(q[0], ("id", "2"));
            ok(r#"{"lrc":{"lyric":"[00:00.00] 作词 : Someone\n[00:01.00]你好\n[00:05.00]世界"},
                   "tlyric":{"lyric":"[00:01.00]hello\n[00:05.00]world"},"code":200}"#)
        });
        let q = Query::new("Song", "A", "", 200.0);
        let f = Netease::new(net(http)).fetch(&q).unwrap().unwrap();
        assert_eq!(f.lines.len(), 2);
        assert_eq!(f.lines[0].text, "你好");
        assert_eq!(f.lines[0].translation.as_deref(), Some("hello"));
        assert_eq!(f.duration, Some(201.0));
    }

    #[test]
    fn netease_prefers_yrc_words_and_keeps_translation() {
        let http = FakeHttp::new(|url, q| {
            if url == NETEASE_SEARCH {
                return ok(r#"{"result":{"songs":[{"id":2,"name":"Song","artists":[{"name":"A"}],"duration":200000}]}}"#);
            }
            assert!(q.contains(&("yv", "-1")));
            ok(r#"{"lrc":{"lyric":"[00:01.00]你好\n[00:05.00]世界"},
                   "tlyric":{"lyric":"[00:01.00]hello\n[00:05.00]world"},
                   "yrc":{"lyric":"[1003,1500](1003,700,0)你(1703,800,0)好\n[5000,1000](5000,1000,0)世界"}}"#)
        });
        let q = Query::new("Song", "A", "", 200.0);
        let f = Netease::new(net(http)).fetch(&q).unwrap().unwrap();
        let sung: Vec<&LyricLine> = f.lines.iter().filter(|l| !l.text.is_empty()).collect();
        assert_eq!(sung[0].text, "你好");
        assert_eq!(sung[0].start, 1.003);
        assert_eq!(sung[0].words.len(), 2);
        assert_eq!(sung[0].translation.as_deref(), Some("hello"));
        assert_eq!(sung[1].translation.as_deref(), Some("world"));
        // Closing break: the song runs long after the last word.
        assert_eq!(f.lines.last().unwrap().text, "");
    }

    #[test]
    fn netease_untimed_lrc_rejected() {
        let http = FakeHttp::new(|url, _| {
            if url == NETEASE_SEARCH {
                return ok(r#"{"result":{"songs":[{"id":2,"name":"Song","artists":[{"name":"A"}],"duration":200000}]}}"#);
            }
            ok(r#"{"lrc":{"lyric":"[00:00.00]a\n[00:00.00]b"}}"#)
        });
        let q = Query::new("Song", "A", "", 200.0);
        assert_eq!(Netease::new(net(http)).fetch(&q).unwrap(), None);
    }

    fn rec(title: &str, artist: &str, duration: f64, lrc: &str) -> String {
        format!(
            r#"{{"trackName":"{title}","artistName":"{artist}","duration":{duration},"syncedLyrics":{}}}"#,
            serde_json::to_string(lrc).unwrap()
        )
    }

    #[test]
    fn speed_edit_picks_consensus_original() {
        let body = format!(
            "[{},{},{},{}]",
            rec("After Dark", "Mr.Kitty", 180.0, "[00:05.00]wrong cut"),
            rec("After Dark", "Mr.Kitty", 259.0, "[00:10.00]I see you"),
            rec("After Dark", "Mr.Kitty", 259.5, "[00:10.00]I see you"),
            rec("After Dark", "Mr.Kitty", 400.0, "[00:10.00]too long for a slowed edit"),
        );
        let http = FakeHttp::new(move |_, _| ok(&body));
        let q = Query::new("After Dark (Slowed + Reverb)", "Mr.Kitty", "", 310.8);
        let f = Lrclib::new(net(http)).fetch(&q).unwrap().unwrap();
        assert_eq!(f.lines[0].text, "I see you");
        assert!(f.duration.is_some_and(|d| (259.0..=259.5).contains(&d)));
    }

    #[test]
    fn speed_edit_prefers_record_timed_for_the_edit() {
        let body = format!(
            "[{},{}]",
            rec("After Dark", "Mr.Kitty", 259.0, "[00:10.00]original"),
            rec("After Dark (Slowed)", "Mr.Kitty", 310.0, "[00:12.00]slowed timing"),
        );
        let http = FakeHttp::new(move |_, _| ok(&body));
        let q = Query::new("After Dark (Slowed + Reverb)", "Mr.Kitty", "", 310.8);
        let f = Lrclib::new(net(http)).fetch(&q).unwrap().unwrap();
        assert_eq!(f.lines[0].text, "slowed timing");
    }

    #[test]
    fn lrclib_tries_youtube_title_pair() {
        let http = FakeHttp::new(|url, q| {
            if url.ends_with("/get") {
                return status(404);
            }
            let track = q.iter().find(|(k, _)| *k == "track_name").map(|(_, v)| *v);
            let artist = q.iter().find(|(k, _)| *k == "artist_name").map(|(_, v)| *v);
            if (track, artist) == (Some("Thành Đô"), Some("GUrbane")) {
                return ok(&format!("[{}]", rec("Thành Đô", "GUrbane", 200.0, "[00:03.00]hit")));
            }
            ok("[]")
        });
        let q = Query::new("Thành Đô - GUrbane | Official MV Lyrics", "ZuongZero Entertainment", "", 201.0);
        let f = Lrclib::new(net(http)).fetch(&q).unwrap().unwrap();
        assert_eq!(f.lines[0].text, "hit");
    }

    /// Manual: `cargo test -p dyn-lyrics -- --ignored live_`
    #[test]
    #[ignore = "network"]
    fn live_netease_yrc_words() {
        let n = Net { http: Arc::new(crate::http::UreqHttp::new()), sleep: Arc::new(std::thread::sleep) };
        let q = Query::new("孤勇者", "陈奕迅", "", 256.0);
        let f = Netease::new(n).fetch(&q).unwrap().expect("netease hit");
        assert!(f.lines.iter().filter(|l| !l.words.is_empty()).count() > 10, "yrc word timings");
    }

    #[test]
    fn netease_instrumental() {
        let http = FakeHttp::new(|url, _| {
            if url == NETEASE_SEARCH {
                return ok(r#"{"result":{"songs":[{"id":2,"name":"Song","artists":[{"name":"A"}],"duration":200000}]}}"#);
            }
            ok(r#"{"lrc":{"lyric":"[00:00.00]纯音乐，请欣赏"}}"#)
        });
        let q = Query::new("Song", "A", "", 200.0);
        assert_eq!(Netease::new(net(http)).fetch(&q).unwrap(), None);
    }
}
