//! Thin synchronous wrappers over the GSMTC WinRT API (bounded waits, error
//! swallowing). Everything here must run on an MTA thread.
//!
//! Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/media.rs, modified 2026-12-08

use crate::select::is_ghost_aumid;
use crate::thumb::Art;
use crate::timeline::{effective_rate, RawTimeline};
use dyn_core::RepeatMode;
use std::sync::mpsc;
use std::time::Duration;
use windows::core::RuntimeType;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionMediaProperties,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows_future::{AsyncOperationCompletedHandler, AsyncStatus, IAsyncOperation};

pub(crate) type Manager = GlobalSystemMediaTransportControlsSessionManager;
pub(crate) type Session = GlobalSystemMediaTransportControlsSession;
pub(crate) type MediaProps = GlobalSystemMediaTransportControlsSessionMediaProperties;

/// Covers can be lossless PNGs of 1.5 - 3 MB (Chromium encodes 1280x720 YouTube
/// art); refuse anything absurd.
const MAX_THUMBNAIL_BYTES: u32 = 8_000_000;
const THUMB_STEP_TIMEOUT: Duration = Duration::from_millis(1200);
const PROPS_TIMEOUT: Duration = Duration::from_millis(800);
const MANAGER_TIMEOUT: Duration = Duration::from_millis(2500);

/// Joins this thread to the MTA (idempotent; failure means it was already
/// initialised differently, which is fine for GSMTC's agile objects).
pub(crate) fn init_mta() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

/// Awaits a WinRT operation with a hard timeout, so a dying browser tab can
/// never wedge a worker forever. Cancels the operation on timeout.
pub(crate) fn await_op<T: RuntimeType + 'static>(
    op: &IAsyncOperation<T>,
    timeout: Duration,
) -> Option<T> {
    if op.Status().ok()? == AsyncStatus::Completed {
        return op.GetResults().ok();
    }
    let (tx, rx) = mpsc::sync_channel::<()>(1);
    let handler = AsyncOperationCompletedHandler::<T>::new(move |_, _| {
        let _ = tx.try_send(());
        Ok(())
    });
    op.SetCompleted(&handler).ok()?;
    if rx.recv_timeout(timeout).is_ok() || op.Status().ok() == Some(AsyncStatus::Completed) {
        op.GetResults().ok()
    } else {
        let _ = op.Cancel();
        None
    }
}

/// The system's session manager (None when the media service is unavailable).
pub(crate) fn request_manager() -> Option<Manager> {
    let op = Manager::RequestAsync().ok()?;
    await_op(&op, MANAGER_TIMEOUT)
}

pub(crate) fn aumid(s: &Session) -> String {
    s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default()
}

/// Real media sessions: shell / utility ghost sessions filtered out.
pub(crate) fn real_sessions(mgr: &Manager) -> windows::core::Result<Vec<Session>> {
    let all = mgr.GetSessions()?;
    Ok(all.into_iter().filter(|s| !is_ghost_aumid(&aumid(s))).collect())
}

/// AUMID of Windows' current session, ghost sessions excluded.
pub(crate) fn current_aumid(mgr: &Manager) -> Option<String> {
    let id = aumid(&mgr.GetCurrentSession().ok()?);
    (!is_ghost_aumid(&id)).then_some(id)
}

/// `(is_playing, playback_rate)`; rate is 0 while not playing.
pub(crate) fn read_playback(s: &Session) -> (bool, f64) {
    let Ok(info) = s.GetPlaybackInfo() else { return (false, 0.0) };
    let playing = info.PlaybackStatus().ok()
        == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
    let reported = info.PlaybackRate().ok().and_then(|r| r.Value().ok());
    (playing, effective_rate(reported, playing))
}

/// Shuffle / repeat as the island shows them: `None` where the session's
/// controls say it can't change them (the button is hidden).
pub(crate) fn read_modes(s: &Session) -> (Option<bool>, Option<RepeatMode>) {
    let Ok(info) = s.GetPlaybackInfo() else { return (None, None) };
    let controls = info.Controls().ok();
    let can_shuffle = controls.as_ref().is_some_and(|c| c.IsShuffleEnabled().unwrap_or(false));
    let can_repeat = controls.as_ref().is_some_and(|c| c.IsRepeatEnabled().unwrap_or(false));
    let shuffle = info.IsShuffleActive().ok().and_then(|v| v.Value().ok());
    let repeat = info.AutoRepeatMode().ok().and_then(|v| v.Value().ok()).map(|m| m.0);
    crate::timeline::modes(can_shuffle, shuffle, can_repeat, repeat)
}

pub(crate) fn is_playing(s: &Session) -> bool {
    read_playback(s).0
}

pub(crate) fn read_timeline(s: &Session) -> Option<RawTimeline> {
    let tl = s.GetTimelineProperties().ok()?;
    let ticks = |r: windows::core::Result<windows::Foundation::TimeSpan>| r.map(|t| t.Duration).unwrap_or(0);
    Some(RawTimeline {
        start: ticks(tl.StartTime()),
        end: ticks(tl.EndTime()),
        position: ticks(tl.Position()),
        last_updated: tl.LastUpdatedTime().map(|t| t.UniversalTime).unwrap_or(0),
    })
}

/// Title / artist / album plus the properties object (for the thumbnail).
pub(crate) struct Props {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub raw: MediaProps,
}

pub(crate) fn read_props(s: &Session) -> Option<Props> {
    let raw = await_op(&s.TryGetMediaPropertiesAsync().ok()?, PROPS_TIMEOUT)?;
    let text = |r: windows::core::Result<windows::core::HSTRING>| r.map(|h| h.to_string()).unwrap_or_default();
    Some(Props {
        title: text(raw.Title()),
        artist: text(raw.Artist()),
        album: text(raw.AlbumTitle()),
        raw,
    })
}

/// Reads the encoded cover (PNG / JPEG) behind `props.Thumbnail`.
pub(crate) fn read_thumbnail(props: &MediaProps) -> Option<Art> {
    let reference = props.Thumbnail().ok()?;
    let stream = await_op(&reference.OpenReadAsync().ok()?, THUMB_STEP_TIMEOUT)?;
    let size = u32::try_from(stream.Size().ok()?).ok()?;
    if size == 0 || size > MAX_THUMBNAIL_BYTES {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let loaded = await_op(&reader.LoadAsync(size).ok()?, THUMB_STEP_TIMEOUT)?;
    if loaded == 0 {
        return None;
    }
    let mut buf = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut buf).ok()?;
    Some(Art::new(buf))
}
