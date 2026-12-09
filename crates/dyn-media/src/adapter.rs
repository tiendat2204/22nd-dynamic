//! Parsing of the mediaremote-adapter `stream --micros` JSON lines.
//!
//! Each line is `{"type":"data","diff":bool,"payload":{...}}`. A non-diff
//! payload replaces the whole state (an empty payload = nothing playing); a
//! diff payload is merged key by key, where `null` removes a key.

use base64::Engine as _;
use dyn_core::{NowPlaying, RepeatMode};
use serde_json::{Map, Value};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Accumulated adapter state plus a decoded-artwork cache.
#[derive(Default)]
pub struct AdapterState {
    fields: Map<String, Value>,
    /// (base64 source string, decoded bytes, id) of the current artwork.
    artwork: Option<(String, Arc<Vec<u8>>, String)>,
}

#[derive(Debug, PartialEq)]
pub enum LineError {
    Json,
    NotData,
}

impl AdapterState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies one stdout line. Returns the resulting now-playing snapshot.
    pub fn apply_line(&mut self, line: &str) -> Result<Option<NowPlaying>, LineError> {
        let v: Value = serde_json::from_str(line.trim()).map_err(|_| LineError::Json)?;
        let obj = v.as_object().ok_or(LineError::Json)?;
        if obj.get("type").and_then(Value::as_str) != Some("data") {
            return Err(LineError::NotData);
        }
        let diff = obj.get("diff").and_then(Value::as_bool).unwrap_or(false);
        let payload = match obj.get("payload") {
            Some(Value::Object(p)) => p.clone(),
            _ => Map::new(),
        };
        if !diff {
            self.fields.clear();
        }
        for (k, v) in payload {
            if v.is_null() {
                self.fields.remove(&k);
            } else {
                self.fields.insert(k, v);
            }
        }
        Ok(self.snapshot())
    }

    /// Current state as a `NowPlaying` (None when no player reports a title).
    pub fn snapshot(&mut self) -> Option<NowPlaying> {
        self.refresh_artwork();
        snapshot_from(&self.fields, self.artwork.as_ref().map(|(_, b, id)| (b, id)))
    }

    fn refresh_artwork(&mut self) {
        match self.fields.get("artworkData").and_then(Value::as_str) {
            None => self.artwork = None,
            Some(b64) => {
                if self.artwork.as_ref().is_some_and(|(s, _, _)| s == b64) {
                    return;
                }
                self.artwork = decode_artwork(b64).map(|bytes| {
                    let id = artwork_id(&bytes);
                    (b64.to_owned(), Arc::new(bytes), id)
                });
            }
        }
    }
}

pub fn decode_artwork(b64: &str) -> Option<Vec<u8>> {
    let cleaned: String = b64.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(cleaned.as_bytes())
        .ok()?;
    (!bytes.is_empty()).then_some(bytes)
}

/// Stable content hash (FNV-1a 64) used as `artwork_id`.
pub fn artwork_id(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}-{}", bytes.len())
}

fn str_field(m: &Map<String, Value>, k: &str) -> String {
    m.get(k).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn micros(m: &Map<String, Value>, k_micros: &str, k_secs: &str) -> Option<f64> {
    if let Some(v) = m.get(k_micros).and_then(Value::as_f64) {
        return Some(v / 1_000_000.0);
    }
    m.get(k_secs).and_then(Value::as_f64)
}

/// MediaRemote shuffle mode (1 off, 2 albums, 3 tracks) as on / off;
/// `None` when the app doesn't report one.
fn shuffle_from(m: &Map<String, Value>) -> Option<bool> {
    match m.get("shuffleMode").and_then(Value::as_i64)? {
        1 => Some(false),
        2 | 3 => Some(true),
        _ => None,
    }
}

/// MediaRemote repeat mode (1 off, 2 track, 3 playlist).
fn repeat_from(m: &Map<String, Value>) -> Option<RepeatMode> {
    match m.get("repeatMode").and_then(Value::as_i64)? {
        1 => Some(RepeatMode::Off),
        2 => Some(RepeatMode::One),
        3 => Some(RepeatMode::All),
        _ => None,
    }
}

/// The adapter's `repeat <mode>` argument for `m`.
pub(crate) fn repeat_code(m: RepeatMode) -> u8 {
    match m {
        RepeatMode::Off => 1,
        RepeatMode::One => 2,
        RepeatMode::All => 3,
    }
}

fn snapshot_from(
    m: &Map<String, Value>,
    artwork: Option<(&Arc<Vec<u8>>, &String)>,
) -> Option<NowPlaying> {
    let title = str_field(m, "title");
    if title.is_empty() {
        return None;
    }
    let is_playing = m.get("playing").and_then(Value::as_bool).unwrap_or(false);
    let playback_rate = if is_playing {
        m.get("playbackRate")
            .and_then(Value::as_f64)
            .filter(|r| *r > 0.0)
            .unwrap_or(1.0)
    } else {
        0.0
    };
    let timestamp = m
        .get("timestampEpochMicros")
        .and_then(Value::as_f64)
        .filter(|t| *t > 0.0)
        .map(|t| UNIX_EPOCH + Duration::from_micros(t as u64))
        .unwrap_or_else(SystemTime::now);
    // Prefer the owning app (e.g. Safari) over a helper process (WebKit.GPU).
    let bundle_id = {
        let parent = str_field(m, "parentApplicationBundleIdentifier");
        if parent.is_empty() {
            str_field(m, "bundleIdentifier")
        } else {
            parent
        }
    };
    Some(NowPlaying {
        title,
        artist: str_field(m, "artist"),
        album: str_field(m, "album"),
        duration: micros(m, "durationMicros", "duration").unwrap_or(0.0).max(0.0),
        elapsed: micros(m, "elapsedTimeMicros", "elapsedTime").unwrap_or(0.0).max(0.0),
        timestamp,
        playback_rate,
        is_playing,
        bundle_id,
        artwork: artwork.map(|(b, _)| Arc::clone(b)),
        artwork_id: artwork.map(|(_, id)| id.clone()),
        shuffle: shuffle_from(m),
        repeat: repeat_from(m),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r#"{"type":"data","diff":false,"payload":{"artist":"Ronboogz","timestampEpochMicros":1796721551006609,"title":"Hai đứa nhóc","bundleIdentifier":"io.github.x","playing":true,"elapsedTimeMicros":171931000,"album":"A","durationMicros":216000000,"artworkData":"aGVsbG8=","artworkMimeType":"image/jpeg"}}"#;

    #[test]
    fn parses_full_payload() {
        let mut s = AdapterState::new();
        let np = s.apply_line(FULL).unwrap().unwrap();
        assert_eq!(np.title, "Hai đứa nhóc");
        assert_eq!(np.artist, "Ronboogz");
        assert_eq!(np.album, "A");
        assert_eq!(np.bundle_id, "io.github.x");
        assert!((np.duration - 216.0).abs() < 1e-9);
        assert!((np.elapsed - 171.931).abs() < 1e-9);
        assert!(np.is_playing);
        assert_eq!(np.playback_rate, 1.0);
        assert_eq!(np.artwork.as_deref().map(|v| v.as_slice()), Some(&b"hello"[..]));
        assert_eq!(np.artwork_id, Some(artwork_id(b"hello")));
        let ts = np.timestamp.duration_since(UNIX_EPOCH).unwrap().as_micros();
        assert_eq!(ts, 1796721551006609);
    }

    #[test]
    fn merges_diff_and_null_removes() {
        let mut s = AdapterState::new();
        s.apply_line(FULL).unwrap();
        let np = s
            .apply_line(r#"{"type":"data","diff":true,"payload":{"playing":false,"artworkData":null}}"#)
            .unwrap()
            .unwrap();
        assert_eq!(np.title, "Hai đứa nhóc");
        assert!(!np.is_playing);
        assert_eq!(np.playback_rate, 0.0);
        assert!(np.artwork.is_none());
        assert!(np.artwork_id.is_none());
    }

    #[test]
    fn empty_non_diff_payload_is_none() {
        let mut s = AdapterState::new();
        s.apply_line(FULL).unwrap();
        let r = s.apply_line(r#"{"type":"data","diff":false,"payload":{}}"#).unwrap();
        assert!(r.is_none());
    }

    #[test]
    fn prefers_parent_bundle_and_seconds_keys() {
        let mut s = AdapterState::new();
        let np = s
            .apply_line(r#"{"type":"data","diff":false,"payload":{"title":"t","bundleIdentifier":"com.apple.WebKit.GPU","parentApplicationBundleIdentifier":"com.apple.Safari","playing":true,"playbackRate":2.0,"duration":30.5,"elapsedTime":1.5}}"#)
            .unwrap()
            .unwrap();
        assert_eq!(np.bundle_id, "com.apple.Safari");
        assert_eq!(np.playback_rate, 2.0);
        assert_eq!(np.duration, 30.5);
        assert_eq!(np.elapsed, 1.5);
    }

    #[test]
    fn shuffle_and_repeat_modes() {
        let mut s = AdapterState::new();
        let np = s.apply_line(FULL).unwrap().unwrap();
        assert_eq!((np.shuffle, np.repeat), (None, None), "absent = unsupported");
        let np = s
            .apply_line(r#"{"type":"data","diff":true,"payload":{"shuffleMode":3,"repeatMode":2}}"#)
            .unwrap()
            .unwrap();
        assert_eq!((np.shuffle, np.repeat), (Some(true), Some(RepeatMode::One)));
        let np = s
            .apply_line(r#"{"type":"data","diff":true,"payload":{"shuffleMode":1,"repeatMode":3}}"#)
            .unwrap()
            .unwrap();
        assert_eq!((np.shuffle, np.repeat), (Some(false), Some(RepeatMode::All)));
        let np = s
            .apply_line(r#"{"type":"data","diff":true,"payload":{"shuffleMode":0,"repeatMode":1}}"#)
            .unwrap()
            .unwrap();
        assert_eq!((np.shuffle, np.repeat), (None, Some(RepeatMode::Off)));
        for m in [RepeatMode::Off, RepeatMode::One, RepeatMode::All] {
            let line = format!(r#"{{"type":"data","diff":true,"payload":{{"repeatMode":{}}}}}"#, repeat_code(m));
            assert_eq!(s.apply_line(&line).unwrap().unwrap().repeat, Some(m));
        }
    }

    #[test]
    fn rejects_garbage_and_non_data() {
        let mut s = AdapterState::new();
        assert_eq!(s.apply_line("not json").unwrap_err(), LineError::Json);
        assert_eq!(s.apply_line(r#"{"type":"error"}"#).unwrap_err(), LineError::NotData);
    }

    #[test]
    fn bad_base64_yields_no_artwork() {
        assert!(decode_artwork("!!!").is_none());
        assert_eq!(decode_artwork("aGVs\nbG8=").unwrap(), b"hello");
    }
}
