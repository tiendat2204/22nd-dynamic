//! Glue between feature crates (background threads) and the island (main thread).
//!
//! Every feature crate publishes `dyn_core::Event`s through a sink that hops to
//! the main queue; `handle` folds them into `State` and pushes a `Display` to
//! the island. Nothing here polls while idle: lyrics are scheduled exactly at
//! the next line, the progress bar ticks only while expanded and playing.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use dyn_core::activity::{self as arb, Arbiter, Kind, Shown, Slot};
use dyn_core::clock::LyricClock;
use dyn_core::{
    active_line, AudioState, BluetoothEvent, Event, EventSink, HudKind, HudState, LyricLine,
    MediaCommand, NowPlaying, PowerState,
};
use dyn_mac_hud::HudInterceptor;
use dyn_lyrics::LyricsService;
use dyn_media::{ArtDecision, ArtworkGate, MediaController, MusicGuard};
use dyn_mac_system::SystemMonitor;
use objc2::rc::Retained;
use objc2::AllocAnyThread;
use objc2_app_kit::NSImage;
use objc2_foundation::NSData;

use crate::island::{self, Activity, Bubble, Display};

#[derive(Default)]
struct State {
    media: Option<MediaController>,
    lyrics: Option<Arc<LyricsService>>,
    /// Lyric requests in order: a video-id lookup still running for an older
    /// track must not request after a newer one ([`request_lyrics`]).
    lyric_gen: Arc<Mutex<u64>>,
    /// The last YouTube video id found: (track key, id).
    video_id: Arc<Mutex<Option<(String, String)>>>,
    system: Option<SystemMonitor>,
    hud: Option<HudInterceptor>,
    _observers: Vec<Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>>,
    now: Option<NowPlaying>,
    /// Latest unfiltered sample from the media source (re-filtered when the
    /// music guard expires or Web Browsing Mode is toggled).
    raw_now: Option<NowPlaying>,
    /// Last track seen (survives `None` gaps) — the artwork gate compares against it.
    last_track: Option<NowPlaying>,
    /// Id of the artwork currently shown.
    artwork_id: Option<String>,
    artwork: Option<Retained<NSImage>>,
    /// Artwork hidden by the stale gate, kept in case it is accepted again.
    stale_art: Option<(String, Retained<NSImage>)>,
    art_gate: ArtworkGate,
    /// Keeps real music on screen while browser clips grab "now playing".
    guard: MusicGuard,
    /// Monotonic playback position for lyrics and the progress bar.
    clock: LyricClock,
    accent: Option<(f64, f64, f64)>,
    /// Lyrics for `lyrics_key` (a `NowPlaying::track_key`).
    lyrics_key: String,
    lines: Arc<Vec<LyricLine>>,
    lyric: Option<String>,
    /// Lines after `lyric` for a multi-line lyric pill (only meaningful while `lyric` is set).
    lyric_next: Vec<String>,
    /// The active line's translation (`lyrics.show_translation`).
    translation: Option<String>,
    /// The expanded lyric area: previous / next lines, the active line's
    /// index and its karaoke fill (`Transition::Karaoke`).
    lyric_area: LyricArea,
    power: Option<PowerState>,
    load: Option<dyn_core::LoadSample>,
    privacy: dyn_core::PrivacyState,
    /// CPU/RAM sampling currently requested from the system monitor.
    load_on: bool,
    audio: Option<AudioState>,
    /// Last battery (percent) of each connected Bluetooth audio device, by
    /// name: the output picker's type line ("Bluetooth · 82%"). Read when it
    /// connects (or at launch), not live.
    bt_battery: std::collections::HashMap<String, u8>,
    /// Which activities show, attached and in the bubble (`dyn_core::activity`).
    arbiter: Arbiter<Activity>,
    /// An arrival the island has not finished showing (see `consume`).
    fresh: Option<Fresh>,
    /// Side by side (`island.multi_activity` = Pair): the sticky sides of
    /// the two activities sharing the island (`dyn_core::pair`).
    pair: dyn_core::pair::PairState,
    /// Web Browsing Mode: hide short social / web clips.
    web_filter: bool,
    lyrics_enabled: bool,
    /// "Replace system HUD" as last applied (the interceptor is restarted when it changes).
    hud_replace: bool,
    sink: Option<EventSink>,
    // ---- Wave C (`crate::glance`)
    /// The "Up Next" line while the peek shows.
    peek: Option<String>,
    /// Next / previous last pressed on the island (no peek right after).
    user_skip_at: Option<Instant>,
    /// Downloads in flight (`system.downloads`), the progress pill's arbiter
    /// entry and what it shows, and the last finished file (its card's click).
    downloads: crate::glance::DownloadBoard,
    download_entry: Option<(u64, crate::glance::DownloadShown)>,
    last_download: Option<PathBuf>,
    /// The latest weather (`weather.*`) and the city it was asked for.
    weather: Option<crate::glance::WeatherSeen>,
    /// The per-app mixer's latest apps (`Event::Mixer`).
    mixer: Option<dyn_core::mixer::MixerState>,
    /// The latest AI quota reading per provider (`ai_quota.*`; Claude, Codex).
    quota: [Option<dyn_core::quota::QuotaReading>; 2],
}

thread_local! {
    static STATE: RefCell<State> =
        RefCell::new(State { web_filter: true, lyrics_enabled: true, ..Default::default() });
    /// Generation counters cancel stale scheduled callbacks.
    static LYRIC_GEN: Cell<u64> = const { Cell::new(0) };
    static ACTIVITY_GEN: Cell<u64> = const { Cell::new(0) };
    /// Epoch of the arbiter's clock (`clock`).
    static EPOCH: Instant = Instant::now();
    static ART_GEN: Cell<u64> = const { Cell::new(0) };
    static GUARD_GEN: Cell<u64> = const { Cell::new(0) };
    static PEEK_GEN: Cell<u64> = const { Cell::new(0) };
}

/// Sink that hops every event onto the main queue.
fn main_sink() -> EventSink {
    Arc::new(|ev: Event| {
        dispatch2::DispatchQueue::main().exec_async(move || handle(ev));
    })
}

pub fn start() {
    // System alerts are derived / gated on the way in (`backends`).
    let sink = crate::backends::start(main_sink());
    let media = MediaController::start(sink.clone());
    let lyrics = LyricsService::new(cache_dir(), sink.clone());
    let system = SystemMonitor::start(sink.clone());
    let replace_hud = crate::settings::read(|c| c.system.replace_system_hud);
    let (hud, _swallowing) = start_hud(sink.clone(), replace_hud);
    if let Some(h) = hud.as_ref() {
        h.set_caps_lock_hud(crate::settings::read(|c| c.system.system_huds));
    }
    let observers = observe_fullscreen();
    crate::meeting::observe_clock();
    crate::widgets::timer::set_on_update(refresh);
    crate::widgets::timer::set_on_finish(|| {
        if dyn_core::focus::current().sounds {
            crate::widgets::timer::play_finish_sound();
        }
        show_activity(
            Kind::FocusDone,
            Activity {
                icon: "checkmark.circle.fill".into(),
                text: crate::settings::t("island.focus.done").into(),
                level: None,
                tint: dyn_style::look::SYSTEM_ORANGE,
                // The alert card (Rex: Done), its glyph wiggling for attention.
                status: Some(dyn_style::status::Status::Done),
                effect: Some(dyn_style::symbol::SymbolEffect::Wiggle),
                ..Default::default()
            },
        );
    });
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.media = Some(media);
        s.lyrics = Some(Arc::new(lyrics));
        s.system = Some(system);
        s.hud = hud;
        s.hud_replace = replace_hud;
        s.sink = Some(sink);
        s._observers = observers;
    });
    // After `media` is in place: the players' launches / quits and their own
    // change notifications drive the media fallback (no `pgrep` polling).
    let players = observe_players();
    STATE.with(|s| s.borrow_mut()._observers.extend(players));
    crate::dev::start(main_sink());
    start_focus();
    arm_progress();
}

// ---------------------------------------------------------------- focus

thread_local! {
    /// The Focus filter's last values (`dyn_focus`).
    static FOCUS_FILTER: Cell<dyn_focus::FocusFilterState> = const { Cell::new(dyn_focus::FocusFilterState::INACTIVE) };
}

/// Listen for the island's Focus filter (System Settings › Focus): the system calls us
/// when a Focus with it turns on / off; no polling.
fn start_focus() {
    let has = dyn_focus::start(|f| dispatch2::DispatchQueue::main().exec_async(move || on_focus_filter(f)));
    if !has {
        dyn_core::focus::set_system_focus(None);
    }
}

fn on_focus_filter(f: dyn_focus::FocusFilterState) {
    FOCUS_FILTER.with(|c| c.set(f));
    dyn_core::focus::set_system_focus(Some(f.is_active()));
    on_settings(&crate::settings::current());
    crate::settings::refresh_studio();
}

/// Put the quiet layer in force: the filter's values (the Studio preset fills unset ones).
fn apply_quiet(cfg: &crate::settings::Config) {
    let f = FOCUS_FILTER.with(Cell::get);
    let layer = if cfg.focus.follow_system { f.layer(&cfg.focus.layer()) } else { dyn_core::focus::QuietLayer::OFF };
    if dyn_core::focus::set_current(layer) {
        eprintln!("22nd Dynamic: quiet layer {layer:?}");
    }
}

/// Start the HUD interceptor. Replacing the system HUD needs Accessibility to
/// swallow keys; otherwise (or when the setting is off) it only mirrors changes.
fn start_hud(sink: EventSink, replace: bool) -> (Option<HudInterceptor>, bool) {
    let swallow = replace && dyn_mac_hud::accessibility_trusted(true);
    match HudInterceptor::start(sink.clone(), swallow) {
        Ok(h) => (Some(h), swallow),
        Err(_) if swallow => match HudInterceptor::start(sink, false) {
            Ok(h) => (Some(h), false),
            Err(e) => {
                eprintln!("22nd Dynamic: HUD disabled: {e}");
                (None, false)
            }
        },
        Err(e) => {
            eprintln!("22nd Dynamic: HUD disabled: {e}");
            (None, false)
        }
    }
}

thread_local! {
    /// Nobody sees the screen: the displays are asleep, or the user's session
    /// is in the background (fast user switching). The hot-process sampler
    /// pauses (nobody sees its alert), as do the AI quota feeder, the media
    /// fallback's quick reads and the lyric timer.
    static SCREENS_ASLEEP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Why: (displays asleep, session in the background).
    static AWAY: Cell<(bool, bool)> = const { Cell::new((false, false)) };
}

/// The hot-process sampler runs only while its alert is on and the displays are awake.
fn sync_hot_process(cfg: &crate::settings::Config) {
    let on = cfg.hot_process.enabled && !SCREENS_ASLEEP.with(|a| a.get());
    STATE.with(|s| {
        if let Some(m) = s.borrow().system.as_ref() {
            m.set_hot_process(on.then(|| cfg.hot_process.config()));
        }
    });
}

/// Displays slept / woke (`display`), or the session went to the background /
/// came back: pause / resume what only matters while someone looks.
fn set_away(display: bool, away: bool) {
    let mut a = AWAY.with(Cell::get);
    if display {
        a.0 = away;
    } else {
        a.1 = away;
    }
    AWAY.with(|c| c.set(a));
    let asleep = a.0 || a.1;
    if SCREENS_ASLEEP.with(|c| c.replace(asleep)) != asleep {
        crate::backends::set_awake(!asleep);
        crate::settings::read(sync_hot_process);
        sync_seen();
    }
}

thread_local! {
    /// The island is on screen (not hidden for a fullscreen app / by the user).
    static ISLAND_SHOWN: Cell<bool> = const { Cell::new(true) };
    /// Bundle ids of the scriptable players running (`observe_players`).
    static PLAYERS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Someone can see the island: it is on screen and the displays are awake.
fn seen() -> bool {
    ISLAND_SHOWN.with(Cell::get) && !SCREENS_ASLEEP.with(Cell::get)
}

/// The island went off screen or came back (`Island::sync_hidden`).
pub fn island_shown(shown: bool) {
    if ISLAND_SHOWN.with(|c| c.replace(shown)) != shown {
        sync_seen();
    }
}

/// What runs only while the island can be seen: the media fallback reads
/// quickly, and the lyric line timer (restarted at the current line).
fn sync_seen() {
    let seen = seen();
    STATE.with(|s| {
        if let Some(m) = s.borrow().media.as_ref() {
            m.set_visible(seen);
        }
    });
    // Hidden: `schedule_lyrics` stops re-arming; shown: the current line.
    schedule_lyrics();
}

/// Spotify / Music: their launches and quits tell the media fallback which
/// run (it then never runs `pgrep`, nor reads while none runs), and their
/// own playback notifications make it read at once.
fn observe_players() -> Vec<Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>> {
    use objc2_app_kit::{NSRunningApplication, NSWorkspace, NSWorkspaceApplicationKey, NSWorkspaceDidLaunchApplicationNotification, NSWorkspaceDidTerminateApplicationNotification};
    use objc2_foundation::{NSDistributedNotificationCenter, NSNotification, NSOperationQueue, NSString};
    let scriptable = |b: &str| MediaController::scriptable_players().any(|p| p == b);
    let running: Vec<String> = NSWorkspace::sharedWorkspace()
        .runningApplications()
        .iter()
        .filter_map(|a| a.bundleIdentifier())
        .map(|b| b.to_string())
        .filter(|b| scriptable(b))
        .collect();
    PLAYERS.with(|p| *p.borrow_mut() = running);
    push_players();
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    let mut out = Vec::new();
    for (name, launched) in unsafe { [(NSWorkspaceDidLaunchApplicationNotification, true), (NSWorkspaceDidTerminateApplicationNotification, false)] } {
        let block = block2::RcBlock::new(move |n: std::ptr::NonNull<NSNotification>| {
            // SAFETY: the notification is live for the block's call.
            let n = unsafe { n.as_ref() };
            let bundle = n
                .userInfo()
                .and_then(|info| unsafe { info.objectForKey(NSWorkspaceApplicationKey) })
                .and_then(|a| a.downcast::<NSRunningApplication>().ok())
                .and_then(|a| a.bundleIdentifier())
                .map(|b| b.to_string());
            let Some(bundle) = bundle.filter(|b| MediaController::scriptable_players().any(|p| p == b)) else { return };
            PLAYERS.with(|p| {
                let mut p = p.borrow_mut();
                p.retain(|b| *b != bundle);
                if launched {
                    p.push(bundle);
                }
            });
            push_players();
        });
        out.push(unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block) });
    }
    let poke = block2::RcBlock::new(|_n: std::ptr::NonNull<NSNotification>| {
        STATE.with(|s| {
            if let Some(m) = s.borrow().media.as_ref() {
                m.poke();
            }
        });
    });
    let distributed = NSDistributedNotificationCenter::defaultCenter();
    let main = NSOperationQueue::mainQueue();
    for name in ["com.spotify.client.PlaybackStateChanged", "com.apple.Music.playerInfo"] {
        let name = NSString::from_str(name);
        out.push(unsafe { distributed.addObserverForName_object_queue_usingBlock(Some(&name), None, Some(&main), &poke) });
    }
    out
}

/// Hand the running players to the media fallback.
fn push_players() {
    let running = PLAYERS.with(|p| p.borrow().clone());
    STATE.with(|s| {
        if let Some(m) = s.borrow().media.as_ref() {
            m.set_players_running(&running);
        }
    });
}

/// Apply Studio settings that live in the controller (called at launch and on change).
pub fn on_settings(cfg: &crate::settings::Config) {
    apply_quiet(cfg);
    crate::backends::apply(cfg);
    // The hot process sampler runs only while its alert is on.
    sync_hot_process(cfg);
    crate::dev::on_settings(cfg);
    crate::agents::apply(cfg);
    crate::update::on_settings(cfg);
    if !cfg.system.downloads {
        clear_downloads();
    }
    let (relyric, restart_hud, refilter) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let refilter = s.web_filter != cfg.media.web_browsing_mode;
        s.web_filter = cfg.media.web_browsing_mode;
        // A Focus can hold the lyrics back (`dyn_core::focus`) without changing the setting.
        let lyrics_on = cfg.lyrics.enabled && dyn_core::focus::current().lyrics;
        let relyric = s.lyrics_enabled != lyrics_on;
        s.lyrics_enabled = lyrics_on;
        if relyric {
            s.lines = Arc::new(Vec::new());
            s.lyric = None;
            s.lyrics_key.clear();
        }
        let restart = s.sink.is_some() && cfg.system.replace_system_hud != s.hud_replace;
        // The last CPU / RAM sample stays even with the idle pill's CPU & RAM
        // off: the System page opens on it instead of "—" (the idle status
        // only shows it while `show_cpu_ram` is on, see `refresh`).
        (relyric, restart.then(|| s.sink.clone()).flatten(), refilter && s.sink.is_some())
    });
    if refilter {
        // Apply the new Web Browsing Mode to what is playing right now.
        let raw = STATE.with(|s| s.borrow().raw_now.clone());
        on_now_playing(raw);
    }
    if let Some(sink) = restart_hud {
        // Stop the old tap before starting the new one.
        STATE.with(|s| s.borrow_mut().hud = None);
        let (hud, _swallowing) = start_hud(sink, cfg.system.replace_system_hud);
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.hud = hud;
            s.hud_replace = cfg.system.replace_system_hud;
        });
    }
    // The Caps Lock HUD (`system.system_huds`; also after a restart above).
    STATE.with(|s| {
        if let Some(h) = s.borrow().hud.as_ref() {
            h.set_caps_lock_hud(cfg.system.system_huds);
        }
    });
    if relyric && STATE.with(|s| s.borrow().lyrics_enabled) {
        if let Some(n) = STATE.with(|s| s.borrow().now.clone()) {
            request_lyrics(&n);
        }
    }
    crate::meeting::on_settings(cfg);
    schedule_lyrics();
    refresh();
}

/// Re-check "is a fullscreen app frontmost?" when the active app or Space changes.
fn observe_fullscreen() -> Vec<Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>> {
    use objc2_app_kit::{NSWorkspace, NSWorkspaceActiveSpaceDidChangeNotification, NSWorkspaceDidActivateApplicationNotification};
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    let block = block2::RcBlock::new(|_n: std::ptr::NonNull<objc2_foundation::NSNotification>| {
        // Fullscreen transitions animate; check once they settle.
        island::dispatch_after(0.6, || handle(Event::Fullscreen(dyn_mac_system::is_fullscreen_app_active())));
    });
    let names = unsafe { [NSWorkspaceDidActivateApplicationNotification, NSWorkspaceActiveSpaceDidChangeNotification] };
    let mut out: Vec<_> = names
        .iter()
        .map(|name| unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block) })
        .collect();
    // The AI quota feeder, the hot-process sampler and the media fallback's
    // quick reads pause while the displays sleep or the session is switched away.
    use objc2_app_kit::{
        NSWorkspaceScreensDidSleepNotification, NSWorkspaceScreensDidWakeNotification, NSWorkspaceSessionDidBecomeActiveNotification,
        NSWorkspaceSessionDidResignActiveNotification,
    };
    let names = unsafe {
        [
            (NSWorkspaceScreensDidSleepNotification, true, true),
            (NSWorkspaceScreensDidWakeNotification, true, false),
            (NSWorkspaceSessionDidResignActiveNotification, false, true),
            (NSWorkspaceSessionDidBecomeActiveNotification, false, false),
        ]
    };
    for (name, display, away) in names {
        let b = block2::RcBlock::new(move |_n: std::ptr::NonNull<objc2_foundation::NSNotification>| set_away(display, away));
        out.push(unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &b) });
    }
    out
}

fn cache_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join("Library/Caches/22nd Dynamic/lyrics")
}

fn handle(ev: Event) {
    // A Focus holds some cards back (`dyn_core::focus`).
    let Some(ev) = dyn_core::focus::gate(ev, &dyn_core::focus::current()) else { return };
    match ev {
        Event::NowPlaying(np) => on_now_playing(np),
        Event::Lyrics(u) => {
            let matches = STATE.with(|s| {
                let s = s.borrow();
                s.lyrics_enabled && s.now.as_ref().is_some_and(|n| n.track_key() == u.track_key)
            });
            if matches {
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    s.lyrics_key = u.track_key;
                    s.lines = u.lines;
                });
                schedule_lyrics();
            }
        }
        Event::Power(p) => on_power(p),
        Event::Audio(a) => {
            let (bt_changed, rows_changed) = STATE.with(|s| {
                let mut s = s.borrow_mut();
                let was = s.audio.as_ref().is_some_and(|a| a.default_is_bluetooth());
                let now = a.default_is_bluetooth();
                // The picker lists the devices and slides the volume.
                let rows = s.audio.as_ref().map(|a| (a.picker_rows(), a.volume, a.muted)) != Some((a.picker_rows(), a.volume, a.muted));
                s.audio = Some(a);
                (was != now, rows)
            });
            // Switching to / from Bluetooth changes the lyric offset.
            if bt_changed {
                schedule_lyrics();
            }
            // The output picker lists the devices: follow adds / removes / the
            // default, and its slider the volume.
            if rows_changed {
                refresh();
            }
        }
        Event::Bluetooth(b) => on_bluetooth(b),
        Event::Hud(h) => on_hud(h),
        Event::Fullscreen(on) => {
            // Also hidden while Rex's Quick Terminal is down over the top edge.
            let hide = crate::dev::hide_for(on && crate::settings::read(|c| c.island.fullscreen_autohide));
            island::with(|i| i.set_suppressed(hide)).unwrap_or(())
        }
        Event::Privacy(p) => {
            // Name who just started capturing (a short pill), then the dots.
            if dyn_core::focus::allows(dyn_core::focus::Card::PrivacyCue) {
                crate::privacy_cue::on_state(&p);
            }
            STATE.with(|s| s.borrow_mut().privacy = p);
            refresh();
        }
        Event::Load(l) => {
            STATE.with(|s| s.borrow_mut().load = Some(l));
            refresh();
        }
        // Wired by the UI wave (device banner, visualizer bars, notification banners,
        // download activity).
        Event::Notice(n) => on_notice(&n),
        Event::Download(d) => on_download(&d),
        // The idle pill's cup, the System page row (the menu reads it as it opens).
        Event::KeepAwake(_) => {
            refresh();
            crate::settings::refresh_studio();
        }
        // The idle pill's glance and the System page's weather row.
        Event::Weather(w) => {
            let city = crate::settings::read(|c| c.weather.city.clone());
            STATE.with(|s| s.borrow_mut().weather = Some(crate::glance::WeatherSeen { city, now: w }));
            refresh();
            crate::settings::refresh_studio();
        }
        Event::Mixer(m) => {
            crate::backends::mixer_live(dyn_core::mixer::live_keys(&m));
            STATE.with(|s| s.borrow_mut().mixer = Some(m));
            refresh();
        }
        // The next meeting's countdown and card (`crate::meeting`).
        Event::Calendar(u) => crate::meeting::on_update(u),
        // The idle ring, the System page's rows and the Studio's status rows.
        Event::Quota(r) => {
            let i = r.provider as usize;
            // A refused login read has no windows but still has something to say.
            let keep = !r.windows.is_empty() || r.source == dyn_core::quota::Source::LoginRefused;
            STATE.with(|s| s.borrow_mut().quota[i] = keep.then_some(r));
            refresh();
            crate::settings::refresh_studio();
        }
        Event::Device(_) | Event::Spectrum(_) | Event::Notification(_) => {}
        Event::Hotkey(h) => crate::input::hotkey(h),
        Event::Dev(d) => crate::dev::on_dev(d),
        Event::Agent(a) => crate::agents::on_event(a),
        Event::HotProcess(a) => crate::hot::on_alert(&a),
    }
}

/// Feed an event as if a backend sent it (`--demo-mic`, `--demo-cam`).
pub(crate) fn demo_event(ev: Event) {
    handle(ev);
}

// ---------------------------------------------------------------- media

fn on_now_playing(np: Option<NowPlaying>) {
    let now = Instant::now();
    let mut peek_input = None;
    let (np, track_changed, recheck, guard_expiry) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.raw_now = np.clone();
        let raw_key = np.as_ref().map(|n| n.track_key());
        let np = if s.web_filter { s.guard.filter(np) } else { np };
        // Showing a held track instead of the raw sample: re-check when it ends.
        let holding = np.is_some() && np.as_ref().map(|n| n.track_key()) != raw_key;
        let guard_expiry = if holding { s.guard.expires_in() } else { None };
        let old_key = s.now.as_ref().map(|n| n.track_key());
        let new_key = np.as_ref().map(|n| n.track_key());
        // Nothing playing (`None`): the artwork is kept (the island hides it). If
        // the same track comes back, the gate says Keep and the cover is still there.
        if let Some(n) = &np {
            let last = s.last_track.take();
            let changed_for_art = last.as_ref().map(|l| l.track_key()) != Some(n.track_key());
            // "Up Next": the last track seen survives `None` gaps between tracks.
            peek_input = Some((
                crate::glance::PeekInput {
                    had_track: last.is_some(),
                    changed: changed_for_art,
                    playing: n.is_playing,
                    since_user_skip: s.user_skip_at.map(|t| t.elapsed().as_secs_f64()),
                    ..Default::default()
                },
                crate::glance::peek_text(&n.title, &n.artist),
            ));
            let d = s.art_gate.observe(last.as_ref(), n, changed_for_art, now);
            apply_art(&mut s, d, n);
            s.clock.observe(&n.track_key(), n.position_now(), n.playback_rate, n.is_playing, n.duration, now);
            s.last_track = Some(n.clone());
        }
        s.now = np.clone();
        let changed = old_key != new_key;
        if changed {
            s.lines = Arc::new(Vec::new());
            s.lyric = None;
            s.lyrics_key.clear();
        }
        (np, changed, s.art_gate.recheck_at(), guard_expiry)
    });
    schedule_guard_recheck(guard_expiry);
    if let Some((input, text)) = peek_input {
        if input.changed && dyn_core::focus::current().peeks {
            start_peek(input, text);
        }
    }
    if track_changed {
        if let Some(n) = &np {
            if STATE.with(|s| s.borrow().lyrics_enabled) {
                request_lyrics(n);
            }
        }
    }
    if let Some(at) = recheck {
        schedule_art_recheck(at);
    }
    push_artwork();
    schedule_lyrics();
    refresh();
}

/// A new track: show "Title · Artist" for `glance::PEEK_SECS` when
/// `glance::peeks` says so (island closed and on screen, not just skipped
/// from the island); any older peek ends either way. `refresh` follows.
fn start_peek(mut input: crate::glance::PeekInput, text: Option<String>) {
    let (expanded, hidden) = island::with(|i| (i.mode() == island::Mode::Expanded, i.hidden())).unwrap_or((true, true));
    input.expanded = expanded;
    input.hidden = hidden;
    let peek = text.filter(|_| crate::glance::peeks(input));
    let gen = PEEK_GEN.with(|g| {
        g.set(g.get() + 1);
        g.get()
    });
    let on = peek.is_some();
    STATE.with(|s| s.borrow_mut().peek = peek);
    if on {
        island::dispatch_after(crate::glance::PEEK_SECS, move || {
            if PEEK_GEN.with(|g| g.get()) == gen {
                STATE.with(|s| s.borrow_mut().peek = None);
                refresh();
            }
        });
    }
}

/// While the guard holds a track, nothing may arrive from the source (a clip
/// keeps playing): re-filter the latest raw sample once the held track ends.
fn schedule_guard_recheck(after: Option<std::time::Duration>) {
    let gen = GUARD_GEN.with(|g| {
        g.set(g.get() + 1);
        g.get()
    });
    let Some(after) = after else { return };
    island::dispatch_after(after.as_secs_f64() + 0.05, move || {
        if GUARD_GEN.with(|g| g.get()) == gen {
            let raw = STATE.with(|s| s.borrow().raw_now.clone());
            on_now_playing(raw);
        }
    });
}

/// Apply an artwork-gate decision to the shown artwork.
fn apply_art(s: &mut State, d: ArtDecision, n: &NowPlaying) {
    match d {
        ArtDecision::Keep => {}
        ArtDecision::Clear => {
            if let (Some(id), Some(img)) = (s.artwork_id.take(), s.artwork.take()) {
                s.stale_art = Some((id, img));
            }
            s.artwork_id = None;
            s.accent = None;
        }
        ArtDecision::Show(id) => {
            let image = match &n.artwork {
                Some(bytes) => decode_image(bytes),
                None => s.stale_art.take().filter(|(sid, _)| *sid == id).map(|(_, img)| img),
            };
            s.accent = image.as_deref().and_then(crate::tint::accent_for);
            s.artwork = image;
            s.artwork_id = Some(id);
        }
    }
}

/// Re-run the artwork gate once a held-back shared cover becomes acceptable.
fn schedule_art_recheck(at: Instant) {
    let gen = ART_GEN.with(|g| {
        g.set(g.get() + 1);
        g.get()
    });
    let secs = at.saturating_duration_since(Instant::now()).as_secs_f64() + 0.02;
    island::dispatch_after(secs, move || {
        if ART_GEN.with(|g| g.get()) != gen {
            return;
        }
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let Some(n) = s.now.clone() else { return };
            let d = s.art_gate.observe(Some(&n), &n, false, Instant::now());
            apply_art(&mut s, d, &n);
        });
        push_artwork();
        refresh();
    });
}

fn push_artwork() {
    let art = STATE.with(|s| s.borrow().artwork.clone());
    island::with(|i| i.set_artwork(art.as_deref()));
}

fn decode_image(bytes: &[u8]) -> Option<Retained<NSImage>> {
    let data = NSData::with_bytes(bytes);
    NSImage::initWithData(NSImage::alloc(), &data)
}

// ---------------------------------------------------------------- lyrics

/// Ask for the lyrics of `n`. A browser source first has the YouTube video
/// id of its front tab read with AppleScript on a helper thread (Chrome,
/// Safari, Arc, Edge, Brave, …; only when that tab shows the track), then
/// asks; the id is remembered for the track. A lookup that finishes after a
/// newer request stays silent.
fn request_lyrics(n: &NowPlaying) {
    let Some((lyrics, gen, cache)) = STATE.with(|s| {
        let s = s.borrow();
        s.lyrics.clone().map(|l| (l, s.lyric_gen.clone(), s.video_id.clone()))
    }) else {
        return;
    };
    let key = n.track_key();
    let mine = {
        let mut g = gen.lock().unwrap_or_else(|e| e.into_inner());
        *g += 1;
        *g
    };
    let known = cache.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|(k, _)| *k == key).map(|(_, id)| id.clone());
    // Browser sessions ask as a video: without an id (Firefox, Automation
    // denied, tab not in front) that is the text search fallback.
    let browser = dyn_media::is_browser(&n.bundle_id);
    let scriptable = dyn_media::youtube::front_tab_script(&n.bundle_id).is_some();
    if known.is_some() || !scriptable {
        if browser {
            lyrics.request_video(n, known.as_deref());
        } else {
            lyrics.request_with_video_id(n, known.as_deref());
        }
        return;
    }
    let (np, fallback) = (n.clone(), lyrics.clone());
    let spawned = std::thread::Builder::new().name("dyn-video-id".into()).spawn(move || {
        let id = dyn_media::youtube::browser_video_id(&np.bundle_id, &np.title);
        if let Some(id) = &id {
            *cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((np.track_key(), id.clone()));
        }
        let g = gen.lock().unwrap_or_else(|e| e.into_inner());
        if *g == mine {
            lyrics.request_video(&np, id.as_deref());
        }
    });
    if spawned.is_err() {
        fallback.request_video(n, None);
    }
}

/// The expanded lyric area's share of the lyric state.
#[derive(Default)]
struct LyricArea {
    prev: Option<String>,
    after: Option<String>,
    idx: Option<usize>,
    karaoke: Option<dyn_core::karaoke::LineFill>,
}

/// Show the active lyric line and schedule a wake-up exactly at the next one.
fn schedule_lyrics() {
    lyric_step(true);
}

/// Find the current lyric line and arm a one-shot for the next one. `full`:
/// a full refresh (track / lyrics / settings changed); the line timer's own
/// steps redraw only the lyric parts (`Island::set_lyric`). While nobody can
/// see the island (hidden, displays asleep) no timer runs; `sync_seen`
/// restarts it at the current line.
fn lyric_step(full: bool) {
    let gen = LYRIC_GEN.with(|g| {
        g.set(g.get() + 1);
        g.get()
    });
    let next_in = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.translation = None;
        s.lyric_area = LyricArea::default();
        let Some(now) = s.now.clone() else {
            s.lyric = None;
            return None;
        };
        if s.lyrics_key != now.track_key() || s.lines.is_empty() {
            s.lyric = None;
            return None;
        }
        let at = Instant::now();
        let pos = s.clock.position(at);
        let on_bt = s.audio.as_ref().is_some_and(|a| a.default_is_bluetooth());
        let offset = crate::settings::read(|c| c.lyrics.offset_for(&now.artist, &now.title, on_bt));
        let idx = active_line(&s.lines, pos, offset);
        s.lyric = idx.map(|i| s.lines[i].text.clone()).filter(|t| !t.trim().is_empty());
        let extra = usize::from(crate::settings::read(|c| c.lyrics.pill_lines)).saturating_sub(1);
        s.lyric_next = dyn_core::status::upcoming_lines(&s.lines, idx, extra);
        s.translation = crate::settings::read(|c| c.lyrics.translation_of(idx.map(|i| &s.lines[i])));
        let karaoke = crate::settings::read(|c| c.lyrics.transition == crate::settings::Transition::Karaoke);
        s.lyric_area = LyricArea {
            prev: dyn_core::status::previous_line(&s.lines, idx),
            after: dyn_core::status::upcoming_lines(&s.lines, idx, 1).pop(),
            idx,
            karaoke: idx
                .filter(|_| karaoke)
                .and_then(|i| dyn_core::karaoke::LineFill::new(&s.lines, i, pos, offset, now.is_playing, now.playback_rate, at)),
        };
        if !now.is_playing || now.playback_rate <= 0.0 {
            return None;
        }
        let next = idx.map_or(0, |i| i + 1);
        s.lines
            .get(next)
            .map(|l| ((l.start + offset - pos) / now.playback_rate).max(0.02))
    });
    if full {
        refresh();
    } else {
        push_lyric_line();
    }
    if let Some(secs) = next_in.filter(|_| seen()) {
        island::dispatch_after(secs + 0.01, move || {
            if LYRIC_GEN.with(|g| g.get()) == gen {
                lyric_step(false);
            }
        });
    }
}

/// The lyric parts of the display as `refresh_island` would set them.
fn push_lyric_line() {
    let line = STATE.with(|s| {
        let s = s.borrow();
        let has = s.now.as_ref().is_some_and(|n| n.track_key() == s.lyrics_key) && !s.lines.is_empty();
        let mut l = island::LyricLine {
            lyric: s.lyric.clone(),
            next: if s.lyric.is_some() { s.lyric_next.clone() } else { Vec::new() },
            translation: s.lyric.as_ref().and(s.translation.clone()),
            ..Default::default()
        };
        if has {
            (l.prev, l.after, l.idx, l.karaoke) = (s.lyric_area.prev.clone(), s.lyric_area.after.clone(), s.lyric_area.idx, s.lyric_area.karaoke.clone());
        }
        l
    });
    island::with(|i| i.set_lyric(line));
}

// ---------------------------------------------------------------- activities

/// Seconds on the arbiter's clock (monotonic, process epoch).
fn clock() -> f64 {
    EPOCH.with(|e| e.elapsed().as_secs_f64())
}

/// A system alert (already gated by `system.notify_*`): the alert card in
/// the Rex status vocabulary (`polish::notice_card`). It ranks as a banner
/// (`Kind::Notification`, unused otherwise on macOS): over media and the
/// timer, under a HUD, for the card's dwell.
fn on_notice(n: &dyn_core::notice::SysNotice) {
    let card = crate::polish::notice_card(n);
    let text = |t: &crate::polish::Text| crate::polish::text_of(t, |k| crate::settings::t(k).to_owned());
    let (r, g, b, _) = card.status.tint();
    // The mixer's forgotten-mute cue is low priority: a plain pill
    // ("Spotify · Muted by Per-app volume", no card); a click opens the Apps view.
    if matches!(n, dyn_core::notice::SysNotice::MixerQuiet { .. }) {
        let detail = card.subtitle.as_ref().map(text).unwrap_or_default();
        show_activity_for(
            Kind::Notification,
            Activity {
                icon: card.icon.into(),
                text: format!("{} \u{00B7} {detail}", text(&card.title)),
                tint: (r, g, b),
                click: Some("mixer-apps".into()),
                ..Default::default()
            },
            dyn_style::alert::DWELL,
        );
        return;
    }
    // A level / wattage trails the card (Apple's trailing presentation)
    // instead of repeating as its subtitle.
    let trailing = crate::polish::notice_trailing(n);
    show_activity_for(
        Kind::Notification,
        Activity {
            icon: card.icon.into(),
            text: text(&card.title),
            tint: (r, g, b),
            status: Some(card.status),
            detail: if trailing.is_some() { Some(String::new()) } else { card.subtitle.as_ref().map(text) },
            trailing,
            ..Default::default()
        },
        dyn_style::alert::DWELL,
    );
}

/// A download started, grew, finished or was cancelled (`system.downloads`):
/// the newest one in flight is a transient pill with a progress ring (the
/// bubble beside media); a finished one is the Done card, whose click shows
/// the file in Finder; a cancelled one simply goes.
fn on_download(ev: &dyn_core::download::DownloadEvent) {
    if !crate::settings::read(|c| c.system.downloads) {
        return clear_downloads();
    }
    let (done, shown) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let done = s.downloads.apply(ev);
        (done, s.downloads.shown())
    });
    // The card first: the island goes from the pill straight to it (no
    // collapse in between when the pill is taken away).
    if let Some(name) = done {
        show_download_done(name);
    }
    show_download_progress(shown);
}

/// Downloads turned off: forget them and take the pill away.
fn clear_downloads() {
    STATE.with(|s| s.borrow_mut().downloads = crate::glance::DownloadBoard::default());
    show_download_progress(None);
}

/// Seconds the progress pill lasts without news (re-pushed on every change).
const DOWNLOAD_PILL_SECS: f64 = dyn_core::download::STALE_SECS as f64;

fn show_download_progress(shown: Option<crate::glance::DownloadShown>) {
    let prev = STATE.with(|s| s.borrow().download_entry.clone());
    let Some(sh) = shown else {
        if let Some((id, _)) = prev {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.arbiter.remove(id);
                s.download_entry = None;
            });
            arm_expiry();
            refresh();
        }
        return;
    };
    // The watcher samples twice a second: push only what the pill shows changing.
    if prev.as_ref().is_some_and(|(_, p)| *p == sh) {
        return;
    }
    // Rex vocabulary (`dyn_style::download`, as on Windows): working, in
    // system blue (never the "needs you" attention blue).
    // A download (as Windows): an ongoing activity that pairs with media.
    let id = show_activity_for(
        Kind::Download,
        Activity {
            icon: dyn_style::download::RING_ICON.into(),
            text: crate::glance::download_title(&sh, crate::settings::t(dyn_style::download::UNNAMED_KEY)),
            tint: dyn_style::download::TINT,
            ring: Some(sh.ring.clone()),
            ..Default::default()
        },
        DOWNLOAD_PILL_SECS,
    );
    STATE.with(|s| s.borrow_mut().download_entry = Some((id, sh)));
}

fn show_download_done(name: String) {
    let path = dyn_mac_system::downloads_dir().and_then(|d| crate::glance::reveal_target(&d, &name));
    STATE.with(|s| s.borrow_mut().last_download = path);
    // The Done card, as on Windows: the checkmark, "Downloaded" over the file.
    let (title, file) = crate::glance::download_done_text(&name, |k| crate::settings::t(k).to_owned());
    let card = dyn_style::download::DONE_CARD;
    let (r, g, b, _) = card.status.tint();
    show_activity_for(
        Kind::Notification,
        Activity {
            icon: card.icon.into(),
            text: title,
            tint: (r, g, b),
            status: Some(card.status),
            detail: Some(file),
            click: Some("reveal-download".into()),
            ..Default::default()
        },
        dyn_style::alert::DWELL,
    );
}

/// The Done card was clicked: select the file in Finder (or open the
/// Downloads folder when it moved on).
fn reveal_download() {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSArray, NSURL};
    let file = STATE.with(|s| s.borrow().last_download.clone()).filter(|p| p.exists());
    let ws = NSWorkspace::sharedWorkspace();
    match file {
        Some(p) => {
            if let Some(url) = NSURL::from_file_path(&p) {
                ws.activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
            }
        }
        None => {
            if let Some(url) = dyn_mac_system::downloads_dir().and_then(|d| NSURL::from_directory_path(&d)) {
                ws.openURL(&url);
            }
        }
    }
}

/// Push an activity into the arbiter (it lasts its kind's time, see
/// `dyn_core::activity`) and show what that changes.
fn show_activity(kind: Kind, a: Activity) {
    show_activity_for(kind, a, kind.secs());
}

/// Push an activity for `secs` seconds (other modules: `crate::meeting`);
/// returns its arbiter id.
pub(crate) fn push_activity(kind: Kind, a: Activity, secs: f64) -> u64 {
    show_activity_for(kind, a, secs)
}

/// Take an activity away early; refreshes when it was live.
pub(crate) fn remove_activity(id: u64) {
    if STATE.with(|s| s.borrow_mut().arbiter.remove(id)) {
        arm_expiry();
        refresh();
    }
}

/// New content for live activity `id`, in place (same recency and expiry:
/// it never jumps ahead of what arrived since). Returns whether it was live.
pub(crate) fn update_activity(id: u64, a: Activity) -> bool {
    let live = STATE.with(|s| s.borrow_mut().arbiter.update_payload(id, a));
    if live {
        refresh();
    }
    live
}

/// Live activity `id`'s content.
pub(crate) fn activity_payload(id: u64) -> Option<Activity> {
    STATE.with(|s| s.borrow().arbiter.get(id).filter(|e| e.deadline > clock()).map(|e| e.payload.clone()))
}

/// Whether the arbiter still holds activity `id` (not expired or replaced).
pub(crate) fn activity_live(id: u64) -> bool {
    STATE.with(|s| {
        let s = s.borrow();
        s.arbiter.get(id).is_some_and(|e| e.deadline > clock())
    })
}

/// [`show_activity`] for `secs` seconds.
fn show_activity_for(kind: Kind, a: Activity, secs: f64) -> u64 {
    if !dyn_core::focus::allows_kind(kind, &dyn_core::focus::current()) {
        return 0;
    }
    let id = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let push = s.arbiter.push_for(kind, a, clock(), secs);
        if push.arrival {
            s.fresh = Some(Fresh { id: push.id, slot: None });
        }
        push.id
    });
    arm_expiry();
    refresh();
    id
}

/// [`show_activity_for`] into a keyed slot (`dyn_core::activity::Kind::is_keyed`:
/// one live entry per key, e.g. per Rex block). Developer activities.
pub(crate) fn show_activity_keyed(kind: Kind, key: u64, a: Activity, secs: f64) -> u64 {
    if !dyn_core::focus::allows_kind(kind, &dyn_core::focus::current()) {
        return 0;
    }
    let id = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let push = s.arbiter.push_keyed_for(kind, key, a, clock(), secs);
        if push.arrival {
            s.fresh = Some(Fresh { id: push.id, slot: None });
        }
        push.id
    });
    arm_expiry();
    refresh();
    id
}

/// An agent session's activity (`crate::agents`): its own keyed slot, so
/// several sessions coexist.
pub(crate) fn show_agent(kind: Kind, key: u64, a: Activity, secs: f64) -> u64 {
    // A Focus holds this card: the session's older one goes too.
    if !dyn_core::focus::allows_kind(kind, &dyn_core::focus::current()) {
        remove_agent(key);
        return 0;
    }
    show_activity_keyed(kind, key, a, secs)
}

/// The agent session `key` ended: its entry goes.
pub(crate) fn remove_agent(key: u64) {
    let removed = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let id = s.arbiter.agent_entry(key).map(|e| e.id);
        id.is_some_and(|id| s.arbiter.remove(id))
    });
    if removed {
        arm_expiry();
        refresh();
    }
}

/// Request `ask_id` of session `key` still has its card (not timed out or swiped away).
pub(crate) fn agent_ask_live(key: u64, ask_id: u64) -> bool {
    STATE.with(|s| {
        s.borrow().arbiter.agent_entry(key).is_some_and(|e| e.kind == Kind::AgentAsk && e.payload.ask.as_ref().is_some_and(|a| a.ask_id == ask_id))
    })
}

/// One one-shot timer at the arbiter's next deadline; after every expiry it
/// re-arms (an entry pushed since, or a timer that fired early, must not be
/// left without one). A newer arm cancels an older one.
fn arm_expiry() {
    let gen = ACTIVITY_GEN.with(|g| {
        g.set(g.get() + 1);
        g.get()
    });
    let Some(at) = STATE.with(|s| s.borrow().arbiter.next_deadline()) else { return };
    island::dispatch_after((at - clock()).max(0.0), move || {
        if ACTIVITY_GEN.with(|g| g.get()) != gen {
            return;
        }
        let changed = STATE.with(|s| s.borrow_mut().arbiter.expire(clock()));
        arm_expiry();
        if changed {
            refresh();
        }
    });
}

fn on_power(p: PowerState) {
    let prev = STATE.with(|s| s.borrow_mut().power.replace(p));
    if prev.map(|o| (o.percent, o.charging)) != Some((p.percent, p.charging)) {
        refresh(); // idle pill battery label
    }
    let plugged_in = p.has_battery
        && p.on_ac
        && prev.is_some_and(|o| !o.on_ac)
        && crate::settings::read(|c| c.system.charging_activity);
    if plugged_in {
        show_activity(
            Kind::Charging,
            Activity {
                // The charging glyph (SF Symbols 4 name; `battery.75.bolt` does not exist).
                icon: "battery.100percent.bolt".into(),
                text: format!("{}%", p.percent),
                level: Some(p.percent as f32 / 100.0),
                tint: dyn_style::look::SYSTEM_GREEN,
                ..Default::default()
            },
        );
    }
}

fn on_bluetooth(b: BluetoothEvent) {
    // The output picker's type line shows the battery, whatever announces it.
    let name = b.name.trim().to_owned();
    let changed = STATE.with(|s| {
        let map = &mut s.borrow_mut().bt_battery;
        match (b.connected, b.battery) {
            (true, Some(pct)) => map.insert(name, pct) != Some(pct),
            _ => map.remove(&name).is_some(),
        }
    });
    if changed {
        refresh();
    }
    if !b.announce || !crate::settings::read(|c| c.system.bluetooth_activity) {
        return;
    }
    let text = match (b.connected, b.battery) {
        (true, Some(pct)) => format!("{} · {pct}%", short(&b.name, 14)),
        (true, None) => short(&b.name, 18),
        (false, _) => format!("{} ✕", short(&b.name, 16)),
    };
    show_activity(
        Kind::Bluetooth,
        Activity {
            icon: if b.name.to_lowercase().contains("airpods") { "airpods".into() } else { "headphones".into() },
            text,
            level: None,
            tint: if b.connected { (0.35, 0.65, 1.0) } else { (0.7, 0.7, 0.75) },
            ..Default::default()
        },
    );
}

/// Caps Lock (Num Lock on Windows only): the key's glyph and "Caps Lock on" /
/// "… off", bright when on, dim when off (`system.system_huds`).
fn on_lock_key(h: HudState) {
    if !crate::settings::read(|c| c.system.system_huds) {
        return;
    }
    let on = h.level >= 0.5;
    let (icon, key) = match (h.kind, on) {
        (HudKind::NumLock, true) => ("number.square.fill", "island.num_lock.on"),
        (HudKind::NumLock, false) => ("number.square", "island.num_lock.off"),
        (_, true) => ("capslock.fill", "island.caps_lock.on"),
        (_, false) => ("capslock", "island.caps_lock.off"),
    };
    show_activity(
        Kind::LockKey,
        Activity {
            icon: icon.into(),
            text: crate::settings::t(key).into(),
            level: None,
            tint: if on { (1.0, 1.0, 1.0) } else { (0.6, 0.6, 0.64) },
            ..Default::default()
        },
    );
}

fn on_hud(h: HudState) {
    let mut h = h;
    if h.kind == HudKind::Volume {
        // Never a "0" HUD the system does not report (hand pass: one
        // unexplained 0 during a swipe test) — re-read a 0 before showing it.
        let live = if h.level <= 0.0 && !h.muted { dyn_mac_system::output_volume() } else { None };
        match crate::polish::volume_hud_level(h.level, h.muted, live) {
            Some(level) => h.level = level,
            None => return,
        }
    }
    let icon = match h.kind {
        HudKind::CapsLock | HudKind::NumLock => return on_lock_key(h),
        // Slashed only when actually muted (VoiceOver: "Volume muted");
        // volume 0 is the wave symbol filled to 0 ("Volume 0%").
        HudKind::Volume if h.muted => "speaker.slash.fill",
        HudKind::Volume if h.level < 0.34 => "speaker.wave.1.fill",
        HudKind::Volume if h.level < 0.67 => "speaker.wave.2.fill",
        HudKind::Volume => "speaker.wave.3.fill",
        HudKind::Brightness => "sun.max.fill",
        HudKind::KeyboardBacklight => "light.max",
    };
    let kind = match h.kind {
        HudKind::Volume => Kind::Volume,
        HudKind::Brightness => Kind::Brightness,
        HudKind::KeyboardBacklight => Kind::KeyboardBacklight,
        HudKind::CapsLock | HudKind::NumLock => Kind::LockKey,
    };
    show_activity(
        kind,
        Activity {
            icon: icon.into(),
            text: String::new(),
            level: Some(if h.muted { 0.0 } else { h.level }),
            tint: (1.0, 1.0, 1.0),
            ..Default::default()
        },
    );
}

fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max - 1).collect::<String>())
    }
}

/// Scroll over the island = volume, in 1/16 steps, shown as a HUD activity.
fn nudge_volume(up: bool) {
    // Read the *current* default device directly: the cached state can lag a
    // device switch, and `set_volume` compares against the live device.
    let live = dyn_mac_system::read_audio_state();
    let (vol, muted) = (live.volume, live.muted);
    let step = 1.0 / 16.0;
    let target = ((vol / step).round() * step + if up { step } else { -step }).clamp(0.0, 1.0);
    if dyn_mac_system::set_volume(target).is_ok() {
        // `set_volume` unmutes only when raising; lowering keeps a muted device muted.
        let still_muted = muted && !up;
        STATE.with(|s| {
            if let Some(a) = s.borrow_mut().audio.as_mut() {
                a.volume = target;
                a.muted = still_muted;
            }
        });
        on_hud(HudState { kind: HudKind::Volume, level: target, muted: still_muted });
    }
}

// ---------------------------------------------------------------- render

/// Push current state into the island.
pub fn refresh() {
    refresh_island();
    // A request whose card went (timed out, swiped away) asks in the terminal.
    crate::agents::sweep();
    // Playback started / stopped: the progress tick follows.
    arm_progress();
}

fn refresh_island() {
    let timer_active = crate::widgets::timer::is_active();
    let side_by_side = crate::settings::read(|c| c.island.multi_activity == dyn_settings::MultiActivity::Pair);
    let timer_now = timer_active.then(|| {
        crate::widgets::timer::with_timer(|t| crate::pair_view::TimerNow {
            remaining: t.remaining(),
            total: t.duration(),
            running: t.is_running(),
            text: t.compact_text(),
        })
    });
    let mut translation = (None, false);
    let mut area = (None, None, None, None);
    let (now, lyric, accent, view, has_lyrics, position, status, privacy, lyric_next, monitor) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let media = match &s.now {
            Some(n) if n.is_playing => arb::Media::Playing,
            Some(_) => arb::Media::Paused,
            None => arb::Media::None,
        };
        s.arbiter.set_media(media);
        s.arbiter.set_timer(timer_active);
        // A refresh may run between an entry's deadline and its timer.
        s.arbiter.expire(clock());
        // Side by side: the pair's sides stand for the arbiter's slots
        // (leading / a takeover attached, trailing detached); the bubble
        // setting keeps the arbiter's own answer.
        let pair = if side_by_side {
            let st = &mut *s;
            Some(st.pair.update(&st.arbiter))
        } else {
            s.pair = dyn_core::pair::PairState::new();
            None
        };
        let shown = pair.map_or_else(|| s.arbiter.shown(), crate::pair_view::shown);
        let (fresh, arrival) = consume(s.fresh, shown);
        s.fresh = fresh;
        let mut view = slots(shown, |id| s.arbiter.get(id).map(|e| e.payload.clone()), arrival);
        if let Some(v) = pair {
            let media = crate::pair_view::MediaNow {
                playing: s.now.as_ref().is_some_and(|n| n.is_playing),
                title: s.now.as_ref().map_or("", |n| n.title.as_str()),
                artist: s.now.as_ref().map_or("", |n| n.artist.as_str()),
            };
            let entry = |id: u64| s.arbiter.get(id).map(|e| (e.kind, activity_now(id, &e.payload, arrival)));
            view = paired(v, view, media, timer_now.as_ref(), entry);
            crate::dev::fill_elapsed(view.pair.as_mut(), v, &s.arbiter, clock());
        }
        let has = s.now.as_ref().is_some_and(|n| n.track_key() == s.lyrics_key) && !s.lines.is_empty();
        let pos = s.clock.position(Instant::now());
        let (show_batt, show_load, show_dots) =
            crate::settings::read(|c| (c.island.show_battery, c.island.show_cpu_ram, c.island.privacy_dots));
        let mut status: Vec<String> = Vec::new();
        if show_batt {
            status.extend(s.power.as_ref().and_then(dyn_core::status::battery_label));
        }
        if show_load {
            status.extend(s.load.as_ref().map(dyn_core::status::load_label));
        }
        let privacy = if show_dots { (s.privacy.camera_in_use, s.privacy.mic_in_use) } else { (false, false) };
        let privacy_text =
            if show_dots { dyn_core::privacy::summary(&s.privacy, |k| crate::settings::t(k).to_owned()) } else { String::new() };
        let next = if s.lyric.is_some() { s.lyric_next.clone() } else { Vec::new() };
        let monitor = dyn_style::sysmon::Reading {
            load: s.load.map(|l| dyn_style::sysmon::Load { cpu: l.cpu, mem_used: l.mem_used_bytes, mem_total: l.mem_total_bytes }),
            battery: s
                .power
                .filter(|p| p.has_battery)
                .map(|p| dyn_style::sysmon::Battery { percent: p.percent, charging: p.charging }),
        };
        let outputs = s.audio.as_ref().map(|a| a.picker_rows_with(|n| s.bt_battery.get(n).copied())).unwrap_or_default();
        let volume = s.audio.as_ref().map(|a| (a.volume, a.muted));
        // The translation row stays for the whole track once any line has one.
        let bilingual = has && crate::settings::read(|c| s.lines.iter().any(|l| c.lyrics.translation_of(Some(l)).is_some()));
        translation = (s.lyric.as_ref().and(s.translation.clone()), bilingual);
        area = if has {
            (s.lyric_area.prev.clone(), s.lyric_area.after.clone(), s.lyric_area.idx, s.lyric_area.karaoke.clone())
        } else {
            (None, None, None, None)
        };
        (s.now.clone(), s.lyric.clone(), s.accent, view, has, pos, status.join("  "), (privacy, privacy_text), (next, outputs, volume), monitor)
    });
    let (lyric_next, outputs, volume) = lyric_next;
    let peek = STATE.with(|s| s.borrow().peek.clone());
    let quota = quota_now();
    let quota_th = crate::settings::read(|c| c.ai_quota.thresholds());
    let idle_glance = crate::glance::IdleGlance {
        awake: crate::backends::keep_awake().on,
        weather: weather_now().as_ref().map(crate::glance::idle_weather),
        quota: dyn_style::quota::idle_ring(&quota, &quota_th, false),
    };
    let quota_rows = dyn_style::quota::rows(&quota, &quota_th, crate::settings::language(), unix_now());
    island::with(|i| {
        let mut d: Display = i.display_snapshot();
        d.peek = peek;
        d.idle_glance = idle_glance;
        d.activity = view.activity;
        d.bubble = view.bubble;
        d.timer_attached = view.timer_attached;
        d.pair = view.pair;
        // A named accent wins; "Album art" uses the artwork tint.
        d.accent = crate::settings::read(|c| c.accent.rgb()).or(accent);
        d.has_lyrics = has_lyrics;
        d.status = status;
        (d.privacy, d.privacy_text) = privacy;
        d.lyric = lyric;
        d.lyric_next = lyric_next;
        d.monitor = monitor;
        d.quota_rows = quota_rows;
        d.outputs = outputs;
        d.volume = volume;
        d.mixer = crate::backends::mixer_on().then(|| STATE.with(|s| s.borrow().mixer.clone()).unwrap_or_default());
        (d.translation, d.has_translation) = translation;
        (d.lyric_prev, d.lyric_after, d.lyric_idx, d.karaoke) = area;
        d.track_offset = now.as_ref().map_or(0.0, |n| crate::settings::read(|c| c.lyrics.track_offset(&n.artist, &n.title)));
        d.timer = timer_active.then(crate::widgets::timer::compact_text);
        match &now {
            Some(n) => {
                d.has_media = true;
                d.title = n.title.clone();
                d.artist = n.artist.clone();
                d.source = app_name(&n.bundle_id);
                d.source_id.clone_from(&n.bundle_id);
                d.playing = n.is_playing;
                d.position = position;
                d.duration = n.duration;
                d.rate = n.playback_rate;
                d.shuffle = n.shuffle;
                d.repeat = n.repeat;
            }
            None => {
                d.has_media = false;
                d.playing = false;
                d.title.clear();
                d.artist.clear();
                d.source.clear();
                d.source_id.clear();
                d.position = 0.0;
                d.duration = 0.0;
                d.shuffle = None;
                d.repeat = None;
            }
        }
        i.set_display(d);
    });
    update_load_sampling();
}

/// The latest weather, while it still answers the settings (on, same city
/// and unit; `glance::weather_current`).
pub fn weather_now() -> Option<dyn_core::weather::WeatherNow> {
    let (enabled, city, unit) = crate::settings::read(|c| (c.weather.enabled, c.weather.city.clone(), c.weather.units));
    STATE.with(|s| crate::glance::weather_current(s.borrow().weather.as_ref(), enabled, &city, unit).cloned())
}

/// The AI quota readings the settings still want (`ai_quota.*`), Claude first.
pub fn quota_now() -> Vec<dyn_core::quota::QuotaReading> {
    let q = crate::settings::read(|c| c.ai_quota.clone());
    STATE.with(|s| s.borrow().quota.iter().flatten().filter(|r| q.wants(r.provider)).cloned().collect())
}

/// Seconds since 1970 (the quota countdowns).
pub fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// What the island draws for the arbiter's answer.
#[derive(Debug, Default, PartialEq)]
struct Slots {
    /// The attached activity (the island's activity presentation).
    activity: Option<Activity>,
    /// What the detached bubble shows.
    bubble: Option<Bubble>,
    /// The focus timer owns the compact island (media, if any, is in the bubble).
    timer_attached: bool,
    /// Side by side: the two activities sharing the island.
    pair: Option<crate::pair_view::Pair>,
}

/// Side by side: a pair becomes the island's two sides (no attached
/// activity, no timer holding the compact tile); a single activity or a
/// takeover stays as `slots` put it. Never a bubble.
fn paired(
    v: dyn_core::pair::View,
    mut s: Slots,
    media: crate::pair_view::MediaNow,
    timer: Option<&crate::pair_view::TimerNow>,
    entry: impl Fn(u64) -> Option<(Kind, crate::pair_view::ActivityNow)>,
) -> Slots {
    s.bubble = None;
    if let dyn_core::pair::View::Pair { leading, trailing } = v {
        let side = |o| {
            let mut s = crate::pair_view::side(o, media, timer, &entry)?;
            // Folded agent sessions say how many work.
            if let Some(n) = s.badge.filter(|_| s.member == dyn_core::pair::Member::Agents) {
                s.label = crate::settings::t("island.pair.agents").replace("{n}", &n.to_string());
            }
            Some(s)
        };
        if let (Some(leading), Some(trailing)) = (side(leading), side(trailing)) {
            s.activity = None;
            s.timer_attached = false;
            s.pair = Some(crate::pair_view::Pair { leading, trailing });
        }
    }
    s
}

/// What a side needs of a pushed activity (`arrival`: the unspent arrival's id).
fn activity_now(id: u64, a: &Activity, arrival: Option<u64>) -> crate::pair_view::ActivityNow {
    crate::pair_view::ActivityNow {
        id,
        arrival: arrival == Some(id),
        icon: a.icon.clone(),
        text: a.text.clone(),
        tint: a.tint,
        level: a.level,
        ring: a.ring.as_ref().map(|r| r.progress),
        slot_value: a.slot_value.clone(),
        click: a.click.clone(),
        label: a.spoken(),
    }
}

/// An arrival (`Push::arrival`) and the slot it first showed in (`Some(true)`
/// attached, `Some(false)` the bubble, `None` not shown yet).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fresh {
    id: u64,
    slot: Option<bool>,
}

/// Follow an arrival across refreshes: it counts (returns its id) from the
/// moment its entry shows, in either slot, for as long as it stays there,
/// and is spent once it leaves that slot — hidden under a HUD, or moved
/// between island and bubble — so a returning activity never re-arrives (no
/// second bounce or announcement). Pushed while hidden (in neither slot, e.g.
/// charging under a HUD with media in the bubble) it is spent at once and
/// never cues later (as Windows).
fn consume(fresh: Option<Fresh>, shown: Shown) -> (Option<Fresh>, Option<u64>) {
    let Some(f) = fresh else { return (None, None) };
    let now = if shown.attached == Some(Slot::Activity(f.id)) {
        Some(true)
    } else if shown.detached == Some(Slot::Activity(f.id)) {
        Some(false)
    } else {
        None
    };
    match (f.slot, now) {
        (None, Some(at)) => (Some(Fresh { id: f.id, slot: Some(at) }), Some(f.id)),
        (Some(was), Some(at)) if was == at => (Some(f), Some(f.id)),
        _ => (None, None),
    }
}

/// Map the arbiter's `shown` slots to the island: an attached pushed activity
/// is the activity presentation (its id the arbiter's; `arrival` while it is
/// the unspent arrival, see `consume`); the detached slot becomes the bubble.
/// `entry` looks up a live entry's payload.
fn slots(shown: Shown, entry: impl Fn(u64) -> Option<Activity>, arrival: Option<u64>) -> Slots {
    let activity = |id: u64| {
        entry(id).map(|mut a| {
            a.id = id;
            a.arrival = arrival == Some(id);
            a
        })
    };
    Slots {
        activity: match shown.attached {
            Some(Slot::Activity(id)) => activity(id),
            _ => None,
        },
        bubble: match shown.detached {
            Some(Slot::Media) => Some(Bubble::Media),
            Some(Slot::Timer) => Some(Bubble::Timer),
            Some(Slot::Activity(id)) => activity(id).map(|a| Bubble::Activity {
                id,
                arrival: a.arrival,
                label: a.spoken(),
                icon: a.icon,
                tint: a.tint,
            }),
            None => None,
        },
        timer_attached: shown.attached == Some(Slot::Timer),
        pair: None,
    }
}

/// CPU/RAM is sampled (every 2 s) only while the floating idle pill or the System page
/// shows it (`dyn_style::sysmon::wants_load_sampling`).
fn update_load_sampling() {
    let idle = crate::settings::read(|c| c.island.show_cpu_ram)
        && island::with(|i| i.shows_idle_status()).unwrap_or(false);
    let page = island::with(|i| i.system_page_visible()).unwrap_or(false);
    // A hidden island (fullscreen app, or hidden from the menu) shows neither.
    let hidden = island::with(|i| i.hidden()).unwrap_or(false);
    let want = dyn_style::sysmon::wants_load_sampling(idle, page, hidden);
    // The progress tick follows the same mode / visibility changes.
    arm_progress();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.load_on != want {
            if let Some(m) = s.system.as_ref() {
                m.set_load_sampling(want);
                s.load_on = want;
            }
        }
    });
}

thread_local! {
    /// A progress tick is scheduled.
    static PROGRESS_ARMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The progress tick is wanted: expanded, shown and playing (the bar itself
/// runs on Core Animation; the tick only moves the time labels).
fn progress_busy() -> bool {
    island::with(|i| i.mode() == island::Mode::Expanded && !i.hidden()).unwrap_or(false)
        && STATE.with(|s| s.borrow().now.as_ref().is_some_and(|n| n.is_playing))
}

/// Start the 2 Hz progress tick when it is wanted and not running (called on
/// mode / visibility changes and play state changes); idle, nothing wakes.
fn arm_progress() {
    if progress_busy() && !PROGRESS_ARMED.with(|a| a.replace(true)) {
        island::dispatch_after(0.5, tick_progress);
    }
}

/// One progress tick (2 Hz) while expanded and playing; it stops itself after.
fn tick_progress() {
    PROGRESS_ARMED.with(|a| a.set(false));
    if progress_busy() {
        refresh();
        arm_progress();
    }
}

pub fn action(name: &str) {
    if crate::backends::action(name) || crate::dev::action(name) || crate::update::action(name) || crate::onboarding::action(name) {
        return;
    }
    match name {
        "volume-up" => return nudge_volume(true),
        "volume-down" => return nudge_volume(false),
        // The island's mode, page or visibility changed: sample CPU / RAM only while shown.
        "sampling" => return update_load_sampling(),
        "picker" => return island::with(|i| i.toggle_picker()).unwrap_or(()),
        // The mixer's cue was clicked: the picker's Apps view.
        "mixer-apps" => return island::with(|i| i.show_mixer_apps()).unwrap_or(()),
        "reveal-download" => return reveal_download(),
        a if crate::agents::action(a) => return,
        "shuffle" | "repeat" => return play_mode(name == "shuffle"),
        "lyrics-earlier" => return nudge_lyrics(Some(-crate::settings::config::Lyrics::NUDGE_STEP_S)),
        "lyrics-later" => return nudge_lyrics(Some(crate::settings::config::Lyrics::NUDGE_STEP_S)),
        "lyrics-offset-reset" => return nudge_lyrics(None),
        _ => {}
    }
    if crate::meeting::action(name) || crate::hot::action(name) {
        return;
    }
    // A swiped-away activity (`crate::input`): gone before its time.
    if let Some(id) = name.strip_prefix("dismiss:").and_then(|v| v.parse::<u64>().ok()) {
        crate::meeting::swiped(id);
        let removed = STATE.with(|s| {
            let mut s = s.borrow_mut();
            // The download pill: it stays away (the watcher keeps reporting progress).
            if s.download_entry.as_ref().is_some_and(|(entry, _)| *entry == id) {
                s.downloads.dismiss();
                s.download_entry = None;
            }
            s.arbiter.remove(id)
        });
        if removed {
            refresh();
        }
        return;
    }
    if let Some(id) = name.strip_prefix("output:").and_then(|v| v.parse::<u32>().ok()) {
        set_default_output(id);
        return;
    }
    if name == "output-volume-done" {
        // The drag let go: show the level and mute the controller knows
        // (each write updated them; a refused write left the system's).
        VOLUME_REFUSED.set(false);
        refresh();
        return;
    }
    if let Some(v) = name.strip_prefix("output-volume:").and_then(|v| v.parse::<f32>().ok()) {
        set_output_volume(v);
        return;
    }
    if name == "sound-settings" {
        open_sound_settings();
        return;
    }
    if let Some(secs) = name.strip_prefix("seek:").and_then(|v| v.parse::<f64>().ok()) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let target = guarded_target(&s);
            if let Some(m) = s.media.as_ref() {
                match &target {
                    Some(bundle) => m.send_to(bundle, MediaCommand::Seek(secs)),
                    None => m.send(MediaCommand::Seek(secs)),
                }
            }
            s.guard.note_seek(secs);
            // Optimistic local update so the bar and lyrics don't jump back.
            if let Some(n) = s.now.as_mut() {
                n.elapsed = secs;
                n.timestamp = std::time::SystemTime::now();
            }
            s.clock.seek(secs, Instant::now());
        });
        schedule_lyrics();
        return;
    }
    if matches!(name, "prev" | "next") {
        // Skipped from the island: the new track needs no peek.
        STATE.with(|s| s.borrow_mut().user_skip_at = Some(Instant::now()));
    }
    let cmd = match name {
        "prev" => Some(MediaCommand::Previous),
        "next" => Some(MediaCommand::Next),
        "toggle" => Some(MediaCommand::TogglePlayPause),
        _ => None,
    };
    STATE.with(|s| {
        let s = s.borrow();
        let Some(media) = s.media.as_ref() else { return };
        // While the guard shows held music, the system now-playing app is the
        // browser clip: address the app the island actually shows.
        let target = guarded_target(&s);
        match (cmd, name, &target) {
            (Some(c), _, Some(bundle)) => media.send_to(bundle, c),
            (Some(c), _, None) => media.send(c),
            (None, "activate-source", Some(_)) => {
                if let Some(n) = s.now.as_ref() {
                    media.activate(n);
                }
            }
            (None, "activate-source", None) => media.activate_source_app(),
            _ => {}
        }
    });
}

/// Shuffle (`shuffle`) or repeat tapped: send the next state to the shown
/// player and show it at once (the player confirms with its next update).
fn play_mode(shuffle: bool) {
    let sent = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let target = guarded_target(&s);
        let n = s.now.as_mut()?;
        let cmd = if shuffle {
            let next = !n.shuffle?;
            n.shuffle = Some(next);
            MediaCommand::SetShuffle(next)
        } else {
            let next = n.repeat?.next();
            n.repeat = Some(next);
            MediaCommand::SetRepeat(next)
        };
        let m = s.media.as_ref()?;
        match &target {
            Some(bundle) => m.send_to(bundle, cmd),
            None => m.send(cmd),
        }
        Some(())
    });
    if sent.is_some() {
        refresh();
    }
}

thread_local! {
    /// The output slider's last write was refused by the device.
    static VOLUME_REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The output picker's volume slider: set the default output's volume (no
/// HUD: the slider shows it). Only with the system monitor running (never in
/// a demo); `DYN_OUTPUT_DRY_RUN` set: only log it.
fn set_output_volume(v: f32) {
    let v = v.clamp(0.0, 1.0);
    if std::env::var_os("DYN_OUTPUT_DRY_RUN").is_some() {
        eprintln!("22nd Dynamic: output picker (dry run): would set the volume to {v:.2}");
        return;
    }
    if STATE.with(|s| s.borrow().system.is_none()) {
        return;
    }
    let muted = STATE.with(|s| s.borrow().audio.as_ref().is_some_and(|a| a.muted));
    VOLUME_REFUSED.set(false);
    match dyn_mac_system::set_volume(v) {
        Ok(()) => STATE.with(|s| {
            if let Some(a) = s.borrow_mut().audio.as_mut() {
                // `set_volume` unmutes only when raising.
                a.muted = muted && v <= a.volume;
                a.volume = v;
            }
        }),
        Err(e) => {
            eprintln!("22nd Dynamic: output volume: {e:?}");
            // The device refused (no software volume, e.g. HDMI passthrough):
            // the slider goes back to the real level when the drag lets go
            // (`output-volume-done`).
            VOLUME_REFUSED.set(true);
        }
    }
}

/// The picker's "Sound Settings…" row: System Settings › Sound.
fn open_sound_settings() {
    island::with(|i| i.close_picker());
    for url in ["x-apple.systempreferences:com.apple.Sound-Settings.extension", "x-apple.systempreferences:com.apple.preference.sound"] {
        let Some(u) = objc2_foundation::NSURL::URLWithString(&objc2_foundation::NSString::from_str(url)) else { continue };
        if objc2_app_kit::NSWorkspace::sharedWorkspace().openURL(&u) {
            return;
        }
    }
}

/// Make output `id` the default (a row of the output picker). The monitor
/// reports the new default as `Event::Audio` (the picker and the Bluetooth
/// lyric offset follow). `DYN_OUTPUT_DRY_RUN` set: only log it.
fn set_default_output(id: u32) {
    if std::env::var_os("DYN_OUTPUT_DRY_RUN").is_some() {
        eprintln!("22nd Dynamic: output picker (dry run): would set the default output to {id}");
        return;
    }
    STATE.with(|s| {
        let s = s.borrow();
        if s.audio.as_ref().is_some_and(|a| a.default_output == Some(id)) {
            return; // already the default
        }
        if let Some(m) = s.system.as_ref() {
            if let Err(e) = m.set_default_output(id) {
                eprintln!("22nd Dynamic: output {id}: {e:?}");
            }
        }
    });
}

/// The expanded nudge: move the shown track's own lyric offset by `delta`
/// seconds (`None`: back to 0), saved in `lyrics.per_track_offsets`. The
/// settings change re-times the lyrics at once (`on_settings`).
fn nudge_lyrics(delta: Option<f64>) {
    let Some((artist, title)) = STATE.with(|s| s.borrow().now.as_ref().map(|n| (n.artist.clone(), n.title.clone()))) else {
        return;
    };
    crate::settings::update(|c| match delta {
        Some(d) => {
            c.lyrics.nudge_track_offset(&artist, &title, d);
        }
        None => {
            c.lyrics.per_track_offsets.remove(&crate::settings::track_key(&artist, &title));
        }
    });
}

/// Bundle id of the shown track when it differs from the system now-playing
/// app (the music guard is holding it).
fn guarded_target(s: &State) -> Option<String> {
    let shown = s.now.as_ref()?;
    let raw = s.raw_now.as_ref().map(|n| n.bundle_id.as_str());
    (s.guard.is_holding() && raw != Some(shown.bundle_id.as_str())).then(|| shown.bundle_id.clone())
}

fn app_name(bundle_id: &str) -> String {
    let known = [
        ("com.spotify.client", "Spotify"),
        ("com.apple.Music", "Music"),
        ("com.apple.Safari", "Safari"),
        ("com.google.Chrome", "Chrome"),
        ("company.thebrowser.Browser", "Arc"),
        ("com.brave.Browser", "Brave"),
        ("com.microsoft.edgemac", "Edge"),
        ("org.mozilla.firefox", "Firefox"),
        ("com.apple.podcasts", "Podcasts"),
        ("org.videolan.vlc", "VLC"),
    ];
    if let Some((_, n)) = known.iter().find(|(id, _)| id.eq_ignore_ascii_case(bundle_id)) {
        return n.to_string();
    }
    // Ask the system for the app's display name.
    objc2_app_kit::NSWorkspace::sharedWorkspace()
        .URLForApplicationWithBundleIdentifier(&objc2_foundation::NSString::from_str(bundle_id))
        .and_then(|u| u.lastPathComponent())
        .map(|n| n.to_string().trim_end_matches(".app").to_string())
        .unwrap_or_else(|| bundle_id.rsplit('.').next().unwrap_or(bundle_id).to_string())
}

/// `--demo-track-change`: three made-up tracks (titles of different widths,
/// Vietnamese diacritics) arrive through the real now-playing path every
/// `DYN_DEMO_TICK` s (default 4), the way a browser source reports them: the
/// title first, the artist 50 ms later, the artwork 120 ms after that, and
/// every other change a duplicate of the last update. No player is touched.
pub fn demo_track_change() {
    const TRACKS: [(&str, &str); 3] = [("Có Đôi Điều", "Shiki"), ("Mùa Thu Và Lời Xin Lỗi", "Hà Anh Tuấn"), ("Em", "Bình")];
    let tick = std::env::var("DYN_DEMO_TICK").ok().and_then(|t| t.parse::<f64>().ok()).unwrap_or(4.0);
    let art: Arc<Vec<u8>> = Arc::new(include_bytes!("../../assets/demo/artwork.jpg").to_vec());
    let np = |title: &str, artist: &str, art: Option<(Arc<Vec<u8>>, String)>| NowPlaying {
        title: title.into(),
        artist: artist.into(),
        album: String::new(),
        duration: 215.0,
        elapsed: 3.0,
        timestamp: std::time::SystemTime::now(),
        playback_rate: 1.0,
        is_playing: true,
        bundle_id: "com.google.Chrome".into(),
        artwork_id: art.as_ref().map(|(_, id)| id.clone()),
        artwork: art.map(|(a, _)| a),
        shuffle: None,
        repeat: None,
    };
    for n in 0..12_usize {
        let (title, artist) = TRACKS[n % 3];
        let at = 0.5 + n as f64 * tick;
        island::dispatch_after(at, move || on_now_playing(Some(np(title, "", None))));
        island::dispatch_after(at + 0.05, move || on_now_playing(Some(np(title, artist, None))));
        let full = np(title, artist, Some((art.clone(), format!("demo-art-{n}"))));
        let dup = full.clone();
        island::dispatch_after(at + 0.17, move || on_now_playing(Some(full)));
        if n % 2 == 1 {
            island::dispatch_after(at + 0.25, move || on_now_playing(Some(dup)));
        }    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn act(icon: &str) -> Activity {
        Activity { icon: icon.into(), tint: (0.1, 0.2, 0.3), ..Default::default() }
    }

    /// The arbiter + `slots`, as `refresh` runs them (`fresh` as kept in `State`).
    fn shown(a: &Arbiter<Activity>, fresh: &mut Option<Fresh>) -> Slots {
        let (f, arrival) = consume(*fresh, a.shown());
        *fresh = f;
        slots(a.shown(), |id| a.get(id).map(|e| e.payload.clone()), arrival)
    }

    fn push(a: &mut Arbiter<Activity>, fresh: &mut Option<Fresh>, kind: Kind, icon: &str, now: f64) -> dyn_core::activity::Push {
        let p = a.push(kind, act(icon), now);
        if p.arrival {
            *fresh = Some(Fresh { id: p.id, slot: None });
        }
        p
    }

    #[test]
    fn media_and_timer_both_show_the_timer_in_the_bubble() {
        let mut a = Arbiter::new();
        a.set_media(arb::Media::Playing);
        a.set_timer(true);
        let s = shown(&a, &mut None);
        assert_eq!((s.activity, s.bubble, s.timer_attached), (None, Some(Bubble::Timer), false));
        // Paused media: the counting timer attaches, media goes to the bubble.
        a.set_media(arb::Media::Paused);
        let s = shown(&a, &mut None);
        assert_eq!((s.bubble, s.timer_attached), (Some(Bubble::Media), true));
    }

    #[test]
    fn hud_attaches_and_media_splits_off() {
        let mut a = Arbiter::new();
        a.set_media(arb::Media::Playing);
        let mut f = None;
        let p = push(&mut a, &mut f, Kind::Volume, "speaker.wave.2.fill", 0.0);
        let s = shown(&a, &mut f);
        let attached = s.activity.expect("HUD attached");
        assert_eq!((attached.id, attached.arrival), (p.id, true));
        assert_eq!(s.bubble, Some(Bubble::Media));
        // Unrelated refreshes keep the same picture (no flip, no re-apply).
        assert_eq!(shown(&a, &mut f).activity.map(|x| x.arrival), Some(true));
        // A level tick: a fresh id, not an arrival.
        let p2 = push(&mut a, &mut f, Kind::Volume, "speaker.wave.3.fill", 0.2);
        let s = shown(&a, &mut f);
        assert_eq!(s.activity.map(|x| (x.id, x.arrival)), Some((p2.id, false)));
    }

    #[test]
    fn charging_beside_media_is_the_bubble_with_its_icon() {
        let mut a = Arbiter::new();
        a.set_media(arb::Media::Playing);
        let mut f = None;
        push(&mut a, &mut f, Kind::Charging, "battery.100percent.bolt", 0.0);
        let s = shown(&a, &mut f);
        assert_eq!(s.activity, None, "media stays attached");
        assert!(matches!(&s.bubble, Some(Bubble::Activity { icon, arrival: true, label, .. }) if icon == "battery.100percent.bolt" && label == "Charging"));
        // Alone it is attached; it expires on the arbiter's clock.
        a.set_media(arb::Media::None);
        let s = shown(&a, &mut f);
        assert_eq!(s.activity.map(|x| x.arrival), Some(false), "moved from the bubble: already arrived");
        assert_eq!(a.next_deadline(), Some(arb::ACTIVITY_SECS));
        assert!(a.expire(arb::ACTIVITY_SECS));
        assert_eq!(shown(&a, &mut f), Slots::default());
        assert_eq!(a.next_deadline(), None, "nothing left to arm");
    }

    #[test]
    fn an_activity_back_from_under_a_hud_does_not_arrive_again() {
        let mut a = Arbiter::new();
        let mut f = None;
        push(&mut a, &mut f, Kind::Bluetooth, "airpods", 0.0);
        assert_eq!(shown(&a, &mut f).activity.map(|x| x.arrival), Some(true));
        push(&mut a, &mut f, Kind::Volume, "speaker.wave.2.fill", 0.5);
        let s = shown(&a, &mut f);
        assert!(s.activity.is_some_and(|x| x.arrival && x.icon.starts_with("speaker")));
        // The AirPods sit in the bubble under the HUD, then come back.
        assert!(matches!(s.bubble, Some(Bubble::Activity { .. })));
        a.expire(0.5 + arb::HUD_SECS);
        let s = shown(&a, &mut f);
        assert_eq!(s.activity.map(|x| (x.icon, x.arrival)), Some(("airpods".to_string(), false)));
    }

    #[test]
    fn pushed_while_hidden_is_spent_and_never_cues() {
        let mut a = Arbiter::new();
        a.set_media(arb::Media::Playing);
        let mut f = None;
        push(&mut a, &mut f, Kind::Volume, "speaker.wave.2.fill", 0.0);
        shown(&a, &mut f);
        // Charging under HUD + media bubble: hidden, so spent at once.
        push(&mut a, &mut f, Kind::Charging, "battery.100percent.bolt", 0.1);
        let s = shown(&a, &mut f);
        assert_eq!(s.bubble, Some(Bubble::Media));
        assert_eq!(f, None);
        a.expire(arb::HUD_SECS);
        // HUD gone: media attached, charging in the bubble — no cue.
        let s = shown(&a, &mut f);
        assert!(matches!(s.bubble, Some(Bubble::Activity { arrival: false, .. })));
    }

    #[test]
    fn an_arrival_in_the_bubble_carries_its_cue_once() {
        let mut a = Arbiter::new();
        a.set_media(arb::Media::Playing);
        let mut f = None;
        let p = push(&mut a, &mut f, Kind::Bluetooth, "airpods", 0.0);
        let s = shown(&a, &mut f);
        assert!(matches!(s.bubble, Some(Bubble::Activity { id, arrival: true, .. }) if id == p.id));
        // Still there on the next refresh: the same picture (the island
        // announces only when the id first shows).
        assert_eq!(shown(&a, &mut f).bubble, s.bubble);
        // Promoted to the island when media stops: already arrived.
        a.set_media(arb::Media::None);
        let s = shown(&a, &mut f);
        assert_eq!(s.activity.map(|x| x.arrival), Some(false));
    }
}
