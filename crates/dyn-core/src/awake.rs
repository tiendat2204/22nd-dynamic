//! Keep Awake: hold off idle sleep (and the display going dark) until turned off or for a
//! while (`keep-awake`, `keep-awake:60`).
//!
//! [`Holder`] is the platform-neutral part: one thread per "on" period owns the platform's
//! guard (an IOPMAssertion, a Windows power request), waits for a new deadline or the end of
//! the current one, then drops the guard. Every change is reported as `Event::KeepAwake`.

use crate::{Event, EventSink};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

/// The longest "for a while": a day.
pub const MAX_MINUTES: u32 = 24 * 60;

/// Whether Keep Awake is on, and until when (`None` = until turned off).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeepAwakeState {
    pub on: bool,
    pub until: Option<SystemTime>,
}

/// What a `keep-awake…` action asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepAwakeRequest {
    Toggle,
    On,
    Off,
    /// On for this many minutes (1..=[`MAX_MINUTES`]).
    For(u32),
}

impl KeepAwakeRequest {
    /// `keep-awake` (toggle), `keep-awake:on`, `keep-awake:off`, `keep-awake:toggle`,
    /// `keep-awake:<minutes>`; anything else is `None`.
    pub fn parse(action: &str) -> Option<KeepAwakeRequest> {
        let rest = action.strip_prefix("keep-awake")?;
        if rest.is_empty() {
            return Some(Self::Toggle);
        }
        match rest.strip_prefix(':')?.trim() {
            "toggle" => Some(Self::Toggle),
            "on" => Some(Self::On),
            "off" => Some(Self::Off),
            n => n.parse::<u32>().ok().filter(|m| *m > 0).map(|m| Self::For(m.min(MAX_MINUTES))),
        }
    }

    /// `(on, minutes)` to apply when Keep Awake is `currently_on`.
    pub fn resolve(self, currently_on: bool) -> (bool, Option<u32>) {
        match self {
            Self::Toggle => (!currently_on, None),
            Self::On => (true, None),
            Self::Off => (false, None),
            Self::For(m) => (true, Some(m)),
        }
    }
}

type Deadline = Option<Instant>;

/// Runs the guard thread and reports [`KeepAwakeState`] changes.
pub struct Holder {
    sink: EventSink,
    state: Arc<Mutex<KeepAwakeState>>,
    running: Option<(Sender<Deadline>, JoinHandle<()>)>,
}

impl Holder {
    pub fn new(sink: EventSink) -> Holder {
        Holder { sink, state: Arc::default(), running: None }
    }

    pub fn state(&self) -> KeepAwakeState {
        *self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// On (`minutes`: `None` = until turned off) or off. `acquire` takes the platform guard on
    /// the holder thread (only when a new "on" period starts); dropping the guard releases it.
    /// A guard that cannot be taken reports "off".
    pub fn set<G: 'static>(
        &mut self,
        on: bool,
        minutes: Option<u32>,
        acquire: impl FnOnce() -> Option<G> + Send + 'static,
    ) {
        if !on {
            if let Some((tx, h)) = self.running.take() {
                drop(tx);
                let _ = h.join();
            }
            self.publish(KeepAwakeState::default());
            return;
        }
        let minutes = minutes.map(|m| m.clamp(1, MAX_MINUTES));
        let span = minutes.map(|m| Duration::from_secs(u64::from(m) * 60));
        let deadline = span.map(|d| Instant::now() + d);
        let until = span.map(|d| SystemTime::now() + d);
        // A thread whose time ran out has dropped its receiver: the send fails, start anew.
        if let Some((tx, _)) = self.running.as_ref() {
            if tx.send(deadline).is_ok() {
                self.publish(KeepAwakeState { on: true, until });
                return;
            }
        }
        if let Some((_, h)) = self.running.take() {
            let _ = h.join();
        }
        let (tx, rx) = mpsc::channel();
        let (state, sink) = (self.state.clone(), self.sink.clone());
        // Published before the thread can expire, so "on" always precedes its "off".
        self.publish(KeepAwakeState { on: true, until });
        let spawned = std::thread::Builder::new()
            .name("dyn-keep-awake".into())
            .spawn(move || hold(rx, deadline, acquire, state, sink));
        match spawned {
            Ok(h) => self.running = Some((tx, h)),
            Err(_) => self.publish(KeepAwakeState::default()),
        }
    }

    fn publish(&self, s: KeepAwakeState) {
        let changed = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::replace(&mut *st, s) != s
        };
        if changed {
            (self.sink)(Event::KeepAwake(s));
        }
    }
}

impl Drop for Holder {
    /// Releases the guard (and joins its thread) without reporting.
    fn drop(&mut self) {
        if let Some((tx, h)) = self.running.take() {
            drop(tx);
            let _ = h.join();
        }
    }
}

fn hold<G>(
    rx: Receiver<Deadline>,
    mut deadline: Deadline,
    acquire: impl FnOnce() -> Option<G>,
    state: Arc<Mutex<KeepAwakeState>>,
    sink: EventSink,
) {
    let Some(guard) = acquire() else {
        expire(&state, &sink);
        return;
    };
    loop {
        let next = match deadline {
            Some(d) => rx.recv_timeout(d.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match next {
            Ok(d) => deadline = d,
            // Turned off: `set` reports it.
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                drop(rx);
                drop(guard);
                expire(&state, &sink);
                return;
            }
        }
    }
    drop(guard);
}

/// The time ran out (or the guard failed): report "off" unless it already is.
fn expire(state: &Mutex<KeepAwakeState>, sink: &EventSink) {
    let was_on = std::mem::take(&mut *state.lock().unwrap_or_else(|e| e.into_inner())).on;
    if was_on {
        sink(Event::KeepAwake(KeepAwakeState::default()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI32, Ordering};

    #[test]
    fn actions_parse() {
        use KeepAwakeRequest::*;
        assert_eq!(KeepAwakeRequest::parse("keep-awake"), Some(Toggle));
        assert_eq!(KeepAwakeRequest::parse("keep-awake:60"), Some(For(60)));
        assert_eq!(KeepAwakeRequest::parse("keep-awake:on"), Some(On));
        assert_eq!(KeepAwakeRequest::parse("keep-awake:off"), Some(Off));
        assert_eq!(KeepAwakeRequest::parse("keep-awake:toggle"), Some(Toggle));
        assert_eq!(KeepAwakeRequest::parse("keep-awake:99999"), Some(For(MAX_MINUTES)));
        assert_eq!(KeepAwakeRequest::parse("keep-awake:0"), None);
        assert_eq!(KeepAwakeRequest::parse("keep-awake:x"), None);
        assert_eq!(KeepAwakeRequest::parse("keep-awakeX"), None);
        assert_eq!(KeepAwakeRequest::parse("toggle"), None);
        assert_eq!(Toggle.resolve(true), (false, None));
        assert_eq!(Toggle.resolve(false), (true, None));
        assert_eq!(For(30).resolve(true), (true, Some(30)));
    }

    /// Counts live guards.
    struct Guard(Arc<AtomicI32>);
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    fn acquire(live: &Arc<AtomicI32>) -> impl FnOnce() -> Option<Guard> + Send + 'static {
        let l = live.clone();
        move || {
            l.fetch_add(1, Ordering::SeqCst);
            Some(Guard(l))
        }
    }

    fn holder() -> (Holder, Arc<Mutex<Vec<KeepAwakeState>>>) {
        let seen: Arc<Mutex<Vec<KeepAwakeState>>> = Arc::default();
        let s = seen.clone();
        let h = Holder::new(Arc::new(move |e| {
            if let Event::KeepAwake(k) = e {
                s.lock().unwrap().push(k);
            }
        }));
        (h, seen)
    }

    fn wait(cond: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(3);
        while !cond() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn on_then_off_takes_and_releases_one_guard() {
        let live = Arc::new(AtomicI32::new(0));
        let (mut h, seen) = holder();
        h.set(true, None, acquire(&live));
        wait(|| live.load(Ordering::SeqCst) == 1);
        assert_eq!(live.load(Ordering::SeqCst), 1);
        assert!(h.state().on && h.state().until.is_none());
        // Already on: a new deadline, the same guard.
        h.set(true, Some(60), acquire(&live));
        assert!(h.state().until.is_some());
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(live.load(Ordering::SeqCst), 1);
        h.set(false, None, acquire(&live));
        assert_eq!(live.load(Ordering::SeqCst), 0, "released before set returns");
        let s = seen.lock().unwrap();
        assert_eq!(s.len(), 3);
        assert!(s[0].on && s[0].until.is_none() && s[1].on && s[1].until.is_some() && !s[2].on);
    }

    #[test]
    fn the_deadline_turns_it_off_and_reports_once() {
        let live = Arc::new(AtomicI32::new(0));
        let (mut h, seen) = holder();
        h.set(true, None, acquire(&live));
        wait(|| live.load(Ordering::SeqCst) == 1);
        // Expire right away: a deadline in the past is what a 0-minute span would give.
        if let Some((tx, _)) = h.running.as_ref() {
            tx.send(Some(Instant::now())).unwrap();
        }
        wait(|| !h.state().on);
        wait(|| live.load(Ordering::SeqCst) == 0);
        assert_eq!(live.load(Ordering::SeqCst), 0);
        assert_eq!(seen.lock().unwrap().iter().filter(|s| !s.on).count(), 1);
        // Off again (already off): nothing new.
        h.set(false, None, acquire(&live));
        assert_eq!(seen.lock().unwrap().iter().filter(|s| !s.on).count(), 1);
        // On again after expiry: a fresh period.
        h.set(true, None, acquire(&live));
        wait(|| live.load(Ordering::SeqCst) == 1);
        assert!(h.state().on);
        drop(h);
        assert_eq!(live.load(Ordering::SeqCst), 0, "drop releases");
    }

    #[test]
    fn a_guard_that_fails_reports_off() {
        let (mut h, seen) = holder();
        h.set(true, None, || None::<()>);
        wait(|| !h.state().on);
        let s = seen.lock().unwrap();
        assert_eq!(s.len(), 2);
        assert!(s[0].on && !s[1].on);
    }
}
