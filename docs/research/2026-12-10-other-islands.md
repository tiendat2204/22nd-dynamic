# Other dynamic islands and notch apps: what they do that we don't (2026-12-10)

Research only. No project code was changed.

## Scope and method

- **Baseline.** What 22nd Dynamic already has comes from `docs/HANDOFF.md` and
  `docs/superpowers/plans/2026-12-10-dynamicrust-gap.md`, checked with a few greps of `app/`, `app-win/` and `crates/`:
  - media: now playing; lyrics (synced, karaoke, translation, offset); Web Browsing Mode; visualizer; shuffle/repeat;
    output picker;
  - system: HUDs (volume, brightness, keyboard backlight, Caps/Num, USB on Windows); charging; Bluetooth/AirPods;
    camera/mic dots (Windows uses ConsentStore); System Monitor; Windows toasts;
  - pages: Shelf (macOS has AirDrop via `NSSharingService`); focus Timer;
  - island: Studio; drag/snap/presets; pin; split island; hover reveal; fullscreen auto-hide; top-edge auto-hide;
    ghost mode (`sharingType = none` / `WDA_EXCLUDEFROMCAPTURE`); scroll-to-volume (Windows); a11y.
  - The arbiter kinds are Volume, Brightness, KeyboardBacklight, Charging, Bluetooth and FocusDone
    (`dyn_core::activity::Kind`). That means no download, recording, focus-mode, network, call or track-change
    activity today.
- **Open-source repos** were shallow-cloned to
  `C:/Users/Admin/AppData/Local/Temp/claude/s/063297950846/scratchpad/ref/<name>` and read:
  - macOS: boring.notch, Atoll, NotchDrop, mew-notch, DynamicNotchKit, Notchmeister, DynamicNotch (jackson-storm),
    SuperIsland, Sapphire;
  - Windows: FluentFlyout, DynamicWin, Fuyu, crest, eIsland, Azr.
- **Commercial apps** were researched from public pages, reviews and changelogs only: NotchNook, Alcove, DynamicLake
  Pro, Droppy, TopNotch, NotchBox, Isle. No binaries were downloaded or run.
- Star counts are from the GitHub API on 2026-12-10.

**Licence rule for copying.** Our crate is `GPL-3.0-only`.

| Licence | Can we copy code? |
|---|---|
| GPL-3.0 (-only or -or-later), MIT, BSD-3-Clause, Apache-2.0 | Yes, with attribution. |
| AGPL-3.0 | Only via GPL-3.0 §13. The copied part keeps AGPL's network clause, so treat it as ideas-only. |
| CC-BY-SA-4.0 | GPL-3-compatible one way. |
| PolyForm-Noncommercial, no licence, closed | No. |

---

## 1. Per-app notes

### macOS

| App | Licence / copy? | Activity | Standout features and interaction details |
|---|---|---|---|
| **boring.notch** (TheBoredTeam) | GPL-3.0, **yes** | 11.6k★, pushed 2026-12-09 | See [boring.notch details](#boringnotch-details) below. |
| **Atoll** (Ebullioscopic; fork of boring.notch, formerly "DynamicIsland") | GPL-3.0, **yes** (NOTICE credits boring.notch; one Lottie file is under the Lottie licence; "Atoll" is a trademark) | 5.5k★, v3.0.1 2026-11-30, very active | See [Atoll details](#atoll-details) below. |
| **NotchDrop** (Lakr233) | MIT, **yes** | 2.1k★, 2026-05 | File tray plus AirDrop. A **"popping" pre-open state**: the pointer over the notch makes it bulge slightly, and a click opens it. A **trackpad haptic** (`NSHapticFeedbackManager.levelChange`, throttled 0.5 s) fires on pop. Click outside closes. Items auto-expire after a configurable time (default 1 day). Option-click × deletes (`NotchViewModel+Events.swift`). The sibling lib NotchNotification (MIT) shows notifications in the notch. |
| **MewNotch** (monuk7735) | GPL-3.0, **yes** | 566★, 2026-10 | HUD-focused. **Several HUD styles**: Minimal L/R, Progress, Compact floating, Now-Playing-text. **Input (mic) volume HUD.** **Audio-device-changed HUD** (`AudioDeviceHUDView`). Screen-lock HUD. Power HUD with optional time remaining. External-display mode: fake **Notch** / floating **Island** / on-demand **HUD**. Separate lock-screen size/visibility. Custom item order. **Bash-script view** (run a command, show its output). Mirror. Shelf that persists and syncs across displays. Per-display enable. |
| **DynamicNotch** (jackson-storm) | GPL-3.0, **yes** | 721★, 2026-12-08 | Best **gesture model**: vertical swipe to dismiss/restore and horizontal swipe; the shape **rubber-bands with the gesture** before committing (`Core/NotchEngine/Models/Swipe/SwipeFeedbackMetrics.swift`, `Features/Notch/Coordinators/GestureCoordinator.swift`). Activities: downloads, AirDrop, timer, screen recording, Focus, Personal Hotspot, VPN/Wi-Fi alerts, low/full battery, external drives, Face-ID-style unlock animation, ScreenshotHub. |
| **DynamicNotchKit** (MrKai77) | MIT, **yes** | 487★, 2026-11 | A library: `DynamicNotch { view }.expand()` and `DynamicNotchInfo(icon,title,description)`, with an automatic `.floating` style on Macs without a notch, hover behaviours and transition config. Useful as a reference for notch-less fallback and the "info toast" API shape. |
| **Notchmeister** (Iconfactory / chockenberry) | BSD-3-Clause, **yes** | 173★, 2026-06 | Pure **Core Animation cursor-proximity effects** around the notch: Glow (a radial `CAGradientLayer` that follows the cursor, with sinusoidal falloff, plus a lit `CAShapeLayer` notch outline), Cylon, Plasma, Portal, Radar, Eye, Festive, Dice. Directly portable to our CA layer tree. |
| **SuperIsland** (shobhit99) | **No licence**, so **no** | 690★, 2026-09 | JS extensions in a sandboxed JavaScriptCore. Notifications are honest about macOS limits (extensions, WhatsApp, public distributed notifications only). **Energy modes** (Normal / Smart / Low Power). Teleprompter, Weather, Calendar, Focus modules. |
| **Sapphire** (cshariq) | AGPL-3.0, ideas only | 439★, 2026-11 | Android Nearby Share receive. Per-app volume and EQ. **Eye Break 20-20-20 reminders**. Persistent weather in the closed notch. Lock-screen weather/music/calendar. Window snap zones. Caffeinate. |
| **NotchNook** (lo.cafe) | Closed, **no** | Pro 2.0.14 2026-12-02 | Hover makes the notch **expand slightly** (peek); a click or **two-finger swipe down** opens it. Tray persists across restarts, stacks files, can paste from the clipboard, and Option-drag moves items. Clipboard History and "Pocket". File converter. **Calendar with next meeting and Meet/Zoom/Teams/Webex join buttons**. Calendar activity auto-dismisses when the event ends. **Camera mirror**. To-dos. Shortcuts. Battery activity only on plug/unplug/full/low transitions. Per-activity fullscreen visibility. **Timer wheels with haptic ticks**. AI-agent approvals. A Windows version is announced. ([lo.cafe/notchnook](https://lo.cafe/notchnook), [what's new](https://getnotchnook.com/whats-new)) |
| **Alcove** (tryalcove.com) | Closed, **no** | v1.7.x, 2026 | "Fluid transitions, instant notifications, live activities, **swipe gestures**, customizable HUDs, **Lock Screen presence**". Strong on AirPods and battery. Atoll credits it as the inspiration for **Minimalistic Mode** and lock-screen widgets. ([sourceforge](https://sourceforge.net/app/alcove/mac/), [ifun.de](https://www.ifun.de/alcove-bringt-das-dynamic-island-auf-den-mac-246561/)) |
| **DynamicLake Pro** | Closed, **no** | Paid, $13.99 | **DynaGlance** (calendar plus weather glance). **Incoming call and meeting activity** for FaceTime, Zoom, Meet and Teams. Apple Music queue. DynaClip (pinned files with search). DynaDrop (drop, then share or convert). Notification filters. Onboarding that explains each permission. Runs from the lock screen. ([thesweetbits](https://thesweetbits.com/tools/dynamiclake-pro)) |
| **Droppy** (iordv; repo now blocked) | Paid on Gumroad (an MIT mirror existed), treat as **no** | Droppy 4 | **Jiggle the mouse while dragging to summon a floating "basket" drop zone anywhere**. Shelf. Clipboard history with **Vision OCR** of images. Redesigned volume/brightness/battery HUDs. "Droplets" extensions such as Pomodoro and meeting controls. ([Product Hunt](https://www.producthunt.com/products/droppy-4)) |
| **TopNotch** | Closed, **no** | Old (1.3.2) | Hides the notch by blacking the menu bar. Works with dynamic wallpapers, across displays and Spaces, and can add rounded screen corners. Only relevant as a "notch-merge" polish reference. |
| **NotchBox** (App Store id6737410946) | Closed, **no** | Active | Network speed chart, app launchpad, water/habit counters, countdown to a date. A reviewer asks for **click or long-press instead of hover-open**. |

#### boring.notch details

- **Gestures.** Two-finger **scroll down opens and scroll up closes**. Each has a sensitivity setting, and the notch
  scales `1 + progress*0.01` while you scroll (`extensions/PanGesture.swift`; `ContentView.swift` `handleDownGesture` /
  `handleUpGesture`).
- **Haptics** fire on hover and when the gesture commits (`.sensoryFeedback(.alignment)`).
- **Opening the shelf on drag.** A **global drag detector** opens the shelf when a file drag nears the notch. It uses
  global `leftMouseDragged` monitors plus `NSPasteboard(name: .drag).changeCount` (`observers/DragDetector.swift`).
- **Lock screen.** A **lock-screen window** built on SkyLight `SLS*` spaces (`BoringNotchSkyLightWindow.swift`, using
  the MIT `Lakr233/SkyLightWindow`).
- **Calendar and Reminders** come from EventKit.
- Mirror (webcam).
- **Download live activity.**
- **"Sneak peek"** of HUDs or track changes while closed, in a standard or inline style.
- HUD replacement, in inline or open-notch style.
- Customizable **music control slots**.
- Hide from screen recording.
- Show on all displays / auto-switch display.
- **Option-key action** (open settings).
- **Onboarding**: a hello animation, a music source picker and a permission page.
- A **What's New** sheet.

#### Atoll details

- **Lock screen**: player with lyrics column and volume slider, weather from Open-Meteo, reminders, timer widgets, and
  a lock/fingerprint animation.
- **Focus/DND activity.** `DoNotDisturbManager` watches `~/Library/DoNotDisturb/DB/Assertions.json` with a
  `DispatchSource` and also listens to the log stream; this needs Full Disk Access.
- **Screen-recording activity with a stop button.** It uses the private `CGSIsScreenWatcherPresent` and
  `CGSRegisterNotifyProc`.
- **Download activity.** It recognises the partial-file extensions `.crdownload`, `.download`, `.part`, `.opdownload`
  and `.fdmdownload`.
- **Network HUD** from `NWPathMonitor`.
- **Charging watts.**
- **Keep Awake** (`IOPMAssertionCreateWithName`).
- **Per-app volume mixer** (CoreAudio process taps).
- Clipboard: a card grid with search and keyboard navigation, plus "open at pointer".
- Colour picker.
- Clean-screen and clean-keyboard modes.
- Clock-app timer mirror.
- Two-finger **swipe between tabs**.
- **Arrow keys seek ±10 s**.
- "Open to" tab, a tab rail, and an **animation speed slider (1–2×)**.
- **Live activities slide aside or fold so they never cover the frontmost app's menus.** `managers/MenuBarLayout.swift`
  reads `kAXMenuBarAttribute` and the children's position and size.
- Minimalistic mode.
- Idle animations.
- **Settings export/import (JSON)**.
- Redesigned **onboarding**: it explains each permission before asking, each one can be skipped, and you pick a layout.
- Sounds: `lock.mp3`, `unlock.mp3`, `lowbattery.mp3`, `timer.mp3`.
- **Extensions over JSON-RPC** (AtollRPC, atoll-js).
- LLM-usage gauges, a terminal tab, and a screen assistant.

### Windows

| App | Licence / copy? | Activity | Standout features and interaction details |
|---|---|---|---|
| **crest** (andrealo20; fork of L4-Notchbar) | GPL-3.0, **yes**. Rust/Tauri backend: `src-tauri/src/*.rs` is directly reusable. | 280★, 1.4.x, 2026-12-09 | See [crest details](#crest-details) below. |
| **FluentFlyout** (unchihugo) | GPL-3.0-or-later, **yes** (C#, so we would port it) | 5.0k★, 2026-12-07 | The most polished media flyout on Windows. See [FluentFlyout details](#fluentflyout-details) below. |
| **Fuyu 浮屿** (TixXin) | AGPL-3.0, ideas only (Rust/Tauri) | 588★, 2026-12-09 | See [Fuyu details](#fuyu-details) below. |
| **eIsland** (JNTMTMTM) | GPL-3.0-or-later plus a §7(b) attribution term, **yes** if attributions are kept | 362★, 2026-12-07 | **Four states: Idle → Hover (peek) → Expanded → Max-expand, and the scroll wheel goes "deeper"**. Lyrics hover views. World clock. Countdown. Wallpaper market. Mini games. A standalone-window mode. |
| **DynamicWin** (FlorianButz) | CC-BY-SA-4.0, but **source removed** (releases only) | 670★, 2025-10 | **"Spring notches"**: small peeking side bubbles for actions that aren't the current view, close to our split bubble. **Scroll to swap views**. Tray items run on double-click and share through the **Windows Share dialog**. Google Calendar. Bluetooth battery. Shake-to-drop was **cut for performance**. |
| **Azr** (Ericismee) | PolyForm-Noncommercial-1.0.0, **no** | 310★, 2026-12-07 | Rust. Dock, Launchpad, menu bar, quick controls and widgets, with the island as one component. ~7 MB RAM. Ideas only. |
| **Isle / Isle Notch, Notchify, Islet** | Closed or tiny | — | Isle Notch has primary / all / specific monitor options. Notchify's lesson is idle CPU cut from 55 % to 5 %, so idle cost matters to reviewers. |
| AI-agent islands (fly-island 1.3k★ GPL-3.0, BrimDeck 1.3k★ Apache-2.0, CodeIsland 2.6k★ MIT, vibe-notch 2.5k★ Apache-2.0, notchi GPL-3.0) | Mostly **copyable** | All active in Dec 2026 | The fastest-growing island niche in 2026: **Claude Code / Codex session status, approvals in the island, quota rings**. They are fed by agent hooks posting to a local socket or HTTP endpoint. |

#### crest details

**Closed state**

- **3 looks**: edge notch, draggable capsule, or a **thin line showing song progress**.
- Any screen edge.
- The closed row **rotates parts that don't fit**.
- **Notices take the row for a few seconds**: timer done, to-do due, meeting soon, download or screenshot saved, quota,
  charger, Bluetooth, internet, Caps, volume and brightness.

**Privacy dots**

- Green while the mic or camera is in use.
- **Red while the screen is recorded.** ConsentStore `graphicsCaptureProgrammatic` and
  `graphicsCaptureWithoutBorder` cover Snipping Tool and Store apps only (`privacy.rs`).

**System integration**

- **Hides the native Windows volume/brightness OSD.** It makes `XamlExplorerHostIslandWindow` (Windows 11) or
  `NativeHWNDHost` (Windows 10) layered, transparent and click-through. A **guard process** restores it on a crash
  (`osd.rs`, adapted from Bloom, GPL-3.0).
- **Turns off Windows' own banners for apps it shows** with `ShowBanner=0` under
  `HKCU\…\Notifications\Settings\<AUMID>`, and marks the ones it changed (`banners.rs`).
- **Copy code** button for OTP notifications.
- **Downloads** via `ReadDirectoryChangesW` on the Downloads folder, plus a size poll once a second only while a
  partial file exists (`downloads.rs`).
- **Modern-Standby guard**: pollers pause while the screen is off, to avoid `DRIVER_POWER_STATE_FAILURE`
  (`standby.rs`).
- One message-only thread for power, network, Bluetooth, mic mute, DND, airplane mode and power mode
  (`sysevents.rs`).
- Per-app **mixer** (WASAPI sessions grouped by program, `mixer.rs`).
- **Window rules per app** for fullscreen: keep the style, switch to the line look, or hide (`screen_policy.rs`).

**Tools and capture**

- **Calendar from ICS / CalDAV** with a notice before each event and a join button.
- **Break reminders** based on real input time (`GetLastInputInfo`, `idle.rs`).
- **Send to phone by QR**.
- Clipboard with decode chips (JWT, Unix time, Base64, JSON, tracker-stripping links).
- **Presentation mode** and **Hide from screen sharing**.

**Input, look and extensibility**

- **Ctrl+Alt+Space** toggles the island; **arrow keys** move between tools.
- **15 themes plus a theme editor.**
- **`crest-notify` CLI**: scripts can post notices, ask button questions, or own a closed-row part.
- Discord voice-call controls.
- A pet that dances to the music.

#### FluentFlyout details

- **"Up Next" flyout when a song ends** (skipped in fullscreen).
- **Headset controls**: it shows the volume flyout when the volume changes *without* local input. That covers Bluetooth
  headset buttons and the phone: `ExternalVolumeMonitor` plus `GetLastInputInfo` with a 500 ms grace period
  (`MainWindow.HeadsetControls.cs`).
- **Taskbar media widget and taskbar visualizer.** They are reparented into `Shell_TrayWnd` with `SetParent`
  (`Windows/TaskbarWindow.xaml.cs`).
- Volume mixer.
- **Media session switcher**.
- **App filtering** (ignore some players).
- Lock-keys flyout.
- Customizable flyout position.
- Mica / acrylic per window.
- **Onboarding window**, **Changelog window**, and a seek bar.

#### Fuyu details

- Messages from QQ, WeChat, Telegram, Discord and WhatsApp, plus mail.
- **Meeting countdown with a join button**.
- Clipboard and file relay.
- Quick translate.
- AI-agent status and approvals.
- Screenshot, recording and **OCR**.
- **Offline voice input**.
- Timer and **sit/eye-break reminders**.
- **Taskbar lyrics** (a window hosted in the taskbar).
- Side dock.
- **Theme market**.
- E2E-encrypted sync.

---

## 2. Ideas we don't have (deduplicated)

Effort: **S** ≤ 1 day, **M** 2–5 days, **L** more than a week, **—** not possible or not applicable. "Copy" means a
licence-compatible open-source implementation exists to adapt (y) or the idea is only seen in closed or incompatible
code (n).

### Gestures and interaction

| # | Idea | Who has it | User value | Mac | Win | How they implement it | Copy |
|---|---|---|---|---|---|---|---|
| G1 | **Two-finger swipe down opens and up closes, with a rubber-band stretch before the commit** | boring.notch, DynamicNotch, NotchNook, Alcove | High: the most "Apple" feel; makes hover-open optional | M | M | macOS: `scrollWheel` with `phase`/`momentumPhase`; accumulate the signed delta, stretch the shape by `progress`, commit past a threshold, and end on a 300 ms quiet period (`PanGesture.swift`, `SwipeFeedbackMetrics.swift`). Windows: `WM_MOUSEWHEEL`/`WM_MOUSEHWHEEL` from a precision touchpad with the same accumulator. Keep scroll-to-volume on a mouse wheel, or behind a modifier. | y |
| G2 | **Horizontal swipe on the compact pill: next/previous track** (one swipe = one skip), and **swipe between tabs** when expanded | Alcove, DynamicNotch, Atoll #794 | High | S | S | The same accumulator on the X axis, with a debounce so one swipe is one action (Atoll fixed a "skips several" bug). The pill nudges in the swipe direction as feedback. | y |
| G3 | **Two-stage hover: "peek" (the pill bulges a few pt, plus a haptic), then open on click or dwell** | NotchDrop (`popping`), NotchNook, eIsland | Medium-high: fewer accidental opens (NotchBox reviewers ask for it) | S | S | A state between closed and expanded; the spring targets +6–8 pt width/height. NotchDrop: `status == .popping` while the pointer is in the inset notch rect, and a click opens. | y |
| G4 | **Trackpad haptics** on peek, on gesture commit, and on timer-wheel ticks | NotchDrop, boring.notch, NotchNook | Medium (polish) | S | — | `NSHapticFeedbackManager.defaultPerformer.perform(.levelChange / .alignment, performanceTime: .now)`, throttled to 0.5 s; a setting, on by default. Windows has no trackpad haptics API. | y |
| G5 | **Global hotkey to toggle the island, plus keyboard control while open**: arrows seek ±10 s or switch tabs, Space plays/pauses, Esc closes | crest (Ctrl+Alt+Space), Atoll (toggle shortcut, arrow seek #768) | Medium-high (accessibility too) | S | S | macOS: `RegisterEventHotKey` (Carbon). Windows: `RegisterHotKey`. The island becomes key or foreground while opened by the hotkey. | y |
| G6 | **Drag-approach auto-open**: when any file drag nears the island, it expands into a drop target. Droppy summons a basket anywhere on a mouse shake. | boring.notch `DragDetector`, Droppy, DynamicWin (cut) | Medium-high: makes the Shelf discoverable | S | M | macOS: global `leftMouseDragged` monitor plus `NSPasteboard(name:.drag).changeCount`, test the notch rect. Windows: no global drag pasteboard; use a low-level mouse hook only while the left button is down, then `OleGetClipboard` / `DoDragDrop` heuristics, or an invisible OLE drop-target band under the island. Shake-to-basket is costly (DynamicWin removed it). | y (Mac) |
| G7 | **Click outside to close; long-press for options** (Option-click delete on shelf items) | NotchDrop, NotchNook | Low-medium | S | S | Global mouse-down monitor when expanded. | y |

### Glance widgets and live activities

| # | Idea | Who has it | User value | Mac | Win | How they implement it | Copy |
|---|---|---|---|---|---|---|---|
| L1 | **Track-change peek / "Up Next"**: when the song changes while collapsed, briefly widen to show the new title, artist and art for about 3 s | boring.notch sneak peek, FluentFlyout Up Next, Atoll | High; trivial on our arbiter | S | S | `track_changed` already exists in `app*/controller.rs`; push a transient `Kind::TrackPeek` with a short `secs()`. Skip it in fullscreen and when expanded. | y |
| L2 | **Download progress activity** (spinner or ring, file name, "done", click to reveal) | boring.notch, Atoll, DynamicNotch, crest | High | S | S | Watch `~/Downloads` (macOS `DispatchSource`/kqueue or FSEvents; Windows `ReadDirectoryChangesW`) for `.crdownload/.download/.part/.opdownload/.fdmdownload`. Poll the size once a second only while one exists. No total is known, so show an indeterminate ring plus bytes. Shared classifier in `dyn-core`. | y |
| L3 | **Calendar glance: next meeting with a countdown activity and a Join button** (Meet/Zoom/Teams/Webex link parsed from the event) | NotchNook, boring.notch, Atoll, DynamicLake, crest, Fuyu, SuperIsland | High | M | M | macOS: EventKit `EKEventStore` (`objc2-event-kit`) with calendar permission. Windows: `Windows.ApplicationModel.Appointments` is unreliable unpackaged, so crest uses **ICS links / CalDAV** with the secret in Credential Manager. The join URL comes from a regex on location, notes or URL. | y (crest calendar.rs) |
| L4 | **Weather glance** (temperature and icon in the compact slot or a page; optional lock-screen widget) | Atoll, Sapphire, SuperIsland, DynamicLake, crest | Medium-high | S | S | **Open-Meteo** (no key): forecast and geocoding endpoints, refreshed every 30 min only while visible. Location: CoreLocation or `Windows.Devices.Geolocation`, **or a typed city** (Atoll #934, avoids the permission). Shared `dyn-weather` crate. | y |
| L5 | **Screen-recording activity**: red dot, elapsed time, stop button | Atoll, DynamicNotch, crest (Windows red dot) | Medium | M | S | Windows: we already read ConsentStore, so add the `graphicsCaptureProgrammatic` and `graphicsCaptureWithoutBorder` keys (Snipping Tool and Store apps only; OBS and Zoom are invisible). macOS: private `CGSIsScreenWatcherPresent` plus `CGSRegisterNotifyProc`; stop via the ⌘⌃⎋ shortcut. | y |
| L6 | **Focus / Do Not Disturb activity** ("Work Focus on" toast, an indicator while on) | Atoll, DynamicNotch, SuperIsland, crest (Windows DND) | Medium | M | S | macOS: watch `~/Library/DoNotDisturb/DB/Assertions.json` (needs **Full Disk Access**) plus `com.apple.focus*` distributed notifications. Windows: Focus Assist / DND state (crest `sysevents.rs`; WNF or `NOC_GLOBAL_SETTING_TOASTS_ENABLED`). | y |
| L7 | **Call / meeting activity**: mic in use by Zoom/Teams/FaceTime/Discord, plus duration and a **mic-mute toggle** | DynamicLake (calls), crest (Discord voice: mute, deafen, hang up) | Medium-high | M | M | Reuse our privacy-dot source and owning-app detection. Mute through the default capture endpoint: Windows `IAudioEndpointVolume::SetMute` on eCapture; macOS `kAudioDevicePropertyMute` on the input scope. | y |
| L8 | **Keep Awake (caffeinate)** toggle with a coffee indicator and remaining time | Atoll (⌘⇧K, 15 min–4 h), Sapphire, crest | Medium | S | S | macOS: `IOPMAssertionCreateWithName(PreventUserIdleSystemSleep / NoDisplaySleep)`. Windows: `PowerCreateRequest` + `PowerSetRequest` (or `SetThreadExecutionState`). | y |
| L9 | **More system events as HUD toasts**: low (20/10 %) and full battery; charging **watts**; **default output device changed** ("Playing on AirPods"); **mic mute**; **online/offline + Wi-Fi name**; VPN; hotspot | MewNotch (device HUD, mic HUD), Atoll (network, watts), DynamicNotch (low/full, VPN, hotspot), NotchNook (transition-only battery), crest | Medium; cheap since the listeners mostly exist | S | S | Default-device listeners already exist (`kAudioHardwarePropertyDefaultOutputDevice`, `IMMNotificationClient::OnDefaultDeviceChanged`), so push a toast. Network: `nw_path_monitor` (macOS; the SSID needs Location) and `INetworkListManager` events (Windows). Watts: `AppleSmartBattery` `AdapterDetails.Watts` (macOS), `IOCTL_BATTERY_QUERY_STATUS` `Rate` (Windows). | y |
| L10 | **Volume HUD for external changes** (headset buttons, phone, other apps) without a key press | FluentFlyout `ExternalVolumeMonitor` | Low-medium | S | S | On the endpoint volume callback, if `GetLastInputInfo` is older than 500 ms, it is external, so show the HUD. | y |
| L11 | **Screenshot just taken**: thumbnail activity, drag it out, click to open | DynamicNotch ScreenshotHub, crest notice | Medium | S | S | Watch the screenshot folder (macOS `com.apple.screencapture location`, default Desktop; Windows `%USERPROFILE%\Pictures\Screenshots`) and reuse the Shelf thumbnail code. | y |
| L12 | **Break reminders (20-20-20 eyes, hourly stand)** from real activity time | Sapphire, crest, Fuyu | Low-medium | S | S | Query idle time on a timer that only runs while the feature is on: `GetLastInputInfo` / `CGEventSourceSecondsSinceLastEventType`. Pause in fullscreen, presentations and DND. | y |
| L13 | **AI-agent status** (Claude Code / Codex sessions, "needs approval", quota rings) | NotchNook Pro, Atoll, Fuyu, crest, CodeIsland, vibe-notch, fly-island, BrimDeck | High for developers (the biggest 2026 trend) | M | M | Agent **hooks** (`settings.json` `hooks`) POST to a localhost socket; the island shows per-session state and approve/deny. Shared crate plus a tiny hook script. | y (CodeIsland MIT, vibe-notch Apache) |
| L14 | **Local notify API / CLI** (`22nd-dynamic notify --title … --progress 0.4 --icon …`) so scripts, builds and CI can raise activities | crest `crest-notify`, AtollRPC (JSON-RPC), SuperIsland / Fuyu plugins | Medium-high (developers) | M | M | Named pipe (Windows) or Unix socket (macOS), with a JSON schema for title, subtitle, progress, icon, buttons and TTL. The arbiter gets a `Kind::External`. | y |

### Shelf, clipboard, share

| # | Idea | Who has it | User value | Mac | Win | How they implement it | Copy |
|---|---|---|---|---|---|---|---|
| F1 | **Clipboard history** (text, images, files; search; keyboard nav; drag out; optional OCR or decode chips) | NotchNook, Atoll, Droppy (Vision OCR), crest, Fuyu, NotchBox | High | M | M | Windows: `AddClipboardFormatListener` (`WM_CLIPBOARDUPDATE`, event-driven, so idle stays 0). macOS: `NSPasteboard.changeCount` polling at 0.5–1 s, the only public way (it breaks our "no idle timers" rule, so make it opt-in). Skip `org.nspasteboard.ConcealedType` and transient types (passwords). Memory-only by default (Atoll #727). | y |
| F2 | **Share from the Shelf on Windows** (Nearby Share / Share sheet), matching AirDrop on macOS | DynamicWin (Windows Share dialog), crest (QR send-to-phone), Atoll (LocalSend) | Medium-high (Windows parity) | — | S | `IDataTransferManagerInterop::ShowShareUIForWindow` with `StorageFile`s; this works unpackaged on Windows 11. | y |
| F3 | **Shelf polish**: Quick Look on Space; per-item × on hover; marquee select; persist across restarts; auto-expire after N days; Option-drag = move; Convert To (image, video, PDF) | boring.notch QuickLookService, Atoll, NotchDrop, NotchNook | Medium | S–M | S–M | macOS: `QLPreviewPanel.shared()`. Windows: no Quick Look, so open with the default app; the shell preview handler is L. | y |

### HUD styles, themes, look

| # | Idea | Who has it | User value | Mac | Win | How they implement it | Copy |
|---|---|---|---|---|---|---|---|
| H1 | **Hide the native Windows volume/brightness flyout** while our HUD replaces it | crest `osd.rs` (from Bloom) | **High on Windows**: today Windows users see two HUDs and the Studio hides "Replace system HUD" | — | M | After a volume or brightness change, burst-scan for a visible small `XamlExplorerHostIslandWindow` (Windows 11) or `NativeHWNDHost` (Windows 10) owned by Explorer. Set `WS_EX_LAYERED \| WS_EX_TRANSPARENT` with alpha 0 and store the original style in a window property. Restore on exit or startup and from a `--osd-guard <pid>` watchdog process. | y |
| H2 | **Suppress duplicate Windows notification banners** for apps we show, plus a **Copy code** button on OTP toasts | crest `banners.rs` | High on Windows: we already mirror toasts, so users see each one twice | — | S | Set `ShowBanner=0` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\<AUMID>` only for keys that exist, mark them (`…HidBanner`) and restore exactly those. Detect an OTP with a regex for 4–8 digits near "code". | y |
| H3 | **HUD style choice**: compact wing (current), progress bar under the notch, vertical side HUD, circular | MewNotch (Minimal / Progress / Compact floating), Atoll (`VerticalHUDView`, `CircularHUDView`), Droppy, crest (iPhone/Mac-drawn battery and Wi-Fi) | Medium | M | M | A layout enum in `dyn-style`; each style is a different layer tree for the same `Kind`. | y |
| H4 | **Minimalistic mode** (artwork and visualizer only, no tabs; smaller expanded card) | Atoll (inspired by Alcove), crest "line" look (thin progress line) | Medium | M | M | An alternative `size_for` / page set; crest's "line" look is a 2–3 pt bar whose width is the song progress. | y |
| H5 | **Themes / presets + editor** (accent source, glass preset, fonts, day/night follow sun) | crest (15 themes, editor), Fuyu (theme market), boring.notch (custom accent) | Medium | M | M | Named bundles over our existing `glass` and `accent` settings, plus JSON import/export (see O3). | y |
| H6 | **Cursor-proximity glow / rim light** on the island edge (subtle "alive" cue while the pointer approaches) | Notchmeister GlowEffect (BSD-3) | Low-medium (delight) | S | S | macOS: radial `CAGradientLayer` masked to the outline, positioned at the cursor, opacity falling off with distance. Windows: `CompositionRadialGradientBrush` on the rim visual. Runs only while the pointer is in the band. | y |
| H7 | **Idle animation / pet** (a face or creature in the compact pill when nothing is playing; dances to music) | boring.notch "not human face", Atoll IdleAnimation, crest pet | Low (fun) | S | S | Lottie or sprite frames, animated only while visible. | y |
| H8 | **Animation speed slider (1–2×)** and "Open to" tab / remember last tab | Atoll #907, #905; crest "Opens on" | Low-medium | S | S | A multiplier on spring durations in `dyn-style`. | y |

### System, multi-display, lifecycle

| # | Idea | Who has it | User value | Mac | Win | How they implement it | Copy |
|---|---|---|---|---|---|---|---|
| O1 | **Onboarding**: welcome, what it does, **explains each permission before asking (skippable)**, pick a layout and media source | Atoll (redesigned), boring.notch (hello animation), DynamicLake, FluentFlyout, MewNotch | High (first impression; Accessibility and Bluetooth permissions) | M | M | A 3–4-step window reusing Studio widgets; check `AXIsProcessTrusted`, Bluetooth and Calendar state live. Windows: privacy toggles and "scroll inactive windows" tips. | y |
| O2 | **What's New after update** | boring.notch, FluentFlyout ChangelogWindow | Low-medium | S | S | Compare the stored version on launch; render a bundled markdown snippet. | y |
| O3 | **Settings export/import** (no secrets) | Atoll SettingsPorter | Low-medium | S | S | Our config is serde already; add a file dialog and a version check. | y |
| O4 | **Lock-screen presence**: player and clock widgets on the macOS lock screen; lock/unlock animation | Atoll, Alcove, boring.notch, MewNotch, Sapphire, DynamicLake | High on macOS | M | — | SkyLight private API: `SLSSpaceCreate` + `SLSSpaceSetAbsoluteLevel` + `SLSShowSpaces` + `SLSSpaceAddWindowsAndRemoveFromSpaces` (**Lakr233/SkyLightWindow, MIT**). Lock state from `com.apple.screenIsLocked` / `…Unlocked` distributed notifications. Windows' secure desktop can't be drawn on. **Unlock-only "welcome back" animation** is S on both (Windows: `WTSRegisterSessionNotification` → `WTS_SESSION_UNLOCK`). | y |
| O5 | **Menu-bar collision avoidance**: compact wings slide to one side or fold when they would cover the frontmost app's menus | Atoll `MenuBarLayout.swift` | Medium on notch Macs with long menus | M | — | AX: `kAXMenuBarAttribute` of the frontmost app → children's `kAXPosition`/`kAXSize`; compute the free span beside the notch; choose a placement of both, leading, trailing or folded. | y |
| O6 | **Multi-display: show on all displays / follow the display with the pointer or active window**; remember displays by hardware ID | boring.notch, Atoll #696, MewNotch, Isle, crest | Medium | M | M | One island window per screen, or reposition on the pointer's screen; macOS `CGDisplaySerialNumber` / `NSScreen` UUID; Windows EDID / `DISPLAYCONFIG_TARGET_DEVICE_NAME`. | y |
| O7 | **Per-app fullscreen rules** (keep / line look / hide; per-activity visibility in fullscreen) | crest `screen_policy.rs`, NotchNook, Atoll | Medium | S | S | Pure rules in `dyn-core` keyed by bundle id or exe; we already detect fullscreen. | y |
| O8 | **Standby-safe polling** (pause System Monitor and brightness/DDC polling while the screen is off or Modern Standby) | crest `standby.rs` | Medium (robustness: avoids 0x9F bugchecks with DDC/CI) | S | S | Windows: `RegisterPowerSettingNotification(GUID_CONSOLE_DISPLAY_STATE)`. macOS: `NSWorkspace.screensDidSleepNotification`. | y |
| O9 | **Energy mode** (Normal / Smart / Low Power) | SuperIsland | Low | S | S | Global multiplier on refresh, visualizer FPS and lyric FPS. | n (no licence) |
| O10 | **Sounds**: optional subtle sounds for lock/unlock, low battery, timer, notices; user-chosen sound file | Atoll (bundled mp3s), crest (custom notice sound), NotchNook | Low-medium | S | S | `NSSound` / `PlaySound` (already used for the timer). A "Play sounds" toggle, off by default. | y |
| O11 | **Camera mirror** (quick look at yourself before a call) | NotchNook, boring.notch, MewNotch, crest, NotchBox | Medium | M | L | macOS: `AVCaptureSession` + `AVCaptureVideoPreviewLayer` in our CA tree (camera permission). Windows: `MediaCapture` → `MediaPlayer` / `CompositionSurface` interop is heavy. | y |
| O12 | **Per-app volume mixer** in the media page | Atoll, Sapphire, crest, FluentFlyout | Medium | L | S | Windows: `IAudioSessionManager2` → sessions grouped by process (crest `mixer.rs`). macOS needs **CoreAudio process taps** (14.2+, audio-capture permission). | y |
| O13 | **Taskbar media/lyrics widget** (for users who keep the island hidden) | FluentFlyout, Fuyu | Medium (Windows) | — | M | `SetParent` into `Shell_TrayWnd`, aligned against `TrayNotifyWnd`; per-monitor secondary taskbars. | y (FluentFlyout) |
| O14 | **Like / favourite current song** | Atoll (Apple Music, Spotify, YT Music, Cider without dev credentials) | Medium | M | L | Atoll uses AppleScript / app-local APIs. On Windows GSMTC has no "like". | y |

---

## 3. Top 15, ranked by value ÷ effort

| Rank | Idea | Why first | Effort (Mac / Win) | Copy from |
|---|---|---|---|---|
| 1 | **L1 Track-change peek ("Up Next")** | Visible every few minutes; the hook (`track_changed`) and the arbiter exist | S / S | boring.notch, FluentFlyout |
| 2 | **H2 Windows: stop double toast banners, plus Copy code** | We already mirror toasts, so today every notification shows twice | — / S | crest `banners.rs` |
| 3 | **L2 Download activity** | Everyone downloads; event-driven, no idle cost | S / S | Atoll, crest `downloads.rs` |
| 4 | **L9 More system toasts** (output device changed, mic mute, low/full battery, watts, online/offline) | Listeners mostly exist; each is one new `Kind` | S / S | MewNotch, Atoll, crest `sysevents.rs` |
| 5 | **G1 + G2 Swipe gestures with rubber-band** (open/close, skip track, switch tabs) | The signature "native" interaction most rivals now have | M / M | boring.notch `PanGesture`, DynamicNotch `GestureCoordinator` |
| 6 | **G3 + G4 Hover peek plus trackpad haptics** | Cuts accidental opens; cheap polish | S / S (haptics Mac only) | NotchDrop |
| 7 | **H1 Hide the native Windows volume/brightness OSD** | Makes our Windows HUDs real replacements | — / M | crest `osd.rs` (+ guard process) |
| 8 | **G5 Global hotkey and keyboard control** | Accessibility plus power users; tiny | S / S | crest, Atoll |
| 9 | **L8 Keep Awake** | One API call per OS; a frequent ask | S / S | Atoll `CaffeinateManager` |
| 10 | **L4 Weather glance** (Open-Meteo, typed-city fallback) | Shared crate, no key, no permission needed | S / S | Atoll `LockScreenWeatherManager` |
| 11 | **L3 Calendar next meeting + Join + countdown** | High daily value; the most-copied feature | M / M | boring.notch / Atoll (EventKit), crest `calendar.rs` (ICS/CalDAV) |
| 12 | **G6 + F2 Drag-approach auto-open shelf, plus Windows Share sheet** | Makes the Shelf discoverable; Windows parity with AirDrop | S / M | boring.notch `DragDetector`; `ShowShareUIForWindow` |
| 13 | **O1 Onboarding with permission explanations** (+ O2 What's New) | First run decides retention; we need Accessibility and Bluetooth | M / M | Atoll onboarding |
| 14 | **F1 Clipboard history** | High value; event-driven on Windows, opt-in poll on macOS | M / M | Atoll `ClipboardManager`, crest `clipboard.rs` |
| 15 | **L5 Screen-recording activity / red dot** | We already read ConsentStore on Windows; macOS via private CGS | M / S | crest `privacy.rs`, Atoll `ScreenRecordingManager` |

**Next tier**:

- L13 AI-agent status: high for developers; M/M; copy from CodeIsland (MIT).
- L14 notify CLI.
- O4 lock screen: macOS only, M; SkyLightWindow is MIT.
- L7 call activity with mic mute.
- L6 Focus/DND.
- O5 menu-bar collision.
- O6 multi-display follow-pointer.
- H3 / H4 HUD styles and minimal mode.
- O8 standby-safe polling. Cheap robustness; do it with any new poller.
- H6 Notchmeister glow.
- O12 Windows mixer.

---

## 4. Licence summary: which repos we can copy from

| Repo | SPDX | Copy into our GPL-3.0-only code? |
|---|---|---|
| TheBoredTeam/boring.notch | GPL-3.0 | **Yes**, with attribution |
| Ebullioscopic/Atoll | GPL-3.0 | **Yes**. Keep its NOTICE (it derives from boring.notch). Don't reuse the "Atoll" name or the Lottie fingerprint asset. |
| monuk7735/mew-notch | GPL-3.0 | **Yes** |
| jackson-storm/DynamicNotch | GPL-3.0 | **Yes** |
| andrealo20/crest | GPL-3.0 | **Yes**. Rust, closest to our Windows code. Some files are themselves adapted from Bloom (GPL-3.0); keep both credits. |
| unchihugo/FluentFlyout | GPL-3.0-or-later | **Yes** (C#, so port it) |
| JNTMTMTM/eIsland | GPL-3.0-or-later + §7(b) | **Yes**, but its author attributions must be kept |
| Lakr233/NotchDrop, Lakr233/SkyLightWindow, Lakr233/NotchNotification | MIT | **Yes** |
| mrkai77/DynamicNotchKit | MIT | **Yes** |
| wxtsky/CodeIsland | MIT | **Yes** |
| farouqaldori/vibe-notch | Apache-2.0 | **Yes** (Apache-2.0 → GPL-3 is OK; keep NOTICE) |
| chockenberry/Notchmeister | BSD-3-Clause | **Yes** |
| ungive/mediaremote-adapter | BSD-3-Clause | Already used |
| TixXin/Fuyu, cshariq/Sapphire | AGPL-3.0 | **Ideas only**. GPL-3 §13 allows combining, but copied parts stay AGPL. |
| FlorianButz/DynamicWin | CC-BY-SA-4.0 | Compatible, but there is no source in the repo |
| Ericismee/Azr | PolyForm-Noncommercial-1.0.0 | **No** |
| shobhit99/SuperIsland | none (all rights reserved) | **No** |
| NotchNook, Alcove, DynamicLake Pro, Droppy (now paid), TopNotch, NotchBox, Isle, Notchify | closed | **No**; behaviour reference only |

Every copied or adapted block should carry the same marker style as the DynamicRust work, for example
`// Adapted from <project> (<licence>), <file>, modified <date>`. Each source also needs a `THIRD_PARTY_NOTICES.md`
entry, which the owner adds.

## Sources

- **macOS repos**:
  - https://github.com/TheBoredTeam/boring.notch
  - https://github.com/Ebullioscopic/Atoll
  - https://github.com/Lakr233/NotchDrop
  - https://github.com/monuk7735/mew-notch
  - https://github.com/jackson-storm/DynamicNotch
  - https://github.com/MrKai77/DynamicNotchKit
  - https://github.com/chockenberry/Notchmeister
  - https://github.com/shobhit99/SuperIsland
  - https://github.com/cshariq/Sapphire
  - https://github.com/Lakr233/SkyLightWindow
- **Windows repos**:
  - https://github.com/andrealo20/crest
  - https://github.com/unchihugo/FluentFlyout
  - https://github.com/TixXin/Fuyu
  - https://github.com/JNTMTMTM/eIsland
  - https://github.com/FlorianButz/DynamicWin
  - https://github.com/Ericismee/Azr
- **AI-agent islands**:
  - https://github.com/wxtsky/CodeIsland
  - https://github.com/farouqaldori/vibe-notch
  - https://github.com/flyl1u/fly-island
- **NotchNook**:
  - https://lo.cafe/notchnook
  - https://getnotchnook.com/whats-new
  - https://www.digitaltrends.com/computing/macbook-notch-redeemed
- **Alcove**:
  - https://sourceforge.net/app/alcove/mac/
  - https://www.ifun.de/alcove-bringt-das-dynamic-island-auf-den-mac-246561/
- **DynamicLake Pro**: https://thesweetbits.com/tools/dynamiclake-pro
- **Droppy**:
  - https://www.producthunt.com/products/droppy-4
  - https://iordv.gumroad.com/l/Droppy
- **TopNotch**: https://9to5mac.com/2021/10/25/third-party-apps-to-hide-the-new-macbook-pros-notch-are-here/
- **NotchBox**: https://apps.apple.com/au/app/id6737410946
- **Isle**: https://toolradar.com/tools/isle-notch
- **Notchify**: https://www.windowscentral.com/software-apps/notchify-brings-macos-style-dynamic-island-flair-to-windows-11
