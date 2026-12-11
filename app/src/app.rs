//! The macOS app: delegate, status item, clock, screen changes and `run`.

use crate::{controller, island, screen, settings, single, widgets};

use std::cell::OnceCell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, AllocAnyThread, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSControlStateValueOff,
    NSControlStateValueOn, NSImage, NSMenu, NSMenuDelegate, NSMenuItem, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength,
};
use objc2_foundation::{MainThreadMarker, NSNotification, NSObject, NSObjectProtocol, NSString};

use island::{Display, Island};

#[derive(Debug, Default)]
struct Ivars {
    status: OnceCell<Retained<NSStatusItem>>,
    /// "Hide island" / "Show island" (re-titled on each toggle).
    visibility: OnceCell<Retained<NSMenuItem>>,
    /// "Keep Awake" and "Keep Awake for 1 Hour" (checked as the menu opens).
    awake: OnceCell<[Retained<NSMenuItem>; 2]>,
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _n: &NSNotification) {
            let mtm = self.mtm();
            let args: Vec<String> = std::env::args().collect();
            crate::onboarding::probe();
            let cfg = crate::onboarding::launch(settings::load());
            let fake_notch = args.iter().any(|a| a == "--fake-notch") || cfg.island.fake_notch;
            let demo_split = args.iter().any(|a| a == "--demo-split");
            // `--demo-pair`: side by side (`dyn_core::pair`) beside the demo
            // media: a timer, then a download, then charging, then alone.
            let demo_pair = args.iter().any(|a| a == "--demo-pair");
            let demo_track = args.iter().any(|a| a == "--demo-track-change");
            // `--demo-mixer`: the demo with an output and fake mixer apps; the
            // picker opens on its Apps view (no audio is touched).
            let demo_mixer = args.iter().any(|a| a == "--demo-mixer");
            // `--demo-output[=hover|plain]`: the same demo with the picker open
            // on its Output view (fake devices; the real output and volume are
            // never touched); `=hover` shows the second row hovered, `=plain`
            // the picker without the mixer (no Output / Apps segments).
            let demo_output: Option<String> = args.iter().find_map(|a| {
                (a == "--demo-output").then(String::new).or_else(|| a.strip_prefix("--demo-output=").map(str::to_string))
            });
            let demo_plain = demo_output.as_deref() == Some("plain");
            let demo_hover = demo_output.as_deref() == Some("hover");
            let demo_output = demo_output.is_some();
            let demo_picker = demo_mixer || demo_output;
            // `--demo-calendar[=secs]`: the meeting pill / card from a fake store (no EventKit).
            let demo_calendar = args.iter().find_map(|a| a.strip_prefix("--demo-calendar")).map(|r| r.strip_prefix('=').and_then(|s| s.parse::<i64>().ok()).unwrap_or(75));
            // `--demo-agent` / `--demo-command`: an AI agent's ask card / a
            // long command's "finished" card, built locally (no listener, no shell).
            let demo_agent = args.iter().any(|a| a == "--demo-agent");
            // `--demo-port[=remote]` / `--demo-remote`: a dev server's port card
            // (a remote host's, without Open) / a command finished on a remote
            // Rex host, built locally (no Rex).
            let demo_port = args.iter().find_map(|a| a.strip_prefix("--demo-port")).map(|r| r == "=remote");
            let demo_remote = args.iter().any(|a| a == "--demo-remote");
            // `--demo-dev[=empty]`: the Dev page with fake agents, running
            // commands, ports and recent commands (or its empty state), open.
            let demo_dev: Option<String> = args.iter().find_map(|a| {
                (a == "--demo-dev").then(String::new).or_else(|| a.strip_prefix("--demo-dev=").map(str::to_string))
            });
            // `--demo-command=fail|progress|fail-error`: the failed card, the
            // running card with Rex output, a failure with its first error.
            let demo_command_kind: Option<String> = args.iter().find_map(|a| {
                (a == "--demo-command").then(String::new).or_else(|| a.strip_prefix("--demo-command=").map(str::to_string))
            });
            let demo_command = demo_command_kind.is_some();
            // `--demo-update[=progress]`: the update card for a made-up 0.3.0
            // (or its download ring), no network.
            let demo_update: Option<String> = args.iter().find_map(|a| {
                (a == "--demo-update").then(String::new).or_else(|| a.strip_prefix("--demo-update=").map(str::to_string))
            });
            // `--demo-hot[=memory|app]`: the hot process card (no sampling);
            // `--demo-mic` / `--demo-cam`: a made-up capture's pill and dots
            // (the real microphone and camera are never touched).
            let demo_hot: Option<String> = args.iter().find_map(|a| {
                (a == "--demo-hot").then(String::new).or_else(|| a.strip_prefix("--demo-hot=").map(str::to_string))
            });
            let demo_mic = args.iter().any(|a| a == "--demo-mic");
            let demo_cam = args.iter().any(|a| a == "--demo-cam");
            let demo_system = demo_hot.is_some() || demo_mic || demo_cam;
            let demo = demo_update.is_some()
                || demo_system
                || demo_split
                || demo_pair
                || demo_picker
                || demo_calendar.is_some()
                || demo_agent
                || demo_command
                || demo_port.is_some()
                || demo_remote
                || demo_track
                || demo_dev.is_some()
                || args.iter().any(|a| a == "--demo");

            // Dev: `--widget-preview=shelf|timer` shows one widget in a plain window.
            if let Some(kind) = widgets::Preview::from_args(&args) {
                let window = widgets::open_preview(mtm, kind);
                std::mem::forget(window);
                return;
            }

            let geo = screen::detect(mtm, fake_notch, cfg.position.monitor);
            let island = Island::install(mtm, geo);
            *island.host().ivars().on_action.borrow_mut() = Some(Box::new(move |name: &str| match name {
                "settings" => settings::open_studio(mtm),
                other => controller::action(other),
            }));
            // A file drag nearing the island opens the Shelf.
            crate::input::start_drag_watch();
            self.install_status_item(mtm);
            observe_screen_changes(args.iter().any(|a| a == "--fake-notch"));
            // Reduce Motion / Reduce Transparency / Increase Contrast switched:
            // restyle and re-apply the current state.
            crate::accessibility::observe(|| {
                island::with(|i| i.accessibility_changed());
            });
            // Low Power Mode switched: the motion budget (`Springs`) changes
            // (no specular, no glint, no decorative loops); re-apply the same way.
            crate::power::observe(|| {
                island::with(|i| i.accessibility_changed());
            });

            tick_clock();
            if !demo {
                controller::start();
                crate::update::start();
                crate::settings::login::ensure_at_launch(cfg.system.launch_at_login);
            }
            // Studio settings: apply now and on every change.
            island.apply_settings(&cfg);
            if !demo {
                controller::on_settings(&cfg);
            }
            settings::subscribe(Box::new(move |c| {
                island::with(|i| i.apply_settings(c));
                // 12 / 24-hour clock switched: re-format now.
                let clock = clock_string();
                island::with(|i| {
                    let mut d = i.display_snapshot();
                    if d.clock != clock {
                        d.clock = clock;
                        i.set_display(d);
                    }
                });
                if !demo {
                    controller::on_settings(c);
                }
            }));
            // `--demo-no-media[=secs]`: the demo starts with nothing playing
            // ("Not playing" page); with `=secs` the demo track arrives then.
            let no_media = args.iter().find_map(|a| a.strip_prefix("--demo-no-media").map(|r| r.strip_prefix('=').and_then(|s| s.parse::<f64>().ok())));
            if demo && no_media.is_some() {
                // `--demo-quota`: the idle AI quota ring at 86 % (warning: orange, with its percent).
                let quota = args.iter().any(|a| a == "--demo-quota").then(|| dyn_style::quota::IdleRing {
                    fraction: 0.86,
                    rgb: dyn_style::look::SYSTEM_ORANGE,
                    label: Some("86%".into()),
                });
                let idle_glance = crate::glance::IdleGlance { quota, ..Default::default() };
                island.set_display(Display { clock: clock_string(), idle_glance, ..Default::default() });
            }
            if let Some(kind) = demo_dev {
                island.set_display(Display { clock: clock_string(), ..Default::default() });
                crate::dev_page::demo(&kind);
                island.apply_settings(&cfg);
                island.set_page(island::Page::Dev);
                let i = island.clone();
                island::dispatch_after(0.6, move || i.apply(island::Mode::Expanded, true));
            } else if let Some(kind) = demo_update {
                island.set_display(Display { clock: clock_string(), ..Default::default() });
                island::dispatch_after(0.5, move || crate::update::demo(&kind));
            } else if demo_system {
                island.set_display(Display { clock: clock_string(), ..Default::default() });
                island::dispatch_after(0.5, move || {
                    if demo_mic || demo_cam {
                        crate::privacy_cue::demo(demo_mic, demo_cam);
                    }
                    if let Some(kind) = &demo_hot {
                        crate::hot::demo(kind);
                    }
                });
            } else if let Some(remote) = demo_port.filter(|_| !demo_agent && !demo_command) {
                island.set_display(Display { clock: clock_string(), ..Default::default() });
                island::dispatch_after(0.5, move || crate::dev::demo_port(remote));
            } else if demo_remote && !demo_agent && !demo_command {
                island.set_display(Display { clock: clock_string(), ..Default::default() });
                island::dispatch_after(0.5, crate::dev::demo_remote);
            } else if demo_agent || demo_command {
                island.set_display(Display { clock: clock_string(), ..Default::default() });
                island::dispatch_after(0.5, move || {
                    if demo_agent {
                        crate::agents::demo();
                    } else {
                        crate::dev::demo(demo_command_kind.as_deref().unwrap_or(""));
                    }
                });
            } else if let Some(secs) = demo_calendar {
                island.set_display(Display { clock: clock_string(), ..Default::default() });
                island::dispatch_after(0.5, move || crate::meeting::demo(secs));
            } else if demo_track {
                // `--demo-track-change`: browser-style track changes (`controller::demo_track_change`).
                crate::controller::demo_track_change();
            } else if demo {
                // A made-up track with bundled abstract artwork (no real artist).
                let show = move || island::with(|i| {
                    i.set_artwork(demo_artwork().as_deref());
                    i.set_display(Display {
                        title: "Afterglow".into(),
                        artist: "Neon Atlas".into(),
                        source: "Music".into(),
                        source_id: "com.apple.Music".into(),
                        playing: true,
                        has_media: true,
                        position: 84.0,
                        duration: 243.0,
                        lyric: Some("Chasing the light across the skyline".into()),
                        lyric_prev: Some("Streetlights fade to violet".into()),
                        lyric_after: Some("Holding on until the morning".into()),
                        lyric_idx: Some(4),
                        has_lyrics: true,
                        track_offset: settings::read(|c| c.lyrics.track_offset("Neon Atlas", "Afterglow")),
                        // With "Show translation" on, the demo line is bilingual.
                        translation: settings::read(|c| c.lyrics.show_translation).then(|| "追逐着天际线上的光".into()),
                        has_translation: settings::read(|c| c.lyrics.show_translation),
                        clock: clock_string(),
                        accent: Some((0.98, 0.45, 0.62)),
                        outputs: if demo_picker { dyn_core::mixer::demo_outputs() } else { Vec::new() },
                        mixer: (demo_picker && !demo_plain).then(dyn_core::mixer::demo),
                        volume: demo_picker.then_some((dyn_core::mixer::DEMO_VOLUME, false)),
                        // The System page's rows (no sampling in a demo).
                        monitor: dyn_style::sysmon::Reading {
                            load: Some(dyn_style::sysmon::Load { cpu: 0.37, mem_used: 9_878_000_000, mem_total: 17_179_869_184 }),
                            battery: Some(dyn_style::sysmon::Battery { percent: 82, charging: true }),
                        },
                        ..Default::default()
                    });
                });
                match no_media {
                    None => {
                        show();
                    }
                    Some(Some(secs)) => island::dispatch_after(secs, move || {
                        show();
                    }),
                    Some(None) => {}
                }
                // `--demo-activity=roll`: then volume ticks up and down every
                // `DYN_DEMO_TICK` s (default 2) — rolling number, no re-bounce.
                let roll = args.iter().any(|a| a == "--demo-activity=roll");
                if roll || args.iter().any(|a| a == "--demo-activity") {
                    let tick = std::env::var("DYN_DEMO_TICK").ok().and_then(|t| t.parse::<f64>().ok()).unwrap_or(2.0);
                    let steps: &[f32] = if roll { &[0.62, 0.69, 0.75, 0.81, 0.75, 0.69, 0.62] } else { &[0.62] };
                    for (n, &level) in steps.iter().enumerate() {
                        island::dispatch_after(0.8 + n as f64 * tick, move || {
                            island::with(|i| {
                                let mut d = i.display_snapshot();
                                d.activity = Some(island::Activity {
                                    icon: "speaker.wave.2.fill".into(),
                                    text: "Volume".into(),
                                    level: Some(level),
                                    tint: (1.0, 1.0, 1.0),
                                    id: 1 + n as u64,
                                    // As the arbiter would: the first push arrives, ticks don't.
                                    arrival: n == 0,
                                    ..Default::default()
                                });
                                // HUD attached, media in the bubble.
                                d.bubble = d.has_media.then_some(island::Bubble::Media);
                                i.set_display(d);
                            });
                        });
                    }
                }
                // `--demo-split` (as on Windows): a charging bubble splits out of
                // the compact media and merges back, every `DYN_DEMO_TICK` s (2.5).
                if demo_split {
                    let tick = std::env::var("DYN_DEMO_TICK").ok().and_then(|t| t.parse::<f64>().ok()).unwrap_or(2.5);
                    demo_split_step(tick, 1);
                }
                if demo_pair {
                    let tick = std::env::var("DYN_DEMO_TICK").ok().and_then(|t| t.parse::<f64>().ok()).unwrap_or(3.0);
                    demo_pair_step(tick, 1);
                }
            }
            // Dev: `--a11y-flip=secs` flips Increase Contrast at runtime every
            // `secs` (three times: on → off → on) through the live restyle path.
            if let Some(secs) = args.iter().find_map(|a| a.strip_prefix("--a11y-flip=")).and_then(|s| s.parse::<f64>().ok()) {
                for n in 1..=3 {
                    island::dispatch_after(secs * f64::from(n), || {
                        crate::accessibility::dev_flip_contrast();
                        island::with(|i| i.accessibility_changed());
                    });
                }
            }
            if let Some(p) = args.iter().find_map(|a| a.strip_prefix("--page=")) {
                island.set_page(island::Page::from_name(p).unwrap_or(island::Page::Media));
            }
            // `--studio [section]` opens the settings window on launch.
            if let Some(i) = args.iter().position(|a| a == "--studio") {
                match args.get(i + 1).filter(|a| !a.starts_with("--")) {
                    Some(section) => settings::open_studio_section(mtm, section),
                    None => settings::open_studio(mtm),
                }
            }
            if args.iter().any(|a| a == "--expanded") || demo_picker {
                let i = island.clone();
                island::dispatch_after(0.6, move || i.apply(island::Mode::Expanded, true));
            }
            // `--demo-reveal`: once expanded, the top band as under the pointer.
            if args.iter().any(|a| a == "--demo-reveal") {
                island::dispatch_after(1.2, || {
                    island::with(|i| i.demo_reveal());
                });
            }
            if demo_picker {
                island::dispatch_after(1.4, move || {
                    island::with(|i| {
                        i.toggle_picker();
                        if demo_mixer {
                            i.set_picker_view(dyn_style::layout::PickerView::Apps);
                        }
                        if demo_hover {
                            i.demo_picker_hover();
                        }
                    });
                });
            }
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _n: &NSNotification) {
            // Tapped apps get their own path back before the process ends.
            crate::backends::shutdown_mixer();
            // Thread-local destructors do not run on exit: stop the Rex stream's child now.
            crate::dev::shutdown();
            settings::flush();
        }
    }

    unsafe impl NSMenuDelegate for AppDelegate {
        /// The status menu opens: Keep Awake's check marks follow the live state.
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, _menu: &NSMenu) {
            if let Some([on, hour]) = self.ivars().awake.get() {
                let st = crate::backends::keep_awake();
                let state = |b: bool| if b { NSControlStateValueOn } else { NSControlStateValueOff };
                on.setState(state(st.on && st.until.is_none()));
                hour.setState(state(st.on && st.until.is_some()));
            }
        }
    }

    impl AppDelegate {
        /// Status menu › Keep Awake (toggle; on until turned off).
        #[unsafe(method(keepAwake:))]
        fn keep_awake(&self, _sender: Option<&AnyObject>) {
            let st = crate::backends::keep_awake();
            // A timed Keep Awake turns into "until turned off", not off.
            controller::action(if st.on && st.until.is_none() { "keep-awake:off" } else { "keep-awake:on" });
        }

        /// Status menu › Keep Awake for 1 Hour (again: off).
        #[unsafe(method(keepAwakeHour:))]
        fn keep_awake_hour(&self, _sender: Option<&AnyObject>) {
            let st = crate::backends::keep_awake();
            controller::action(if st.on && st.until.is_some() { "keep-awake:off" } else { "keep-awake:60" });
        }

        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: Option<&AnyObject>) {
            settings::open_studio(self.mtm());
        }

        /// Status menu › Hide island / Show island (this session only).
        #[unsafe(method(toggleIsland:))]
        fn toggle_island(&self, _sender: Option<&AnyObject>) {
            let hidden = island::with(|i| {
                let hide = !i.user_hidden();
                i.set_user_hidden(hide);
                hide
            })
            .unwrap_or(false);
            if let Some(item) = self.ivars().visibility.get() {
                item.setTitle(&NSString::from_str(visibility_title(hidden)));
            }
        }
    }
);

impl AppDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars::default());
        unsafe { msg_send![super(this), init] }
    }

    fn install_status_item(&self, mtm: MainThreadMarker) {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = item.button(mtm) {
            let img = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str("capsule.fill"),
                Some(&NSString::from_str("22nd Dynamic")),
            );
            button.setImage(img.as_deref());
        }
        let menu = NSMenu::new(mtm);
        let studio = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(settings::t("menu.settings")),
                Some(sel!(openSettings:)),
                &NSString::from_str(","),
            )
        };
        unsafe { studio.setTarget(Some(self)) };
        menu.addItem(&studio);
        let visibility = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(visibility_title(false)),
                Some(sel!(toggleIsland:)),
                &NSString::from_str(""),
            )
        };
        unsafe { visibility.setTarget(Some(self)) };
        menu.addItem(&visibility);
        let _ = self.ivars().visibility.set(visibility);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let awake = [("menu.keep_awake", sel!(keepAwake:)), ("menu.keep_awake_hour", sel!(keepAwakeHour:))].map(|(key, action)| {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(settings::t(key)),
                    Some(action),
                    &NSString::from_str(""),
                )
            };
            unsafe { item.setTarget(Some(self)) };
            menu.addItem(&item);
            item
        });
        let _ = self.ivars().awake.set(awake);
        menu.setDelegate(Some(ProtocolObject::from_ref(self)));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let quit = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(settings::t("menu.quit")),
                Some(sel!(terminate:)),
                &NSString::from_str("q"),
            )
        };
        menu.addItem(&quit);
        item.setMenu(Some(&menu));
        let _ = self.ivars().status.set(item);
    }
}

/// The status menu's visibility item: what choosing it does next.
fn visibility_title(hidden: bool) -> &'static str {
    settings::t(if hidden { "menu.show_island" } else { "menu.hide_island" })
}

/// `--demo-split`: step `n` shows (odd) or merges (even) a charging bubble
/// beside the demo media, then re-arms itself `tick` s later.
fn demo_split_step(tick: f64, n: u64) {
    island::dispatch_after(tick, move || {
        island::with(|i| {
            let mut d = i.display_snapshot();
            d.bubble = (n % 2 == 1 && d.has_media).then(|| island::Bubble::Activity {
                id: n,
                // As the arbiter would: each split is a fresh arrival.
                arrival: true,
                icon: "battery.100percent.bolt".into(),
                tint: dyn_style::look::SYSTEM_GREEN,
                label: "Charging, 85%".into(),
            });
            i.set_display(d);
        });
        demo_split_step(tick, n + 1);
    });
}

/// `--demo-pair`: step `n` pairs the demo media with a running timer, a
/// download at 42 %, charging at 85 % (an arrival), then nothing, and
/// re-arms itself `tick` s later.
fn demo_pair_step(tick: f64, n: u64) {
    use crate::pair_view::{activity_side, media_side, timer_side, ActivityNow, MediaNow, Pair, TimerNow};
    use dyn_core::activity::Kind;
    use dyn_core::pair::Member;
    island::dispatch_after(tick, move || {
        island::with(|i| {
            let mut d = i.display_snapshot();
            d.bubble = None;
            let media = media_side(MediaNow { playing: d.playing, title: &d.title, artist: &d.artist });
            let trailing = match n % 4 {
                1 => Some(timer_side(&TimerNow { remaining: 724.0, total: 1500.0, running: true, text: "12:04".into() })),
                2 => {
                    let a = ActivityNow {
                        id: n,
                        icon: dyn_style::download::RING_ICON.into(),
                        text: "report.pdf".into(),
                        tint: dyn_style::download::TINT,
                        ring: Some(Some(0.42)),
                        label: "report.pdf, 42%".into(),
                        ..Default::default()
                    };
                    Some(activity_side(Member::Activity(Kind::Download, 0), Kind::Download, &a, 1))
                }
                3 => {
                    let a = ActivityNow {
                        id: n,
                        arrival: true,
                        icon: "battery.100percent.bolt".into(),
                        text: "85%".into(),
                        tint: dyn_style::look::SYSTEM_GREEN,
                        level: Some(0.85),
                        label: "Charging, 85%".into(),
                        ..Default::default()
                    };
                    Some(activity_side(Member::Activity(Kind::Charging, 0), Kind::Charging, &a, 1))
                }
                _ => None,
            };
            d.pair = trailing.filter(|_| d.has_media).map(|trailing| Pair { leading: media, trailing });
            i.set_display(d);
        });
        demo_pair_step(tick, n + 1);
    });
}

/// The demo track's artwork: an abstract gradient bundled with the app.
fn demo_artwork() -> Option<Retained<NSImage>> {
    let data = objc2_foundation::NSData::with_bytes(include_bytes!("../../assets/demo/artwork.jpg"));
    NSImage::initWithData(NSImage::alloc(), &data)
}

fn clock_string() -> String {
    let mut t: libc_time::time_t = 0;
    unsafe { libc_time::time(&mut t) };
    clock_of(t)
}

/// `at` as the clock reads it ("21:30" / "9:30 PM", the clock setting).
pub fn clock_at(at: std::time::SystemTime) -> String {
    let secs = at.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as libc_time::time_t;
    clock_of(secs)
}

fn clock_of(t: libc_time::time_t) -> String {
    // Local time via libc to avoid a date crate.
    let mut tm = std::mem::MaybeUninit::<libc_time::tm>::zeroed();
    unsafe {
        libc_time::localtime_r(&t, tm.as_mut_ptr());
        let tm = tm.assume_init();
        let h24 = settings::read(|c| c.island.clock_24h);
        dyn_settings::format_clock(tm.tm_hour.clamp(0, 23) as u32, tm.tm_min.clamp(0, 59) as u32, h24)
    }
}

/// Minimal libc bindings for local time.
mod libc_time {
    #[allow(non_camel_case_types)]
    pub type time_t = i64;
    #[repr(C)]
    #[allow(non_camel_case_types)]
    pub struct tm {
        pub tm_sec: i32,
        pub tm_min: i32,
        pub tm_hour: i32,
        pub tm_mday: i32,
        pub tm_mon: i32,
        pub tm_year: i32,
        pub tm_wday: i32,
        pub tm_yday: i32,
        pub tm_isdst: i32,
        pub tm_gmtoff: i64,
        pub tm_zone: *const i8,
    }
    extern "C" {
        pub fn time(t: *mut time_t) -> time_t;
        pub fn localtime_r(t: *const time_t, out: *mut tm) -> *mut tm;
    }
}

/// Update the clock now and again at the start of every minute: the idle
/// line only (`Island::set_clock`; nothing drawn while the island is hidden).
fn tick_clock() {
    island::with(|i| i.set_clock(clock_string()));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let wait = 60.0 - (now % 60.0) + 0.05;
    island::dispatch_after(wait, tick_clock);
}

thread_local! {
    static SCREEN_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Re-detect the island's display when displays are added, removed or rearranged.
fn observe_screen_changes(fake_notch_arg: bool) {
    let block = block2::RcBlock::new(move |_n: std::ptr::NonNull<NSNotification>| {
        // Displays change in bursts: settle first, then re-detect once.
        let gen = SCREEN_GEN.with(|g| {
            g.set(g.get() + 1);
            g.get()
        });
        island::dispatch_after(0.3, move || {
            if SCREEN_GEN.with(|g| g.get()) != gen {
                return;
            }
            let Some(mtm) = MainThreadMarker::new() else { return };
            let fake = fake_notch_arg || settings::read(|c| c.island.fake_notch);
            let geo = screen::detect(mtm, fake, settings::read(|c| c.position.monitor));
            island::with(|i| i.set_geometry(geo));
        });
    });
    let center = objc2_foundation::NSNotificationCenter::defaultCenter();
    let token = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(objc2_app_kit::NSApplicationDidChangeScreenParametersNotification),
            None,
            None,
            &block,
        )
    };
    // Lives as long as the app.
    std::mem::forget(token);
}

pub fn run() {
    // One island per session: a second launch just exits.
    let _instance = match single::acquire() {
        Ok(lock) => Some(lock),
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
            eprintln!("22nd Dynamic is already running");
            return;
        }
        Err(e) => {
            eprintln!("22nd Dynamic: instance lock unavailable ({e}); continuing");
            None
        }
    };
    let mtm = MainThreadMarker::new().expect("must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let delegate = AppDelegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
}
