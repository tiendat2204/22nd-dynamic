//! Glue between the backends (background threads) and the island (UI
//! thread) — the Windows port of `app/src/controller.rs`.
//!
//! Every backend publishes `dyn_core::Event`s through [`ui::sink`], which
//! hops to the UI thread; [`handle`] folds them into `State` and pushes a
//! `Display` to the island. Nothing here polls while idle:
//!
//! - lyrics are scheduled exactly at the next line (one-shot);
//! - the elapsed / remaining labels are pushed about once per second, and only
//!   while the island is expanded on the media page and playing (the bar
//!   itself runs on the compositor) — a one-shot chain that stops otherwise;
//! - the music guard and the artwork gate each get one re-check one-shot;
//! - activities (charging, Bluetooth, volume HUD, "Focus complete") share one
//!   expiry one-shot, armed at the arbiter's next deadline (re-armed after
//!   every push and every expiry); CPU/RAM is sampled only while the idle
//!   pill shows it.
//!
//! System events (power, audio, Bluetooth, HUD, privacy, load, fullscreen) are
//! folded by [`crate::system::SystemState`]; the controller applies its
//! [`Reaction`](crate::system::Reaction)s. It also owns what the pointer does
//! ([`Pointer`], the input layer's sink), the Shelf / Timer page events, the
//! tray icon, and keeps an open Studio in sync with the settings.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use dyn_core::activity::Kind;
use dyn_core::clock::LyricClock;
use dyn_core::{active_line, Event, LyricLine, MediaCommand, NowPlaying};
use dyn_lyrics::LyricsService;
use dyn_media::{ArtDecision, ArtworkGate, MusicGuard};
use dyn_win_media::MediaController;
use dyn_win_notify::{NotificationMonitor, ToastAccess};

use crate::input::{InputSink, InputState, Point};
use crate::island::{Display, Island, Mode, Page};
use crate::layout::Control;
use crate::pages::PagesEvent;
use crate::settings::{self, Config, Language};
use crate::system::{self, Reaction, SystemHooks, SystemState};
use crate::tray::Tray;
use crate::ui::{self, OneShot};

/// The activity clock: seconds since the first call (monotonic).
/// The controller's clock (the ask card's arming compares presses with it).
pub fn clock_now() -> f64 {
    now_s()
}

fn now_s() -> f64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_secs_f64()
}

#[derive(Default)]
struct State {
    media: Option<MediaController>,
    lyrics: Option<Arc<LyricsService>>,
    /// Lyric requests in order: a video-id lookup still running for an older
    /// track must not request after a newer one ([`request_lyrics`]).
    lyric_gen: Arc<Mutex<u64>>,
    /// The last YouTube video id found: (track key, id).
    video_id: Arc<Mutex<Option<(String, String)>>>,
    /// System monitor + fullscreen hook (after [`start`]).
    hooks: Option<SystemHooks>,
    /// Notification banners' backend (toasts, social tabs), after [`start`].
    notify: Option<NotificationMonitor>,
    /// `notifications.enabled` as last told to the monitor.
    notify_on: bool,
    /// The banner part a left press went down on.
    banner_press: Option<crate::banner::Hit>,
    /// The Dev page row a left press went down on (its click).
    dev_press: Option<dyn_rex::action::DevAction>,
    /// The ask card button a left press went down on (with the session key
    /// and request), if the card was armed when it did.
    ask_press: Option<(dyn_style::agent::AskButton, u64, u64)>,
    /// The AI-agent listener (`agents.enabled`), and why it failed to start.
    agents: Option<dyn_ipc::server::Listener>,
    /// The wait told to asking clients (`agents.timeout_s`).
    agents_wait: Option<dyn_ipc::server::WaitSecs>,
    agents_error: Option<String>,
    /// Activities, idle status, privacy dots, fullscreen auto-hide.
    sys: SystemState,
    /// Spectrum frames → equalizer levels (while the visualizer listens).
    viz: dyn_core::visualizer::Smoother,
    /// Without the backends (demo): the id of the activity we put on screen
    /// ourselves ("Focus complete"), so its clear only removes that one.
    demo_activity: Option<u64>,
    tray: Option<Tray>,
    /// The tray tooltip's language.
    lang: Option<Language>,
    /// A file drag expanded the island (collapse again if it leaves).
    opened_by_drag: bool,
    /// The control the left button went down on.
    pressed: Option<Control>,
    /// The per-app mixer's latest apps (`Event::Mixer`).
    mixer: Option<dyn_core::mixer::MixerState>,
    now: Option<NowPlaying>,
    /// Latest unfiltered sample from the media source (re-filtered when the
    /// music guard expires or Web Browsing Mode is toggled).
    raw_now: Option<NowPlaying>,
    /// Last track seen (survives `None` gaps) — the artwork gate compares against it.
    last_track: Option<NowPlaying>,
    /// Id of the artwork currently shown.
    artwork_id: Option<String>,
    artwork: Option<Rc<[u8]>>,
    /// Artwork hidden by the stale gate, kept in case it is accepted again.
    stale_art: Option<(String, Rc<[u8]>)>,
    art_gate: ArtworkGate,
    /// Keeps real music on screen while browser clips grab "now playing".
    guard: MusicGuard,
    /// Monotonic playback position for lyrics and the progress labels.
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
    /// The expanded lyric area's previous / next lines and the active line's index.
    lyric_prev: Option<String>,
    lyric_after: Option<String>,
    lyric_idx: Option<usize>,
    /// The active line's karaoke fill (`Transition::Karaoke`).
    karaoke: Option<dyn_core::karaoke::LineFill>,
    /// Web Browsing Mode: hide short social / web clips.
    web_filter: bool,
    lyrics_enabled: bool,
    /// The backends run (after [`start`]).
    started: bool,
    /// "Up Next": the new track's text while the peek shows ([`PEEK_T`]).
    peek: Option<String>,
    /// When the user last pressed next / previous (no peek for their own skip).
    user_skip: Option<Instant>,
    /// Id of the banner whose one-time code was just copied ("Copied").
    copied: Option<u64>,
}

thread_local! {
    static STATE: RefCell<State> =
        RefCell::new(State { web_filter: true, lyrics_enabled: true, ..Default::default() });
    static ISLAND: RefCell<Option<Rc<Island>>> = const { RefCell::new(None) };
    /// One pending wake-up per chain; scheduling again replaces it.
    static LYRIC_T: OneShot = const { OneShot::new() };
    static ART_T: OneShot = const { OneShot::new() };
    static GUARD_T: OneShot = const { OneShot::new() };
    static TICK_T: OneShot = const { OneShot::new() };
    static TRIM_T: OneShot = const { OneShot::new() };
    static ACTIVITY_T: OneShot = const { OneShot::new() };
    /// Re-reads the notification access a moment after banners are turned on.
    static ACCESS_T: OneShot = const { OneShot::new() };
    /// Ends the "Up Next" peek.
    static PEEK_T: OneShot = const { OneShot::new() };
    /// Dismisses a banner a moment after its code was copied.
    static COPY_T: OneShot = const { OneShot::new() };
}

/// Seconds after launch / a track change before the working set is trimmed
/// (lyrics fetched, artwork decoded by then).
const TRIM_AFTER_S: f64 = 8.0;

fn schedule_trim() {
    TRIM_T.with(|t| t.schedule(TRIM_AFTER_S, ui::trim_working_set));
}

/// Run `f` on the island (no controller borrow may be held).
pub(crate) fn with_island<R>(f: impl FnOnce(&Rc<Island>) -> R) -> Option<R> {
    let island = ISLAND.with(|i| i.borrow().clone())?;
    Some(f(&island))
}

fn log_err(what: &str, r: windows::core::Result<()>) {
    if let Err(e) = r {
        eprintln!("22nd Dynamic: {what}: {e}");
    }
}

/// Drive `island` (pointer, pages, tray, actions, settings). [`start`] adds
/// the backends.
pub fn attach(island: Rc<Island>) {
    island.on_mode_change(|| ui::post(mode_changed));
    // The Shelf / Timer pages take their input on the hit window; without it
    // (subclassing refused) the rest of the island still works.
    if let Err(e) = island.pages().attach(island.panel().hit_hwnd()) {
        eprintln!("22nd Dynamic: Shelf / Timer input unavailable: {e}");
    }
    island.pages().on_event(on_pages_event);
    #[cfg(debug_assertions)]
    log_err("pages dev flags", crate::pages::dev_flags(island.pages()));
    crate::input::install(Rc::new(Pointer));
    crate::interact::attach();
    ISLAND.with(|i| *i.borrow_mut() = Some(island));
    match Tray::new() {
        Ok(tray) => STATE.with(|s| s.borrow_mut().tray = Some(tray)),
        Err(e) => eprintln!("22nd Dynamic: tray icon unavailable: {e}"),
    }
    settings::subscribe(Box::new(apply_settings));
}

/// Start the backends (after [`attach`]). Settings must be loaded.
pub fn start() {
    ui::set_event_handler(handle);
    // System alerts are derived / gated on the way in (`backends`).
    let sink = crate::backends::start(ui::sink());
    let media = MediaController::start(sink.clone());
    let lyrics = LyricsService::new(cache_dir(), sink.clone());
    // Fullscreen means a fullscreen app on the island's monitor.
    let panel = with_island(|i| i.panel().hwnd().0 as isize).unwrap_or(0);
    let cfg = settings::current();
    let notify = NotificationMonitor::start(sink.clone(), cfg.notifications.enabled);
    let hooks = SystemHooks::start(sink, panel);
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.media = Some(media);
        s.lyrics = Some(Arc::new(lyrics));
        s.hooks = Some(hooks);
        s.notify = Some(notify);
        s.notify_on = cfg.notifications.enabled;
        s.sys = SystemState::new(system::Settings::from_config(&cfg));
        s.started = true;
    });
    start_focus();
    apply_settings(&cfg);
    schedule_trim();
    if cfg.notifications.enabled {
        watch_access();
    }
}

/// The island is hidden from the tray ("Hide island", this session only).
pub fn island_hidden() -> bool {
    with_island(|i| i.user_hidden()).unwrap_or(false)
}

/// The tray's "Hide island" / "Show island".
pub fn set_island_hidden(hide: bool) {
    log_err("hide island", with_island(|i| i.set_user_hidden(hide)).unwrap_or(Ok(())));
    // A hidden island shows no banners, so Windows shows its own meanwhile.
    let hide_system = settings::read(|c| c.notifications.hide_system_banner) && !hide;
    STATE.with(|s| {
        if let Some(m) = s.borrow().notify.as_ref() {
            m.set_hide_system_banners(hide_system);
        }
    });
    if hide {
        // Banners don't wait for the island to come back.
        let r = STATE.with(|s| s.borrow_mut().sys.clear_banners());
        apply_system(r);
    }
    // The idle status sampling follows what is on screen.
    sync_load_sampling();
}

/// Stop the backends and let go of the island (before it is torn down).
pub fn shutdown() {
    for t in [&LYRIC_T, &ART_T, &GUARD_T, &TICK_T, &TRIM_T, &ACTIVITY_T, &ACCESS_T, &PEEK_T, &COPY_T] {
        t.with(|t| t.cancel());
    }
    FOCUS.with(|f| f.borrow_mut().take());
    crate::backends::shutdown();
    crate::dev::shutdown();
    crate::interact::shutdown();
    let old = STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    drop(old); // backends stop their threads
    if let Some(island) = ISLAND.with(|i| i.borrow_mut().take()) {
        island.clear_mode_listener();
    }
}

/// Settings changed (or at launch): the island's look, the tray, an open
/// Studio, then the controller's part.
fn apply_settings(cfg: &Config) {
    log_err("settings", with_island(|i| i.apply_settings(cfg)).unwrap_or(Ok(())));
    let lang = cfg.system.language;
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.lang.replace(lang) != Some(lang) {
            if let Some(t) = s.tray.as_ref() {
                t.set_language(lang);
            }
        }
    });
    // The change may come from the tray or a dev action: the Studio re-reads its
    // controls (after the current message, never inside its own notification).
    if dyn_win_studio::is_open() {
        ui::post(dyn_win_studio::refresh);
    }
    // Without the backends (demo) the island's content isn't ours to refresh.
    if STATE.with(|s| s.borrow().started) {
        on_settings(cfg);
    }
}

/// Apply Studio settings that live in the controller.
fn on_settings(cfg: &Config) {
    apply_quiet(cfg);
    crate::backends::apply(cfg);
    crate::dev::on_settings(cfg);
    apply_agents(cfg);
    let r = STATE.with(|s| s.borrow_mut().sys.apply_settings(system::Settings::from_config(cfg)));
    apply_system(r);
    crate::meeting::on_settings(cfg);
    // The System page's Keep Awake / weather lines (language, glance off).
    publish_live();
    // Lock keys / brightness / USB sources; the visualizer style.
    STATE.with(|s| {
        if let Some(h) = s.borrow().hooks.as_ref() {
            h.set_system_huds(cfg.system.system_huds);
        }
    });
    sync_spectrum();
    let island_hidden = island_hidden();
    let turned_on = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let on = cfg.notifications.enabled;
        // Both ignore a repeat of the same value (this also runs at launch).
        if let Some(m) = s.notify.as_ref() {
            m.set_hide_system_banners(cfg.notifications.hide_system_banner && !island_hidden);
        }
        if let Some(h) = s.hooks.as_ref() {
            h.set_replace_windows_osd(cfg.system.replace_windows_osd);
        }
        let changed = std::mem::replace(&mut s.notify_on, on) != on;
        if changed {
            if let Some(m) = s.notify.as_ref() {
                m.set_enabled(on);
            }
        }
        changed && on
    });
    if turned_on {
        watch_access();
    } else {
        publish_access();
    }
    let (relyric, refilter) = STATE.with(|s| {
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
        (relyric, refilter && s.started)
    });
    if refilter {
        // Apply the new Web Browsing Mode to what is playing right now.
        let raw = STATE.with(|s| s.borrow().raw_now.clone());
        on_now_playing(raw);
    }
    if relyric && STATE.with(|s| s.borrow().lyrics_enabled) {
        if let Some(n) = STATE.with(|s| s.borrow().now.clone()) {
            request_lyrics(&n);
        }
    }
    schedule_lyrics();
}

/// The expanded nudge: move the shown track's own lyric offset by `delta`
/// seconds (`None`: back to 0), saved in `lyrics.per_track_offsets`. The
/// settings change re-times the lyrics at once (`on_settings`).
fn nudge_lyrics(delta: Option<f64>) {
    let Some((artist, title)) = STATE.with(|s| s.borrow().now.as_ref().map(|n| (n.artist.clone(), n.title.clone()))) else {
        return;
    };
    settings::update(|c| match delta {
        Some(d) => {
            c.lyrics.nudge_track_offset(&artist, &title, d);
        }
        None => {
            c.lyrics.per_track_offsets.remove(&dyn_settings::track_key(&artist, &title));
        }
    });
}

/// `%LOCALAPPDATA%\22nd Dynamic\lyrics`.
fn cache_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("22nd Dynamic").join("lyrics")
}

/// `DYN_DEBUG` set: log events to stderr (development).
fn debug_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("DYN_DEBUG").is_some())
}

fn debug_event(ev: &Event) {
    match ev {
        Event::NowPlaying(Some(n)) => eprintln!(
            "[now] {} — {} ({}) {:.1}/{:.1}s rate {} playing {} art {:?}",
            n.title,
            n.artist,
            n.bundle_id,
            n.position_now(),
            n.duration,
            n.playback_rate,
            n.is_playing,
            n.artwork_id
        ),
        Event::NowPlaying(None) => eprintln!("[now] none"),
        Event::Lyrics(u) => eprintln!("[lyrics] {} lines from {}", u.lines.len(), u.source),
        Event::Audio(a) => {
            let outputs: Vec<String> =
                a.picker_rows().iter().map(|o| format!("{}={}{}", o.id, o.name, if o.selected { "*" } else { "" })).collect();
            eprintln!("[audio] bluetooth {} volume {:.3} outputs {outputs:?}", a.default_is_bluetooth(), a.volume)
        }
        Event::Load(_) | Event::Spectrum(_) => {}
        other => eprintln!("[system] {other:?}"),
    }
}

fn handle(ev: Event) {
    if debug_on() {
        debug_event(&ev);
    }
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
        Event::Audio(_)
        | Event::Power(_)
        | Event::Load(_)
        | Event::Privacy(_)
        | Event::Bluetooth(_)
        | Event::Hud(_)
        | Event::Device(_)
        | Event::Fullscreen(_) => {
            let audio = matches!(ev, Event::Audio(_));
            let r = STATE.with(|s| s.borrow_mut().sys.at(now_s()).handle(&ev));
            apply_system(r);
            // The output picker lists the devices and the volume: follow adds /
            // removes / the default, and the level and mute (our own slider
            // writes come back here too, so the slider shows what the system
            // confirmed, e.g. unmuted by raising it).
            if audio {
                let shown = with_island(|i| {
                    let d = i.display_snapshot();
                    (d.outputs, d.volume)
                });
                let system = STATE.with(|s| s.borrow().sys.audio().map(|a| (a.volume, a.muted)));
                if shown != Some((output_rows(), system)) {
                    refresh();
                }
            }
        }
        Event::Notification(_) => {
            // The user hid the island: banners are dropped, not saved for later.
            if island_hidden() {
                return;
            }
            let r = STATE.with(|s| s.borrow_mut().sys.at(now_s()).handle(&ev));
            apply_system(r);
        }
        Event::Spectrum(bands) => on_spectrum(bands),
        Event::Download(_) | Event::Notice(_) | Event::KeepAwake(_) | Event::Weather(_) | Event::Quota(_) => {
            // System notices don't wait for a hidden island.
            if matches!(ev, Event::Notice(_)) && island_hidden() {
                return;
            }
            let live = matches!(ev, Event::KeepAwake(_) | Event::Weather(_) | Event::Quota(_));
            let r = STATE.with(|s| s.borrow_mut().sys.at(now_s()).handle(&ev));
            apply_system(r);
            if live {
                publish_live();
            }
        }
        Event::Hotkey(a) => crate::interact::on_hotkey(a),
        Event::Mixer(m) => {
            STATE.with(|s| s.borrow_mut().mixer = Some(m));
            refresh();
        }
        // The next meeting's pill and card (`crate::meeting`).
        Event::Calendar(u) => crate::meeting::on_update(u),
        // Developer: the Rex watcher, and a long command finished (the shell
        // snippet via `22nd-notify`): `crate::dev`.
        Event::Dev(d) => crate::dev::on_dev(d),
        Event::Agent(_) => {
            if let Event::Agent(a) = &ev {
                if settings::read(|c| c.agents.enabled) {
                    crate::dev_page::on_agent(&a.msg);
                    crate::dev::on_agent(&a.msg);
                }
            }
            let r = STATE.with(|s| s.borrow_mut().sys.at(now_s()).handle(&ev));
            apply_system(r);
        }
        // TODO(Windows): no hot process sampler yet (docs/HANDOFF.md, hot process alert).
        Event::HotProcess(_) => {}
    }
}

/// Run `f` on the system state at the activity clock (`crate::meeting`),
/// then carry out its reaction.
pub(crate) fn with_system<R>(f: impl FnOnce(&mut SystemState) -> (Reaction, R)) -> R {
    let (r, out) = STATE.with(|s| f(s.borrow_mut().sys.at(now_s())));
    apply_system(r);
    out
}

// ---------------------------------------------------------------- focus

thread_local! {
    /// The Windows Focus subscription (`focus.follow_system`), and whether Focus is on.
    static FOCUS: RefCell<Option<dyn_win_system::FocusWatch>> = const { RefCell::new(None) };
    static FOCUS_ON: Cell<bool> = const { Cell::new(false) };
}

/// Subscribe to Windows Focus sessions (one event subscription, no polling).
fn start_focus() {
    let watch = dyn_win_system::FocusWatch::start(|on| ui::post_from_any(move || on_focus(on)));
    let on = watch.as_ref().map(|(_, on)| *on);
    eprintln!("22nd Dynamic: Windows Focus {}", on.map_or("unsupported", |o| if o { "on" } else { "off" }));
    dyn_core::focus::set_system_focus(on);
    FOCUS_ON.with(|f| f.set(on == Some(true)));
    FOCUS.with(|f| *f.borrow_mut() = watch.map(|(w, _)| w));
}

/// Windows Focus turned on / off: re-apply the settings under the new quiet layer.
fn on_focus(on: bool) {
    dyn_core::focus::set_system_focus(Some(on));
    FOCUS_ON.with(|f| f.set(on));
    if STATE.with(|s| s.borrow().started) {
        on_settings(&settings::current());
    }
    if dyn_win_studio::is_open() {
        dyn_win_studio::refresh();
    }
}

/// Put the quiet layer in force: the Studio's Focus preset while Windows Focus is on.
fn apply_quiet(cfg: &Config) {
    let on = FOCUS_ON.with(Cell::get);
    let layer = dyn_core::focus::QuietLayer::for_focus(on, cfg.focus.follow_system, cfg.focus.layer());
    if dyn_core::focus::set_current(layer) {
        eprintln!("22nd Dynamic: quiet layer {layer:?} (Focus {})", if on { "on" } else { "off" });
    }
}

// ---------------------------------------------------------------- agents

/// Start or stop the AI-agent listener (`agents.enabled`; the pipe only this
/// user can open). Its messages arrive as `Event::Agent` on the UI thread.
fn apply_agents(cfg: &Config) {
    let secs = cfg.agents.timeout_secs() as u64;
    let running = STATE.with(|s| {
        let s = s.borrow();
        if let Some(w) = &s.agents_wait {
            w.store(secs, std::sync::atomic::Ordering::SeqCst);
        }
        s.agents.is_some()
    });
    // Also carries the Developer snippets' "command finished" reports.
    if !cfg.agents.enabled {
        crate::dev_page::clear_agents();
    }
    let on = cfg.agents.enabled || cfg.developer.long_commands;
    if on && !running {
        let sink = ui::sink();
        let handler: dyn_ipc::server::Handler = Arc::new(move |i| match i {
            dyn_ipc::server::Incoming::Agent(ev) => sink(Event::Agent(ev)),
            dyn_ipc::server::Incoming::Command(c) => sink(Event::Dev(dyn_core::dev::DevEvent::CommandDone(c))),
            dyn_ipc::server::Incoming::Schedule(op) => ui::post_from_any(move || crate::dev::on_schedule(op)),
        });
        let wait: dyn_ipc::server::WaitSecs = Arc::new(std::sync::atomic::AtomicU64::new(secs));
        let started = dyn_ipc::Endpoint::default_for_user()
            .ok_or_else(|| "no user SID".to_string())
            .and_then(|ep| dyn_ipc::server::listen(ep, handler, wait.clone()).map_err(|e| e.to_string()));
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            match started {
                Ok(l) => {
                    s.agents = Some(l);
                    s.agents_wait = Some(wait);
                    s.agents_error = None;
                }
                Err(e) => {
                    eprintln!("22nd Dynamic: agents listener: {e}");
                    s.agents_error = Some(e);
                }
            }
        });
    } else if !on {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.agents = None;
            s.agents_error = None;
        });
    }
}

thread_local! {
    /// The last hook install / uninstall's outcome (Studio › Agents).
    static HOOKS_RESULT: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Studio › Agents status line: the last result, a listener error, or
/// whether our hooks are installed.
fn agents_line(lang: dyn_settings::Language) -> String {
    use dyn_settings::i18n::t_in;
    if let Some(r) = HOOKS_RESULT.with(|r| r.borrow().clone()) {
        return r;
    }
    if let Some(e) = STATE.with(|s| s.borrow().agents_error.clone()) {
        return t_in(lang, "agents.failed").replace("{n}", &e);
    }
    let on = dyn_ipc::install::Paths::user().is_some_and(|p| dyn_ipc::install::installed(&p));
    t_in(lang, if on { "agents.installed" } else { "agents.not_installed" }).to_string()
}

/// Install (or uninstall) our hooks from the Studio button: preview every
/// file's diff in a confirm box (Cancel is the default), write only on OK,
/// with a timestamped backup beside each file. Never runs on its own.
fn agents_hooks(install: bool) {
    use dyn_settings::i18n::t_in;
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDOK, MB_DEFBUTTON2, MB_ICONWARNING, MB_OKCANCEL};
    let lang = settings::language();
    let set = |text: String| {
        HOOKS_RESULT.with(|r| *r.borrow_mut() = Some(text));
        publish_live();
    };
    let Some(paths) = dyn_ipc::install::Paths::user() else { return set(t_in(lang, "agents.no_agents").into()) };
    if paths.present().is_empty() {
        return set(t_in(lang, "agents.no_agents").into());
    }
    let bridge = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("22nd-notify.exe"))).filter(|p| p.is_file());
    let Some(bridge) = bridge else { return set(t_in(lang, "agents.failed").replace("{n}", "22nd-notify.exe")) };
    let plans = match dyn_ipc::install::plan(&paths, &bridge, install) {
        Ok(p) => p,
        Err(e) => return set(t_in(lang, "agents.failed").replace("{n}", &e.to_string())),
    };
    if plans.is_empty() {
        return set(t_in(lang, "agents.nothing").into());
    }
    // The whole diff, in a text file the user can scroll (Notepad or their
    // editor); the box only asks. Nothing is applied that was not shown.
    let diff: String = plans.iter().map(|p| p.diff()).collect::<Vec<_>>().join("\n");
    let Some(preview) = dyn_core::paths::data_dir().map(|d| d.join("hooks-preview.diff.txt")) else { return };
    let written = std::fs::create_dir_all(preview.parent().unwrap_or(&preview))
        .and_then(|_| std::fs::write(&preview, diff.replace('\n', "\r\n")));
    if let Err(e) = written {
        return set(t_in(lang, "agents.failed").replace("{n}", &e.to_string()));
    }
    let file_w: Vec<u16> = preview.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
    let opened = unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            windows::core::w!("open"),
            PCWSTR(file_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    };
    // ShellExecute returns a value > 32 on success; without the file open, nothing is applied.
    if opened.0 as isize <= 32 {
        return set(t_in(lang, "agents.failed").replace("{n}", &preview.display().to_string()));
    }
    let text = format!("{}\n\n{}", t_in(lang, "agents.preview_file"), preview.display());
    let title = t_in(lang, if install { "agents.install" } else { "agents.uninstall" }).trim_end_matches('…').to_string();
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (text_w, title_w) = (wide(&text), wide(&title));
    let owner = dyn_win_studio::hwnd().map(|h| windows::Win32::Foundation::HWND(h as *mut _));
    let answer = unsafe { MessageBoxW(owner, PCWSTR(text_w.as_ptr()), PCWSTR(title_w.as_ptr()), MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2) };
    if answer != IDOK {
        return;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    match dyn_ipc::install::apply(&plans, now) {
        Ok(backups) => {
            let names: Vec<String> = backups.iter().map(|b| b.display().to_string()).collect();
            set(if names.is_empty() { t_in(lang, "agents.installed").into() } else { t_in(lang, "agents.done").replace("{n}", &names.join(", ")) })
        }
        Err(e) => set(t_in(lang, "agents.failed").replace("{n}", &e.to_string())),
    }
}

/// Answer request `ask_id` of session `key` (a button, or Esc = pass); a
/// stale request does nothing.
pub fn answer_agent(key: u64, ask_id: u64, d: dyn_core::agent::Decision) {
    let (r, answered) = STATE.with(|s| s.borrow_mut().sys.at(now_s()).answer_agent(key, ask_id, d));
    apply_system(r);
    if answered {
        // No request of the session waits any more: the Dev tab stops
        // showing it as waiting (and its dot goes).
        crate::dev_page::on_answered(key);
    }
}

/// The Dev page's model changed (`crate::dev_page`).
pub(crate) fn dev_page_changed() {
    log_err("dev page", with_island(|i| i.dev_page_changed()).unwrap_or(Ok(())));
}

/// A second passed on the Dev page: re-read its clocks. Whether it still shows.
pub(crate) fn dev_page_tick() -> bool {
    let on = with_island(|i| i.dev_page_visible()).unwrap_or(false);
    if on {
        log_err("dev page", with_island(|i| i.dev_page_tick()).unwrap_or(Ok(())));
    }
    on
}

// ---------------------------------------------------------------- system

/// Carry out what the system state asks for after an event or a setting.
fn apply_system(r: Reaction) {
    if let Some(hide) = r.suppress {
        // Also hidden while Rex's Quick Terminal is down over the top edge.
        let hide = hide || crate::dev::quick_terminal_down();
        log_err("fullscreen", with_island(|i| i.set_suppressed(hide)).unwrap_or(Ok(())));
    }
    if r.rearm {
        arm_expiry();
    }
    if r.audio_route_changed {
        // Switching to / from Bluetooth changes the lyric offset (refreshes too).
        schedule_lyrics();
    } else if r.refresh {
        refresh();
    } else if r.suppress.is_some() {
        sync_load_sampling();
    }
}

/// (Re-)arm the one activity expiry one-shot at the arbiter's next deadline
/// (or cancel it: nothing left to expire).
fn arm_expiry() {
    let next = STATE.with(|s| s.borrow().sys.next_deadline());
    ACTIVITY_T.with(|t| match next {
        Some(at) => t.schedule((at - now_s()).max(0.0), on_expiry),
        None => t.cancel(),
    });
}

/// The expiry one-shot fired: drop what is due, re-arm for the rest (a timer
/// that fired a little early, or an entry pushed since, keeps its own).
fn on_expiry() {
    let changed = STATE.with(|s| s.borrow_mut().sys.expire(now_s()));
    arm_expiry();
    if changed {
        refresh();
    }
}

// ---------------------------------------------------------------- notifications

/// Show the monitor's notification access on the Studio's System page (re-read
/// while open).
fn publish_access() {
    let Some(access) = STATE.with(|s| s.borrow().notify.as_ref().map(NotificationMonitor::access)) else { return };
    let a = match access {
        ToastAccess::Unknown => dyn_win_studio::NotificationAccess::Unknown,
        ToastAccess::Allowed => dyn_win_studio::NotificationAccess::Allowed,
        ToastAccess::Denied => dyn_win_studio::NotificationAccess::Denied,
        ToastAccess::Unavailable => dyn_win_studio::NotificationAccess::Unavailable,
    };
    if dyn_win_studio::notification_access() != a {
        dyn_win_studio::set_notification_access(a);
        if dyn_win_studio::is_open() {
            dyn_win_studio::refresh();
        }
    }
}

/// Banners were turned on: Windows answers the access request on the
/// monitor's thread; read the answer a few times while it may still come.
fn watch_access() {
    fn step(left: u32) {
        publish_access();
        let unknown = STATE.with(|s| s.borrow().notify.as_ref().is_some_and(|m| m.access() == ToastAccess::Unknown));
        if left > 0 && unknown && STATE.with(|s| s.borrow().notify_on) {
            ACCESS_T.with(|t| t.schedule(2.0, move || step(left - 1)));
        }
    }
    ACCESS_T.with(|t| t.schedule(0.5, || step(15)));
}

/// The Studio opens: show the access it will read.
pub fn studio_opening() {
    publish_access();
    publish_live();
}

/// Keep Awake, the weather and AI usage readings, for the tray check mark and the
/// Studio's System page (re-read while open).
pub(crate) fn publish_live() {
    let lang = settings::language();
    let (awake, weather, quota) = STATE.with(|s| {
        let s = s.borrow();
        let now = system::unix_now();
        let mut quota: [Option<String>; 2] = [None, None];
        for r in s.sys.quota_readings() {
            quota[r.provider as usize] = Some(dyn_style::quota::status_line(&r, lang, now));
        }
        (s.sys.keep_awake(), s.sys.weather().map(|w| crate::glance::weather_line(w, lang)), quota)
    });
    let until = awake.until.map(local_hm);
    let live = dyn_win_studio::LiveStatus {
        keep_awake: awake.on,
        keep_awake_line: crate::glance::keep_awake_line(awake.on, until.as_deref(), lang),
        weather_line: weather,
        calendar_available: dyn_win_system::has_package_identity(),
        calendar_line: crate::meeting::status_line(lang),
        quota_lines: quota,
        agents_line: agents_line(lang),
        update_line: crate::update::status_line(lang),
        update_available: crate::update::available(),
        rex_hosts_line: crate::dev::hosts_line(lang),
        rex_remote_refused: dyn_rex::remote_control() == Some(false),
    };
    if dyn_win_studio::live_status() != live {
        dyn_win_studio::set_live_status(live);
        if dyn_win_studio::is_open() {
            ui::post(dyn_win_studio::refresh);
        }
    }
}

/// A future moment as local "HH:MM" (the Keep Awake deadline).
fn local_hm(at: std::time::SystemTime) -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let ahead = at.duration_since(std::time::SystemTime::now()).map_or(0, |d| d.as_secs() + 59) / 60;
    let mins = (u64::from(t.wHour) * 60 + u64::from(t.wMinute) + ahead) % (24 * 60);
    format!("{:02}:{:02}", mins / 60, mins % 60)
}

/// The "Downloaded" card was clicked: show the file in its folder (Explorer
/// with it selected), then dismiss the card. `false` when no such card shows.
fn open_download_done() -> bool {
    let Some(name) = STATE.with(|s| s.borrow().sys.download_done_shown()) else { return false };
    if let Some(dir) = dyn_win_system::downloads_dir() {
        show_in_folder(&dir.join(&name));
    }
    let r = STATE.with(|s| s.borrow_mut().sys.at(now_s()).dismiss_download_done());
    apply_system(r);
    true
}

/// Explorer, opened on `path`'s folder with it selected. `DYN_OPEN_DRY_RUN`
/// set: only log it (live checks).
fn show_in_folder(path: &std::path::Path) {
    use std::os::windows::process::CommandExt;
    if std::env::var_os("DYN_OPEN_DRY_RUN").is_some() {
        eprintln!("22nd Dynamic: (dry run) would show {} in Explorer", path.display());
        return;
    }
    let arg = format!("/select,\"{}\"", path.display());
    if let Err(e) = std::process::Command::new("explorer.exe").raw_arg(arg).spawn() {
        eprintln!("22nd Dynamic: Explorer: {e}");
    }
}

/// The shown banner was clicked: bring its source forward, then dismiss it.
fn open_banner() {
    let b = STATE.with(|s| s.borrow().sys.banner().cloned());
    if let Some(b) = b {
        STATE.with(|s| {
            if let Some(m) = s.borrow().notify.as_ref() {
                m.activate(&b);
            }
        });
    }
    dismiss_banner();
}

/// Seconds "Copied" shows before the banner goes.
const COPIED_SECS: f64 = 1.2;

/// "Copy code" on the shown banner: its one-time code to the clipboard, the
/// button says "Copied", then the banner goes.
fn copy_code() {
    let Some(b) = STATE.with(|s| s.borrow().sys.banner().cloned()) else { return };
    let Some(code) = b.otp.as_deref() else { return };
    if !dyn_win_notify::copy_to_clipboard(code) {
        eprintln!("22nd Dynamic: the clipboard is busy; code not copied");
        return;
    }
    STATE.with(|s| s.borrow_mut().copied = Some(b.id));
    refresh();
    COPY_T.with(|t| {
        t.schedule(COPIED_SECS, move || {
            let still = STATE.with(|s| s.borrow().sys.banner().is_some_and(|c| c.id == b.id));
            if still {
                dismiss_banner();
            }
        })
    });
}

/// Dismiss the shown banner (the next one in line comes).
fn dismiss_banner() {
    let r = STATE.with(|s| s.borrow_mut().sys.at(now_s()).dismiss_banner());
    apply_system(r);
}

fn banner_shown() -> bool {
    with_island(|i| i.banner_shown()).unwrap_or(false)
}

/// Swiped away: the banner, or the attached activity / alert.
pub(crate) fn dismiss_activity() {
    if banner_shown() {
        dismiss_banner();
        return;
    }
    let Some(id) = with_island(|i| i.display_snapshot().activity.map(|a| a.id)).flatten() else { return };
    // The meeting pill swiped away: that meeting is dismissed.
    crate::meeting::swiped(id);
    let r = STATE.with(|s| s.borrow_mut().sys.at(now_s()).dismiss(id));
    apply_system(r);
}

/// The shown track's playback position and duration (seconds), if any.
pub(crate) fn media_position() -> Option<(f64, f64)> {
    STATE.with(|s| {
        let s = s.borrow();
        let n = s.now.as_ref()?;
        Some((s.clock.position(Instant::now()), n.duration))
    })
}

/// CPU/RAM is sampled only while the floating idle pill or the System page shows
/// it (and the visualizer listens only while its equalizer moves on screen).
fn sync_load_sampling() {
    let Some((idle, page)) = with_island(|i| (i.shows_idle_status(), i.system_page_visible())) else { return };
    STATE.with(|s| {
        let s = s.borrow();
        if let Some(h) = s.hooks.as_ref() {
            h.set_load_sampling(s.sys.wants_load_sampling(idle, page));
        }
    });
    sync_spectrum();
}

/// Loopback capture for the visualizer: on only while a live style's
/// equalizer moves on screen (compact, playing, not hidden); off costs nothing.
fn sync_spectrum() {
    let Some(running) = with_island(|i| i.eq_running()) else { return };
    let on = system::wants_spectrum(settings::read(|c| c.media.visualizer_style), running);
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !on {
            s.viz.reset();
        }
        if let Some(h) = s.hooks.as_ref() {
            h.set_spectrum(on);
        }
    });
}

/// A spectrum frame (at most ~30 a second, only while listening): smoothed
/// and handed straight to the equalizer, no refresh.
fn on_spectrum(bands: [f32; 5]) {
    let frame = STATE.with(|s| s.borrow_mut().viz.feed(bands));
    log_err("visualizer", with_island(|i| i.set_spectrum(frame)).unwrap_or(Ok(())));
}

/// Scroll over the island: `steps` volume steps (+ = up), then the HUD. This
/// app's own volume changes come back as `Audio` only, so the HUD is shown here.
fn volume_steps(steps: i32) {
    let mut hud = None;
    for _ in 0..steps.unsigned_abs() {
        if let Some(h) = system::nudge_volume(steps > 0) {
            hud = Some(h);
        }
    }
    if let Some(h) = hud {
        let r = STATE.with(|s| s.borrow_mut().sys.at(now_s()).handle(&Event::Hud(h)));
        apply_system(r);
    }
}

// ---------------------------------------------------------------- pages

fn on_pages_event(e: PagesEvent) {
    match e {
        PagesEvent::DragHover(true) => {
            let opened = with_island(|i| -> windows::core::Result<bool> {
                i.set_page(Page::Shelf)?;
                if i.mode() == Mode::Expanded {
                    return Ok(false);
                }
                i.apply(Mode::Expanded, true)?;
                Ok(true)
            });
            match opened {
                Some(Ok(true)) => STATE.with(|s| s.borrow_mut().opened_by_drag = true),
                Some(Err(e)) => log_err("drag", Err(e)),
                _ => {}
            }
        }
        PagesEvent::DragHover(false) => {
            if STATE.with(|s| std::mem::take(&mut s.borrow_mut().opened_by_drag)) {
                let r = with_island(|i| if i.mode() == Mode::Expanded { i.apply(i.resting_mode(), true) } else { Ok(()) });
                log_err("drag", r.unwrap_or(Ok(())));
            }
        }
        PagesEvent::Dropped => STATE.with(|s| s.borrow_mut().opened_by_drag = false),
        PagesEvent::TimerChanged => push_timer(),
        PagesEvent::ShelfEmptied => log_err("shelf", with_island(|i| i.refit_page()).unwrap_or(Ok(()))),
        PagesEvent::TimerFinished => {
            let done = crate::pages::focus_done_activity(settings::language(), 0);
            let r = STATE.with(|s| s.borrow_mut().sys.at(now_s()).push(Kind::FocusDone, done));
            apply_system(r);
        }
    }
}

/// The compact countdown ("24:59") changed: patch it into the display. A
/// timer that starts or ends changes what the arbiter attaches / splits off
/// (timer vs media): a full refresh then.
fn push_timer() {
    // Its labels only (the compact wing, a paired timer's digits), unless the
    // timer started, ended, paused or resumed: that is a refresh.
    let r = with_island(|i| i.set_timer(i.pages().timer_compact_text(), i.pages().timer_ring()));
    match r {
        Some(Ok(true)) | None => {}
        Some(Ok(false)) => refresh(),
        Some(Err(e)) => log_err("timer", Err(e)),
    }
}

// ---------------------------------------------------------------- pointer

/// What the pointer does on the island (the input layer's sink): hover opens,
/// a click opens, double-click activates the source app, middle-click plays /
/// pauses, scroll changes the volume, and the expanded island's controls (tab
/// row, gear, media buttons, progress bar) act on release.
pub struct Pointer;

impl Pointer {
    fn activate(c: Control) {
        match c {
            Control::Tab(page) => log_err("page", with_island(|i| i.set_page(page)).unwrap_or(Ok(()))),
            Control::Gear => settings::open_studio(None),
            // The pin: the setting is the state (persisted; the island follows it, `pin_changed`).
            Control::Pin => settings::update(|c| c.island.keep_expanded = !c.island.keep_expanded),
            Control::Prev => action("prev"),
            Control::Toggle => action("toggle"),
            Control::Next => action("next"),
            Control::NudgeEarlier => action("lyrics-earlier"),
            Control::NudgeReset => action("lyrics-offset-reset"),
            Control::NudgeLater => action("lyrics-later"),
            Control::Seek(f) => {
                let duration = STATE.with(|s| s.borrow().now.as_ref().map_or(0.0, |n| n.duration));
                if duration > 0.0 {
                    action(&format!("seek:{}", f64::from(f) * duration));
                }
            }
            Control::Shuffle => action("shuffle"),
            Control::Repeat => action("repeat"),
            Control::Output => action("picker"),
            Control::Device(i) => {
                let id = with_island(|isl| isl.display_snapshot().outputs.get(i).map(|o| o.id)).flatten();
                if let Some(id) = id {
                    action(&format!("output:{id}"));
                }
            }
            Control::PickerView(view) => log_err("picker", with_island(|i| i.set_picker_view(view)).unwrap_or(Ok(()))),
            Control::OutputVolume(f) => output_volume(f, true),
            Control::SoundSettings => action("sound-settings"),
            Control::MixerLevel(i, f) => {
                if let Some(key) = mixer_key(i) {
                    mixer_level(key, dyn_core::mixer::level_from_fraction(f), true);
                }
            }
            Control::MixerMute(i) => {
                let app = with_island(|isl| isl.display_snapshot().mixer.and_then(|m| m.apps.get(i).cloned())).flatten();
                if let Some(a) = app {
                    let muted = !a.muted;
                    update_mixer_app(&a.key, |a| a.muted = muted);
                    action(&dyn_core::mixer::MixerAction::Mute { key: a.key, muted }.encode());
                }
            }
        }
    }
}

impl InputSink for Pointer {
    fn state(&self) -> InputState {
        with_island(|i| i.input_state())
            .unwrap_or(InputState { mode: Mode::Idle, hover_open: false, hover_delay_ms: 0, keep_expanded: false })
    }

    fn hover(&self, inside: bool) {
        // A due banner under the pointer stays (`banner::GRACE_SECS` at a
        // time); an alert card's dwell pauses.
        STATE.with(|s| s.borrow_mut().sys.at(now_s()).set_hovered(inside));
        arm_expiry();
        log_err("hover", with_island(|i| i.set_hover_inside(inside)).unwrap_or(Ok(())));
        // Auto-hide may have tucked / revealed the idle pill.
        sync_load_sampling();
    }

    fn expand(&self) {
        // Hovering a banner (or the "Downloaded" card) keeps it readable (and
        // clickable) instead of opening the island.
        if banner_shown() || STATE.with(|s| s.borrow().sys.download_done_shown().is_some()) {
            return;
        }
        let r = with_island(|i| -> windows::core::Result<()> {
            if i.mode() == Mode::Expanded {
                return Ok(());
            }
            // Side by side: the page of the side under the pointer.
            if let Some(page) = i.pair_page_under_pointer() {
                i.set_page(page)?;
            }
            i.apply(Mode::Expanded, true)
        });
        log_err("expand", r.unwrap_or(Ok(())));
    }

    fn collapse(&self) {
        // Our menu / Share sheet took the pointer: its end decides (`keys::hold`).
        if crate::keys::held() {
            return;
        }
        log_err("collapse", with_island(|i| i.apply(i.resting_mode(), true)).unwrap_or(Ok(())));
    }

    fn click(&self) {
        if open_download_done() {
            return;
        }
        // Side by side: the trailing side's own click (a Rex pill focuses
        // its block, an agent its pane); media / the timer open their page.
        if let Some(slot) = with_island(|i| i.pair_under_press()).flatten() {
            if slot.activity.as_ref().is_some_and(|a| crate::dev::click(a.id)) {
                return;
            }
            self.expand();
            return;
        }
        // A developer card / pill: focus its Rex block (`crate::dev`).
        if let Some(id) = with_island(|i| i.activity_id()).flatten() {
            if crate::dev::click(id) {
                return;
            }
        }
        self.expand();
    }

    fn double_click(&self) {
        action("activate-source");
    }

    fn middle_click(&self) {
        if banner_shown() {
            dismiss_banner();
            return;
        }
        action("toggle");
    }

    fn right_click(&self) {
        if banner_shown() {
            dismiss_banner();
        }
    }

    fn swipe_move(&self, pts: f64) {
        // The island leans the way the fingers go, where a swipe acts.
        if crate::interact::swipes() {
            log_err("swipe", with_island(|i| i.stretch(pts as f32)).unwrap_or(Ok(())));
        }
    }

    fn swipe_end(&self, dir: Option<dyn_style::gesture::SwipeDir>) {
        log_err("swipe", with_island(|i| i.release_stretch(dir.is_some())).unwrap_or(Ok(())));
        if let (Some(dir), Some(mode)) = (dir, with_island(|i| i.mode())) {
            crate::interact::swipe(dir, mode);
        }
    }

    fn peek(&self, on: bool) {
        log_err("peek", with_island(|i| i.peek(on)).unwrap_or(Ok(())));
    }

    fn scroll_steps(&self, steps: i32) {
        // Over the Dev page the wheel scrolls its rows (wheel up = list up).
        if with_island(|i| i.scroll_dev_page(-steps)).and_then(Result::ok).unwrap_or(false) {
            return;
        }
        // Over the open output picker the wheel scrolls its rows (wheel up = list up).
        if with_island(|i| i.picker_open()).unwrap_or(false) {
            log_err("picker", with_island(|i| i.scroll_picker(-steps)).unwrap_or(Ok(())));
            return;
        }
        volume_steps(steps);
    }

    fn pointer_down(&self, p: Point) -> bool {
        // Side by side, a click acts on the side it went down on.
        with_island(|i| i.note_press(p));
        // The ask card's buttons answer on release over the same button of
        // the same request — and only a press that began once the card was
        // armed (`ARM_SECS` after its request came on it).
        if let Some(hit) = with_island(|i| i.ask_hit(p)).flatten() {
            let armed = with_island(|i| dyn_style::agent::armed(i.ask_since(), now_s())).unwrap_or(false);
            STATE.with(|s| s.borrow_mut().ask_press = armed.then_some(hit));
            return true;
        }
        // A Dev page row: its click on release over the same row.
        if let Some(a) = with_island(|i| i.dev_page_hit(p)).flatten() {
            STATE.with(|s| s.borrow_mut().dev_press = Some(a));
            return true;
        }
        // The banner takes every left press: open on release, or the ×.
        if let Some(hit) = with_island(|i| i.banner_hit(p)).flatten() {
            STATE.with(|s| s.borrow_mut().banner_press = Some(hit));
            return true;
        }
        let Some(c) = with_island(|i| i.control_at(p)).flatten() else { return false };
        STATE.with(|s| s.borrow_mut().pressed = Some(c));
        show_press(c, true, Some(p));
        // A press on the progress bar shows the knob and holds the fill
        // under the pointer; the seek is sent once, on release (macOS).
        if matches!(c, Control::Seek(_)) {
            scrub(p);
        }
        // The output volume slider follows the pointer at once.
        if let Control::OutputVolume(f) = c {
            output_volume(f, false);
        }
        // A mixer slider follows the pointer at once (the app's volume too).
        if let Control::MixerLevel(i, f) = c {
            if let Some(key) = mixer_key(i) {
                mixer_level(key, dyn_core::mixer::level_from_fraction(f), false);
            }
        }
        true
    }

    fn pointer_drag(&self, p: Point) {
        // A held button lets go while the pointer is off it, and presses
        // again when it comes back.
        let Some(pressed) = STATE.with(|s| s.borrow().pressed) else { return };
        if matches!(pressed, Control::Seek(_)) {
            // The knob follows the pointer along the bar.
            scrub(p);
            return;
        }
        if let Control::OutputVolume(_) = pressed {
            output_volume(with_island(|isl| isl.volume_fraction(p)).unwrap_or(0.0), false);
            return;
        }
        if let Control::MixerLevel(..) = pressed {
            // The held app (by key: the list may reorder mid-drag).
            if let Some((key, _)) = with_island(|isl| isl.mixer_drag()).flatten() {
                let f = with_island(|isl| isl.mixer_fraction(p)).unwrap_or(0.0);
                mixer_level(key, dyn_core::mixer::level_from_fraction(f), false);
            }
            return;
        }
        let under = with_island(|i| i.control_at(p)).flatten();
        show_press(pressed, holds_press(pressed, under), Some(p));
    }

    fn pointer_move(&self, p: Option<Point>) {
        let over = p.and_then(|p| with_island(|i| i.control_at(p)).flatten());
        track_hover(matches!(over, Some(Control::Seek(_))));
        // Secondary controls near the pointer fade up (`reveal`).
        log_err("reveal", with_island(|i| i.set_pointer(p)).unwrap_or(Ok(())));
    }

    fn pointer_up(&self, p: Point) {
        if let Some((button, key, ask_id)) = STATE.with(|s| s.borrow_mut().ask_press.take()) {
            if with_island(|i| i.ask_hit(p)).flatten() == Some((button, key, ask_id)) {
                answer_agent(key, ask_id, button.decision());
            }
            return;
        }
        if let Some(a) = STATE.with(|s| s.borrow_mut().dev_press.take()) {
            if with_island(|i| i.dev_page_hit(p)).flatten().as_ref() == Some(&a) {
                crate::dev::run_action(&a);
            }
            return;
        }
        if let Some(hit) = STATE.with(|s| s.borrow_mut().banner_press.take()) {
            // Released on the part it went down on.
            if with_island(|i| i.banner_hit(p)).flatten() == Some(hit) {
                match hit {
                    // A meeting card: the body and the button join, the × dismisses the meeting.
                    crate::banner::Hit::Open | crate::banner::Hit::Copy if crate::meeting::card_shown() => {
                        action("calendar-join")
                    }
                    crate::banner::Hit::Close if crate::meeting::card_shown() => action("calendar-dismiss"),
                    // A dev server's port card: the body and Open open it, the × dismisses it.
                    crate::banner::Hit::Open | crate::banner::Hit::Copy if crate::dev::port_card_shown() => {
                        crate::dev::port_clicked(true)
                    }
                    crate::banner::Hit::Close if crate::dev::port_card_shown() => crate::dev::port_clicked(false),
                    // The update card: the body and Update install it, the × is Later.
                    crate::banner::Hit::Open | crate::banner::Hit::Copy if crate::update::card_shown() => action("update-install"),
                    crate::banner::Hit::Close if crate::update::card_shown() => action("update-later"),
                    // What's New: the body opens Studio's page, the × dismisses it.
                    crate::banner::Hit::Open | crate::banner::Hit::Copy if crate::onboarding::card_shown() => action("whats-new-open"),
                    crate::banner::Hit::Close if crate::onboarding::card_shown() => action("whats-new-later"),
                    crate::banner::Hit::Open => open_banner(),
                    crate::banner::Hit::Close => dismiss_banner(),
                    crate::banner::Hit::Copy => copy_code(),
                }
            }
            return;
        }
        let Some(pressed) = STATE.with(|s| s.borrow_mut().pressed.take()) else { return };
        show_press(pressed, false, None);
        let now = with_island(|i| i.control_at(p)).flatten();
        match (pressed, now) {
            // Clicked or dragged along the bar: seek where it was let go.
            (Control::Seek(_), _) => {
                if let Some(b) = end_scrub(Some(p)) {
                    Pointer::activate(Control::Seek(b));
                }
                track_hover(matches!(now, Some(Control::Seek(_))));
            }
            // Let go anywhere: the level where the pointer is (x only).
            (Control::OutputVolume(_), _) => output_volume(with_island(|isl| isl.volume_fraction(p)).unwrap_or(0.0), true),
            (Control::MixerLevel(i, _), _) => {
                let f = with_island(|isl| isl.mixer_fraction(p)).unwrap_or(0.0);
                let key = with_island(|isl| isl.mixer_drag()).flatten().map(|(k, _)| k).or_else(|| mixer_key(i));
                if let Some(key) = key {
                    mixer_level(key, dyn_core::mixer::level_from_fraction(f), true);
                }
            }
            (Control::MixerMute(i), Some(Control::MixerMute(j))) if i == j => Pointer::activate(pressed),
            (c, Some(n)) if n == c => Pointer::activate(c),
            _ => {}
        }
    }

    fn drag_begin(&self) -> bool {
        let armed = with_island(|i| crate::dock::begin(i)).unwrap_or(false);
        if armed {
            island_press(true);
        }
        armed
    }

    fn drag_move(&self, dx: i32, dy: i32, free: bool) {
        // A drag is not a hold (the swell stays while it is carried).
        ISLAND_HOLD.with(|h| h.set((h.get().0, false)));
        with_island(|i| crate::dock::moved(i, dx, dy, free));
    }

    fn drag_end(&self, free: bool) -> bool {
        island_press(false);
        with_island(|i| crate::dock::end(i, free)).unwrap_or(false)
    }

    fn pointer_cancel(&self) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.banner_press = None;
            s.ask_press = None;
        });
        if let Some(pressed) = STATE.with(|s| s.borrow_mut().pressed.take()) {
            show_press(pressed, false, None);
            if let Control::Seek(_) = pressed {
                end_scrub(None);
                track_hover(false);
            }
            if let Control::MixerLevel(..) = pressed {
                log_err("mixer", with_island(|i| i.set_mixer_drag(None)).unwrap_or(Ok(())));
            }
            if let Control::OutputVolume(_) = pressed {
                log_err("volume", with_island(|i| i.set_volume_drag(None, None)).unwrap_or(Ok(())));
            }
        }
    }
}

/// The picker's output volume slider at fraction `f` (whole percent): the
/// row holds it and the system follows at once; `done` (released) lets go,
/// the row keeping the level until the system reports it.
fn output_volume(f: f32, done: bool) {
    let level = (f.clamp(0.0, 1.0) * 100.0).round() / 100.0;
    let changed = with_island(|isl| isl.volume_drag() != Some(level)).unwrap_or(false);
    let r = with_island(|isl| if done { isl.set_volume_drag(None, Some(level)) } else { isl.set_volume_drag(Some(level), None) });
    log_err("volume", r.unwrap_or(Ok(())));
    if changed || done {
        action(&format!("output-volume:{level:.2}"));
    }
    // A refused write (no software volume): back to the system's level and
    // mute once the drag lets go, not the level it was let go at.
    if done && VOLUME_REFUSED.with(|r| r.replace(false)) {
        refresh();
    }
}

thread_local! {
    /// The output slider's last write was refused by the device.
    static VOLUME_REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The key of shown mixer app `i`.
fn mixer_key(i: usize) -> Option<String> {
    with_island(|isl| isl.display_snapshot().mixer.and_then(|m| m.apps.get(i).map(|a| a.key.clone()))).flatten()
}

/// Mixer slider of app `key` at `level`: sent to the app's sessions now;
/// `done` (released) drops the drag hold and keeps the level on the row
/// until the sessions report it.
fn mixer_level(key: String, level: f32, done: bool) {
    let r = with_island(|isl| {
        if done {
            isl.set_mixer_drag(None)
        } else if isl.mixer_drag() != Some((key.clone(), level)) {
            isl.set_mixer_drag(Some((key.clone(), level)))
        } else {
            Ok(())
        }
    });
    log_err("mixer", r.unwrap_or(Ok(())));
    if done {
        update_mixer_app(&key, |a| a.level = level);
    }
    action(&dyn_core::mixer::MixerAction::Level { key, level }.encode());
}

/// Change app `key` of the shown mixer (and the controller's copy) at once,
/// before its sessions report the change.
fn update_mixer_app(key: &str, f: impl Fn(&mut dyn_core::mixer::MixerApp)) {
    STATE.with(|s| {
        if let Some(a) = s.borrow_mut().mixer.as_mut().and_then(|m| m.apps.iter_mut().find(|a| a.key == key)) {
            f(a);
        }
    });
    refresh();
}

/// Progress-bar drag at `p` (knob + held fill).
fn scrub(p: Point) {
    log_err("scrub", with_island(|i| i.set_scrub(p)).unwrap_or(Ok(())));
}

/// End of a bar drag (`None`: cancelled): where to seek, if anywhere.
fn end_scrub(p: Option<Point>) -> Option<f32> {
    match with_island(|i| i.end_scrub(p))? {
        Ok(seek) => seek,
        Err(e) => {
            log_err("scrub", Err(e));
            None
        }
    }
}

/// The progress track grows while the pointer is over it.
fn track_hover(over: bool) {
    log_err("track hover", with_island(|i| i.set_track_hover(over)).unwrap_or(Ok(())));
}

/// The pointer keeps a press on `pressed` while it is over that control.
fn holds_press(pressed: Control, under: Option<Control>) -> bool {
    under == Some(pressed)
}

thread_local! {
    /// The control drawn pressed, so a drag only animates on a change.
    static PRESS_SHOWN: Cell<Option<Control>> = const { Cell::new(None) };
    /// The island press: (generation, held and not moved). A hold of
    /// `ISLAND_PRESS.hold` on a resting island opens it.
    static ISLAND_HOLD: Cell<(u64, bool)> = const { Cell::new((0, false)) };
}

/// The island itself went down (`true`, no control under the pointer) or
/// was let go / dragged away: swell or settle, and arm the hold.
fn island_press(down: bool) {
    let (gen, _) = ISLAND_HOLD.with(|h| h.get());
    let gen = gen.wrapping_add(1);
    ISLAND_HOLD.with(|h| h.set((gen, down)));
    log_err("swell", with_island(|i| i.swell(down)).unwrap_or(Ok(())));
    if !down {
        return;
    }
    let state = with_island(|i| i.input_state());
    if !state.is_some_and(|s| crate::polish::hold_expands(s.mode, s.hover_open)) {
        return;
    }
    crate::ui::dispatch_after(dyn_style::timing::ISLAND_PRESS.hold, move || {
        if ISLAND_HOLD.with(|h| h.get()) != (gen, true) {
            return;
        }
        // Held: open now (the release then finds it open), settling the swell.
        ISLAND_HOLD.with(|h| h.set((gen, false)));
        log_err("swell", with_island(|i| i.swell(false)).unwrap_or(Ok(())));
        log_err("hold", with_island(|i| if i.mode() != Mode::Expanded { i.apply(Mode::Expanded, true) } else { Ok(()) }).unwrap_or(Ok(())));
    });
}

/// Draw `c` pressed (`down`, the glow from the pointer `at`) or released,
/// if that changes anything.
fn show_press(c: Control, down: bool, at: Option<Point>) {
    let want = down.then_some(c);
    if PRESS_SHOWN.with(|s| s.replace(want)) == want {
        return;
    }
    log_err("press", with_island(|i| i.press(c, down, at)).unwrap_or(Ok(())));
}

// ---------------------------------------------------------------- media

fn on_now_playing(np: Option<NowPlaying>) {
    let now = Instant::now();
    let peeked = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.raw_now = np.clone();
        let raw_key = np.as_ref().map(|n| n.track_key());
        let np = if s.web_filter { s.guard.filter(np) } else { np };
        // Showing a held track instead of the raw sample: re-check when it ends.
        let guard_expiry = if holding(np.as_ref(), raw_key.as_deref()) { s.guard.expires_in() } else { None };
        let old_key = s.now.as_ref().map(|n| n.track_key());
        let new_key = np.as_ref().map(|n| n.track_key());
        // Nothing playing (`None`): the artwork is kept (the island hides it). If
        // the same track comes back, the gate says Keep and the cover is still there.
        if let Some(n) = &np {
            let last = s.last_track.take();
            let changed_for_art = last.as_ref().map(|l| l.track_key()) != Some(n.track_key());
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
        (np, changed, s.art_gate.recheck_at(), guard_expiry, old_key, new_key)
    });
    let (np, track_changed, recheck, guard_expiry, old_key, new_key) = peeked;
    if track_changed {
        up_next(old_key.as_deref(), new_key.as_deref(), np.as_ref());
    }
    schedule_guard_recheck(guard_expiry);
    if track_changed {
        schedule_trim();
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
}

/// A new track: widen the resting pill to "title · artist" for a moment
/// (`glance::peek_wanted` decides), or end a peek of the previous track.
fn up_next(old: Option<&str>, new: Option<&str>, np: Option<&NowPlaying>) {
    let Some(mode) = with_island(|i| i.mode()) else { return };
    let (hidden, since) = STATE.with(|s| {
        let s = s.borrow();
        (s.sys.suppressed(), s.user_skip.map(|t| t.elapsed().as_secs_f64()))
    });
    let gate = crate::glance::PeekGate {
        mode,
        hidden: hidden || island_hidden(),
        playing: np.is_some_and(|n| n.is_playing),
        since_user_skip: since,
    };
    let text = np
        .filter(|_| dyn_core::focus::current().peeks && crate::glance::peek_wanted(old, new, gate))
        .and_then(|n| crate::glance::peek_text(&n.title, &n.artist));
    let on = text.is_some();
    STATE.with(|s| s.borrow_mut().peek = text);
    PEEK_T.with(|t| {
        if on {
            t.schedule(crate::glance::PEEK_SECS, || {
                STATE.with(|s| s.borrow_mut().peek = None);
                refresh();
            });
        } else {
            t.cancel();
        }
    });
}

/// The guard shows a held track instead of the raw sample (`raw_key`).
fn holding(shown: Option<&NowPlaying>, raw_key: Option<&str>) -> bool {
    shown.is_some_and(|n| Some(n.track_key().as_str()) != raw_key)
}

/// While the guard holds a track, nothing may arrive from the source (a clip
/// keeps playing): re-filter the latest raw sample once the held track ends.
fn schedule_guard_recheck(after: Option<Duration>) {
    GUARD_T.with(|t| match after {
        Some(after) => t.schedule(after.as_secs_f64() + 0.05, || {
            let raw = STATE.with(|s| s.borrow().raw_now.clone());
            on_now_playing(raw);
        }),
        None => t.cancel(),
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
                Some(bytes) => Some(Rc::<[u8]>::from(bytes.as_slice())),
                None => s.stale_art.take().filter(|(sid, _)| *sid == id).map(|(_, img)| img),
            };
            // Bytes WIC can't decode count as no artwork (placeholder, no accent).
            let decoded = image.and_then(|img| decode_accent(&img).map(|accent| (img, accent)));
            s.accent = decoded.as_ref().and_then(|(_, a)| *a);
            s.artwork = decoded.map(|(img, _)| img);
            s.artwork_id = Some(id);
        }
    }
}

/// Decode the artwork (kept by the renderer for the tiles that draw it
/// next) and sample its accent: `None` if undecodable, else the album tint
/// (if it has a vibrant hue).
fn decode_accent(bytes: &Rc<[u8]>) -> Option<Option<(f64, f64, f64)>> {
    let rgba = with_island(|i| i.renderer().thumbnail_rgba(bytes, crate::tint::SIDE))?.ok()?;
    Some(crate::tint::dominant(&rgba))
}

/// Re-run the artwork gate once a held-back shared cover becomes acceptable.
fn schedule_art_recheck(at: Instant) {
    let secs = at.saturating_duration_since(Instant::now()).as_secs_f64() + 0.02;
    ART_T.with(|t| {
        t.schedule(secs, || {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                let Some(n) = s.now.clone() else { return };
                let d = s.art_gate.observe(Some(&n), &n, false, Instant::now());
                apply_art(&mut s, d, &n);
            });
            push_artwork();
            refresh();
        })
    });
}

fn push_artwork() {
    let art = STATE.with(|s| s.borrow().artwork.clone());
    log_err("artwork", with_island(|i| i.set_artwork(art)).unwrap_or(Ok(())));
}

// ---------------------------------------------------------------- lyrics

/// Ask for the lyrics of `n`. A browser source first has its YouTube video
/// id looked up on a helper thread (UI Automation on the browser window; the
/// id picks lyrics timed for that video), then asks; the id is remembered for
/// the track. Without an id the browser session still asks as a video (text
/// search fallback on the cleaned title, `LyricsService::request_video`). A
/// lookup that finishes after a newer request stays silent.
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
    if !dyn_win_media::is_browser_aumid(&n.bundle_id) {
        lyrics.request_with_video_id(n, known.as_deref());
        return;
    }
    if known.is_some() {
        lyrics.request_video(n, known.as_deref());
        return;
    }
    let (np, fallback) = (n.clone(), lyrics.clone());
    let spawned = std::thread::Builder::new().name("dyn-video-id".into()).spawn(move || {
        let id = dyn_win_media::youtube_video_id(&np.bundle_id, &np.title);
        if debug_on() {
            eprintln!("[video-id] {}", id.as_deref().unwrap_or("none"));
        }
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

/// What the lyric display shows at a position.
#[derive(Clone, Debug, PartialEq)]
struct LyricView {
    /// Index of the active line.
    idx: Option<usize>,
    lyric: Option<String>,
    next: Vec<String>,
    /// The expanded lyric area: the last sung line before the active one and
    /// the first one after it.
    prev: Option<String>,
    after: Option<String>,
    /// Seconds until the next line starts (None: last line, paused).
    next_in: Option<f64>,
}

/// The active line at `pos` (with `offset`), the `extra` lines after it, and
/// when the next line starts at playback `rate` (only while playing).
fn lyric_view(lines: &[LyricLine], pos: f64, offset: f64, extra: usize, playing: bool, rate: f64) -> LyricView {
    let idx = active_line(lines, pos, offset);
    let lyric = idx.map(|i| lines[i].text.clone()).filter(|t| !t.trim().is_empty());
    let next = dyn_core::status::upcoming_lines(lines, idx, extra);
    let prev = dyn_core::status::previous_line(lines, idx);
    let after = dyn_core::status::upcoming_lines(lines, idx, 1).pop();
    let next_in = if playing && rate > 0.0 {
        let n = idx.map_or(0, |i| i + 1);
        lines.get(n).map(|l| ((l.start + offset - pos) / rate).max(0.02))
    } else {
        None
    };
    LyricView { idx, lyric, next, prev, after, next_in }
}

/// Show the active lyric line and schedule a wake-up exactly at the next
/// one. The caller changed more than the line (a track, a seek, lyrics
/// loaded): everything is refreshed.
fn schedule_lyrics() {
    show_lyrics(true);
}

/// [`schedule_lyrics`]; `full: false` is the one-shot's own step, which
/// redraws only the lyric labels ([`refresh_lyric`]).
fn show_lyrics(full: bool) {
    let next_in = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.translation = None;
        s.lyric_prev = None;
        s.lyric_after = None;
        s.lyric_idx = None;
        s.karaoke = None;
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
        let on_bt = s.sys.audio().is_some_and(|a| a.default_is_bluetooth());
        let (offset, extra) = settings::read(|c| {
            (c.lyrics.offset_for(&now.artist, &now.title, on_bt), usize::from(c.lyrics.pill_lines).saturating_sub(1))
        });
        let view = lyric_view(&s.lines, pos, offset, extra, now.is_playing, now.playback_rate);
        if debug_on() && view.lyric != s.lyric {
            eprintln!("[line] {pos:.2}s {:?} (next in {:?})", view.lyric, view.next_in);
        }
        s.lyric = view.lyric;
        s.lyric_next = view.next;
        s.lyric_prev = view.prev;
        s.lyric_after = view.after;
        s.lyric_idx = view.idx;
        let karaoke = settings::read(|c| c.lyrics.transition == dyn_settings::Transition::Karaoke);
        s.karaoke = view
            .idx
            .filter(|_| karaoke)
            .and_then(|i| dyn_core::karaoke::LineFill::new(&s.lines, i, pos, offset, now.is_playing, now.playback_rate, at));
        s.translation = settings::read(|c| c.lyrics.translation_of(view.idx.map(|i| &s.lines[i])));
        view.next_in
    });
    if full {
        refresh();
    } else {
        refresh_lyric();
    }
    LYRIC_T.with(|t| match next_in {
        Some(secs) => t.schedule(secs + 0.01, || show_lyrics(false)),
        None => t.cancel(),
    });
}

/// A screen reader invoked one side of a paired island (`uia`): the same
/// as a click on it — a Rex pill or an agent focuses its block, otherwise
/// the island opens on that side's page.
pub fn invoke_side(side: dyn_core::pair::Side) {
    let Some((id, page)) = with_island(|i| i.pair_side(side)).flatten() else { return };
    if id.is_some_and(crate::dev::click) {
        return;
    }
    let r = with_island(|i| -> windows::core::Result<()> {
        if let Some(page) = page {
            i.set_page(page)?;
        }
        if i.mode() == Mode::Expanded {
            return Ok(());
        }
        i.apply(Mode::Expanded, true)
    });
    log_err("invoke", r.unwrap_or(Ok(())));
}

/// The lyric line moved on: only the lyric labels are redrawn
/// ([`Island::set_lyric`]); a full [`refresh`] when more changed (a line
/// came or went, lyrics loaded). Built as `refresh` builds those fields.
fn refresh_lyric() {
    let step = STATE.with(|s| {
        let s = s.borrow();
        if !s.started {
            return None;
        }
        let has_lyrics = s.now.as_ref().is_some_and(|n| n.track_key() == s.lyrics_key) && !s.lines.is_empty();
        let keep = |v: &Option<String>| if has_lyrics { v.clone() } else { None };
        Some(crate::island::LyricStep {
            lyric: s.lyric.clone(),
            next: if s.lyric.is_some() { s.lyric_next.clone() } else { Vec::new() },
            prev: keep(&s.lyric_prev),
            after: keep(&s.lyric_after),
            idx: s.lyric_idx.filter(|_| has_lyrics),
            karaoke: s.karaoke.clone().filter(|_| has_lyrics),
            translation: s.lyric.as_ref().and(s.translation.clone()),
            has_lyrics,
            has_translation: has_lyrics
                && settings::read(|c| s.lines.iter().any(|l| c.lyrics.translation_of(Some(l)).is_some())),
        })
    });
    match step.and_then(|step| with_island(|i| i.set_lyric(step))) {
        Some(Ok(true)) => {}
        Some(Err(e)) => log_err("lyric", Err(e)),
        Some(Ok(false)) | None => refresh(),
    }
}

// ---------------------------------------------------------------- render

/// Push current state into the island: the display is edited in place
/// (strings re-use their buffers), never copied whole.
pub fn refresh() {
    let named = settings::read(|c| c.accent.rgb());
    // Built before the display is borrowed (they read the controller only).
    let outputs = output_rows();
    let mixer_on = crate::backends::mixer_on();
    // Due activities are dropped first (see `system_share`): re-arm if any went.
    let mut expired = false;
    let r = with_island(|i| {
        let timer = i.pages().timer_compact_text();
        let ring = i.pages().timer_ring();
        i.update_display(|d| {
            d.timer = timer;
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                let s = &mut *s;
                if !s.started {
                    // Demo: the content is the demo's; only our own activity comes and goes.
                    expired = s.sys.expire(now_s());
                    let ours = s.sys.activity();
                    let shown = d.activity.as_ref().map(|a| a.id);
                    match ours {
                        Some(a) => {
                            s.demo_activity = Some(a.id);
                            d.arrival = s.sys.arrival();
                            d.activity = Some(a);
                        }
                        None if shown.is_some() && shown == s.demo_activity.take() => d.activity = None,
                        None => {}
                    }
                    return;
                }
                let now = s.now.as_ref();
                let media = crate::split::media_of(now.is_some(), now.is_some_and(|n| n.is_playing));
                s.sys.set_timer_ring(ring);
                expired = system_share(&mut s.sys, now_s(), media, d.timer.is_some(), d);
                let now = s.now.as_ref();
                let has_lyrics = now.is_some_and(|n| n.track_key() == s.lyrics_key) && !s.lines.is_empty();
                // A named accent wins; "Album art" uses the artwork tint.
                d.accent = named.or(s.accent);
                d.has_lyrics = has_lyrics;
                d.outputs = outputs;
                d.volume = s.sys.audio().map(|a| (a.volume, a.muted));
                d.mixer = mixer_on.then(|| s.mixer.clone().unwrap_or_default());
                d.lyric.clone_from(&s.lyric);
                if s.lyric.is_some() {
                    d.lyric_next.clone_from(&s.lyric_next);
                } else {
                    d.lyric_next.clear();
                }
                let keep = |v: &Option<String>| if has_lyrics { v.clone() } else { None };
                d.lyric_prev = keep(&s.lyric_prev);
                d.lyric_after = keep(&s.lyric_after);
                d.lyric_idx = s.lyric_idx.filter(|_| has_lyrics);
                d.karaoke = s.karaoke.clone().filter(|_| has_lyrics);
                // The translation row stays for the whole track once any line has one.
                d.has_translation =
                    has_lyrics && settings::read(|c| s.lines.iter().any(|l| c.lyrics.translation_of(Some(l)).is_some()));
                d.translation = s.lyric.as_ref().and(s.translation.clone());
                d.track_offset = now.map_or(0.0, |n| settings::read(|c| c.lyrics.track_offset(&n.artist, &n.title)));
                d.peek.clone_from(&s.peek);
                d.banner_copied = d.banner.as_ref().is_some_and(|b| s.copied == Some(b.id));
                match now {
                    Some(n) => {
                        d.has_media = true;
                        d.title.clone_from(&n.title);
                        d.artist.clone_from(&n.artist);
                        d.source = dyn_win_media::app_name(&n.bundle_id);
                        d.playing = n.is_playing;
                        d.position = s.clock.position(Instant::now());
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
                        d.position = 0.0;
                        d.duration = 0.0;
                        d.rate = 0.0;
                        d.shuffle = None;
                        d.repeat = None;
                    }
                }
            });
        })
    });
    log_err("refresh", r.unwrap_or(Ok(())));
    if expired {
        arm_expiry();
    }
    sync_progress_tick();
    sync_load_sampling();
}

/// The media page's once-a-second label tick: the position only (the bar
/// runs on the compositor), not a whole refresh.
fn tick_progress() {
    let position = STATE.with(|s| s.borrow().clock.position(Instant::now()));
    log_err("progress", with_island(|i| i.set_position(position)).unwrap_or(Ok(())));
    sync_progress_tick();
}

/// The pushed activities' share of `d` at `now` (activity clock): drop what
/// is due first — a refresh may run between an entry's deadline and its
/// one-shot (macOS `refresh` expires first too) — then rank them against
/// media and the focus timer. Returns whether something expired: re-arm.
fn system_share(sys: &mut SystemState, now: f64, media: dyn_core::activity::Media, timer: bool, d: &mut Display) -> bool {
    let expired = sys.expire(now);
    sys.set_sources(media, timer);
    sys.apply_to(d);
    crate::dev::arm_elapsed(d.pair.as_ref().and_then(|p| p.since), now);
    expired
}

/// Seconds until the next progress-label update, or `None` (no tick): only
/// while the media page is on screen and playing. Lands just after the next
/// whole second of playback, so the labels flip on time.
fn progress_tick_delay(media_page_visible: bool, playing: bool, rate: f64, position: f64) -> Option<f64> {
    if !media_page_visible || !playing {
        return None;
    }
    let rate = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
    let frac = if position.is_finite() { position.max(0.0).fract() } else { 0.0 };
    Some(((1.0 - frac) / rate).max(0.05) + 0.02)
}

/// The island changed mode or page. Entering the media page: push the
/// current position now (the labels were last drawn whenever they were last
/// visible), which also arms the tick; otherwise just re-sync the tick.
fn mode_changed() {
    crate::interact::mode_changed();
    let media_page = with_island(|i| i.mode() == Mode::Expanded && i.page() == Page::Media).unwrap_or(false);
    if media_page && STATE.with(|s| s.borrow().started) {
        refresh();
    } else {
        sync_progress_tick();
        sync_load_sampling();
    }
}

/// (Re)arm the label tick for the current mode and playback, or stop it.
fn sync_progress_tick() {
    let Some(visible) = with_island(|i| i.mode() == Mode::Expanded && i.page() == Page::Media) else { return };
    let (playing, rate, pos) = STATE.with(|s| {
        let s = s.borrow();
        let n = s.now.as_ref();
        (n.is_some_and(|n| n.is_playing), n.map_or(1.0, |n| n.playback_rate), s.clock.position(Instant::now()))
    });
    TICK_T.with(|t| match progress_tick_delay(visible, playing, rate, pos) {
        Some(secs) => t.schedule(secs, tick_progress),
        None => t.cancel(),
    });
}

// ---------------------------------------------------------------- actions

/// Rows of the output picker, from the system monitor's audio state.
fn output_rows() -> Vec<dyn_core::OutputRow> {
    STATE.with(|s| s.borrow().sys.audio().map(|a| a.picker_rows()).unwrap_or_default())
}

/// The picker's volume slider: the default output's volume (no HUD: the
/// slider shows it). `DYN_OUTPUT_DRY_RUN` set: only log it.
fn set_output_volume(v: f32) {
    let v = v.clamp(0.0, 1.0);
    if std::env::var_os("DYN_OUTPUT_DRY_RUN").is_some() {
        eprintln!("22nd Dynamic: output picker (dry run): would set the volume to {v:.2}");
        return;
    }
    let refused = dyn_win_system::set_volume(v).map_err(|e| eprintln!("22nd Dynamic: output volume: {e}")).is_err();
    VOLUME_REFUSED.with(|r| r.set(refused));
}

/// The picker's "Sound settings" row: Settings › System › Sound.
fn open_sound_settings() {
    use windows::core::w;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    log_err("picker", with_island(|i| if i.picker_open() { i.toggle_picker().map(|_| ()) } else { Ok(()) }).unwrap_or(Ok(())));
    // SAFETY: static NUL-terminated strings.
    unsafe { ShellExecuteW(None, w!("open"), w!("ms-settings:sound"), None, None, SW_SHOWNORMAL) };
}

/// Make output `id` the default (off the UI thread: the endpoint switch can
/// take a moment). `DYN_OUTPUT_DRY_RUN` set: only log what would be switched
/// (live checks that must not change the user's device).
fn set_default_output(id: u32) {
    let rows = output_rows();
    let name = rows.iter().find(|o| o.id == id).map_or_else(String::new, |o| o.name.clone());
    if std::env::var_os("DYN_OUTPUT_DRY_RUN").is_some() {
        eprintln!("22nd Dynamic: output picker (dry run): would set the default output to {id} ({name})");
        return;
    }
    if rows.iter().any(|o| o.id == id && o.selected) {
        return; // already the default
    }
    let spawned = std::thread::Builder::new().name("dyn-output-switch".into()).spawn(move || {
        if let Err(e) = dyn_win_system::set_default_output(id) {
            eprintln!("22nd Dynamic: output {name}: {e}");
        }
    });
    if let Err(e) = spawned {
        eprintln!("22nd Dynamic: output switch thread: {e}");
    }
}

/// Island buttons and the `--action=` hook: `prev`, `next`, `toggle`,
/// `seek:<secs>`, `shuffle`, `repeat`, `picker` (open / close the output
/// picker), `output:<device id>`, `activate-source`, `volume-up`,
/// `volume-down`, `quit`, `lyrics-earlier`, `lyrics-later`,
/// `lyrics-offset-reset` (this track's lyric offset, see [`nudge_lyrics`]),
/// `island-hide`, `island-show`.
/// Debug builds add development aids (see [`dev_action`]).
pub fn action(name: &str) {
    if crate::backends::action(name) || crate::meeting::action(name) || crate::update::action(name) || crate::dev::action(name) || crate::onboarding::action(name) {
        return;
    }
    match name {
        "quit" => {
            unsafe { windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0) };
            return;
        }
        "agents-install" => return agents_hooks(true),
        "agents-uninstall" => return agents_hooks(false),
        "volume-up" => return volume_steps(1),
        "volume-down" => return volume_steps(-1),
        // The tray's Hide / Show island.
        "island-hide" => return set_island_hidden(true),
        "island-show" => return set_island_hidden(false),
        // What the global hotkey does (scripts, checks).
        "hotkey" => return handle(Event::Hotkey(dyn_core::hotkey::HotkeyAction::ToggleIsland)),
        _ => {}
    }
    // `studio[:<section>]` opens the Studio (release too, like the tray / gear).
    if let Some(rest) = name.strip_prefix("studio") {
        settings::open_studio(rest.strip_prefix(':'));
        return;
    }
    #[cfg(debug_assertions)]
    if dev_action(name) {
        return;
    }
    // Media actions need the backends (not in the demo modes).
    if !STATE.with(|s| s.borrow().started) {
        return;
    }
    if name == "picker" {
        log_err("picker", with_island(|i| i.toggle_picker().map(|_| ())).unwrap_or(Ok(())));
        return;
    }
    if let Some(id) = name.strip_prefix("output:").and_then(|v| v.parse::<u32>().ok()) {
        set_default_output(id);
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
    if name == "shuffle" || name == "repeat" {
        play_mode(name == "shuffle");
        return;
    }
    let nudge = match name {
        "lyrics-earlier" => Some(Some(-dyn_settings::Lyrics::NUDGE_STEP_S)),
        "lyrics-later" => Some(Some(dyn_settings::Lyrics::NUDGE_STEP_S)),
        "lyrics-offset-reset" => Some(None),
        _ => None,
    };
    if let Some(delta) = nudge {
        nudge_lyrics(delta);
        return;
    }
    if let Some(secs) = name.strip_prefix("seek:").and_then(|v| v.parse::<f64>().ok()) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let target = guarded_target(s.now.as_ref(), s.raw_now.as_ref(), s.guard.is_holding());
            if let Some(m) = s.media.as_ref() {
                match &target {
                    Some(app) => m.send_to(app, MediaCommand::Seek(secs)),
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
        // The user's own skip: the island shows the new track anyway (no peek).
        STATE.with(|s| s.borrow_mut().user_skip = Some(Instant::now()));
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
        // While the guard shows held music, the system's current session is
        // the browser clip: address the app the island actually shows.
        let target = guarded_target(s.now.as_ref(), s.raw_now.as_ref(), s.guard.is_holding());
        match (cmd, name, &target) {
            (Some(c), _, Some(app)) => media.send_to(app, c),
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
/// session and show it at once (the player confirms with its next update).
fn play_mode(shuffle: bool) {
    let sent = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let target = guarded_target(s.now.as_ref(), s.raw_now.as_ref(), s.guard.is_holding());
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
            Some(app) => m.send_to(app, cmd),
            None => m.send(cmd),
        }
        Some(())
    });
    if sent.is_some() {
        refresh();
    }
}

/// Debug-build aids for screenshots and live checks: `mode:<idle|compact|
/// expanded|activity>`, `page:<media|shelf|timer|system>`, `settings:<json>` (merged
/// into the settings like a Studio change). True if
/// `name` was one.
#[cfg(debug_assertions)]
fn dev_action(name: &str) -> bool {
    if let Some(patch) = name.strip_prefix("settings:") {
        match settings::patched(&settings::current(), patch) {
            Ok(next) => settings::update(|c| *c = next),
            Err(e) => eprintln!("22nd Dynamic: settings patch: {e}"),
        }
        return true;
    }
    if let Some(ev) = name.strip_prefix("hud:").and_then(dev_hud_event) {
        handle(ev);
        return true;
    }
    // Wave C activities without a real download / device / network change.
    if let Some(v) = name.strip_prefix("demo-dev") {
        crate::dev_page::demo(v.strip_prefix(':').unwrap_or(""));
        return true;
    }
    if let Some(v) = name.strip_prefix("demo-port") {
        crate::dev::demo_port(v == ":remote");
        return true;
    }
    if let Some(v) = name.strip_prefix("demo-command") {
        crate::dev::demo(v.strip_prefix(':').unwrap_or(""));
        return true;
    }
    if let Some(v) = name.strip_prefix("demo-download") {
        demo_download(v == ":bytes", 0);
        return true;
    }
    // `timer-demo:<minutes>:<skip seconds>`: start a focus timer run now (`--timer-demo`).
    if let Some((m, sk)) = name.strip_prefix("timer-demo:").and_then(|v| v.split_once(':')) {
        if let (Ok(m), Ok(sk)) = (m.parse(), sk.parse()) {
            log_err("timer demo", with_island(|i| i.pages().demo_timer(m, Duration::from_secs(sk))).unwrap_or(Ok(())));
        }
        return true;
    }
    // `demo-agents:<n>`: n agent sessions at work (no hook, no pipe), for 10 min.
    if let Some(n) = name.strip_prefix("demo-agents:").and_then(|v| v.parse::<u64>().ok()) {
        use dyn_core::agent::{AgentMsg, Phase, Source};
        let lang = settings::language();
        let r = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let mut r = system::Reaction::default();
            for i in 0..n.min(4) {
                let msg = AgentMsg { source: Source::Claude, phase: Phase::Working, project: format!("demo-{}", i + 1), ..Default::default() };
                let a = system::agent_activity(Kind::Agent, &msg, lang, true);
                r = r.or(s.sys.at(now_s()).push_keyed_for(Kind::Agent, 0xA6E0 + i, a, 600.0).0);
            }
            r
        });
        apply_system(r);
        return true;
    }
    if let Some(ev) = name.strip_prefix("notice:").and_then(dev_notice) {
        handle(Event::Notice(ev));
        return true;
    }
    if let Some(w) = name.strip_prefix("weather:").and_then(dev_weather) {
        handle(Event::Weather(w));
        return true;
    }
    // The "Copied" look without touching the clipboard.
    if name == "otp-copied" {
        let id = STATE.with(|s| s.borrow().sys.banner().map(|b| b.id));
        STATE.with(|s| s.borrow_mut().copied = id);
        refresh();
        return true;
    }
    // `banner:<body>`: a plain banner from the same sender.
    let plain = name.strip_prefix("banner:");
    if name == "otp-banner" || plain.is_some() {
        handle(Event::Notification(dyn_core::Banner {
            id: 9_000_001 + u64::from(plain.is_some()) + plain.map_or(0, |b| b.len() as u64),
            app: "Messages".into(),
            title: "Bank".into(),
            body: plain.unwrap_or("Your verification code is 482913. Don't share it.").into(),
            icon: None,
            accent: 0x34C759,
            badge: "M",
            unread: 0,
            target: dyn_core::BannerTarget { window: 0, hint: "dev.otp".into() },
            otp: plain.is_none().then(|| "482913".into()),
            join: None,
            update: false,
        }));
        return true;
    }
    // `spectrum:0.9,0.4,0.6,0.2,0.1`: a visualizer frame as if the loopback had heard it.
    if let Some(v) = name.strip_prefix("spectrum:") {
        let vals: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if let Ok(bands) = <[f32; 5]>::try_from(vals) {
            handle(Event::Spectrum(bands));
        }
        return true;
    }
    // `now:fake` puts a playing track on screen without touching any player
    // (`now:none` clears it); the next real now-playing event replaces it.
    if let Some(v) = name.strip_prefix("now:") {
        // `now:fake:<title>|<artist>`: another fake track (the "Up Next" peek).
        let (title, artist) = match v.strip_prefix("fake:") {
            Some(t) => t.split_once('|').unwrap_or((t, "22nd Dynamic")),
            None => ("Visualizer check", "22nd Dynamic"),
        };
        let fake = (v == "fake" || v.starts_with("fake:")).then(|| NowPlaying {
            title: title.into(),
            artist: artist.into(),
            album: String::new(),
            duration: 240.0,
            elapsed: 30.0,
            timestamp: std::time::SystemTime::now(),
            playback_rate: 1.0,
            is_playing: true,
            bundle_id: "dev.fake".into(),
            artwork: None,
            artwork_id: None,
            shuffle: None,
            repeat: None,
        });
        handle(Event::NowPlaying(fake));
        return true;
    }
    if let Some(m) = name.strip_prefix("mode:").and_then(Mode::from_name) {
        log_err("mode", with_island(|i| i.apply(m, true)).unwrap_or(Ok(())));
        return true;
    }
    // `peek:on|off`: the two-stage hover's bulge (a posted mouse move is
    // followed at once by WM_MOUSELEAVE when the real pointer is elsewhere).
    if let Some(v) = name.strip_prefix("peek:") {
        log_err("peek", with_island(|i| i.peek(v == "on")).unwrap_or(Ok(())));
        return true;
    }
    // `share:<path>`: the Share sheet for a file (as the shelf tile's menu does).
    if let Some(p) = name.strip_prefix("share:") {
        with_island(|i| i.pages().dev_share(PathBuf::from(p)));
        return true;
    }
    // `drag-zone:on|off`: grow the drop target as if a drag were nearing.
    if let Some(v) = name.strip_prefix("drag-zone:") {
        crate::input::set_drag_near(v == "on");
        return true;
    }
    if let Some(p) = name.strip_prefix("page:") {
        let page = Page::from_name(p).unwrap_or(Page::Media);
        log_err("page", with_island(|i| i.set_page(page)).unwrap_or(Ok(())));
        return true;
    }
    false
}

/// Debug builds: a download that runs for a few seconds and finishes
/// (`demo-download`; `demo-download:bytes`: no known total, only bytes).
#[cfg(debug_assertions)]
fn demo_download(bytes_only: bool, step: u32) {
    thread_local! {
        static DEMO_T: OneShot = const { OneShot::new() };
    }
    use dyn_core::download::{DownloadEvent, DownloadState};
    const STEPS: u32 = 10;
    let name = if bytes_only { "ubuntu-24.04-desktop-amd64.iso" } else { "Quarterly report.pdf" };
    let f = step as f32 / STEPS as f32;
    let state = match step {
        0 => DownloadState::Started,
        s if s >= STEPS => DownloadState::Done,
        _ => DownloadState::Progress,
    };
    let progress = if bytes_only && state != DownloadState::Done { None } else { Some(f) };
    let bytes = (f64::from(f) * 48_300_000.0) as u64;
    handle(Event::Download(DownloadEvent { name: name.into(), progress, bytes, state }));
    if step < STEPS {
        DEMO_T.with(|t| t.schedule(0.6, move || demo_download(bytes_only, step + 1)));
    }
}

/// Debug builds: a system notice (`notice:output:<name>`, `notice:mic-muted`,
/// `notice:mic-on`, `notice:battery-low:<pct>`, `notice:battery-full`,
/// `notice:watts:<w>`, `notice:offline`, `notice:online`).
#[cfg(debug_assertions)]
fn dev_notice(spec: &str) -> Option<dyn_core::notice::SysNotice> {
    use dyn_core::notice::SysNotice;
    Some(match spec {
        "mic-muted" => SysNotice::MicMuted(true),
        "mic-on" => SysNotice::MicMuted(false),
        "battery-full" => SysNotice::BatteryFull,
        "offline" => SysNotice::Network { online: false },
        "online" => SysNotice::Network { online: true },
        _ => {
            if let Some(name) = spec.strip_prefix("output:") {
                SysNotice::OutputChanged { name: name.into() }
            } else if let Some(p) = spec.strip_prefix("battery-low:").and_then(|v| v.parse::<u8>().ok()) {
                SysNotice::BatteryLow { percent: p, threshold: if p <= 10 { 10 } else { 20 } }
            } else {
                SysNotice::ChargingWatts(spec.strip_prefix("watts:")?.parse().ok()?)
            }
        }
    })
}

/// Debug builds: a weather reading (`weather:<temp>,<wmo code>,<city>[,f]`).
#[cfg(debug_assertions)]
fn dev_weather(spec: &str) -> Option<dyn_core::weather::WeatherNow> {
    use dyn_core::weather::{TempUnit, WeatherCondition, WeatherNow};
    let mut it = spec.split(',').map(str::trim);
    let temp: f32 = it.next()?.parse().ok()?;
    let code: u8 = it.next()?.parse().ok()?;
    let city = it.next().unwrap_or("Hanoi").to_string();
    let unit = if it.next() == Some("f") { TempUnit::Fahrenheit } else { TempUnit::Celsius };
    Some(WeatherNow {
        temp,
        code,
        condition: WeatherCondition::from_wmo(code),
        high: temp + 3.0,
        low: temp - 5.0,
        city,
        unit,
        is_day: true,
    })
}

/// Debug builds: a system HUD event as if the monitor had seen it
/// (`hud:caps-on`, `hud:num-off`, `hud:bright:0.4`, `hud:usb-in:<name>`,
/// `hud:usb-out:<name>`), to try the HUDs without the keys / a device.
#[cfg(debug_assertions)]
fn dev_hud_event(spec: &str) -> Option<Event> {
    use dyn_core::{DeviceEvent, DeviceKind, HudKind, HudState};
    let lock = |kind, on: bool| Event::Hud(HudState { kind, level: if on { 1.0 } else { 0.0 }, muted: false });
    let usb = |name: &str, connected| Event::Device(DeviceEvent { name: name.into(), kind: DeviceKind::Usb, connected });
    Some(match spec {
        "caps-on" => lock(HudKind::CapsLock, true),
        "caps-off" => lock(HudKind::CapsLock, false),
        "num-on" => lock(HudKind::NumLock, true),
        "num-off" => lock(HudKind::NumLock, false),
        _ => {
            if let Some(level) = spec.strip_prefix("bright:").and_then(|v| v.parse::<f32>().ok()) {
                Event::Hud(HudState { kind: HudKind::Brightness, level: level.clamp(0.0, 1.0), muted: false })
            } else if let Some(name) = spec.strip_prefix("usb-in:") {
                usb(name, true)
            } else {
                usb(spec.strip_prefix("usb-out:")?, false)
            }
        }
    })
}

/// App id of the shown track when it differs from the raw now-playing app
/// (the music guard is holding it).
fn guarded_target(shown: Option<&NowPlaying>, raw: Option<&NowPlaying>, holding: bool) -> Option<String> {
    let shown = shown?;
    let raw = raw.map(|n| n.bundle_id.as_str());
    (holding && raw != Some(shown.bundle_id.as_str())).then(|| shown.bundle_id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A refresh between a HUD's deadline and its one-shot drops it (no
    /// expired frame), and says so (re-arm) — macOS `refresh` expires first.
    #[test]
    fn a_refresh_expires_due_activities_first() {
        use dyn_core::activity::{Media, HUD_SECS};
        use dyn_core::{HudKind, HudState};
        let mut sys = SystemState::new(system::Settings::default());
        sys.at(10.0).handle(&Event::Hud(HudState { kind: HudKind::Volume, level: 0.5, muted: false }));
        let mut d = Display::default();
        assert!(!system_share(&mut sys, 10.5, Media::None, false, &mut d), "still live");
        assert!(d.activity.is_some());
        assert!(system_share(&mut sys, 10.0 + HUD_SECS, Media::None, false, &mut d), "expired: re-arm");
        assert!(d.activity.is_none(), "not shown past its deadline");
        assert_eq!(sys.next_deadline(), None);
    }

    #[test]
    fn a_press_holds_only_over_its_control() {
        assert!(holds_press(Control::Next, Some(Control::Next)));
        assert!(!holds_press(Control::Next, Some(Control::Prev)));
        assert!(!holds_press(Control::Tab(Page::Media), Some(Control::Tab(Page::Shelf))));
        assert!(!holds_press(Control::Toggle, None));
    }

    fn np(title: &str, app: &str) -> NowPlaying {
        NowPlaying {
            title: title.into(),
            artist: "A".into(),
            album: String::new(),
            duration: 200.0,
            elapsed: 0.0,
            timestamp: std::time::SystemTime::now(),
            playback_rate: 1.0,
            is_playing: true,
            bundle_id: app.into(),
            artwork: None,
            artwork_id: None,
            shuffle: None,
            repeat: None,
        }
    }

    fn line(start: f64, text: &str) -> LyricLine {
        LyricLine { start, text: text.into(), ..Default::default() }
    }

    #[test]
    fn guard_target_only_while_holding_another_app() {
        let spotify = np("Song", "Spotify.exe");
        let clip = np("Clip", "MSEdge");
        assert_eq!(guarded_target(Some(&spotify), Some(&clip), true), Some("Spotify.exe".into()));
        // Not holding, or the raw app is the shown one: the current session.
        assert_eq!(guarded_target(Some(&spotify), Some(&clip), false), None);
        assert_eq!(guarded_target(Some(&spotify), Some(&spotify), true), None);
        assert_eq!(guarded_target(None, Some(&clip), true), None);
        // Raw went away (clip closed) while holding: still address the shown app.
        assert_eq!(guarded_target(Some(&spotify), None, true), Some("Spotify.exe".into()));
    }

    #[test]
    fn holding_means_showing_something_else_than_raw() {
        let song = np("Song", "Spotify.exe");
        assert!(!holding(Some(&song), Some(&song.track_key())));
        assert!(holding(Some(&song), Some("clip")));
        assert!(holding(Some(&song), None));
        assert!(!holding(None, Some("clip")));
    }

    #[test]
    fn lyric_view_active_line_and_next_wakeup() {
        let lines = vec![line(1.0, "one"), line(5.0, "two"), line(9.0, " "), line(12.0, "four")];
        // Before the first line: nothing shown, wake at the first.
        let v = lyric_view(&lines, 0.5, 0.0, 0, true, 1.0);
        assert_eq!(v.lyric, None);
        assert!((v.next_in.unwrap() - 0.5).abs() < 1e-9);
        // On line two, with the next two sung lines (the blank one is skipped).
        let v = lyric_view(&lines, 6.0, 0.0, 2, true, 1.0);
        assert_eq!(v.lyric.as_deref(), Some("two"));
        assert_eq!(v.next, vec!["four".to_string()]);
        // The expanded area's neighbours.
        assert_eq!((v.prev.as_deref(), v.after.as_deref()), (Some("one"), Some("four")));
        assert!((v.next_in.unwrap() - 3.0).abs() < 1e-9);
        let v = lyric_view(&lines, 0.5, 0.0, 0, true, 1.0);
        assert_eq!((v.prev, v.after.as_deref()), (None, Some("one")));
        // An instrumental break shows nothing.
        assert_eq!(lyric_view(&lines, 10.0, 0.0, 0, true, 1.0).lyric, None);
        // Offset: lyrics 2 s later.
        assert_eq!(lyric_view(&lines, 6.0, 2.0, 0, true, 1.0).lyric.as_deref(), Some("one"));
        // Double speed halves the wait; paused or last line: no wake-up.
        assert!((lyric_view(&lines, 6.0, 0.0, 0, true, 2.0).next_in.unwrap() - 1.5).abs() < 1e-9);
        assert_eq!(lyric_view(&lines, 6.0, 0.0, 0, false, 1.0).next_in, None);
        assert_eq!(lyric_view(&lines, 13.0, 0.0, 0, true, 1.0).next_in, None);
        // Never a zero / negative wait.
        assert_eq!(lyric_view(&lines, 4.999_999, 0.0, 0, true, 1.0).next_in, Some(0.02));
    }

    #[test]
    fn progress_tick_only_while_media_page_shows_and_plays() {
        assert_eq!(progress_tick_delay(false, true, 1.0, 10.0), None);
        assert_eq!(progress_tick_delay(true, false, 1.0, 10.0), None);
        // Lands just after the next whole second.
        let d = progress_tick_delay(true, true, 1.0, 10.25).unwrap();
        assert!((d - 0.77).abs() < 1e-9, "{d}");
        // Faster playback reaches it sooner; a bad rate counts as 1×.
        assert!((progress_tick_delay(true, true, 2.0, 10.0).unwrap() - 0.52).abs() < 1e-9);
        assert_eq!(progress_tick_delay(true, true, 0.0, 10.25), progress_tick_delay(true, true, 1.0, 10.25));
        // Never busy-loops, never waits more than ~a second at 1×.
        assert!(progress_tick_delay(true, true, 1.0, 10.999).unwrap() >= 0.05);
        assert!(progress_tick_delay(true, true, 1.0, 10.0).unwrap() <= 1.03);
        assert!(progress_tick_delay(true, true, 1.0, f64::NAN).is_some());
    }

    #[test]
    fn lyrics_cache_lives_in_local_appdata() {
        let dir = cache_dir();
        assert!(dir.ends_with("22nd Dynamic\\lyrics") || dir.ends_with("22nd Dynamic/lyrics"));
    }
}
