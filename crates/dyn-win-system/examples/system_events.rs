//! Prints system events for a while and exercises the control paths:
//! `cargo run -p dyn-win-system --example system_events [secs] [--no-touch] [--startup] [--privacy-sim] [--idle]`
//!
//! Unless `--no-touch` is given it nudges the default output volume by a few percent (through
//! the crate's `set_volume`, and once through a plain Core Audio call to stand in for another
//! app / the volume keys), briefly mutes, and restores everything before exiting.
//! `--startup` also toggles the Run-key entry and restores its previous state.
//! `--privacy-sim` (needs 27+ s) fakes camera / microphone users in the ConsentStore for a few
//! seconds and removes them again.

#[cfg(not(windows))]
fn main() {
    eprintln!("dyn-win-system is Windows only");
}

#[cfg(windows)]
fn main() {
    imp::main();
}

#[cfg(windows)]
mod imp {
    use dyn_core::{AudioState, Event, EventSink};
    use dyn_win_system::{
        is_fullscreen_app_active, is_start_with_windows, read_audio_state, read_power_state,
        set_start_with_windows, SystemMonitor,
    };
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use windows::core::GUID;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    fn describe_audio(a: &AudioState) -> String {
        let default = a
            .default_output
            .and_then(|id| a.outputs.iter().find(|d| d.id == id))
            .map(|d| format!("{} [{:?}]", d.name, d.kind))
            .unwrap_or_else(|| "none".into());
        format!(
            "Audio default={default} volume={:.0}% muted={} outputs={}",
            a.volume * 100.0,
            a.muted,
            a.outputs.len()
        )
    }

    /// Changes the volume the way another app would: no event context of ours.
    fn external_set_volume(v: f32) -> Result<(), String> {
        // SAFETY: plain COM calls on this thread.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let en: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
            let dev = en
                .GetDefaultAudioEndpoint(eRender, eMultimedia)
                .map_err(|e| e.to_string())?;
            let ep: IAudioEndpointVolume =
                dev.Activate(CLSCTX_ALL, None).map_err(|e| e.to_string())?;
            ep.SetMasterVolumeLevelScalar(v, &GUID::zeroed())
                .map_err(|e| e.to_string())
        }
    }

    // ---- fake ConsentStore entries for --privacy-sim ------------------------------------

    const CONSENT: &str =
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

    fn reg(args: &[&str]) {
        let _ = std::process::Command::new("reg").args(args).output();
    }

    fn filetime_now() -> u64 {
        let d = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        (d.as_secs() + 11_644_473_600) * 10_000_000
    }

    /// Writes `LastUsedTimeStart` / `LastUsedTimeStop` the way Windows does for an app that
    /// starts (`in_use`) or stops using the device.
    fn set_consent(key: &str, in_use: bool) {
        let now = filetime_now();
        let stop = if in_use { 0 } else { now + 1 };
        for (name, v) in [("LastUsedTimeStart", now), ("LastUsedTimeStop", stop)] {
            reg(&["add", key, "/v", name, "/t", "REG_QWORD", "/d", &v.to_string(), "/f"]);
        }
    }

    /// Deletes the fake entries on drop, even if the run is interrupted by a panic.
    struct SimEntries(Vec<String>);

    impl Drop for SimEntries {
        fn drop(&mut self) {
            for k in &self.0 {
                reg(&["delete", k, "/f"]);
            }
        }
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let secs: u64 = args.iter().find_map(|a| a.parse().ok()).unwrap_or(30);
        let touch = !args.iter().any(|a| a == "--no-touch");
        let startup = args.iter().any(|a| a == "--startup");
        let privacy_sim = args.iter().any(|a| a == "--privacy-sim");
        // Idle mode: load sampling off and no polling in this thread, to measure the monitor's
        // own idle CPU (`Get-Process system_events | select CPU` before / after).
        let idle = args.iter().any(|a| a == "--idle");

        let t0 = Instant::now();
        let sink: EventSink = Arc::new(move |e: Event| {
            let t = t0.elapsed().as_secs_f32();
            match e {
                Event::Audio(a) => println!("[{t:6.2}s] {}", describe_audio(&a)),
                Event::Load(l) => println!(
                    "[{t:6.2}s] Load cpu={:.1}% mem={:.2}/{:.2} GiB",
                    l.cpu * 100.0,
                    l.mem_used_bytes as f64 / (1u64 << 30) as f64,
                    l.mem_total_bytes as f64 / (1u64 << 30) as f64
                ),
                other => println!("[{t:6.2}s] {other:?}"),
            }
        });

        let initial = read_audio_state();
        println!("output devices ({}):", initial.outputs.len());
        for d in &initial.outputs {
            let mark = if Some(d.id) == initial.default_output { "*" } else { " " };
            println!("  {mark} id={:#010x} kind={:<14} {}", d.id, format!("{:?}", d.kind), d.name);
        }
        println!("power now: {:?}", read_power_state());
        println!("fullscreen app active (primary monitor): {}", is_fullscreen_app_active(0));
        println!("start with Windows: {}", is_start_with_windows());
        println!("--- events ({secs}s) ---");

        let mon = SystemMonitor::start(sink);
        mon.set_load_sampling(!idle);

        // Sleeps until `s` seconds after start; meanwhile reports fullscreen transitions (the
        // app calls `is_fullscreen_app_active` on foreground changes; here we just poll).
        let fullscreen = std::cell::Cell::new(false);
        let at = |s: f32| {
            let target = t0 + Duration::from_secs_f32(s);
            loop {
                let left = target.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                if idle {
                    // Measuring the monitor's idle CPU: this thread must not wake either.
                    std::thread::sleep(left);
                    continue;
                }
                std::thread::sleep(left.min(Duration::from_millis(200)));
                let fs = is_fullscreen_app_active(0);
                if fs != fullscreen.replace(fs) {
                    println!("[{:6.2}s] Fullscreen app active: {fs}", t0.elapsed().as_secs_f32());
                }
            }
        };
        let say = |msg: &str| println!("[{:6.2}s] >> {msg}", t0.elapsed().as_secs_f32());

        let (v0, m0) = (initial.volume, initial.muted);
        // Small step toward the middle so it is never jarring.
        let step = if v0 > 0.5 { -0.05 } else { 0.05 };

        if touch && secs >= 14 {
            at(3.0);
            say(&format!("set_volume({:.2}) via dyn_win_system (own change: Audio, no Hud)", v0 + step));
            println!("          result: {:?}", dyn_win_system::set_volume((v0 + step).clamp(0.0, 1.0)));
            at(5.0);
            say(&format!("external SetMasterVolumeLevelScalar({:.2}) (other app: Audio + Hud)", v0 + 2.0 * step));
            println!("          result: {:?}", external_set_volume((v0 + 2.0 * step).clamp(0.0, 1.0)));
            at(7.0);
            say("set_muted(true)");
            println!("          result: {:?}", dyn_win_system::set_muted(true));
            at(8.0);
            say(&format!("restore: volume {v0:.2}, muted {m0}"));
            let _ = dyn_win_system::set_muted(m0);
            let _ = dyn_win_system::set_volume(v0);
        }

        if startup && secs >= 14 {
            at(10.0);
            let before = is_start_with_windows();
            say(&format!("startup: before={before}"));
            println!("          set(true)={} now={}", set_start_with_windows(true), is_start_with_windows());
            println!("          set(false)={} now={}", set_start_with_windows(false), is_start_with_windows());
            if before {
                println!("          restore set(true)={}", set_start_with_windows(true));
            }
        }

        if privacy_sim && secs >= 27 {
            // Packaged app entry: microphone in use 12 s .. 15 s.
            let mic = format!(r"{CONSENT}\microphone\dyn-win-system-example_8wekyb3d8bbwe");
            // NonPackaged entries are only believed while their exe is really running: a stale
            // entry (crashed app) must not light the dot, this process's own entry must.
            let me = std::env::current_exe()
                .map(|p| p.to_string_lossy().replace('\\', "#"))
                .unwrap_or_default();
            let stale = format!(r"{CONSENT}\webcam\NonPackaged\C:#nonexistent#stale#app.exe");
            let live = format!(r"{CONSENT}\webcam\NonPackaged\{me}");
            let _cleanup = SimEntries(vec![mic.clone(), stale.clone(), live.clone()]);

            at(12.0);
            say("fake packaged app starts using the microphone");
            set_consent(&mic, true);
            at(15.0);
            say("fake packaged app stops");
            set_consent(&mic, false);
            at(17.0);
            say("stale NonPackaged camera entry (exe not running): expect no event");
            set_consent(&stale, true);
            at(20.0);
            say("this process's own NonPackaged camera entry: expect camera on");
            set_consent(&live, true);
            at(23.0);
            say("own entry stops: expect camera off");
            set_consent(&live, false);
            at(25.0);
            say("entries removed");
        }

        at(secs as f32);
        let t = Instant::now();
        drop(mon);
        println!("stopped in {:?}", t.elapsed());
        let end = read_audio_state();
        println!("final: {}", describe_audio(&end));
    }
}
