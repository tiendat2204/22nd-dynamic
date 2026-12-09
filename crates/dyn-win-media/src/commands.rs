//! Executes playback commands on one worker thread, in send order.
//!
//! Commands go to a specific session (by AUMID), else the one the island
//! shows, else Windows' current session. With no session at all, play/pause,
//! next and previous fall back to the hardware media keys.
//!
//! Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/media.rs, modified 2026-12-08

use crate::queue::{collapse_seeks, Job};
use crate::select::is_ghost_aumid;
use crate::shared::Shared;
use crate::timeline::{repeat_raw, secs_to_ticks};
use crate::winrt::{aumid, await_op, init_mta, read_timeline, real_sessions, request_manager, Manager, Session};
use dyn_core::MediaCommand;
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::Duration;
use windows::Media::MediaPlaybackAutoRepeatMode;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
};

/// Longest a single command may block the queue.
const COMMAND_TIMEOUT: Duration = Duration::from_millis(1500);

pub(crate) fn run(shared: Arc<Shared>, rx: Receiver<Job>) {
    init_mta();
    let mut manager: Option<Manager> = None;
    while let Ok(first) = rx.recv() {
        if shared.stopped() {
            return;
        }
        for job in collapse_seeks(first, rx.try_iter()) {
            run_job(&shared, &mut manager, job);
        }
    }
}

fn run_job(shared: &Shared, manager: &mut Option<Manager>, job: Job) {
    if manager.is_none() {
        *manager = request_manager();
    }
    let session = match manager.as_ref().map(|m| find_session(m, job.target.as_deref(), shared)) {
        Some(Ok(found)) => found,
        // The manager stopped answering: forget it, re-request on the next command.
        Some(Err(())) => {
            *manager = None;
            None
        }
        None => None,
    };
    match session {
        Some(s) => {
            let _ = execute(&s, job.cmd);
        }
        None => fallback_media_key(job.cmd),
    }
    // Most players raise events themselves; this covers the ones that don't.
    shared.refresh();
}

/// `target` AUMID, else the displayed session, else Windows' current session.
/// `Err` = the manager failed; `Ok(None)` = no session.
fn find_session(mgr: &Manager, target: Option<&str>, shared: &Shared) -> Result<Option<Session>, ()> {
    let sessions = real_sessions(mgr).map_err(|_| ())?;
    let by_id = |id: &str| sessions.iter().find(|s| aumid(s) == id).cloned();
    Ok(target
        .and_then(by_id)
        .or_else(|| shared.active_aumid().and_then(|id| by_id(&id)))
        .or_else(|| mgr.GetCurrentSession().ok().filter(|s| !is_ghost_aumid(&aumid(s))))
        .or_else(|| sessions.first().cloned()))
}

/// Runs one command on a session; `Some(true)` = the app accepted it.
fn execute(s: &Session, cmd: MediaCommand) -> Option<bool> {
    let op = match cmd {
        MediaCommand::Play => s.TryPlayAsync(),
        MediaCommand::Pause => s.TryPauseAsync(),
        MediaCommand::TogglePlayPause => s.TryTogglePlayPauseAsync(),
        MediaCommand::Next => s.TrySkipNextAsync(),
        MediaCommand::Previous => s.TrySkipPreviousAsync(),
        MediaCommand::Seek(secs) => {
            // Positions are relative to the timeline start (usually 0).
            let start = read_timeline(s).map(|t| t.start).unwrap_or(0);
            s.TryChangePlaybackPositionAsync(start + secs_to_ticks(secs))
        }
        MediaCommand::SetShuffle(on) => s.TryChangeShuffleActiveAsync(on),
        MediaCommand::SetRepeat(m) => s.TryChangeAutoRepeatModeAsync(MediaPlaybackAutoRepeatMode(repeat_raw(m))),
    };
    await_op(&op.ok()?, COMMAND_TIMEOUT)
}

/// No session to talk to: press the media key instead. Play / pause / seek have
/// no unambiguous key, so they do nothing.
fn fallback_media_key(cmd: MediaCommand) {
    let vk = match cmd {
        MediaCommand::TogglePlayPause => VK_MEDIA_PLAY_PAUSE,
        MediaCommand::Next => VK_MEDIA_NEXT_TRACK,
        MediaCommand::Previous => VK_MEDIA_PREV_TRACK,
        MediaCommand::Play
        | MediaCommand::Pause
        | MediaCommand::Seek(_)
        | MediaCommand::SetShuffle(_)
        | MediaCommand::SetRepeat(_) => return,
    };
    send_media_key(vk);
}

fn send_media_key(vk: VIRTUAL_KEY) {
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, ..Default::default() } },
    };
    let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}
