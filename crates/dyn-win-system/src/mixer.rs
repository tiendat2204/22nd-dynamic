//! Per-app volume mixer: the audio sessions of the default output, grouped by
//! process executable, each with its session volume and mute
//! (`IAudioSessionManager2` + `IAudioSessionEnumerator` + `ISimpleAudioVolume`),
//! reported as `Event::Mixer`.
//!
//! Event-driven on its own thread (`dyn-win-mixer`), which exists only while the
//! mixer is on: `IAudioSessionNotification` (a session was created),
//! `IAudioSessionEvents` (volume, mute, state, disconnect) and
//! `IMMNotificationClient` (the default output changed: rebind) only post a
//! message; the thread re-reads the sessions and emits when the list or its
//! order changed (`dyn_core::mixer::diff`). Written from Microsoft's Core Audio docs; the
//! session-per-process grouping follows deej (omriharel/deej, MIT,
//! `pkg/deej/session_finder_windows.go`).

use crate::audio::{create_enumerator, ComGuard};
use dyn_core::mixer::{self, MixerApp, MixerState, Recency};
use dyn_core::{Event, EventSink};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Instant;
use windows::core::{implement, Interface, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, PROPERTYKEY};
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, AudioSessionDisconnectReason, AudioSessionState, AudioSessionStateActive,
    AudioSessionStateExpired, EDataFlow, ERole, IAudioSessionControl, IAudioSessionControl2,
    IAudioSessionEvents, IAudioSessionEvents_Impl, IAudioSessionManager2, IAudioSessionNotification,
    IAudioSessionNotification_Impl, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl,
    ISimpleAudioVolume, DEVICE_STATE,
};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::{CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

/// Scans a queued change waits for its app's sessions before it is dropped.
const QUEUE_SCANS: u8 = 5;

/// Event context on our own `SetMasterVolume` / `SetMute` calls.
const MIXER_EVENT_CONTEXT: GUID = GUID::from_u128(0x2b6f_0f4e_88a1_4d6c_9e57_61c2_0b3d_a917);

enum Cmd {
    /// Something about the sessions changed: re-read them.
    Refresh,
    /// A session's display name changed: re-read the names too.
    Renamed,
    /// The default output changed: bind to the new one.
    Rebind,
    Level(String, f32),
    Mute(String, bool),
    Stop,
}

/// The mixer's thread; dropping it unregisters every callback and joins.
pub struct AudioMixer {
    tx: Sender<Cmd>,
    thread: Option<JoinHandle<()>>,
}

impl AudioMixer {
    /// Starts reading sessions; emits the first `Event::Mixer` right away.
    pub fn start(sink: EventSink) -> Option<AudioMixer> {
        let (tx, rx) = channel();
        let ttx = tx.clone();
        let thread = std::thread::Builder::new().name("dyn-win-mixer".into()).spawn(move || run(rx, ttx, sink)).ok()?;
        Some(AudioMixer { tx, thread: Some(thread) })
    }

    /// Set every session of app `key` to `level` (0..=1).
    pub fn set_level(&self, key: &str, level: f32) {
        let _ = self.tx.send(Cmd::Level(key.to_owned(), mixer::clamp_level(level)));
    }

    pub fn set_muted(&self, key: &str, muted: bool) {
        let _ = self.tx.send(Cmd::Mute(key.to_owned(), muted));
    }
}

impl Drop for AudioMixer {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// ------------------------------------------------------------------ callbacks

/// A session's volume / mute / state changed or it went away.
#[implement(IAudioSessionEvents)]
struct SessionEvents {
    tx: Sender<Cmd>,
}

impl IAudioSessionEvents_Impl for SessionEvents_Impl {
    fn OnDisplayNameChanged(&self, _name: &PCWSTR, _ctx: *const GUID) -> windows::core::Result<()> {
        let _ = self.tx.send(Cmd::Renamed);
        Ok(())
    }

    fn OnIconPathChanged(&self, _path: &PCWSTR, _ctx: *const GUID) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnSimpleVolumeChanged(&self, _volume: f32, _mute: windows::core::BOOL, _ctx: *const GUID) -> windows::core::Result<()> {
        let _ = self.tx.send(Cmd::Refresh);
        Ok(())
    }

    fn OnChannelVolumeChanged(&self, _n: u32, _v: *const f32, _changed: u32, _ctx: *const GUID) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnGroupingParamChanged(&self, _param: *const GUID, _ctx: *const GUID) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnStateChanged(&self, _state: AudioSessionState) -> windows::core::Result<()> {
        let _ = self.tx.send(Cmd::Refresh);
        Ok(())
    }

    fn OnSessionDisconnected(&self, _reason: AudioSessionDisconnectReason) -> windows::core::Result<()> {
        let _ = self.tx.send(Cmd::Refresh);
        Ok(())
    }
}

/// A new session on the bound output (fires only after the first
/// `GetSessionEnumerator`).
#[implement(IAudioSessionNotification)]
struct NewSessions {
    tx: Sender<Cmd>,
}

impl IAudioSessionNotification_Impl for NewSessions_Impl {
    fn OnSessionCreated(&self, _session: windows::core::Ref<IAudioSessionControl>) -> windows::core::Result<()> {
        let _ = self.tx.send(Cmd::Refresh);
        Ok(())
    }
}

/// The default output changed.
#[implement(IMMNotificationClient)]
struct DefaultOutput {
    tx: Sender<Cmd>,
}

impl IMMNotificationClient_Impl for DefaultOutput_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _id: &PCWSTR) -> windows::core::Result<()> {
        if flow == eRender && role == eMultimedia {
            let _ = self.tx.send(Cmd::Rebind);
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> windows::core::Result<()> {
        Ok(())
    }
}

// ------------------------------------------------------------------ thread

/// One session we listen to.
struct Tracked {
    control: IAudioSessionControl2,
    volume: ISimpleAudioVolume,
    events: IAudioSessionEvents,
    /// The app it belongs to (`MixerApp::key`); empty for sessions we skip
    /// (system sounds, our own process).
    key: String,
    pid: u32,
    path: Option<String>,
}

impl Drop for Tracked {
    fn drop(&mut self) {
        // SAFETY: unregisters the sink registered when the session was tracked.
        let _ = unsafe { self.control.UnregisterAudioSessionNotification(&self.events) };
    }
}

/// The bound output's session manager.
struct Bound {
    manager: IAudioSessionManager2,
    notify: IAudioSessionNotification,
    /// By session instance id.
    sessions: HashMap<String, Tracked>,
}

impl Drop for Bound {
    fn drop(&mut self) {
        self.sessions.clear();
        // SAFETY: unregisters the notification registered in `bind`.
        let _ = unsafe { self.manager.UnregisterSessionNotification(&self.notify) };
    }
}

fn run(rx: Receiver<Cmd>, tx: Sender<Cmd>, sink: EventSink) {
    let _com = ComGuard::new();
    let Some(enumerator) = create_enumerator() else { return };
    let client: IMMNotificationClient = DefaultOutput { tx: tx.clone() }.into();
    // SAFETY: the client stays alive until unregistered below.
    let registered = unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }.is_ok();
    let start = Instant::now();
    let mut recency = Recency::default();
    let mut names: HashMap<String, String> = HashMap::new();
    let mut last: Option<Vec<MixerApp>> = None;
    let mut bound = bind(&enumerator, &tx);
    // Changes sent before their app's sessions were read: (level, mute, scans
    // left) by key. Dropped after a few scans or on a rebind (another output).
    let mut queued: HashMap<String, (Option<f32>, Option<bool>, u8)> = HashMap::new();
    let _ = tx.send(Cmd::Refresh);
    'run: while let Ok(cmd) = rx.recv() {
        let mut refresh = false;
        let mut next = Some(cmd);
        // Coalesce a burst (a slider drag, a browser opening five sessions).
        while let Some(c) = next {
            match c {
                Cmd::Stop => break 'run,
                Cmd::Refresh => refresh = true,
                Cmd::Renamed => {
                    names.clear();
                    refresh = true;
                }
                Cmd::Rebind => {
                    queued.clear();
                    drop(bound.take());
                    bound = bind(&enumerator, &tx);
                    refresh = true;
                }
                // Before the app's sessions are read (the first scan, a
                // rebind), the change waits for them.
                Cmd::Level(key, level) => {
                    if !set_level(&bound, &key, level) {
                        let q = queued.entry(key).or_insert((None, None, QUEUE_SCANS));
                        (q.0, q.2) = (Some(level), QUEUE_SCANS);
                    }
                }
                Cmd::Mute(key, muted) => {
                    if !set_muted(&bound, &key, muted) {
                        let q = queued.entry(key).or_insert((None, None, QUEUE_SCANS));
                        (q.1, q.2) = (Some(muted), QUEUE_SCANS);
                    }
                }
            }
            next = rx.try_recv().ok();
        }
        if !refresh {
            continue;
        }
        let mut apps = match bound.as_mut() {
            Some(b) => scan(b, &tx, &mut names),
            None => Vec::new(),
        };
        // Queued changes whose app now has sessions.
        queued.retain(|key, (level, muted, left)| {
            let mut applied = false;
            if let Some(l) = *level {
                applied |= set_level(&bound, key, l);
            }
            if let Some(m) = *muted {
                applied |= set_muted(&bound, key, m);
            }
            if applied {
                if let Some(a) = apps.iter_mut().find(|a| &a.key == key) {
                    a.level = level.unwrap_or(a.level);
                    a.muted = muted.unwrap_or(a.muted);
                }
            }
            *left = left.saturating_sub(1);
            !applied && *left > 0
        });
        recency.order(&mut apps, start.elapsed().as_millis() as u64);
        // Emit on any add / remove / change (`diff`) or a new order.
        let changed = last.as_ref().is_none_or(|l| {
            !mixer::diff(l, &apps).is_empty() || l.iter().map(|a| &a.key).ne(apps.iter().map(|a| &a.key))
        });
        if changed {
            last = Some(apps.clone());
            sink(Event::Mixer(MixerState { apps, blocked: false }));
        }
    }
    drop(bound);
    if registered {
        // SAFETY: matches the registration above.
        let _ = unsafe { enumerator.UnregisterEndpointNotificationCallback(&client) };
    }
}

/// The default output's session manager, with the new-session notification.
fn bind(enumerator: &IMMDeviceEnumerator, tx: &Sender<Cmd>) -> Option<Bound> {
    // SAFETY: plain COM calls; the notification is kept alive in `Bound`.
    unsafe {
        let dev = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
        let manager: IAudioSessionManager2 = dev.Activate(CLSCTX_ALL, None).ok()?;
        let notify: IAudioSessionNotification = NewSessions { tx: tx.clone() }.into();
        manager.RegisterSessionNotification(&notify).ok()?;
        Some(Bound { manager, notify, sessions: HashMap::new() })
    }
}

/// Run `f` on every session of app `key`; whether there was one.
fn for_app(bound: &Option<Bound>, key: &str, mut f: impl FnMut(&ISimpleAudioVolume)) -> bool {
    let Some(b) = bound else { return false };
    let mut any = false;
    for t in b.sessions.values().filter(|t| t.key == key) {
        f(&t.volume);
        any = true;
    }
    any
}

fn set_level(bound: &Option<Bound>, key: &str, level: f32) -> bool {
    for_app(bound, key, |v| {
        // SAFETY: a live session volume.
        let _ = unsafe { v.SetMasterVolume(level, &MIXER_EVENT_CONTEXT) };
    })
}

fn set_muted(bound: &Option<Bound>, key: &str, muted: bool) -> bool {
    for_app(bound, key, |v| {
        // SAFETY: a live session volume.
        let _ = unsafe { v.SetMute(muted, &MIXER_EVENT_CONTEXT) };
    })
}

/// Re-read the sessions (tracking new ones, dropping gone ones) and group
/// them into apps by executable.
fn scan(b: &mut Bound, tx: &Sender<Cmd>, names: &mut HashMap<String, String>) -> Vec<MixerApp> {
    let own = unsafe { GetCurrentProcessId() };
    let mut seen: Vec<String> = Vec::new();
    // SAFETY: enumerating live sessions of a bound manager.
    unsafe {
        let Ok(list) = b.manager.GetSessionEnumerator() else { return Vec::new() };
        let count = list.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(control) = list.GetSession(i) else { continue };
            let Ok(c2) = control.cast::<IAudioSessionControl2>() else { continue };
            let Some(id) = take_string(c2.GetSessionInstanceIdentifier()) else { continue };
            seen.push(id.clone());
            if b.sessions.contains_key(&id) {
                continue;
            }
            let Ok(volume) = control.cast::<ISimpleAudioVolume>() else { continue };
            let events: IAudioSessionEvents = SessionEvents { tx: tx.clone() }.into();
            if control.RegisterAudioSessionNotification(&events).is_err() {
                continue;
            }
            let pid = c2.GetProcessId().unwrap_or(0);
            // S_OK: the system sounds session (not an app).
            let system = c2.IsSystemSoundsSession().0 == 0;
            let path = (!system && pid != 0 && pid != own).then(|| exe_path(pid)).flatten();
            let key = path.as_deref().map(exe_key).unwrap_or_default();
            b.sessions.insert(id, Tracked { control: c2, volume, events, key, pid, path });
        }
    }
    b.sessions.retain(|id, _| seen.contains(id));
    // Sessions in a fixed order (by instance id), so the session that speaks
    // for an app is the same on every scan.
    let mut sessions: Vec<(&String, &Tracked)> = b.sessions.iter().filter(|(_, t)| !t.key.is_empty()).collect();
    sessions.sort_by(|a, b| a.0.cmp(b.0));
    // Names (cleared on a display-name change): the first named session's
    // display name, else the executable's description, else its file name.
    for (_, t) in &sessions {
        if !names.contains_key(&t.key) {
            // SAFETY: a read on a live session.
            let display = unsafe { take_string(t.control.GetDisplayName()) }.filter(|n| !n.trim().is_empty() && !n.starts_with('@'));
            if let Some(n) = display {
                names.insert(t.key.clone(), n);
            }
        }
    }
    for (_, t) in &sessions {
        if !names.contains_key(&t.key) {
            let stem = mixer::fallback_name(&t.key);
            let info = t.path.as_deref().map(|p| (version_string(p, "FileDescription"), version_string(p, "ProductName")));
            let (desc, product) = info.unwrap_or_default();
            let name = app_display_name(desc, product, &stem);
            names.insert(t.key.clone(), name);
        }
    }
    let mut apps: Vec<MixerApp> = Vec::new();
    for (_, t) in sessions {
        // SAFETY: reads on a live session.
        let (state, level, muted) = unsafe {
            (
                t.control.GetState().unwrap_or(AudioSessionStateExpired),
                t.volume.GetMasterVolume().unwrap_or(1.0),
                t.volume.GetMute().map(|m| m.as_bool()).unwrap_or(false),
            )
        };
        if state == AudioSessionStateExpired {
            continue;
        }
        let playing = state == AudioSessionStateActive;
        match apps.iter_mut().find(|a| a.key == t.key) {
            // The first playing session (in id order) speaks for the app.
            Some(a) => {
                if playing && !a.playing {
                    (a.level, a.muted, a.playing) = (level, muted, true);
                }
            }
            None => apps.push(MixerApp {
                pending: None,
                key: t.key.clone(),
                name: names.get(&t.key).cloned().unwrap_or_else(|| mixer::fallback_name(&t.key)),
                pid: t.pid,
                path: t.path.clone(),
                level: mixer::clamp_level(level),
                muted,
                playing,
            }),
        }
    }
    apps
}

/// A CoTaskMem string from Core Audio, copied and freed.
unsafe fn take_string(r: windows::core::Result<PWSTR>) -> Option<String> {
    let p = r.ok()?;
    if p.is_null() {
        return None;
    }
    let s = p.to_string().ok();
    CoTaskMemFree(Some(p.0.cast()));
    s
}

/// The executable of process `pid`.
fn exe_path(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed before returning.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// The app key of an executable path: its file name, lower-case.
fn exe_key(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase()
}

/// The name a mixer row shows: the executable's `FileDescription` ("Spotify", "Google
/// Chrome"); its `ProductName` when the description is missing or just the file name
/// again ("ytm-rs"); else the file name (`stem`).
fn app_display_name(desc: Option<String>, product: Option<String>, stem: &str) -> String {
    let real = |n: &Option<String>| n.as_deref().map(str::trim).filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case(stem)).map(str::to_owned);
    real(&desc).or_else(|| real(&product)).or(desc.filter(|d| !d.trim().is_empty())).unwrap_or_else(|| stem.to_owned())
}

/// One string of the executable's version resource (`FileDescription`, `ProductName`), if any.
fn version_string(path: &str, key: &str) -> Option<String> {
    let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    // SAFETY: the version block is a buffer we own for the whole lookup.
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut block = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(wide.as_ptr()), None, size, block.as_mut_ptr().cast()).ok()?;
        let query = |sub: &str| -> Option<(*mut std::ffi::c_void, u32)> {
            let sub: Vec<u16> = sub.encode_utf16().chain(Some(0)).collect();
            let mut out = std::ptr::null_mut();
            let mut len = 0u32;
            VerQueryValueW(block.as_ptr().cast(), PCWSTR(sub.as_ptr()), &mut out, &mut len).as_bool().then_some((out, len))
        };
        // First language / code page pair, else US English / Unicode.
        let (lang, cp) = match query("\\VarFileInfo\\Translation") {
            Some((p, len)) if len >= 4 && !p.is_null() => {
                let pair = std::slice::from_raw_parts(p as *const u16, 2);
                (pair[0], pair[1])
            }
            _ => (0x0409, 0x04b0),
        };
        let (p, len) = query(&format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\{key}"))?;
        if p.is_null() || len == 0 {
            return None;
        }
        let text = std::slice::from_raw_parts(p as *const u16, len as usize);
        let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        let s = String::from_utf16_lossy(&text[..end]).trim().to_owned();
        (!s.is_empty()).then_some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_names_prefer_a_real_description_then_the_product() {
        let s = |v: &str| Some(v.to_string());
        assert_eq!(app_display_name(s("Google Chrome"), s("Google Chrome"), "chrome"), "Google Chrome");
        assert_eq!(app_display_name(s("ytm-rs"), s("YouTube Music"), "ytm-rs"), "YouTube Music");
        assert_eq!(app_display_name(None, s("YouTube Music"), "ytm-rs"), "YouTube Music");
        assert_eq!(app_display_name(s("  "), None, "vlc"), "vlc");
        assert_eq!(app_display_name(s("YTM-RS"), None, "ytm-rs"), "YTM-RS");
        assert_eq!(app_display_name(None, None, "discord"), "discord");
    }

    #[test]
    fn exe_keys_are_lowercase_file_names() {
        assert_eq!(exe_key(r"C:\Program Files\Spotify\Spotify.exe"), "spotify.exe");
        assert_eq!(exe_key("discord.exe"), "discord.exe");
    }
}
