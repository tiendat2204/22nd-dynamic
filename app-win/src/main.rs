//! 22nd Dynamic for Windows 11: the island on Windows.UI.Composition.
//!
//! The shape is a Composition visual tree driven by compositor springs (see
//! `motion`), so the app does no per-frame work: it only reacts to events.
//!
//! Without flags the island shows what is playing (media sessions, synced
//! lyrics) — see `controller`.
//!
//! Flags: `--demo` cycles Idle → Compact → Expanded → Activity every 1.5 s
//! with the macOS demo content; `--demo-activity` shows the demo content and a
//! volume activity (0.62) after 0.8 s; `--demo-mode=<idle|compact|expanded|activity>`
//! holds one mode (screenshots); `--demo-split` shows the demo content in
//! compact and splits / merges a charging bubble every 2.5 s (the gooey neck);
//! `--demo-lyrics` (with a demo mode) steps placeholder word-timed lyric lines
//! every 3.2 s (the lyric area scroll and the karaoke fill);
//! `--page=<media|shelf|timer|system>` picks the
//! expanded page; `--simulate-device-lost` replaces the
//! rendering device after 3 s (device-lost recovery check).
//! `--demo-alert=<focus|working|blocked|error|bt|usb>` shows the alert card;
//! `--demo-roll` ticks a volume level every 0.9 s (digit roll).
//! `--demo-mixer` (with a demo mode) gives the demo an output and fake apps
//! for the picker's Apps view (`dyn_core::mixer::demo`; no audio touched).
//! `--action=<name>` hands an action to the running instance and exits
//! (`prev`, `next`, `toggle`, `seek:<secs>`, `activate-source`, `volume-up`,
//! `volume-down`, `hotkey` (as if the global hotkey was pressed), `quit`; debug builds add `mode:<name>`, `page:<name>`,
//! `settings:<json>`, `studio[:<section>]`, `peek:on|off` (hover bulge), `drag-zone:on|off`
//! (the grown drop target); see `controller::action`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Shared event types; the controller (media, system activities) builds on them.
use dyn_core as _;

#[cfg(windows)]
mod accessibility;
#[cfg(windows)]
mod backends;
#[cfg(windows)]
mod banner;
#[cfg(windows)]
mod compose;
#[cfg(windows)]
mod contrast;
#[cfg(windows)]
mod controller;
#[cfg(windows)]
mod dev;
#[cfg(windows)]
mod dev_page;
#[cfg(windows)]
mod dock;
#[cfg(windows)]
mod dragnear;
#[cfg(windows)]
mod glance;
#[cfg(windows)]
mod icons;
#[cfg(windows)]
mod interact;
#[cfg(windows)]
mod island;
#[cfg(windows)]
mod keys;
#[cfg(windows)]
mod live;
#[cfg(windows)]
mod input;
#[cfg(all(windows, test))]
mod key_lint;
#[cfg(windows)]
pub use dyn_style::layout;
#[cfg(windows)]
mod log;
#[cfg(windows)]
mod lyric_area;
#[cfg(windows)]
mod marquee;
#[cfg(windows)]
mod meeting;
#[cfg(windows)]
mod update;
#[cfg(windows)]
mod onboarding;
#[cfg(windows)]
mod menu;
#[cfg(windows)]
mod morph;
#[cfg(windows)]
mod motion;
#[cfg(windows)]
mod pages;
#[cfg(windows)]
mod placement;
#[cfg(windows)]
mod polish;
#[cfg(windows)]
mod digits;
#[cfg(windows)]
mod reveal;
#[cfg(windows)]
mod render;
#[cfg(windows)]
mod settings;
// Pure split-island glue: also built (and tested) off Windows.
#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code))]
mod split;
#[cfg(windows)]
mod system;
#[cfg(windows)]
mod tint;
#[cfg(windows)]
mod transition;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod uia;
#[cfg(windows)]
mod visualizer;
#[cfg(windows)]
mod window;

#[cfg(not(windows))]
fn main() {
    eprintln!("app-win is the Windows build of 22nd Dynamic; use the `app` crate on macOS.");
}

#[cfg(windows)]
fn main() {
    if let Err(e) = run() {
        eprintln!("22nd Dynamic: {e}");
        std::process::exit(1);
    }
}

/// One-shot timers (`Panel::start_timer` ids).
#[cfg(windows)]
mod timers {
    /// `--demo`: next mode, every 1.5 s.
    pub const DEMO: usize = 1;
    pub const DEMO_STEP_MS: u32 = 1500;
    /// The clock, at each minute boundary.
    pub const CLOCK: usize = 2;
    /// `--demo-activity`: show the volume activity.
    pub const ACTIVITY: usize = 3;
    /// `--simulate-device-lost`.
    pub const DEVICE: usize = 4;
    /// `--demo-mode=…`: enter the held mode.
    pub const HOLD: usize = 5;
    /// `--demo-split`: split / merge the bubble.
    pub const SPLIT: usize = 6;
    pub const SPLIT_STEP_MS: u32 = 2500;
    /// `--demo-lyrics`: the next placeholder lyric line.
    pub const LYRICS: usize = 0x31;
    pub const LYRICS_STEP_MS: u32 = 3200;
    /// `--demo-alert=…`: show the alert card.
    pub const ALERT: usize = 0x41;
    /// `--demo-roll`: the next volume level (digit roll), every 0.9 s.
    pub const ROLL: usize = 0x42;
    pub const ROLL_STEP_MS: u32 = 900;
    /// A bubble merge has settled: release the neck.
    pub const NECK: usize = crate::island::NECK_TIMER;
}

/// Local time as `HH:MM` (or `h:MM AM` with the 24-hour clock off), and
/// milliseconds until the next minute starts.
#[cfg(windows)]
fn clock_now() -> (String, u32) {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let left = (60 - u32::from(t.wSecond)) * 1000 - u32::from(t.wMilliseconds);
    let h24 = settings::read(|c| c.island.clock_24h);
    (dyn_settings::format_clock(t.wHour.into(), t.wMinute.into(), h24), left.max(1) + 50)
}

/// The macOS `--demo` content.
#[cfg(windows)]
fn demo_display(position: f64) -> island::Display {
    let show_translation = settings::read(|c| c.lyrics.show_translation);
    island::Display {
        title: "Midnight City".into(),
        artist: "M83".into(),
        source: "Spotify".into(),
        playing: true,
        has_media: true,
        position,
        duration: 243.0,
        rate: 1.0,
        lyric: Some("We're in the city, it's the dark city".into()),
        has_lyrics: true,
        track_offset: settings::read(|c| c.lyrics.track_offset("M83", "Midnight City")),
        // With "Show translation" on, the demo line is bilingual.
        translation: show_translation.then(|| "我们在城市里，这是黑暗之城".into()),
        has_translation: show_translation,
        clock: clock_now().0,
        accent: Some((0.98, 0.45, 0.62)),
        shuffle: Some(true),
        repeat: Some(dyn_core::RepeatMode::One),
        // `--demo-mixer` / `--demo-output`: outputs to pick and fake apps in the mixer.
        outputs: if demo_mixer() { dyn_core::mixer::demo_outputs() } else { Vec::new() },
        mixer: demo_mixer().then(dyn_core::mixer::demo),
        volume: demo_mixer().then_some((dyn_core::mixer::DEMO_VOLUME, false)),
        ..Default::default()
    }
}

/// `--demo-mixer` / `--demo-output`: the demo content carries fake outputs
/// and mixer apps.
#[cfg(windows)]
fn demo_mixer() -> bool {
    std::env::args().any(|a| a == "--demo-mixer" || a == "--demo-output")
}

/// `--demo-lyrics`: placeholder word-timed lines (3.2 s each, four words
/// sung over the first 2.4 s) for the lyric area and the karaoke fill.
#[cfg(windows)]
fn demo_lyric_lines() -> Vec<dyn_core::LyricLine> {
    (0..8)
        .map(|i| {
            let start = f64::from(i) * 3.2;
            let names = ["one", "two", "three", "four", "five", "six", "seven", "eight"];
            let words: Vec<dyn_core::LyricWord> = ["line ", names[i as usize], " word ", "a b c"]
                .iter()
                .enumerate()
                .map(|(w, t)| dyn_core::LyricWord { start: start + w as f64 * 0.6, end: start + w as f64 * 0.6 + 0.6, text: (*t).into() })
                .collect();
            let text = format!("line {} word a b c", names[i as usize]);
            dyn_core::LyricLine { start, text, translation: None, words }
        })
        .collect()
}

/// The demo display on placeholder line `idx` (just started).
#[cfg(windows)]
fn demo_lyrics_display(base: island::Display, idx: usize) -> island::Display {
    let lines = demo_lyric_lines();
    let idx = idx % lines.len();
    let karaoke = settings::read(|c| c.lyrics.transition == dyn_settings::Transition::Karaoke);
    island::Display {
        lyric: Some(lines[idx].text.clone()),
        lyric_prev: dyn_core::status::previous_line(&lines, Some(idx)),
        lyric_after: dyn_core::status::upcoming_lines(&lines, Some(idx), 1).pop(),
        lyric_idx: Some(idx),
        translation: None,
        has_translation: false,
        karaoke: karaoke
            .then(|| dyn_core::karaoke::LineFill::new(&lines, idx, lines[idx].start, 0.0, true, 1.0, std::time::Instant::now()))
            .flatten(),
        ..base
    }
}

#[cfg(windows)]
fn volume_activity() -> island::Activity {
    island::Activity {
        icon: "speaker.wave.2.fill".into(),
        text: "Volume".into(),
        level: Some(0.62),
        tint: (1.0, 1.0, 1.0),
        command: None, id: 1,
    }
}

/// A fresh activity id for the demos (each demo activity arrives anew:
/// `Display::arrival`).
#[cfg(windows)]
fn demo_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// `--demo-alert=<focus|working|blocked|error|bt|usb>`: an alert-card activity.
#[cfg(windows)]
fn demo_alert_activity(kind: &str) -> island::Activity {
    use dyn_style::status::Status;
    let status = |s: Status, text: &str| {
        let (r, g, b, _) = s.tint();
        island::Activity { icon: s.symbol().into(), text: text.into(), level: None, tint: (r, g, b), command: None, id: 0 }
    };
    match kind {
        "working" => status(Status::Working, "Building release"),
        "blocked" => status(Status::Blocked, "Needs your input"),
        "error" => status(Status::Error, "Build failed"),
        "bt" => island::Activity {
            icon: "airpods".into(),
            text: "AirPods Pro · 80%".into(),
            level: None,
            tint: (0.35, 0.65, 1.0),
            command: None, id: 0,
        },
        "usb" => island::Activity {
            icon: "cable.connector".into(),
            text: "Kingston connected".into(),
            level: None,
            tint: (0.2, 0.83, 0.6),
            command: None, id: 0,
        },
        _ => pages::focus_done_activity(settings::read(|c| c.system.language), 0),
    }
}

/// `--demo-split`'s bubble: a charging activity beside the playing media.
#[cfg(windows)]
fn charging_bubble(id: u64) -> island::Bubble {
    island::Bubble::Activity(island::Activity {
        icon: "battery.75.bolt".into(),
        text: "85%".into(),
        level: Some(0.85),
        tint: dyn_style::look::SYSTEM_GREEN,
        command: None,
        id,
    })
}

/// Demo artwork (not in the macOS demo, which has none): exercises the WIC path.
#[cfg(windows)]
const DEMO_ART: &[u8] = include_bytes!("../assets/demo-art.png");

#[cfg(windows)]
fn run() -> windows::core::Result<()> {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Instant;

    use island::{Island, Mode};
    use window::{Panel, PanelEvent};

    let args: Vec<String> = std::env::args().skip(1).collect();
    // The updater's helper (a copy of this exe in the updates folder): swap
    // the install folders and exit, before anything else starts.
    if args.first().map(String::as_str) == Some(dyn_update::win::APPLY_FLAG) {
        std::process::exit(update::apply_main(&args));
    }
    // The flyout guard (`system.replace_windows_osd`): before the single-instance check.
    if let Some(pid) = args.iter().position(|a| a == dyn_win_system::OSD_GUARD_FLAG).and_then(|i| args.get(i + 1)) {
        std::process::exit(dyn_win_system::osd_guard(pid));
    }
    // The banner guard (`notifications.hide_system_banner`): likewise.
    if let Some(pid) = args.iter().position(|a| a == dyn_win_notify::BANNER_GUARD_FLAG).and_then(|i| args.get(i + 1)) {
        std::process::exit(dyn_win_notify::banner_guard(pid));
    }
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let hold = args.iter().find_map(|a| a.strip_prefix("--demo-mode=")).and_then(layout::Mode::from_name);
    let demo_activity = has("--demo-activity");
    let demo_split = has("--demo-split");
    let demo_lyrics = has("--demo-lyrics");
    let demo_alert = args.iter().find_map(|a| a.strip_prefix("--demo-alert=")).map(str::to_string);
    let demo_roll = has("--demo-roll");
    let cycle = has("--demo") && hold.is_none() && !demo_activity && !demo_split && demo_alert.is_none() && !demo_roll;
    let demo = cycle || demo_activity || demo_split || hold.is_some() || demo_alert.is_some() || demo_roll;
    if let Some(action) = args.iter().find_map(|a| a.strip_prefix("--action=")) {
        if !ui::send_action(action) {
            eprintln!("22nd Dynamic is not running (or not answering)");
        }
        return Ok(());
    }
    let Some(_instance) = window::single_instance() else {
        return Ok(()); // already running
    };
    // Release builds have no console: log stderr and panics to a file. Only the
    // running instance logs (and rotates), not `--action` calls or second launches.
    #[cfg(not(debug_assertions))]
    log::init();
    window::set_dpi_awareness();
    let queue = window::dispatcher_queue()?;
    ui::init()?;
    onboarding::probe();
    let cfg = settings::load();
    onboarding::launch(demo);

    let panel = Panel::create()?;
    // Screen readers: activities are announced on the hit window's element.
    uia::init(panel.hit_hwnd());
    let glass = compose::Glass::new(panel.hwnd(), &dyn_style::GlassLook::from_settings(&cfg.glass), cfg.glass.shadow)?;
    let island = Rc::new(Island::new(panel, glass)?);
    island.apply_settings(&cfg)?;
    // Screen readers: where each side of a paired island is.
    {
        let weak = Rc::downgrade(&island);
        uia::set_side_rects(move || weak.upgrade()?.pair_side_rects());
    }
    let started = Instant::now();
    // Demo song position: 84 s at launch, advancing in real time.
    let demo_pos = move || 84.0 + started.elapsed().as_secs_f64() % 150.0;
    let step = Rc::new(Cell::new(Mode::Idle));
    let roll_step = Rc::new(Cell::new(0usize));
    let alert_kind = demo_alert.clone();

    let handler = {
        let island = island.clone();
        let step = step.clone();
        move |event: PanelEvent| {
            let result = match event {
                PanelEvent::Timer(timers::DEMO) => {
                    island.panel().start_timer(timers::DEMO, timers::DEMO_STEP_MS);
                    let next = step.get().next_demo();
                    step.set(next);
                    let mut d = demo_display(demo_pos());
                    match next {
                        Mode::Idle => d = island::Display { clock: d.clock, ..Default::default() },
                        Mode::Activity => {
                            let id = demo_id();
                            d.activity = Some(island::Activity { id, ..volume_activity() });
                            d.arrival = Some(id);
                            d.bubble = Some(island::Bubble::Media);
                        }
                        _ => {}
                    }
                    island.set_display(d).and_then(|()| {
                        if island.mode() != next {
                            island.apply(next, true)
                        } else {
                            Ok(())
                        }
                    })
                }
                PanelEvent::Timer(timers::CLOCK) => {
                    let (clock, next_ms) = clock_now();
                    island.panel().start_timer(timers::CLOCK, next_ms);
                    // The clock label only (and a paired agent's minutes).
                    island.set_clock(clock)
                }
                PanelEvent::Timer(timers::ACTIVITY) => {
                    let mut d = island.display_snapshot();
                    let id = demo_id();
                    d.activity = Some(island::Activity { id, ..volume_activity() });
                    d.arrival = Some(id);
                    d.bubble = Some(island::Bubble::Media);
                    island.set_display(d)
                }
                PanelEvent::Timer(timers::ALERT) => {
                    let mut d = island.display_snapshot();
                    let id = demo_id();
                    d.activity = Some(island::Activity { id, ..demo_alert_activity(alert_kind.as_deref().unwrap_or("")) });
                    d.arrival = Some(id);
                    island.set_display(d)
                }
                PanelEvent::Timer(timers::ROLL) => {
                    island.panel().start_timer(timers::ROLL, timers::ROLL_STEP_MS);
                    const LEVELS: [f32; 6] = [0.62, 0.63, 0.71, 0.48, 0.5, 1.0];
                    let n = roll_step.get();
                    roll_step.set(n + 1);
                    let mut d = island.display_snapshot();
                    // One activity (same id): its level ticks.
                    let id = d.activity.as_ref().map_or_else(demo_id, |a| a.id);
                    d.activity = Some(island::Activity { id, level: Some(LEVELS[n % LEVELS.len()]), ..volume_activity() });
                    if n == 0 {
                        d.arrival = Some(id);
                    }
                    island.set_display(d)
                }
                PanelEvent::Timer(timers::SPLIT) => {
                    island.panel().start_timer(timers::SPLIT, timers::SPLIT_STEP_MS);
                    let mut d = island.display_snapshot();
                    let id = demo_id();
                    d.bubble = if d.bubble.is_some() { None } else { Some(charging_bubble(id)) };
                    d.arrival = Some(id);
                    island.set_display(d)
                }
                PanelEvent::Timer(timers::HOLD) => match hold {
                    Some(Mode::Activity) => {
                        let mut d = island.display_snapshot();
                        let id = demo_id();
                        d.activity = Some(island::Activity { id, ..volume_activity() });
                        d.arrival = Some(id);
                        d.bubble = Some(island::Bubble::Media);
                        island.set_display(d)
                    }
                    Some(m) => island.apply(m, true),
                    None => Ok(()),
                },
                PanelEvent::Timer(timers::LYRICS) => {
                    island.panel().start_timer(timers::LYRICS, timers::LYRICS_STEP_MS);
                    let base = island.display_snapshot();
                    let idx = base.lyric_idx.map_or(0, |i| i + 1);
                    let d = demo_lyrics_display(base, idx);
                    // Like the controller's lyric one-shot: the lyric labels only,
                    // the whole display when a line came or went.
                    let step = island::LyricStep {
                        lyric: d.lyric.clone(),
                        next: d.lyric_next.clone(),
                        prev: d.lyric_prev.clone(),
                        after: d.lyric_after.clone(),
                        idx: d.lyric_idx,
                        karaoke: d.karaoke.clone(),
                        translation: d.translation.clone(),
                        has_lyrics: d.has_lyrics,
                        has_translation: d.has_translation,
                    };
                    match island.set_lyric(step) {
                        Ok(true) => Ok(()),
                        Ok(false) => island.set_display(d),
                        Err(e) => Err(e),
                    }
                }
                PanelEvent::Timer(timers::DEVICE) => island.renderer().recover(),
                PanelEvent::Timer(timers::NECK) => {
                    island.neck_settled();
                    Ok(())
                }
                PanelEvent::Timer(_) => Ok(()),
                PanelEvent::Relayout => island.relayout(),
                PanelEvent::Material => island.refresh_material(),
                PanelEvent::Clock => {
                    meeting::clock_changed();
                    Ok(())
                }
                PanelEvent::DeviceReplaced => {
                    if std::env::var_os("DYN_DEBUG").is_some() {
                        eprintln!("rendering device replaced: redrawing all surfaces");
                    }
                    island.redraw()
                }
            };
            if let Err(e) = result {
                eprintln!("22nd Dynamic: {event:?}: {e}");
            }
        }
    };
    island.panel().on_event(handler);
    // Animation / transparency effects switched: `PanelEvent::Material`.
    let a11y = accessibility::watch(island.panel().hwnd());

    let (clock, next_ms) = clock_now();
    if demo {
        island.set_artwork(Some(Rc::from(DEMO_ART)))?;
        let d = if hold == Some(Mode::Idle) || cycle {
            island::Display { clock, ..Default::default() }
        } else {
            demo_display(demo_pos())
        };
        island.set_display(d)?;
    } else {
        island.set_display(island::Display { clock, ..Default::default() })?;
    }
    if let Some(p) = args.iter().find_map(|a| a.strip_prefix("--page=")) {
        island.set_page(island::Page::from_name(p).unwrap_or(island::Page::Media))?;
    }
    island.panel().show();
    island.panel().start_timer(timers::CLOCK, next_ms);
    // 12 / 24-hour clock switched: re-format now (the timer re-arms itself).
    {
        let weak = Rc::downgrade(&island);
        let h24 = Cell::new(cfg.island.clock_24h);
        settings::subscribe(Box::new(move |c| {
            if h24.replace(c.island.clock_24h) != c.island.clock_24h {
                if let Some(i) = weak.upgrade() {
                    i.panel().start_timer(timers::CLOCK, 1);
                }
            }
        }));
    }
    if cycle {
        island.panel().start_timer(timers::DEMO, timers::DEMO_STEP_MS);
    }
    if demo_activity {
        island.panel().start_timer(timers::ACTIVITY, 800);
    }
    if demo_split {
        island.panel().start_timer(timers::SPLIT, 800);
    }
    if demo_alert.is_some() {
        island.panel().start_timer(timers::ALERT, 800);
    }
    if demo_roll {
        island.panel().start_timer(timers::ROLL, 800);
    }
    if demo_lyrics && demo {
        island.panel().start_timer(timers::LYRICS, 400);
    }
    if hold.is_some() {
        island.panel().start_timer(timers::HOLD, 600);
    }
    if has("--simulate-device-lost") {
        island.panel().start_timer(timers::DEVICE, 3000);
    }
    // Actions work in the demo too (quit, mode, page, settings); media ones
    // need the controller's backends.
    ui::set_action_handler(|a| controller::action(&a));
    controller::attach(island.clone());
    if !demo {
        controller::start();
        // `--demo-update`: the update card for a made-up 0.3.0 (no network).
        if has("--demo-update") {
            ui::dispatch_after(1.0, update::demo);
        } else {
            update::start();
        }
    }

    window::run_loop();

    // Orderly teardown: the backends and every closure holding the island
    // first (controller, settings listeners, UI timers, the panel handler),
    // then the island (surfaces, visual tree, then both windows), then the
    // DispatcherQueue.
    controller::shutdown();
    settings::flush();
    settings::clear_listeners();
    ui::shutdown();
    window::clear_handler();
    uia::clear_side_rects();
    drop(a11y);
    debug_assert_eq!(Rc::strong_count(&island), 1);
    drop(island);
    window::shutdown_queue(queue);
    Ok(())
}
