//! AppleScript fallback for Spotify and Music (used when the MediaRemote
//! adapter is unavailable). Polls via `/usr/bin/osascript` only while one of
//! the two apps is running.

use dyn_core::{MediaCommand, NowPlaying, RepeatMode};
use std::process::{Command, Stdio};
use std::time::SystemTime;

pub const SPOTIFY: &str = "com.spotify.client";
pub const MUSIC: &str = "com.apple.Music";

/// (process name for pgrep, bundle id, AppleScript application name)
pub const PLAYERS: &[(&str, &str, &str)] = &[("Spotify", SPOTIFY, "Spotify"), ("Music", MUSIC, "Music")];

const SEP: char = '\u{1f}';

fn query_script(app: &str) -> String {
    // Spotify reports duration in ms; Music in seconds. Normalised in `parse_reply`.
    let extra = if app == "Spotify" { "artwork url of t" } else { "\"\"" };
    // Shuffle / repeat, read in their own `try` so an old player without them
    // still reports the track.
    let (shuffle, repeat) = if app == "Spotify" { ("shuffling", "repeating") } else { ("shuffle enabled", "song repeat") };
    format!(
        r#"try
tell application "{app}"
  if player state is stopped then return "stopped"
  set t to current track
  set s to ASCII character 31
  set sh to ""
  set rp to ""
  try
    set sh to ({shuffle} as string)
    set rp to ({repeat} as string)
  end try
  return (name of t) & s & (artist of t) & s & (album of t) & s & ((duration of t) as string) & s & ((player position) as string) & s & ((player state) as string) & s & {extra} & s & sh & s & rp
end tell
on error
  return "stopped"
end try"#
    )
}

fn parse_num(s: &str) -> f64 {
    // AppleScript formats reals with the user's locale decimal separator.
    s.trim().replace(',', ".").parse().unwrap_or(0.0)
}

/// Parsed AppleScript reply: the snapshot plus Spotify's artwork URL, if any.
#[derive(Debug, PartialEq)]
pub struct Reply {
    pub np: NowPlaying,
    pub artwork_url: Option<String>,
}

/// Parses the `query_script` output. `None` = stopped / no track.
pub fn parse_reply(bundle_id: &str, out: &str) -> Option<Reply> {
    let out = out.trim_end_matches(['\n', '\r']);
    if out.is_empty() || out == "stopped" {
        return None;
    }
    let f: Vec<&str> = out.split(SEP).collect();
    if f.len() < 6 || f[0].is_empty() {
        return None;
    }
    let mut duration = parse_num(f[3]);
    if bundle_id == SPOTIFY {
        duration /= 1000.0;
    }
    let is_playing = f[5].trim() == "playing";
    let artwork_url = f.get(6).map(|s| s.trim()).filter(|s| s.starts_with("http")).map(str::to_owned);
    let shuffle = f.get(7).and_then(|s| parse_bool(s));
    let repeat = f.get(8).and_then(|s| parse_repeat(s));
    Some(Reply {
        np: NowPlaying {
            title: f[0].to_owned(),
            artist: f[1].to_owned(),
            album: f[2].to_owned(),
            duration,
            elapsed: parse_num(f[4]),
            timestamp: SystemTime::now(),
            playback_rate: if is_playing { 1.0 } else { 0.0 },
            is_playing,
            bundle_id: bundle_id.to_owned(),
            artwork: None,
            artwork_id: None,
            shuffle,
            repeat,
        },
        artwork_url,
    })
}

fn parse_bool(s: &str) -> Option<bool> {
    match s.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Music's `song repeat` (`off` / `one` / `all`) or Spotify's `repeating`
/// (`true` / `false`: Spotify has no repeat-one in AppleScript).
fn parse_repeat(s: &str) -> Option<RepeatMode> {
    match s.trim() {
        "off" | "false" => Some(RepeatMode::Off),
        "all" | "true" => Some(RepeatMode::All),
        "one" => Some(RepeatMode::One),
        _ => None,
    }
}

pub fn is_running(process_name: &str) -> bool {
    Command::new("/usr/bin/pgrep")
        .args(["-xq", process_name])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn osascript(script: &str, args: &[&str]) -> Option<String> {
    let out = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Queries one player. Only call when it is running (AppleScript would launch it).
pub fn query(app: &str, bundle_id: &str) -> Option<Reply> {
    parse_reply(bundle_id, &osascript(&query_script(app), &[])?)
}

pub fn fetch_url(url: &str) -> Option<Vec<u8>> {
    let out = Command::new("/usr/bin/curl")
        .args(["-sfL", "--max-time", "5", url])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
}

/// AppleScript statement for a command (Spotify and Music share the dictionary).
pub fn command_script(app: &str, cmd: MediaCommand) -> String {
    let body = match cmd {
        MediaCommand::TogglePlayPause => "playpause".to_owned(),
        MediaCommand::Play => "play".to_owned(),
        MediaCommand::Pause => "pause".to_owned(),
        MediaCommand::Next => "next track".to_owned(),
        MediaCommand::Previous => "previous track".to_owned(),
        MediaCommand::Seek(s) => format!("set player position to {:.3}", s.max(0.0)),
        // Spotify: `shuffling` / `repeating` (no repeat-one); Music: `shuffle
        // enabled` / `song repeat`.
        MediaCommand::SetShuffle(on) if app == "Spotify" => format!("set shuffling to {on}"),
        MediaCommand::SetShuffle(on) => format!("set shuffle enabled to {on}"),
        MediaCommand::SetRepeat(m) if app == "Spotify" => format!("set repeating to {}", m.is_on()),
        MediaCommand::SetRepeat(m) => format!(
            "set song repeat to {}",
            match m {
                RepeatMode::Off => "off",
                RepeatMode::All => "all",
                RepeatMode::One => "one",
            }
        ),
    };
    format!("tell application \"{app}\" to {body}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_spotify_reply() {
        let out = "Song\u{1f}Artist\u{1f}Album\u{1f}215000\u{1f}12,5\u{1f}playing\u{1f}https://i.scdn.co/x\n";
        let r = parse_reply(SPOTIFY, out).unwrap();
        assert_eq!(r.np.title, "Song");
        assert_eq!(r.np.duration, 215.0);
        assert_eq!(r.np.elapsed, 12.5);
        assert!(r.np.is_playing);
        assert_eq!(r.artwork_url.as_deref(), Some("https://i.scdn.co/x"));
    }

    #[test]
    fn parses_music_reply_paused() {
        let out = "Song\u{1f}Artist\u{1f}Album\u{1f}200.5\u{1f}3\u{1f}paused\u{1f}\n";
        let r = parse_reply(MUSIC, out).unwrap();
        assert_eq!(r.np.duration, 200.5);
        assert!(!r.np.is_playing);
        assert_eq!(r.np.playback_rate, 0.0);
        assert!(r.artwork_url.is_none());
    }

    #[test]
    fn stopped_or_garbage_is_none() {
        assert!(parse_reply(MUSIC, "stopped\n").is_none());
        assert!(parse_reply(MUSIC, "").is_none());
        assert!(parse_reply(MUSIC, "a\u{1f}b").is_none());
    }

    #[test]
    fn command_scripts() {
        assert_eq!(command_script("Music", MediaCommand::Next), "tell application \"Music\" to next track");
        assert_eq!(
            command_script("Spotify", MediaCommand::Seek(12.25)),
            "tell application \"Spotify\" to set player position to 12.250"
        );
        assert_eq!(command_script("Spotify", MediaCommand::SetShuffle(true)), "tell application \"Spotify\" to set shuffling to true");
        assert_eq!(command_script("Music", MediaCommand::SetShuffle(false)), "tell application \"Music\" to set shuffle enabled to false");
        assert_eq!(
            command_script("Spotify", MediaCommand::SetRepeat(RepeatMode::One)),
            "tell application \"Spotify\" to set repeating to true"
        );
        assert_eq!(
            command_script("Music", MediaCommand::SetRepeat(RepeatMode::One)),
            "tell application \"Music\" to set song repeat to one"
        );
    }

    #[test]
    fn reads_shuffle_and_repeat_when_present() {
        let out = "S\u{1f}A\u{1f}B\u{1f}200\u{1f}3\u{1f}playing\u{1f}\u{1f}true\u{1f}one\n";
        let r = parse_reply(MUSIC, out).unwrap();
        assert_eq!((r.np.shuffle, r.np.repeat), (Some(true), Some(RepeatMode::One)));
        let out = "S\u{1f}A\u{1f}B\u{1f}200000\u{1f}3\u{1f}playing\u{1f}https://x\u{1f}false\u{1f}true\n";
        let r = parse_reply(SPOTIFY, out).unwrap();
        assert_eq!((r.np.shuffle, r.np.repeat), (Some(false), Some(RepeatMode::All)));
        // Older replies (no fields) = unsupported.
        let r = parse_reply(MUSIC, "S\u{1f}A\u{1f}B\u{1f}200\u{1f}3\u{1f}paused\u{1f}\n").unwrap();
        assert_eq!((r.np.shuffle, r.np.repeat), (None, None));
    }
}
