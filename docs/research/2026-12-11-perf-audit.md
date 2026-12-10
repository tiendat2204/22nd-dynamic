# Performance audit — 2026-12-11

Scope: `main` @ `0075aca` (after the ~156-commit pull: Rex/Dev tab, updater, calendar, agents/notify IPC,
per-app mixer, quota, hot-process watch, camera/mic naming). The rule being checked: smooth and as light as
possible on CPU/GPU/RAM — compositor-driven animation, CPU work only per event, ~0 % CPU at idle, no
per-frame loops, no needless polling.

No code was changed. Part 1 was measured on Windows 11 (this machine) with my own release instance only.
Part 2 is a static read of `app-win/`, `app/` and `crates/`. The macOS half was read but not run.

## 1. Measured on Windows (release build, own instance)

Setup:
- `cargo build -p app-win --release` (2 min 37 s), then `target\release\22nd-dynamic-win.exe`.
- `APPDATA` and `LOCALAPPDATA` pointed at an empty temp folder, so the owner's config, shelf and logs were untouched. The first runs used default settings. The variant runs wrote a small `config.json` before launch (unset fields stay default).
- Every phase started only after no `22nd-dynamic-win` had run for ≥ 1.5 s. Another session kept relaunching a **debug** instance, so the runs waited for gaps. Each phase ended with `--action=quit` to my own instance only.
- Warm-up 12 s (past the 8 s working-set trim), then a 60 s window.
- CPU = `TotalProcessorTime` delta, cross-checked with `\Process(22nd-dynamic-win)\% Processor Time` sampled at 1 s. Per-thread CPU came from thread descriptions (Rust thread names).
- Child processes were polled every 2 s (`Win32_Process`).
- **Context-switch counters were unusable**: `\Thread(22nd-dynamic-win/*)\Context Switches/sec` returned 0 or nonsense such as 100 k/s at 2 % CPU. Wakeups are therefore inferred from the per-thread CPU and from code reading.

**Owner's media.** Music was playing on this PC during every run (a browser media session). The default run therefore had the live visualizer (spectrum capture) on (log: `visualizer: spectrum on`). A true "nothing playing" idle could not be produced without touching the owner's playback. The `quiet` row (visualizer Off) is the closest: media is shown but static, so it costs only per-event work.

| Phase (config) | CPU / 60 s | % of 1 core | Private | WS (peak) | Handles | Threads | GDI / USER | Children seen |
|---|---|---|---|---|---|---|---|---|
| **default**, compact, music playing → spectrum live (run 1) | 1 469 ms | 2.41 % | 16.8 MB | 20.4 (57.9) MB | 537 | 27 | 7 / 36 | `rex.exe version` |
| default (run 2, per-thread) | 1 469 ms | 2.42 % | 16.8 MB | 23.1 (55.5) MB | 533 | 25 | 7 / 34 | — |
| visualizer **Off** (everything else default) | 500 ms | 0.82 % | 17.1 MB | 24.3 (52.6) MB | 511 | 29 | 7 / 33 | `rex.exe version` |
| visualizer **Classic** (compositor loop, no capture) | 453 ms | 0.75 % | 16.9 MB | 19.4 (52.5) MB | 527 | 30 | 7 / 34 | `rex.exe …` |
| **quiet**: visualizer Off + `developer.rex` off + `notifications` off | **15.6 ms** | **0.03 %** | 14.4 MB | 15.8 (44.2) MB | 436 | 22 | 7 / 28 | none |
| quiet + notifications **on** | 516 ms | 0.85 % | 16.7 MB | 18.8 (51.6) MB | 512 | 23 | 7 / 29 | none |
| quiet + Rex watcher **on** (Rex installed, server not running) | 78 ms (+ child CPU) | 0.13 % | 14.5 MB | 15.4 (44.9) MB | 441 | 25 | 7 / 29 | `rex.exe version` |
| System page open (`--page=system` + `--action=hotkey`), default config | 406 ms | 0.67 % | 17.4 MB | 28.3 (55.7) MB | 551 | 28 | 10 / 41 | `rex.exe … api call client.list` |
| Dev page open (`--page=dev` + hotkey), default config | 578 ms | 0.95 % | 17.9 MB | 24.2 (52.7) MB | 559 | 27 | 10 / 42 | `rex.exe` |
| `--demo-mode=compact` (demo media, compact; no backends) | **0 ms** | 0 % | 12.3 MB | 34.7 MB | 326 | 10 | 7 / 15 | — |
| `--demo-mode=expanded --demo-lyrics` (line step every 3.2 s) | 62.5 ms | 0.10 % | 12.6 MB | 35.5 MB | 323 | 8 | 7 / 15 | — |

Notes:
- The `--demo*` flags are present in release, so no debug build was needed. Demo mode does not start the controller or the backends, so those rows show the UI and compositor cost alone. Compact with the looping equalizer costs **0 ms** of CPU in our process: the animation is fully compositor-driven, as intended.
- **Attribution.** The quiet config costs ~0 (15.6 ms/min). Notifications add **≈ 500 ms/min** (toast poll + tab scan, on a WinRT thread-pool thread, not on `dyn-win-notify` itself). The live spectrum adds **≈ 970 ms/min**. The Rex reconnect loop adds ≈ 60 ms/min in-process, plus `rex.exe` children. A standalone probe of `rex --autostart=false events --json --all` with no server took 62 ms CPU and 87 ms wall, and `rex version` took ~96 ms wall.
- The per-thread breakdown in the default run: an unnamed thread-pool thread ≈ 1.0 s, the UI thread ≈ 0.7 s, another ≈ 0.27 s. The spectrum thread's own share was small (FFT on 64 points); the UI thread's share is the per-frame animation creation (#4). The thread sums differ from the process delta by up to 40 %, so treat them as relative only.
- **Startup to first visible window:** 434 ms on the very first (cold) launch, which also creates the profile; 60–96 ms warm. CPU at first window: 31–94 ms. This is the time from `Start-Process` until a visible top-level window of the pid exists. There is no explicit "first frame" log line.
- **Memory:** private bytes 14.4 MB (quiet) to 17–18 MB (default, pages open), or 12.3 MB in demo. The working set peaks at 44–58 MB during startup and drops to 15–28 MB after the 8 s `SetProcessWorkingSetSize(-1,-1)` trim. Use private bytes when comparing.
- **Handles and threads:** 436 / 22 (quiet) to 559 / 28. GDI 7–10 (peak 14), USER 34–42. Each feature adds a thread: notify, mixer, downloads, hotkey, spectrum (parked), fullscreen hook, ipc-accept, rex-watch, calendar, quota, weather when on. Parked threads cost only stack and handles.
- **Exe:** `22nd-dynamic-win.exe` is 6 842 368 B (6.5 MB), with LTO, strip and `panic=abort`.

### Background threads that wake by themselves (Windows, default settings)

| Thread / timer | Period | While idle? | While hidden / display off? |
|---|---|---|---|
| `dyn-win-notify` toast poll (no `NotificationChanged`) | 1 s | **yes** | **yes** |
| `dyn-win-notify` social-tab UIA scan | 8 s (only if a browser window exists) | **yes** | **yes** |
| `rex-watch` reconnect (Rex installed, server down) | 3 → 60 s back-off, then 60 s forever; 2 process spawns each | **yes** | **yes** |
| `dyn-win-spectrum` | 34 ms (+ 2 s device check) | only while media plays, compact, live style | no (parked) |
| `dyn-win-downloads` size tick | 500 ms | only with a partial file (**forever if abandoned**) | yes |
| `dyn-win-system` load sample | 2 s | only when CPU/RAM is shown or the System page is open | no |
| `dyn-win-media` safety resync | 5 s | while a session plays | yes |
| UI clock one-shot | 60 s (aligned to the minute) | yes | yes (renders anyway) |
| UI update tick | 30 min | yes | yes |
| UI progress tick | ~1 s | expanded media page + playing only | no |
| UI Dev page tick | 1 s | Dev page open with a clock only | no |
| `dyn-weather` / `dyn-quota` / calendar | 30 min / 90 s + 5 min / 30 min | only when enabled (all off by default) | weather yes, quota no |
| `dyn-fullscreen-hook` | event (foreground + LOCATIONCHANGE of the foreground process) | per foreground-app activity | yes |
| `dyn-win-osd` burst | 100 ms × 0.8 s after a volume change | no | — |


## 2. Findings, ranked by impact (idle cost first)

"Idle" means the island is at rest (compact or idle pill), nothing is playing, and the default settings
are in place. Costs are measured where marked **(m)** and estimated everywhere else.

| # | Where | What | Runs when | Cost | Fix |
|---|-------|------|-----------|------|-----|
| 1 | `crates/dyn-win-notify/src/worker.rs:22, 248-257, 189-215`; `toast.rs:5-6, 69, 85` | Toast polling at **1 Hz** whenever `NotificationChanged` is refused, which is the normal case for an unpackaged exe. Each tick is a `GetNotificationsAsync` WinRT round trip. `notifications.enabled` is **on by default** (`config.rs:766`). | Idle, hidden and display-off alike, whenever toast access is allowed | **(m) 0.85 % of one core at idle** (515 ms CPU / 60 s, quiet config ± notifications: 15.6 → 515 ms), almost all of it on a WinRT thread-pool thread (the async completions), together with #2. This is **the largest steady idle cost**. | (a) Package identity (sparse package), which also unlocks calendar and gives real events. (b) Until then, back the poll off 1 → 2 → 5 s while nothing changes, and pause it while the island is hidden, the display is off or the session is locked (the quota feeder already gets `set_active`; give notify the same). (c) Use a cheap trigger instead: `ReadDirectoryChangesW` on `%LOCALAPPDATA%\Microsoft\Windows\Notifications\` (wpndatabase `-wal`), and poll only after a write. |
| 2 | `crates/dyn-win-notify/src/worker.rs:20, 232-244`; `tabs.rs:75-105, 349-377` | Social-tab scan every **8 s**: `EnumWindows` plus a UI Automation walk of the tab strip of every **non-foreground** browser window. | Idle and hidden, whenever notifications are on and any Chrome/Edge/Firefox window exists | Included in #1's measured 0.85 % (notifications on/off toggles both). A UIA walk is cross-process, estimated 5–50 ms per window per scan, split with the browser, whose UI thread it wakes every 8 s. | Make it event-driven. Hook `EVENT_OBJECT_NAMECHANGE` for browser top-level windows (the "(3) …" title already carries the count). Run a UIA tab walk only on that event or on a foreground change, with the interval as a fallback (≥ 60 s). Pause while the display is off or the island is hidden. |
| 3 | `crates/dyn-rex/src/lib.rs:455-478` (supervise), `:165-170` (`find_rex`), `app-win/src/dev.rs:211-212` | Windows has no Rex launch notification, so the watcher is always told "Rex is running". While the Rex **server** is not running, each attempt spawns `rex version` (`find_rex` is not cached) and `rex --autostart=false events …`, which fails, then backs off 3 → 6 → … → 60 s and repeats **forever**. `developer.rex` is **on by default** (`crates/dyn-settings/src/config.rs:715`). | Idle, hidden and display-off alike, whenever `rex.exe` is on PATH and its server is down | **(m)** `rex events` probe: 62 ms CPU, 87 ms wall, exit 4 ("no Rex server is running"). `rex version`: about 96 ms wall. So ≈ 2 process spawns (52 MB image) every 60 s in steady state, and 5–6 spawns in the first ~90 s. In-process **(m) 0.13 %** (78 ms / 60 s vs 15.6 ms with `developer.rex` off), plus the child processes, which are billed to `rex.exe` and so not counted in that 0.13 %. | Detect the server without a process. On Windows the server is the named pipe `\\.\pipe\rex-<user SID>` (from the CLI error text). Check it with `WaitNamedPipeW(…, 0)` or `GetFileAttributesW` (a microsecond, no spawn) on the existing foreground hook (`dev.rs:297`) and at most every 5 min otherwise. Spawn `rex events` only once the pipe exists. Cache `find_rex()` and re-validate it by path + mtime. |
| 4 | `app-win/src/visualizer.rs:208-219` + `app-win/src/motion.rs:288-311` | Per spectrum frame (≤ 30 Hz) and per bar (5): `CreateScalarKeyFrameAnimation`, an `InsertExpressionKeyFrame("this.StartingValue")` that is parsed every time, `CreateCubicBezierEasingFunction`, and 2 `HSTRING` allocations, then `StartAnimation`. That is **~150 new WinRT animation objects/s** plus a compositor commit per frame. | Music playing, compact, live visualizer style (the capture parks otherwise, which is good) | **(m) +1.6 % of one core** while music plays: default Bars style 2.42 % vs visualizer Off 0.82 % (1 469 vs 500 ms / 60 s). This includes WASAPI capture and FFT, but the per-frame animation churn is the part that can be cut. DWM's cost is extra. Classic (compositor loop, no capture) 0.75 %, the same as Off. | Create the easing function and the `HSTRING`s once per visualizer. Keep one keyframe animation per bar and only re-insert its end keyframe (`StartAnimation` snapshots it). Better still, write the 5 targets into one `CompositionPropertySet` and bind each bar once with an `ExpressionAnimation` or a `ScalarNaturalMotionAnimation` (FinalValue = property), so each frame costs 5 `InsertScalar` calls. Skip bars whose target moved < 0.01. |
| 5 | `crates/dyn-core/src/download.rs:98, 185-200`; `crates/dyn-win-system/src/downloads.rs:185-196` (macOS `crates/dyn-mac-system/src/downloads.rs:92-98, 295-309`) | `busy()` stays true while an **abandoned** partial file stays in Downloads: a paused or failed Chrome `.crdownload`, or a Firefox `.part`. The watcher then samples sizes at 2 Hz (`TICK_MS` 500) **forever**. `system.downloads` is on by default. | Idle, after any abandoned download, until the file is deleted | 2 wakes/s, each with `stat` + `exists` calls. Small per tick, unbounded in time. | Mark an `Active` entry stale once its size has not moved for N × `STALE_SECS`, emit nothing, and stop the tick until the next name change in the folder. |
| 6 | `app/src/controller.rs:1318-1326` (armed at `:169`) | **macOS:** `tick_progress` re-arms itself every **1 s forever**, and every 0.5 s with a full `refresh()` while expanded and playing. | Always (idle, hidden) | 86 k main-thread wakes a day. 2 Hz full refresh while expanded. | Arm it on entering Expanded + playing and stop otherwise (Windows does this: `app-win/src/controller.rs:1850`). The bar is CA-driven, so the tick only needs the two time labels. |
| 7 | `crates/dyn-mac-hud/src/tap.rs:20, 299` (started `app/src/controller.rs:135`) | **macOS:** the HUD worker re-probes brightness every **5 s** (DisplayServices + CoreBrightness keyboard backlight, XPC/IOKit), even with "Replace HUD" off. | Always | ~17 k cross-process reads a day | Re-probe on `CGDisplayRegisterReconfigurationCallback` or after a failed perform. Drop the timed `recv`. |
| 8 | `app-win/src/system/foreground.rs:225-251` (hook), `:57-58` (filter) | `EVENT_OBJECT_LOCATIONCHANGE` is hooked for the whole **foreground process**. Every caret blink or move, cursor move, scroll or child-window move in that app is delivered to our hook thread out-of-context. The `OBJID_WINDOW` filter runs only **after** the wake. | Always, scaled by user activity in the foreground app (an editor or browser being typed in or scrolled) | **Not observed in this run**: the `dyn-fullscreen-hook` thread used 0 ms CPU in every 60 s window, with no user typing during the measurement. Estimated tens to hundreds of wakes/s while someone types or scrolls in the foreground app. Not idle in the "nobody at the PC" sense, but the cost lands while the user is busy. | Use the shell's own signal. Register an AppBar (`SHAppBarMessage(ABM_NEW)` with a callback message, without `ABM_SETPOS`, so it reserves no space) and react to `ABN_FULLSCREENAPP`, which fires when a fullscreen window opens or closes on that monitor, F11 in place included. Keep `EVENT_SYSTEM_FOREGROUND` and drop the location hook. If the hook must stay, arm it only for ~2 s after a foreground change or a click. |
| 9 | `crates/dyn-rex/src/output.rs:100-112, 120-129`; `app-win/src/dev.rs:145-153, 807-853` | Rex running peek: each read starts a **new thread and 1–3 `rex.exe` processes** (Format, BlobRead, Pwd). It runs every 2 s while the running card shows and every 3–15 s while the pill shows, for any command running > 10 s. | While a long command runs in Rex (Dev features on) | Measured `rex` spawn ≈ 60 ms CPU, so estimated **3–9 % of a core** while the card shows, plus process creation and image mapping of a 52 MB exe | Talk to the Rex server over its pipe directly (one JSON request per read, no process), or keep one long-lived `rex api` process. Merge Format + BlobRead + Pwd into one call. Read on the stream's block-output event instead of a timer where Rex sends one. |
| 10 | `app-win/src/controller.rs:1740-1838` (`refresh`) → `app-win/src/island.rs:4089-4183` (`render_content`) | Every refresh clones `Display` twice (`display_snapshot()`, then `render_content`'s `.clone()`). It rebuilds `output_rows()` and the mixer `Vec`, formats both time labels, clones each label's `TextState` (`render.rs:727-731`) and rebuilds the UIA name string (`update_accessible_name`). The surfaces are **not** redrawn when unchanged (the `drawn` memo in `render.rs:727-733` and the digit early-out in `digits.rs:216-219` are good). | 1 Hz while expanded + playing; every lyric line (also while hidden); every 2 s load sample when CPU/RAM is shown; each activity | Estimated 50–200 µs and a few dozen small allocations per refresh. Low in absolute terms. | A labels-only path for the progress tick. Skip `render_content` while the island is suppressed (mark dirty, render on show). Keep `Display` behind an `Rc` with per-section dirty bits. |
| 11 | `app/src/island.rs:5290-5480`, `app/src/digits.rs:78-89`, `app/src/controller.rs:1087-1200` | **macOS:** `render_content` sets AppKit/CALayer properties **without comparing** them first: title, artist, times, tint, the `symbol("timer")` lookup, eq look, lyric colours. `DigitRoll::set` always calls `render()`, which re-measures each glyph by allocating an `NSString` and an `NSDictionary`. `refresh_island` also runs while hidden. | Every refresh (2 Hz while expanded + playing, every lyric line, 1 Hz timer, 2 s load) | Redundant AppKit invalidations and redraws | Compare before set (as Windows already does for labels). In `DigitRoll::set`, return early when text, colour and bounds are unchanged, and cache glyph widths per (char, font). Skip rendering while suppressed. |
| 12 | `app/src/controller.rs:1300-1316, 331-334`; `app/src/island.rs:4588` | **macOS:** CPU/RAM sampling (2 s) keeps running **while the island is hidden**, because `suppressed` is not passed as `hidden`. Every sample triggers a full `refresh()`, even when the label is unchanged. | `show_cpu_ram` on, non-notch, hidden | A full refresh every 2 s for nothing | Pass `suppressed` as `hidden`, and refresh only when the label string or the System rows changed. Windows passes `self.suppressed()` (`app-win/src/system.rs:896-901`). |
| 13 | `app/src/input.rs:384-412` | **macOS:** a global `LeftMouseDragged` monitor calls `NSPasteboard(name: .drag).changeCount` (pasteboard-server IPC) on **every drag event in every app**: window moves, text selection, 60–120 Hz. | Any drag anywhere | Estimated 60–120 IPCs/s during drags | Read `changeCount` once per drag (on the first dragged event), and stop checking for the rest of that drag once no file was found. |
| 14 | `crates/dyn-media/src/lib.rs:381-424` | **macOS:** the AppleScript fallback (only when the MediaRemote adapter fails) runs `pgrep` per player every 3 s and `osascript` per running player every 1 s. | Idle, in that fallback mode only | About 2 process spawns every 3 s. The worst idle cost **if** this path is ever hit. | NSWorkspace launch/terminate notifications plus the players' distributed notifications (`com.spotify.client.PlaybackStateChanged`, `com.apple.Music.playerInfo`). |
| 15 | `app-win/src/render.rs:1109-1116`; `app-win/src/island.rs:4016-4022`; `app-win/src/controller.rs:1582` | Artwork is **WIC-decoded 3–4 times per track change**: compact tile, expanded art, bubble art (each `ImageInner::paint` decodes the bytes again), plus the accent thumbnail. | Per track change | Estimated 5–40 ms CPU per track change, depending on cover size | Decode once per artwork generation into an `IWICBitmap` or a scaled cache, and share it. Paint the bubble art only when a bubble shows. |
| 16 | `crates/dyn-rex/src/lib.rs:157-170`; `app/src/dev.rs:150-193`; `app/src/settings/studio.rs:1779` | `find_rex()` runs `rex version` once per candidate on every supervise loop and every `refresh_hosts`. On macOS it also runs on **every app launch or quit** while Rex runs, and once as a blocking call on the main thread when Studio first opens. | Per event | ≈ 60–100 ms per spawn | Cache the found CLI (path + mtime). Filter app-launch notifications to Rex's bundle id. Move the Studio call off the main thread. |
| 17 | `crates/dyn-mac-system/src/worker.rs:395-401` | **macOS:** the hot-process sampler (10 s, with a full pid scan every 30 s) keeps running while the island is hidden or the display is asleep. Windows has no sampler yet (`app-win/src/controller.rs:498-499`). | `hot_process.enabled` (default **on**, `config.rs:867`) | A few ms per 30 s | Pause it while the display sleeps. Hidden is debatable, because the alert is the point. |
| 18 | `crates/dyn-win-system/src/spectrum.rs:24, 393-398` | While capturing, `default_render_id` (COM call + `String`) runs every 2 s to notice an output switch | Music playing, visualizer live | Small | Use the system worker's existing `IMMNotificationClient` (OnDefaultDeviceChanged) to wake the spectrum thread instead |
| 19 | `app-win/src/main.rs:410-416`; `app/src/app.rs:545-556`; `app-win/src/controller.rs:1691-1735` (`schedule_lyrics`) | The clock tick (once a minute, both apps) and the lyric-line one-shots run `set_display`/`refresh` **while the island is hidden** for fullscreen. | Hidden (fullscreen video with music) | Small | Skip while suppressed; render once on show |
| 20 | `app-win/src/compose.rs:617-640` | Pointer specular: `motion::natural_motion(c, s)` builds a new NaturalMotion animation plus an `HSTRING` per move (throttled to 30 Hz, `crates/dyn-style/src/look.rs:126`) | Pointer over the island | Small | Cache the spring animation per `Spring` and the `"x"` `HSTRING` |
| 21 | `app-win/src/update.rs:44-45, 102-145` (macOS `app/src/update.rs:73-87`) | The update tick wakes every 30 min even with `auto_check` off. During a check the UI thread polls the answer every 0.5 s (install: 0.2 s). | Always (tick) / per check | Negligible | Re-arm from settings only while `auto_check` is on. Hand the answer back with `ui::post_from_any` instead of polling. |
| 22 | `crates/dyn-weather/src/lib.rs:18-20, 223-266`; `app-win/src/backends.rs:78-81` | Weather fetch every 30 min (retry 5 min) with a fresh `ureq` agent and TLS handshake. Not paused while hidden or display-off (the quota feeder is). | `weather` on (off by default) | Negligible | Pause like quota (`set_active`). Share one `ureq::Agent` across lyrics, quota, update and weather (`dyn-lyrics/src/http.rs:60`, `dyn-quota/src/sources.rs:160`, `dyn-update/src/net.rs:68`, `dyn-weather/src/lib.rs:170`). |
| 23 | `crates/dyn-win-media/src/worker.rs` (doc at top) | 5 s safety-net GSMTC resync while the selected session plays | Playing | Small | Fine; could stretch to 15 s once events have proven reliable for that app |
| 24 | `crates/dyn-win-studio/src/win/toggle.rs:44, 123-148` | Studio toggles animate on a 15 ms CPU `SetTimer` with GDI repaint | Only during a toggle slide in Studio (~0.2 s) | Negligible | Acceptable (Studio is GDI); note only |
| 25 | `crates/dyn-win-notify/src/banners.rs:352`, `crates/dyn-win-system/src/osd.rs:205-221` | "Hide Windows' banner" and "Replace volume flyout" each keep a **guard copy of the exe** running (blocked in `WaitForSingleObject`) | Option on (both off by default) | One extra process each (a few MB of private memory, shared image) | Fine by design. Could share one guard process for both. |

### Checked and fine

- **IPC server** (`crates/dyn-ipc/src/server.rs:276-310`): it blocks in `ConnectNamedPipe`. The 500 ms sleep runs only after a pipe-create error.
- **Calendar** (`crates/dyn-win-system/src/calendar.rs:63-110`): 30 min re-read plus a `StoreChanged` push, only when enabled. Unpackaged, it parks in `recv`.
- **Quota** (`crates/dyn-quota/src/lib.rs:35-39`): 90 s local scan and 5 min account fetch, only when enabled, and paused while hidden or display-off.
- **System worker** (`crates/dyn-win-system/src/worker.rs:1-8, 438-500`): blocks in `MsgWaitForMultipleObjectsEx`. CPU/RAM is sampled every 2 s only while it is shown, and hidden is respected. The 60 s ConsentStore retry runs only if the key is missing.
- **Mixer**, **hotkey**, **Keep Awake**, **OSD burst** (100 ms scans for 0.8 s after a volume change only), **dragnear** (0.2 s recheck only while a button is held), **tray** and **meeting** one-shots, the **System/Dev page** 1 s tick (only while the page shows something with a clock), and the **timer page** (one coalescing-free one-shot per displayed second while running): all are event-driven.
- **Spectrum capture** is parked (no audio client) unless a live style shows and media plays (`app-win/src/controller.rs:906`).
- **Labels** are drawn only on change (`render.rs:727-733`, `digits.rs:216-219`). Regexes are compiled once (`OnceLock` in `dyn-core/src/peek.rs:160-166` and `meeting_link.rs:126-128`).
- **D2D on WARP** (`app-win/src/render.rs:5-10, 275`): the CPU rasterizes the small surfaces, and only on change. Keep it: no GPU device memory, and text redraws are rare.
- **Working-set trim** (`app-win/src/ui.rs:251-256`, 8 s after launch or a track change): the low working set it gives is real but cosmetic. Judge RAM by private bytes (below). The next use soft-faults pages back.

### Binary / dependencies

- `22nd-dynamic-win.exe`: **6.5 MB** (6 842 368 B), plus a 2.9 MB PDB not shipped. The release profile already uses `lto = true`, `codegen-units = 1`, `strip`, `panic = "abort"` and `opt-level = 3`. `opt-level = "s"` would likely cut 15–25 %; whether that is worth it is untested.
- `cargo tree -d` (Windows target, normal deps): only `syn` 2/3, which is build-time and adds nothing to the binary, and `webpki-roots` 0.26 (a shim over 1.0, no duplicate data). There are 128 unique normal crates. The TLS stack (`ureq` 2 + `rustls` 0.23 + `ring`) is shared by lyrics, quota, update and weather. `regex` 1.13 (in `dyn-core`, for peek and meeting links) is likely the next largest contributor. `cargo bloat` was not installed and was not run.

## 3. Suggested order of work

1. **Notifications (#1, #2):** back the poll off and pause it while hidden or display-off, and make the tab scan title-event driven. That takes the default idle from ~0.85 % to ~0.
2. **Rex (#3, #9, #16):** a pipe-existence check instead of spawning, a cached `find_rex`, and peek reads without a process.
3. **Visualizer (#4, #18):** no per-frame animation-object churn.
4. **Downloads stale partial (#5)**, both platforms.
5. **macOS always-on ticks (#6, #7, #12)**, then compare-before-set (#11).
6. **Fullscreen detection via `ABN_FULLSCREENAPP` (#8).**

With 1–3 done, default settings with music playing should sit near the `quiet` row (0.03 %), plus the spectrum capture itself.

## After lane P

Measured 2026-12-10 (evening) on the same PC with release builds of `db3c515` (before) and of lane P (after).
Each run used an empty temp `APPDATA` / `LOCALAPPDATA` and started only when no other `22nd-dynamic-win` was running.
After a 12 s warm-up, `TotalProcessorTime` was read over a 60 s window. Before and after ran back to back for each row.
**No media was playing** (there was no media session at all), and the live spectrum cannot be measured
without touching the owner's playback, so it was not measured: in the default rows the visualizer is at rest. Rex is installed
(`C:\Program Files\Rex Server\rex.exe`); its server was not running.

| Config | Before (CPU / 60 s) | After (CPU / 60 s) | Children (before → after) |
|---|---|---|---|
| default, compact (notifications on, Rex on, visualizer Bars at rest) | 828 ms (run 1: 938) | **94 ms** | `rex events` + `rex ls` (or `rex api call client.list`) → none |
| visualizer Off, rest default | 672 ms (run 1: 688) | **109 ms** | `rex api call client.list` → none |
| quiet (visualizer Off, Rex off, notifications off) | 62.5 ms | **31 ms** | none |
| quiet + notifications on | 625 ms (run 1: 391) | **47 ms** | none |
| quiet + Rex on, no server | 109 ms + 2 `rex.exe` | **31 ms**, no process | `rex events`, `rex ls` → none |
| visualizer live (music playing) | not measured (nothing playing) | — | — |

Private bytes were 15–16 MB both before and after. Threads: 21–27. While notifications are on and the island is shown,
the notify hint thread adds one.

What changed (audit numbering):

1. **Toasts.** The 1 Hz `GetNotificationsAsync` is gone. A change notification on
   `%LOCALAPPDATA%\Microsoft\Windows\Notifications` now triggers a read 0.3 s later, plus one follow-up.
   During a burst there is at most one read per 2 s. The fallback read backs off from 1 s to 30 s (10 s if
   the folder cannot be watched). Measured: a toast writes `wpndatabase.db-wal` within 0.3 s, and **every
   read writes it too** (~40 writes during the ~0.5 s read). Writes up to 2.5 s after our own read are
   therefore ignored. Live check: a test toast showed on the island within ~1.2 s. Worst-case latency:
   a toast that lands in that 2.5 s window waits for the fallback read (≤ 30 s).
   While the island is hidden or the display is off, nothing runs: no reads, no scans, no hint thread
   (`dyn_win_notify::set_active`, fed by `backends::set_shown`). When it comes back, only a toast younger
   than 2 min is announced.
2. **Tabs.** A browser window title change now triggers the UIA scan (`EVENT_OBJECT_NAMECHANGE`,
   `OBJID_WINDOW`, hooked per browser pid; the pids come from a foreground hook). The scan runs ≥ 0.5 s
   after the change and ≥ 5 s after the last scan. Otherwise it runs every 60 s (was 8 s). A background tab
   whose count changes without a window title change is seen within 60 s.
3. **Rex reconnect.** On Windows the local server is detected by listing `\\.\pipe\`, which spawns
   nothing and opens no client connection. The check backs off from 5 s to 60 s, and runs at once when a
   Rex window comes to the front. `find_rex()` is cached by path + mtime: `rex version` runs once per
   install, at start.
4. **Visualizer.** The live glides are built once: one keyframe animation per bar or dot property, each
   ending on an expression into one `CompositionPropertySet`. A frame calls `InsertScalar` and restarts
   only the targets that moved ≥ 0.004. A frame creates no Composition objects or `HSTRING`s. Not
   measured (no music).
5. **Downloads.** A partial file whose size has not changed for 30 s is no longer sampled. Windows then
   also watches size and write changes in the folder (macOS: every FSEvents rescan) and samples again
   on the next one.
8. **Fullscreen.** A hidden app bar with no position receives `ABN_FULLSCREENAPP`. Once that signal has
   arrived (island on the primary monitor), the `EVENT_OBJECT_LOCATIONCHANGE` hook is no longer installed.
   Until then, or on another monitor, the old hook stays, so nothing regresses where the shell signal
   never comes. Not tested with a real fullscreen transition (that needs the foreground).
9. **Rex output peek.** Each read is one `rex do -e <script>` process (format + blob_read + pwd)
   instead of 1–3 `rex api call`s. If that fails where the separate calls work (an older Rex), the
   separate calls are used for the rest of the run. Not tested live (no Rex server running here).

Left for other lanes or files:
- #10 and #15 (`app-win/src/island.rs`, `controller.rs`): render while suppressed; artwork decoded 3–4× per track.
- #18: the spectrum's 2 s device check.
- #19: clock and lyric refresh while hidden.
- #20: `compose.rs` pointer specular.
- #21: the `update.rs` tick.
- #22: weather is not paused while hidden (`dyn-weather` + `backends.rs`).
- The macOS items.

## After wave 3

Lane w3win, measured 2026-12-11 on the same PC: release builds of `2fd0782` (before) and of the lane (after), each
with an empty temp `APPDATA` / `LOCALAPPDATA` (`island.hover_open` off, Specular highlights on). Each phase started
only after no other `22nd-dynamic-win` had run for 1.5 s; the instance was ended by its own process id. After a
12 s warm-up, `TotalProcessorTime` over a 60 s window. Demo mode (no controller, no backends): these rows are the UI
thread and compositor cost alone. CPU time ticks in 15.6 ms steps, so a difference of one tick is noise.

| Phase | Before (CPU / 60 s) | After (CPU / 60 s) | Private |
|---|---|---|---|
| idle pill with the clock (`--demo-mode=idle`, one minute tick in the window) | 0 ms | 0 ms | 12.0 → 12.4 MB |
| compact with artwork (`--demo-mode=compact`) | 0 ms | 0 ms | 12.8 → 12.6 MB |
| expanded, lyrics demo (`--demo-mode=expanded --demo-lyrics`, a line every 3.2 s) | 46.9 ms (0.08 %) | 62.5 ms (0.10 %) | 13.0 → 13.0 MB |
| pointer over the island: `WM_MOUSEMOVE` posted to our own hit window every ~16 ms (≈ 2 100 moves) | 1 781 ms (2.97 %) | 1 719 ms (2.86 %) | 12.8 → 13.0 MB |

Reading the numbers:
- Idle and compact were already at 0 in demo mode; a minute tick and a once-per-track decode don't show in a
  60 s window. What changed there is per event: a clock tick no longer re-runs `render_content` (artwork, lyrics,
  extras, bubble, pair, activity), and a track change decodes its cover once instead of 3–4 times.
- Expanded with lyrics: 3 vs 4 ticks, within noise. The lyric step now redraws only the lyric parts, but the demo's
  steps were already cheap (labels redraw only on change).
- Pointer: posted moves cannot hold the hover. `TrackMouseEvent` posts `WM_MOUSELEAVE` at once because the real
  pointer is elsewhere, so every move runs enter + leave and the specular's fade in / out, not the glide. The cost
  is the input path (hover state, reveal, pair hit-test); the specular is a few percent of it. Per move the glide
  now writes one property and restarts one prebuilt animation (before: a new spring animation, a boxed value and
  three `HSTRING`s, plus a new keyframe animation per fade).
- Not measurable here: the spectrum's device change (#18, no music played on purpose), GSMTC (#23, needs a playing
  session), weather (#22, off by default) and the update tick (#21: no timer with `auto_check` off, instead of one
  every 30 min).

What changed (audit numbering):

15. **Artwork.** One WIC decode per cover, kept by the renderer (short side ≥ 256 px, at most four covers, dropped
    once nothing else holds the bytes); the tiles and the accent sample scale from it.
18. **Spectrum.** The default output's change is pushed by `IMMNotificationClient` while capturing; the 2 s
    `default_render_id` poll runs only if the callback can't be registered.
19. **Clock and lyrics.** `Island::set_clock` and `Island::set_lyric`: labels only; the full refresh only when a line
    comes or goes (or lyrics load, a seek, a new track). Hidden, both only keep the text.
20. **Pointer specular.** One prebuilt glide (`x` → `spot.tx`) restarted per move; fades, names and radius cached.
21. **Update tick.** Armed only while `updates.auto_check` is on. A check's answer and the install's progress / end
    are posted to the UI thread (no 0.5 s / 0.2 s polls).
22. **Weather.** Paused while hidden or display-off (`WeatherService::set_active`); one `ureq` agent.
23. **GSMTC.** Safety-net resync 5 s → 15 s once the session's events reported a change and three resyncs found
    nothing new; a resync that catches a missed change keeps that session on 5 s.
