//! Background lyrics worker.

use crate::cache::{Clock, DiskCache};
use crate::http::{Http, UreqHttp};
use crate::lrc::rescale;
use crate::matching::Query;
use crate::providers::{Found, Lrclib, Net, Netease, Provider, Sleep};
use crate::youtube::{apply_sponsorblock_mv_shift, fetch_sponsorblock_segments, needs_mv_alignment, Unison};
use dyn_core::{Event, EventSink, LyricLine, LyricsUpdate, NowPlaying};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::SystemTime;

/// Disk-cache key: the track identity plus its rounded duration, so a radio
/// edit and an extended mix with the same tags don't share lyrics. A YouTube
/// video id is appended when known (lyrics may be aligned to that video).
pub(crate) fn cache_key(track_key: &str, duration: f64, video_id: Option<&str>) -> String {
    let secs = if duration.is_finite() { duration.round() as i64 } else { 0 };
    match video_id {
        Some(v) => format!("{track_key}\u{1f}{secs}\u{1f}{v}"),
        None => format!("{track_key}\u{1f}{secs}"),
    }
}

/// Resolves synced lyrics for the playing track on a background thread.
///
/// Each [`request`](Self::request) supersedes any pending one: if the track
/// changes while a lookup is in flight, that result is cached but not emitted.
/// Results arrive as [`Event::Lyrics`] through the [`EventSink`]. `source` is
/// `"unison"`, `"lrclib"`, `"netease"`, `"cache"`, or `"none"` (nothing found;
/// `lines` empty).
///
/// Dropping the service stops the worker after its current lookup.
pub struct LyricsService {
    tx: Sender<Job>,
    generation: Arc<AtomicU64>,
}

struct Job {
    generation: u64,
    key: String,
    title: String,
    artist: String,
    album: String,
    duration: f64,
    video_id: Option<String>,
    /// A video in a browser (YouTube), id known or not.
    video: bool,
}

impl Job {
    fn cache_key(&self) -> String {
        if self.video && self.video_id.is_none() {
            // The text-search fallback matches more loosely than an audio
            // player's lookup: its answers (and misses) are kept apart.
            return cache_key(&format!("{}\u{1f}video", self.key), self.duration, None);
        }
        cache_key(&self.key, self.duration, self.video_id.as_deref())
    }
}

impl LyricsService {
    /// Start the worker. `cache_dir` is created on first write.
    pub fn new(cache_dir: PathBuf, sink: EventSink) -> Self {
        Self::with_parts(
            cache_dir,
            sink,
            Arc::new(UreqHttp::new()),
            Arc::new(std::thread::sleep),
            Arc::new(SystemTime::now),
        )
    }

    pub(crate) fn with_parts(
        cache_dir: PathBuf,
        sink: EventSink,
        http: Arc<dyn Http>,
        sleep: Sleep,
        clock: Clock,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let net = Net { http, sleep };
        let worker = Worker {
            cache: DiskCache::new(cache_dir, clock),
            providers: vec![
                Box::new(Unison::new(net.clone())),
                Box::new(Lrclib::new(net.clone())),
                Box::new(Netease::new(net.clone())),
            ],
            net,
            sink,
            generation: generation.clone(),
            memo: None,
        };
        std::thread::Builder::new()
            .name("dyn-lyrics".into())
            .spawn(move || worker.run(rx))
            .expect("spawn lyrics worker");
        LyricsService { tx, generation }
    }

    /// Ask for lyrics of `np`. Cheap; safe to call on every now-playing update
    /// (repeat requests for the same track are answered from memory).
    pub fn request(&self, np: &NowPlaying) {
        self.request_with_video_id(np, None);
    }

    /// Like [`request`](Self::request), for an item whose YouTube video id is
    /// known (YouTube / YouTube Music). Enables lyrics timed for that exact video
    /// and music-video intro alignment; an invalid id is ignored.
    pub fn request_with_video_id(&self, np: &NowPlaying, video_id: Option<&str>) {
        self.send(np, video_id, false);
    }

    /// Ask for lyrics of a video playing in a browser (a YouTube tab), with
    /// its video id when the tab exposes it. Without one this is the text
    /// search fallback: LRCLIB / NetEase searched with the cleaned video
    /// title (uploader channel dropped, both readings of "A - B" scored,
    /// music-video length tolerated); Unison and SponsorBlock need the id.
    pub fn request_video(&self, np: &NowPlaying, video_id: Option<&str>) {
        self.send(np, video_id, true);
    }

    fn send(&self, np: &NowPlaying, video_id: Option<&str>, video: bool) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let video_id =
            video_id.map(str::trim).filter(|v| crate::youtube::is_valid_video_id(v)).map(str::to_string);
        let _ = self.tx.send(Job {
            generation,
            key: np.track_key(),
            title: np.title.clone(),
            artist: np.artist.clone(),
            album: np.album.clone(),
            duration: np.duration,
            video: video || video_id.is_some(),
            video_id,
        });
    }
}

struct Worker {
    cache: DiskCache,
    providers: Vec<Box<dyn Provider>>,
    net: Net,
    sink: EventSink,
    generation: Arc<AtomicU64>,
    /// Last definitive result, re-emitted for repeat requests of the same track.
    memo: Option<(String, Arc<Vec<LyricLine>>, &'static str)>,
}

struct Resolved {
    lines: Vec<LyricLine>,
    source: &'static str,
    /// False when the answer is a fallback after a network failure.
    definitive: bool,
}

impl Worker {
    fn run(mut self, rx: Receiver<Job>) {
        while let Ok(mut job) = rx.recv() {
            // Only the newest pending request matters.
            while let Ok(newer) = rx.try_recv() {
                job = newer;
            }
            if job.generation != self.generation.load(Ordering::SeqCst) {
                continue;
            }
            let memo_key = job.cache_key();
            if let Some((key, lines, source)) = &self.memo {
                if *key == memo_key {
                    self.emit(&job.key, lines.clone(), source);
                    continue;
                }
            }
            let r = self.resolve(&job);
            if job.generation != self.generation.load(Ordering::SeqCst) {
                continue; // track changed while fetching: stale
            }
            let lines = Arc::new(r.lines);
            if r.definitive {
                self.memo = Some((memo_key, lines.clone(), r.source));
            }
            self.emit(&job.key, lines, r.source);
        }
    }

    fn emit(&self, key: &str, lines: Arc<Vec<LyricLine>>, source: &'static str) {
        (self.sink)(Event::Lyrics(LyricsUpdate { track_key: key.to_string(), lines, source }));
    }

    fn resolve(&self, job: &Job) -> Resolved {
        if job.title.trim().is_empty() {
            return Resolved { lines: Vec::new(), source: "none", definitive: true };
        }
        let disk_key = job.cache_key();
        let cached = self.cache.get(&disk_key);
        if let Some(hit) = &cached {
            if hit.fresh {
                return Resolved { lines: hit.lines.clone(), source: "cache", definitive: true };
            }
        }

        let q = if job.video {
            Query::for_video(&job.title, &job.artist, &job.album, job.duration)
        } else {
            Query::new(&job.title, &job.artist, &job.album, job.duration)
        }
        .with_video_id(job.video_id.as_deref());
        let mut failed = false;
        for p in &self.providers {
            match p.fetch(&q) {
                Ok(Some(found)) => {
                    let (lines, settled) = self.align(&q, found);
                    // If the alignment lookup failed, don't cache: retry next time.
                    if settled {
                        let _ = self.cache.put(&disk_key, p.name(), &lines);
                    }
                    return Resolved { lines, source: p.name(), definitive: settled };
                }
                Ok(None) => {}
                Err(_) => failed = true,
            }
        }
        if failed {
            // Network trouble: prefer stale cache; never write a negative entry.
            return match cached {
                Some(hit) => Resolved { lines: hit.lines, source: "cache", definitive: false },
                None => Resolved { lines: Vec::new(), source: "none", definitive: false },
            };
        }
        let _ = self.cache.put(&disk_key, "none", &[]);
        Resolved { lines: Vec::new(), source: "none", definitive: true }
    }

    /// Speed-edit retiming, then (with a video id) SponsorBlock music-video
    /// alignment. The flag is `false` when SponsorBlock was unreachable.
    fn align(&self, q: &Query, found: Found) -> (Vec<LyricLine>, bool) {
        let video_timed = found.video_timed;
        let mut matched = found.duration;
        let mut lines = adjust_for_speed_edit(q, found);
        let (Some(vid), Some(duration), false) = (q.video_id.as_deref(), q.duration, video_timed) else {
            return (lines, true);
        };
        if q.speed_edit.is_some() {
            matched = Some(duration); // already stretched to the played length
        }
        if !needs_mv_alignment(&lines, matched, duration) {
            return (lines, true);
        }
        match fetch_sponsorblock_segments(&self.net, vid, duration) {
            Ok(segs) => {
                apply_sponsorblock_mv_shift(&mut lines, &segs, duration, matched);
                (lines, true)
            }
            Err(_) => (lines, false),
        }
    }
}

/// For slowed / sped-up edits, stretch timestamps from the original recording's
/// duration to the playing track's duration (only when the ratio fits the
/// edit's direction, so lyrics already timed for the edit stay as they are).
fn adjust_for_speed_edit(q: &Query, found: Found) -> Vec<LyricLine> {
    let mut lines = found.lines;
    if let (Some(edit), Some(played), Some(original)) = (q.speed_edit, q.duration, found.duration) {
        if let Some(ratio) = edit.ratio(played, original) {
            rescale(&mut lines, ratio);
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::fake::{ok, status, FakeHttp};
    use crate::http::Response;
    use crate::http::TransportError;
    use std::sync::Mutex;
    use std::time::Duration;

    const T: Duration = Duration::from_secs(5);

    #[test]
    fn cache_key_includes_rounded_duration() {
        assert_eq!(cache_key("k", 215.4, None), cache_key("k", 215.0, None));
        assert_ne!(cache_key("k", 215.0, None), cache_key("k", 230.0, None));
        // Unchanged without a video id; distinct per video otherwise.
        assert_eq!(cache_key("k", 215.0, None), "k\u{1f}215");
        assert_ne!(cache_key("k", 215.0, Some("aaaaaaaaaaa")), cache_key("k", 215.0, Some("bbbbbbbbbbb")));
        assert_ne!(cache_key("k", 215.0, Some("aaaaaaaaaaa")), cache_key("k", 215.0, None));
    }

    fn np(title: &str, artist: &str, duration: f64) -> NowPlaying {
        NowPlaying {
            title: title.into(),
            artist: artist.into(),
            album: String::new(),
            duration,
            elapsed: 0.0,
            timestamp: SystemTime::now(),
            playback_rate: 1.0,
            is_playing: true,
            bundle_id: "test".into(),
            artwork: None,
            artwork_id: None,
            shuffle: None,
            repeat: None,
        }
    }

    fn service(
        dir: &std::path::Path,
        http: Arc<FakeHttp>,
        clock: Clock,
    ) -> (LyricsService, Receiver<LyricsUpdate>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let sink: EventSink = Arc::new(move |e| {
            if let Event::Lyrics(u) = e {
                let _ = tx.lock().unwrap().send(u);
            }
        });
        let svc = LyricsService::with_parts(dir.to_path_buf(), sink, http, Arc::new(|_| {}), clock);
        (svc, rx)
    }

    fn now_clock() -> Clock {
        Arc::new(SystemTime::now)
    }

    fn lrclib_song(title: &str, duration: f64, lrc: &str) -> String {
        format!(
            r#"{{"trackName":"{title}","artistName":"A","duration":{duration},"instrumental":false,"syncedLyrics":{}}}"#,
            serde_json::to_string(lrc).unwrap()
        )
    }

    fn lrclib_only(lrc: &'static str) -> FakeHttp {
        FakeHttp::new(move |url, _| {
            if url.ends_with("/get") {
                ok(&lrclib_song("Song", 200.0, lrc))
            } else {
                status(404)
            }
        })
    }

    #[test]
    fn found_then_memo_then_disk_cache() {
        let dir = tempfile::tempdir().unwrap();
        let http = Arc::new(lrclib_only("[00:01.00]a\n[00:02.00]b"));
        let (svc, rx) = service(dir.path(), http.clone(), now_clock());
        let p = np("Song", "A", 200.0);
        svc.request(&p);
        let u = rx.recv_timeout(T).unwrap();
        assert_eq!(u.track_key, p.track_key());
        assert_eq!(u.source, "lrclib");
        assert_eq!(u.lines.len(), 2);

        let calls = http.calls.lock().unwrap().len();
        svc.request(&p);
        let u2 = rx.recv_timeout(T).unwrap();
        assert!(Arc::ptr_eq(&u.lines, &u2.lines), "served from memory");
        assert_eq!(http.calls.lock().unwrap().len(), calls);
        drop(svc);

        let (svc, rx) = service(dir.path(), Arc::new(FakeHttp::new(|_, _| panic!("no network"))), now_clock());
        svc.request(&p);
        let u = rx.recv_timeout(T).unwrap();
        assert_eq!(u.source, "cache");
        assert_eq!(u.lines.len(), 2);
    }

    #[test]
    fn memo_respects_duration() {
        let dir = tempfile::tempdir().unwrap();
        let http = Arc::new(lrclib_only("[00:01.00]a
[00:02.00]b"));
        let (svc, rx) = service(dir.path(), http.clone(), now_clock());
        svc.request(&np("Song", "A", 200.0));
        rx.recv_timeout(T).unwrap();
        let calls = http.calls.lock().unwrap().len();
        // Same tags, different edit: must not be answered from memory.
        svc.request(&np("Song", "A", 240.0));
        rx.recv_timeout(T).unwrap();
        assert!(http.calls.lock().unwrap().len() > calls, "looked up again");
    }

    #[test]
    fn netease_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let http = Arc::new(FakeHttp::new(|url, _| {
            if url.contains("lrclib") {
                if url.ends_with("/get") { status(404) } else { ok("[]") }
            } else if url.contains("search") {
                ok(r#"{"result":{"songs":[{"id":7,"name":"Song","artists":[{"name":"A"}],"duration":200000}]}}"#)
            } else {
                ok(r#"{"lrc":{"lyric":"[00:03.00]x"},"tlyric":{"lyric":"[00:03.00]y"}}"#)
            }
        }));
        let (svc, rx) = service(dir.path(), http, now_clock());
        svc.request(&np("Song", "A", 200.0));
        let u = rx.recv_timeout(T).unwrap();
        assert_eq!(u.source, "netease");
        assert_eq!(u.lines[0].translation.as_deref(), Some("y"));
    }

    #[test]
    fn not_found_is_empty_and_negative_cached() {
        let dir = tempfile::tempdir().unwrap();
        let http = Arc::new(FakeHttp::new(|url, _| {
            if url.ends_with("/get") {
                status(404)
            } else if url.contains("lrclib") {
                ok("[]")
            } else {
                ok(r#"{"result":{"songs":[]}}"#)
            }
        }));
        let (svc, rx) = service(dir.path(), http, now_clock());
        let p = np("Song", "A", 200.0);
        svc.request(&p);
        let u = rx.recv_timeout(T).unwrap();
        assert!(u.lines.is_empty());
        assert_eq!(u.source, "none");
        drop(svc);

        let (svc, rx) = service(dir.path(), Arc::new(FakeHttp::new(|_, _| panic!("no network"))), now_clock());
        svc.request(&p);
        let u = rx.recv_timeout(T).unwrap();
        assert!(u.lines.is_empty());
        assert_eq!(u.source, "cache");
    }

    #[test]
    fn stale_cache_served_when_network_fails() {
        let dir = tempfile::tempdir().unwrap();
        let p = np("Song", "A", 200.0);
        let past: Clock = Arc::new(|| SystemTime::now() - Duration::from_secs(30 * 24 * 3600));
        DiskCache::new(dir.path().to_path_buf(), past)
            .put(&cache_key(&p.track_key(), p.duration, None), "lrclib", &[LyricLine { start: 1.0, text: "old".into(), ..Default::default() }])
            .unwrap();

        let http = Arc::new(FakeHttp::new(|_, _| Err(TransportError("offline".into()))));
        let (svc, rx) = service(dir.path(), http.clone(), now_clock());
        svc.request(&p);
        let u = rx.recv_timeout(T).unwrap();
        assert_eq!(u.source, "cache");
        assert_eq!(u.lines[0].text, "old");
        assert!(!http.calls.lock().unwrap().is_empty(), "stale entry triggered a refetch");
    }

    #[test]
    fn network_failure_without_cache_is_not_memoized() {
        let dir = tempfile::tempdir().unwrap();
        let http = Arc::new(FakeHttp::new(|_, _| Err(TransportError("offline".into()))));
        let (svc, rx) = service(dir.path(), http.clone(), now_clock());
        let p = np("Song", "A", 200.0);
        svc.request(&p);
        assert!(rx.recv_timeout(T).unwrap().lines.is_empty());
        let n = http.calls.lock().unwrap().len();
        svc.request(&p);
        rx.recv_timeout(T).unwrap();
        assert!(http.calls.lock().unwrap().len() > n, "retried");
        assert!(std::fs::read_dir(dir.path()).map(|d| d.count()).unwrap_or(0) == 0, "no negative entry");
    }

    #[test]
    fn newer_request_supersedes_in_flight_one() {
        let dir = tempfile::tempdir().unwrap();
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let started_tx = Mutex::new(started_tx);
        let release_rx = Mutex::new(release_rx);
        let http = Arc::new(FakeHttp::new(move |url, q| {
            let title = q.iter().find(|(k, _)| *k == "track_name").map(|(_, v)| *v).unwrap_or("");
            if title == "First" {
                let _ = started_tx.lock().unwrap().send(());
                let _ = release_rx.lock().unwrap().recv_timeout(T);
            }
            if url.ends_with("/get") {
                ok(&lrclib_song(title, 200.0, "[00:01.00]x"))
            } else {
                Ok(Response { status: 404, body: String::new(), retry_after: None })
            }
        }));
        let (svc, rx) = service(dir.path(), http, now_clock());
        let a = np("First", "A", 200.0);
        let b = np("Second", "A", 200.0);
        svc.request(&a);
        started_rx.recv_timeout(T).unwrap();
        svc.request(&b);
        release_tx.send(()).unwrap();
        let u = rx.recv_timeout(T).unwrap();
        assert_eq!(u.track_key, b.track_key());
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err(), "stale result dropped");
        // The superseded result was still cached.
        let c = DiskCache::new(dir.path().to_path_buf(), now_clock());
        assert!(c.get(&cache_key(&a.track_key(), a.duration, None)).is_some());
    }

    #[test]
    fn speed_edit_rescaled() {
        let dir = tempfile::tempdir().unwrap();
        let http = Arc::new(FakeHttp::new(|url, _| {
            assert!(url.ends_with("/search"));
            ok(&format!("[{}]", lrclib_song("Song", 200.0, "[00:10.00]a\n[00:20.00]b")))
        }));
        let (svc, rx) = service(dir.path(), http, now_clock());
        svc.request(&np("Song (Slowed + Reverb)", "A", 250.0));
        let u = rx.recv_timeout(T).unwrap();
        let starts: Vec<f64> = u.lines.iter().map(|l| l.start).collect();
        assert_eq!(starts, [12.5, 25.0]);
    }

    #[test]
    fn empty_title_is_empty_result() {
        let dir = tempfile::tempdir().unwrap();
        let (svc, rx) = service(dir.path(), Arc::new(FakeHttp::new(|_, _| panic!("no network"))), now_clock());
        svc.request(&np("", "", 0.0));
        let u = rx.recv_timeout(T).unwrap();
        assert!(u.lines.is_empty());
    }

    #[test]
    fn speed_edit_ratio_guard() {
        let q = Query::new("Song sped up", "A", "", 100.0);
        let lines = vec![LyricLine { start: 10.0, text: "a".into(), ..Default::default() }];
        let f = |d| Found { lines: lines.clone(), duration: Some(d), video_timed: false };
        assert_eq!(adjust_for_speed_edit(&q, f(500.0))[0].start, 10.0, "ratio out of range");
        assert_eq!(adjust_for_speed_edit(&q, f(101.0))[0].start, 10.0, "diff too small");
        assert_eq!(adjust_for_speed_edit(&q, f(125.0))[0].start, 8.0);
        assert_eq!(adjust_for_speed_edit(&q, f(80.0))[0].start, 10.0, "sped up can't be longer");
    }

    const VID: &str = "dQw4w9WgXcQ";

    /// LRCLIB knows the studio recording (256.8 s); the video is 274 s with an
    /// 11.79 s non-music intro and an outro.
    fn mv_http(sponsorblock: fn() -> Result<Response, TransportError>) -> FakeHttp {
        FakeHttp::new(move |url, _| {
            if url.contains("unison") {
                status(404)
            } else if url.contains("sponsor.ajay.app") {
                sponsorblock()
            } else if url.ends_with("/get") {
                ok(&lrclib_song("Song", 256.8, "[00:13.49]first\n[04:14.00]last"))
            } else {
                status(404)
            }
        })
    }

    fn sb_ok() -> Result<Response, TransportError> {
        ok(&format!(
            r#"[{{"videoID":"{VID}","segments":[
                {{"segment":[0,11.79],"actionType":"skip","videoDuration":274.1}},
                {{"segment":[268.557,274.1],"actionType":"skip","videoDuration":274.1}}]}}]"#
        ))
    }

    fn starts(u: &LyricsUpdate) -> Vec<f64> {
        u.lines.iter().map(|l| (l.start * 100.0).round() / 100.0).collect()
    }

    #[test]
    fn video_id_aligns_studio_lyrics_to_the_mv() {
        let dir = tempfile::tempdir().unwrap();
        let http = Arc::new(mv_http(sb_ok));
        let (svc, rx) = service(dir.path(), http.clone(), now_clock());
        let p = np("Song (Official Video)", "A", 274.0);
        svc.request_with_video_id(&p, Some(VID));
        let u = rx.recv_timeout(T).unwrap();
        assert_eq!(u.source, "lrclib");
        assert_eq!(starts(&u), [25.28, 265.79]);
        let calls = http.calls.lock().unwrap().clone();
        assert!(calls[0].contains("unison"), "video-id lookup first: {calls:?}");
        // Cached under the video-specific key, already aligned.
        let c = DiskCache::new(dir.path().to_path_buf(), now_clock());
        let hit = c.get(&cache_key(&p.track_key(), p.duration, Some(VID))).unwrap();
        assert!((hit.lines[0].start - 25.28).abs() < 0.01);
        assert!(c.get(&cache_key(&p.track_key(), p.duration, None)).is_none());
    }

    #[test]
    fn no_video_id_no_youtube_lookups() {
        let dir = tempfile::tempdir().unwrap();
        let http = Arc::new(mv_http(|| panic!("no SponsorBlock without a video id")));
        let (svc, rx) = service(dir.path(), http.clone(), now_clock());
        svc.request_with_video_id(&np("Song", "A", 274.0), Some("not a video id"));
        let u = rx.recv_timeout(T).unwrap();
        assert_eq!(starts(&u), [13.49, 254.0]);
        assert!(http.calls.lock().unwrap().iter().all(|c| !c.contains("unison")));
    }

    #[test]
    fn browser_video_without_id_searches_by_text() {
        // Third-party upload, 40 s longer than the studio cut LRCLIB knows.
        let dir = tempfile::tempdir().unwrap();
        let http = Arc::new(FakeHttp::new(|url, q| {
            assert!(!url.contains("unison") && !url.contains("sponsor"), "no id: {url}");
            if url.ends_with("/search") && q.contains(&("track_name", "Mặt Mộc")) {
                assert!(q.contains(&("artist_name", "Phương Ly")), "{q:?}");
                return ok(&format!(
                    "[{}]",
                    lrclib_song("Mặt Mộc", 200.0, "[00:01.00]a\n[00:02.00]b").replace(r#""A""#, r#""Phương Ly""#)
                ));
            }
            ok("[]")
        }));
        let (svc, rx) = service(dir.path(), http.clone(), now_clock());
        let p = np("Phương Ly - Mặt Mộc | Official MV", "Kiều Entertainment", 240.0);
        svc.request_video(&p, None);
        let u = rx.recv_timeout(T).unwrap();
        assert_eq!(u.source, "lrclib");
        assert_eq!(u.lines.len(), 2);
        // Kept apart from an audio player's (stricter) answer for the same tags.
        let c = DiskCache::new(dir.path().to_path_buf(), now_clock());
        assert!(c.get(&cache_key(&p.track_key(), p.duration, None)).is_none());

        // The same session through the plain request: the channel is the artist
        // and 40 s is too far, so nothing is found.
        let dir = tempfile::tempdir().unwrap();
        let (svc, rx) = service(dir.path(), http, now_clock());
        svc.request(&p);
        assert!(rx.recv_timeout(T).unwrap().lines.is_empty());
    }

    #[test]
    fn sponsorblock_down_serves_unaligned_without_caching() {
        let dir = tempfile::tempdir().unwrap();
        let http = Arc::new(mv_http(|| Err(TransportError("offline".into()))));
        let (svc, rx) = service(dir.path(), http.clone(), now_clock());
        let p = np("Song", "A", 274.0);
        svc.request_with_video_id(&p, Some(VID));
        let u = rx.recv_timeout(T).unwrap();
        assert_eq!(starts(&u), [13.49, 254.0]);
        assert!(std::fs::read_dir(dir.path()).map(|d| d.count()).unwrap_or(0) == 0, "not cached");
        // Not memoized either: the next request tries again.
        let n = http.calls.lock().unwrap().len();
        svc.request_with_video_id(&p, Some(VID));
        rx.recv_timeout(T).unwrap();
        assert!(http.calls.lock().unwrap().len() > n);
    }

    #[test]
    fn unison_exact_video_skips_alignment() {
        let dir = tempfile::tempdir().unwrap();
        let http = Arc::new(FakeHttp::new(|url, _| {
            assert!(url.contains("unison"), "nothing else needed: {url}");
            ok(&format!(
                r#"{{"data":{{"videoId":"{VID}","format":"lrc","lyrics":"[00:25.00]<00:25.00>timed <00:25.50>for <00:26.00>video"}}}}"#
            ))
        }));
        let (svc, rx) = service(dir.path(), http, now_clock());
        svc.request_with_video_id(&np("Song", "A", 274.0), Some(VID));
        let u = rx.recv_timeout(T).unwrap();
        assert_eq!(u.source, "unison");
        assert_eq!(u.lines[0].text, "timed for video");
        assert_eq!(u.lines[0].words.len(), 3);
    }
}
