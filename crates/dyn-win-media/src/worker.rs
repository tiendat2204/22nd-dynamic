//! The session worker: owns the GSMTC manager, subscribes to its change
//! events, and turns "something changed" into `Event::NowPlaying`.
//!
//! Event-driven: it sleeps in `recv` until a session / media / playback /
//! timeline event arrives. The only timers are one-shot and short-lived:
//! a safety-net resync while the selected session is playing (5 s, stretched
//! to 15 s once that session's events have proven reliable: see [`Trust`]),
//! a 1 s artwork re-read for a few seconds after a track change, and the
//! 2.2 s "hold the previous track" grace while a browser swaps sessions.
//!
//! Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/media.rs, modified 2026-12-08

use crate::names::app_name;
use crate::select::{select_best, Candidate};
use crate::shared::{Msg, Shared};
use crate::thumb::{tracks_may_share_artwork, ThumbnailTracker};
use crate::timeline::{is_stale_timeline, resolve_position, split_artist_album};
use crate::winrt::{
    aumid, current_aumid, init_mta, is_playing, read_modes, read_playback, read_props, read_thumbnail,
    read_timeline, real_sessions, request_manager, Manager, Props, Session,
};
use dyn_core::NowPlaying;
use dyn_media::Deduper;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    CurrentSessionChangedEventArgs, MediaPropertiesChangedEventArgs, PlaybackInfoChangedEventArgs,
    SessionsChangedEventArgs, TimelinePropertiesChangedEventArgs,
};

/// Resync interval while the selected session is playing, in case an event was
/// missed. A paused or stopped session sleeps until its next event.
const SAFETY_NET: Duration = Duration::from_secs(5);
/// The same once the session's events have proven reliable ([`Trust`]).
const SAFETY_NET_TRUSTED: Duration = Duration::from_secs(15);
/// Clean resyncs (each found nothing the events had not already reported) a
/// session needs, after an event that reported a change, to be trusted.
const TRUST_CLEAN_RESYNCS: u32 = 3;

/// Whether the selected session's own events can be relied on, so its
/// safety-net resync can stretch to [`SAFETY_NET_TRUSTED`]: an event has
/// reported a change, and [`TRUST_CLEAN_RESYNCS`] resyncs found nothing the
/// events had not. One resync that finds a change the events missed keeps
/// the session on [`SAFETY_NET`] for as long as it stays selected.
#[derive(Debug, Default)]
struct Trust {
    /// The session (AUMID) this is about; another one starts over.
    id: String,
    /// An event-driven pass published a change.
    event_seen: bool,
    clean: u32,
    missed: bool,
}

impl Trust {
    /// A pass over session `id` ended: woken `by_event` (else by the
    /// safety net) and it `changed` what is shown.
    fn observe(&mut self, id: &str, by_event: bool, changed: bool) {
        if self.id != id {
            *self = Trust { id: id.to_owned(), ..Trust::default() };
        }
        if by_event {
            self.event_seen |= changed;
        } else if changed {
            self.missed = true;
        } else {
            self.clean = self.clean.saturating_add(1);
        }
    }

    /// The safety-net interval for session `id`.
    fn safety_net(&self, id: &str) -> Duration {
        if self.id == id && self.event_seen && !self.missed && self.clean >= TRUST_CLEAN_RESYNCS {
            SAFETY_NET_TRUSTED
        } else {
            SAFETY_NET
        }
    }
}

/// What woke the worker for this pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Woke {
    /// An event (or a command's refresh).
    Event,
    /// The safety-net resync.
    SafetyNet,
    /// Another timer (artwork retry, stale window, grace) or the first pass.
    Other,
}
/// Retry interval while the media service can't be reached.
const MANAGER_RETRY: Duration = Duration::from_secs(5);
/// How long the previous track is kept while a browser swaps its session or
/// briefly reports an empty title between two videos.
const GRACE: Duration = Duration::from_millis(2200);
/// How long a timeline equal to the previous track's is distrusted.
const STALE_TIMELINE_WINDOW: Duration = Duration::from_secs(2);
/// Floor for any timed wake-up, so a bookkeeping slip can never become a busy loop.
const MIN_WAIT: Duration = Duration::from_millis(100);
/// A burst of events (Chromium sends several per track change) is handled once.
const DEBOUNCE: Duration = Duration::from_millis(40);
const DEBOUNCE_MAX: Duration = Duration::from_millis(200);

pub(crate) fn run(shared: Arc<Shared>, rx: Receiver<Msg>) {
    init_mta();
    let mut worker = Worker::new(shared.clone());
    let mut props_changed = false;
    let mut next = worker.step(false, Woke::Other);
    loop {
        let msg = match next {
            Some(d) => rx.recv_timeout(d),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let woke = match msg {
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Msg::Refresh { props }) => {
                props_changed |= props;
                let deadline = Instant::now() + DEBOUNCE_MAX;
                while Instant::now() < deadline {
                    match rx.recv_timeout(DEBOUNCE) {
                        Ok(Msg::Refresh { props }) => props_changed |= props,
                        Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                        Err(RecvTimeoutError::Timeout) => break,
                    }
                }
                Woke::Event
            }
            Err(RecvTimeoutError::Timeout) if worker.net_armed => Woke::SafetyNet,
            Err(RecvTimeoutError::Timeout) => Woke::Other,
        };
        if shared.stopped() {
            return;
        }
        next = worker.step(std::mem::take(&mut props_changed), woke);
    }
}

/// Registrations on one session; removed on drop.
struct Watched {
    session: Session,
    tokens: [Option<i64>; 3],
}

impl Watched {
    fn attach(session: Session, wake: &Sender<Msg>) -> Self {
        let (a, b, c) = (wake.clone(), wake.clone(), wake.clone());
        let props = session
            .MediaPropertiesChanged(&TypedEventHandler::<Session, MediaPropertiesChangedEventArgs>::new(
                move |_, _| {
                    let _ = a.send(Msg::Refresh { props: true });
                    Ok(())
                },
            ))
            .ok();
        let playback = session
            .PlaybackInfoChanged(&TypedEventHandler::<Session, PlaybackInfoChangedEventArgs>::new(
                move |_, _| {
                    let _ = b.send(Msg::Refresh { props: false });
                    Ok(())
                },
            ))
            .ok();
        let timeline = session
            .TimelinePropertiesChanged(
                &TypedEventHandler::<Session, TimelinePropertiesChangedEventArgs>::new(move |_, _| {
                    let _ = c.send(Msg::Refresh { props: false });
                    Ok(())
                }),
            )
            .ok();
        Watched { session, tokens: [props, playback, timeline] }
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        let [props, playback, timeline] = self.tokens;
        if let Some(t) = props {
            let _ = self.session.RemoveMediaPropertiesChanged(t);
        }
        if let Some(t) = playback {
            let _ = self.session.RemovePlaybackInfoChanged(t);
        }
        if let Some(t) = timeline {
            let _ = self.session.RemoveTimelinePropertiesChanged(t);
        }
    }
}

/// The manager plus its two event registrations.
struct ManagerEvents {
    mgr: Manager,
    tokens: [Option<i64>; 2],
}

impl ManagerEvents {
    /// `None` when `SessionsChanged` can't be registered: without it a session
    /// appearing would never wake the worker, so the manager is unusable and the
    /// caller falls back to its retry path.
    fn attach(mgr: Manager, wake: &Sender<Msg>) -> Option<Self> {
        let (a, b) = (wake.clone(), wake.clone());
        let sessions = mgr
            .SessionsChanged(&TypedEventHandler::<Manager, SessionsChangedEventArgs>::new(move |_, _| {
                let _ = a.send(Msg::Refresh { props: false });
                Ok(())
            }))
            .ok();
        let current = mgr
            .CurrentSessionChanged(&TypedEventHandler::<Manager, CurrentSessionChangedEventArgs>::new(
                move |_, _| {
                    let _ = b.send(Msg::Refresh { props: false });
                    Ok(())
                },
            ))
            .ok();
        // Built before the check so Drop unregisters `CurrentSessionChanged`.
        let events = ManagerEvents { mgr, tokens: [sessions, current] };
        sessions.map(|_| events)
    }
}

impl Drop for ManagerEvents {
    fn drop(&mut self) {
        let [sessions, current] = self.tokens;
        if let Some(t) = sessions {
            let _ = self.mgr.RemoveSessionsChanged(t);
        }
        if let Some(t) = current {
            let _ = self.mgr.RemoveCurrentSessionChanged(t);
        }
    }
}

struct Worker {
    shared: Arc<Shared>,
    manager: Option<ManagerEvents>,
    watched: Vec<Watched>,
    dedup: Deduper,
    /// AUMID of the displayed session.
    active: Option<String>,
    /// Properties of the displayed session, fetched on change only.
    props: Option<Props>,
    props_session: Option<Session>,
    track_key: String,
    track_artist: String,
    track_album: String,
    thumbs: ThumbnailTracker,
    /// `(position, end)` of the previous track's timeline, distrusted until `stale_until`.
    prev_tl_sig: Option<(i64, i64)>,
    last_tl_sig: Option<(i64, i64)>,
    stale_until: Option<Instant>,
    /// When the session list went empty / the title went empty (grace timers).
    lost_since: Option<Instant>,
    empty_since: Option<Instant>,
    /// The selected session's event reliability (its safety-net interval).
    trust: Trust,
    /// The pending timed wake-up is the safety net.
    net_armed: bool,
    /// What started the current pass.
    woke: Woke,
    /// The last [`Worker::publish`] changed what is shown (a mirror of the
    /// shared deduper's verdict, kept by `probe`).
    changed: bool,
    probe: Deduper,
}

impl Worker {
    fn new(shared: Arc<Shared>) -> Self {
        Worker {
            shared,
            manager: None,
            watched: Vec::new(),
            dedup: Deduper::new(),
            active: None,
            props: None,
            props_session: None,
            track_key: String::new(),
            track_artist: String::new(),
            track_album: String::new(),
            thumbs: ThumbnailTracker::default(),
            prev_tl_sig: None,
            last_tl_sig: None,
            stale_until: None,
            lost_since: None,
            empty_since: None,
            trust: Trust::default(),
            net_armed: false,
            woke: Woke::Other,
            changed: false,
            probe: Deduper::new(),
        }
    }

    fn manager(&mut self) -> Option<Manager> {
        if self.manager.is_none() {
            let mgr = request_manager()?;
            // No SessionsChanged subscription: treat the manager as unavailable
            // (the caller then retries after MANAGER_RETRY).
            self.manager = Some(ManagerEvents::attach(mgr, &self.shared.wake)?);
        }
        self.manager.as_ref().map(|m| m.mgr.clone())
    }

    fn sync_watchers(&mut self, sessions: &[Session]) {
        self.watched.retain(|w| sessions.contains(&w.session));
        for s in sessions {
            if !self.watched.iter().any(|w| &w.session == s) {
                self.watched.push(Watched::attach(s.clone(), &self.shared.wake));
            }
        }
    }

    fn clear_track(&mut self) {
        self.active = None;
        self.props = None;
        self.props_session = None;
        self.track_key.clear();
        self.track_artist.clear();
        self.track_album.clear();
        self.thumbs.reset();
        self.prev_tl_sig = None;
        self.last_tl_sig = None;
        self.stale_until = None;
        self.empty_since = None;
        self.shared.set_active_aumid(None);
    }

    fn publish(&mut self, np: Option<NowPlaying>) {
        self.changed = self.probe.filter(np.clone()).is_some();
        self.shared.publish(&mut self.dedup, np);
    }

    /// Re-reads everything and publishes. Returns how long until the next
    /// timed wake-up is needed (`None` = sleep until an event); `woke` is
    /// what started this pass.
    fn step(&mut self, props_changed: bool, woke: Woke) -> Option<Duration> {
        let now = Instant::now();
        self.woke = woke;
        self.net_armed = false;
        let Some(mgr) = self.manager() else {
            // The media service is unreachable: show nothing, retry slowly.
            self.clear_track();
            self.publish(None);
            return Some(MANAGER_RETRY);
        };
        let Ok(sessions) = real_sessions(&mgr) else {
            self.manager = None; // stale manager: re-request on the next pass
            self.watched.clear();
            return Some(Duration::from_secs(1));
        };
        self.sync_watchers(&sessions);

        let ids: Vec<String> = sessions.iter().map(aumid).collect();
        let playing: Vec<bool> = sessions.iter().map(is_playing).collect();
        let current = current_aumid(&mgr);
        let candidates: Vec<Candidate<'_>> = ids
            .iter()
            .zip(&playing)
            .map(|(id, &is_playing)| Candidate {
                app_id: id,
                is_playing,
                is_current: current.as_deref() == Some(id.as_str()),
            })
            .collect();
        match select_best(&candidates, self.active.as_deref()) {
            Some(i) => self.on_session(&sessions[i], &ids[i], now, props_changed),
            None => self.on_no_session(now),
        }
    }

    fn on_no_session(&mut self, now: Instant) -> Option<Duration> {
        self.empty_since = None;
        // A browser tears its session down briefly between two videos: keep
        // showing the previous track for a moment instead of flashing "idle".
        if !self.track_key.is_empty() {
            let since = *self.lost_since.get_or_insert(now);
            let waited = now.saturating_duration_since(since);
            if waited < GRACE {
                return Some(GRACE - waited);
            }
        }
        self.lost_since = None;
        self.clear_track();
        self.publish(None);
        None
    }

    fn on_empty_title(&mut self, now: Instant, playing: bool) -> Option<Duration> {
        if !self.track_key.is_empty() {
            let since = *self.empty_since.get_or_insert(now);
            let waited = now.saturating_duration_since(since);
            if waited < GRACE {
                return Some(GRACE - waited);
            }
        }
        // Keep the session selected (so commands still reach it) but show nothing.
        let active = self.active.clone();
        self.clear_track();
        self.active = active.clone();
        self.shared.set_active_aumid(active);
        self.publish(None);
        self.wake_after(playing.then_some(SAFETY_NET), None, None)
    }

    /// [`next_wake`], noting whether the wake-up it picks is the safety net.
    fn wake_after(&mut self, net: Option<Duration>, art_retry: Option<Duration>, stale: Option<Duration>) -> Option<Duration> {
        let next = next_wake(net, art_retry, stale);
        self.net_armed = net.is_some() && next == net.map(|n| n.max(MIN_WAIT));
        next
    }

    fn on_session(
        &mut self,
        session: &Session,
        id: &str,
        now: Instant,
        props_changed: bool,
    ) -> Option<Duration> {
        self.lost_since = None;
        let new_session =
            self.active.as_deref() != Some(id) || self.props_session.as_ref() != Some(session);
        if new_session {
            self.active = Some(id.to_owned());
            self.shared.set_active_aumid(Some(id.to_owned()));
        }

        // Media properties only change on an event, a session switch, or while
        // an artwork retry is open; otherwise the cached copy is current.
        let fetched = props_changed
            || new_session
            || self.props.is_none()
            || self.thumbs.should_read(false, false);
        if fetched {
            match read_props(session) {
                Some(p) => {
                    self.props = Some(p);
                    self.props_session = Some(session.clone());
                }
                None if new_session => {
                    self.props = None;
                    self.props_session = None;
                }
                None => {}
            }
        }

        let is_apple = app_name(id) == "Apple Music";
        let (mut title, artist, album) = match &self.props {
            Some(p) if is_apple => {
                let (a, b) = split_artist_album(&p.artist, &p.album);
                (p.title.clone(), a, b)
            }
            Some(p) => (p.title.clone(), p.artist.clone(), p.album.clone()),
            None => Default::default(),
        };
        if is_apple && title.trim().eq_ignore_ascii_case("not playing") {
            title.clear();
        }
        if title.trim().is_empty() {
            return self.on_empty_title(now, is_playing(session));
        }
        self.empty_since = None;

        let key = format!("{id}\u{1f}{title}\u{1f}{artist}");
        let track_changed = key != self.track_key;
        if track_changed {
            let may_share =
                tracks_may_share_artwork(&self.track_artist, &self.track_album, &artist, &album);
            self.prev_tl_sig = self.last_tl_sig.take();
            self.stale_until = self.prev_tl_sig.map(|_| now + STALE_TIMELINE_WINDOW);
            self.track_key = key;
            self.track_artist = artist.clone();
            self.track_album = album.clone();
            self.thumbs.on_track_changed(now, may_share);
        }

        if fetched && self.thumbs.should_read(track_changed, props_changed) {
            let art = self.props.as_ref().and_then(|p| read_thumbnail(&p.raw));
            self.thumbs.apply(art, now);
        }

        if self.stale_until.is_some_and(|u| now >= u) {
            self.prev_tl_sig = None;
            self.stale_until = None;
        }
        let (is_playing, rate) = read_playback(session);
        let (shuffle, repeat) = read_modes(session);
        let raw = read_timeline(session);
        let stale = raw.is_some_and(|t| is_stale_timeline(self.prev_tl_sig, t.position, t.end));
        if let Some(t) = raw.filter(|_| !stale) {
            self.prev_tl_sig = None;
            self.stale_until = None;
            self.last_tl_sig = Some((t.position, t.end));
        }
        let pos = resolve_position(raw, SystemTime::now(), stale);

        let art = self.thumbs.current();
        let np = NowPlaying {
            title,
            artist,
            album,
            duration: pos.duration,
            elapsed: pos.elapsed,
            timestamp: pos.timestamp,
            playback_rate: rate,
            is_playing,
            bundle_id: id.to_owned(),
            artwork: art.map(|a| Arc::clone(&a.bytes)),
            artwork_id: art.map(|a| a.id.clone()),
            shuffle,
            repeat,
        };
        self.publish(Some(np));
        // The other timers' passes (artwork retry, stale window) prove nothing either way.
        if self.woke != Woke::Other {
            self.trust.observe(id, self.woke == Woke::Event, self.changed);
        }

        let retry = self.thumbs.next_retry_in(now);
        let stale = self.stale_until.map(|u| u.saturating_duration_since(now));
        let net = is_playing.then(|| self.trust.safety_net(id));
        self.wake_after(net, retry, stale)
    }
}

/// Time until the next timed wake-up (`None` = sleep until an event): the
/// soonest of the safety-net resync (`Some` only while the selected session
/// plays), the artwork retry and the stale-timeline window, never below
/// [`MIN_WAIT`].
fn next_wake(safety_net: Option<Duration>, art_retry: Option<Duration>, stale_window: Option<Duration>) -> Option<Duration> {
    [safety_net, art_retry, stale_window]
        .into_iter()
        .flatten()
        .min()
        .map(|wait| wait.max(MIN_WAIT))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NET: Option<Duration> = Some(SAFETY_NET);

    #[test]
    fn safety_net_runs_only_while_playing() {
        assert_eq!(next_wake(NET, None, None), Some(SAFETY_NET));
        assert_eq!(next_wake(None, None, None), None);
    }

    #[test]
    fn short_timers_still_run_when_not_playing() {
        let retry = Duration::from_secs(1);
        assert_eq!(next_wake(None, Some(retry), None), Some(retry));
        let window = Duration::from_millis(1500);
        assert_eq!(next_wake(None, None, Some(window)), Some(window));
        assert_eq!(next_wake(None, Some(retry), Some(window)), Some(retry));
    }

    #[test]
    fn the_soonest_timer_wins_while_playing() {
        let retry = Duration::from_secs(1);
        assert_eq!(next_wake(NET, Some(retry), None), Some(retry));
        // A timer further out than the safety net does not delay it.
        assert_eq!(next_wake(NET, Some(Duration::from_secs(60)), None), Some(SAFETY_NET));
    }

    #[test]
    fn a_due_timer_never_busy_loops() {
        assert_eq!(next_wake(NET, Some(Duration::ZERO), None), Some(MIN_WAIT));
        assert_eq!(next_wake(None, None, Some(Duration::from_millis(5))), Some(MIN_WAIT));
    }

    #[test]
    fn a_session_starts_on_the_short_safety_net() {
        let t = Trust::default();
        assert_eq!(t.safety_net("spotify"), SAFETY_NET);
    }

    #[test]
    fn reliable_events_stretch_the_safety_net() {
        let mut t = Trust::default();
        // An event reported the track; resyncs then find nothing new.
        t.observe("spotify", true, true);
        for _ in 0..TRUST_CLEAN_RESYNCS - 1 {
            t.observe("spotify", false, false);
            assert_eq!(t.safety_net("spotify"), SAFETY_NET);
        }
        t.observe("spotify", false, false);
        assert_eq!(t.safety_net("spotify"), SAFETY_NET_TRUSTED);
        // Only for that session.
        assert_eq!(t.safety_net("chrome"), SAFETY_NET);
    }

    #[test]
    fn clean_resyncs_without_an_event_prove_nothing() {
        let mut t = Trust::default();
        // Events that changed nothing (a command's refresh) don't count.
        t.observe("app", true, false);
        for _ in 0..10 {
            t.observe("app", false, false);
        }
        assert_eq!(t.safety_net("app"), SAFETY_NET);
    }

    #[test]
    fn a_missed_event_keeps_the_short_safety_net() {
        let mut t = Trust::default();
        t.observe("chrome", true, true);
        // A resync found a change no event had reported.
        t.observe("chrome", false, true);
        for _ in 0..10 {
            t.observe("chrome", false, false);
            t.observe("chrome", true, true);
        }
        assert_eq!(t.safety_net("chrome"), SAFETY_NET);
        // Another session starts over.
        t.observe("spotify", true, true);
        for _ in 0..TRUST_CLEAN_RESYNCS {
            t.observe("spotify", false, false);
        }
        assert_eq!(t.safety_net("spotify"), SAFETY_NET_TRUSTED);
    }
}
