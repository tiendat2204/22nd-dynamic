# Toward Rex and Apple: what is new, and what we still lack (2026-12-11)

Research only. No project code was changed. This follows three earlier notes and does not repeat them:
`2026-12-10-rex-ui.md` (Rex visual and Lua brief, cited as **Rex #n**), `2026-12-10-apple-island-motion.md`
(springs, geometry, glass and symbol-effect gaps, cited as **G#**), and `2026-12-10-other-islands.md` (rival
apps, cited as **L#, O#, H#, F#**). The baseline of what 22nd Dynamic already has comes from `to-do.md`,
`docs/HANDOFF.md` and a few greps. That baseline includes the Rex watcher (`rex events --json --all`, read-only
`rex api call`s), the Dev tab, ports, peek, first error, remote hosts, agent hooks and ask cards, the quota
ring, calendar, mixer, weather, keep awake and the updater.

## 0. Sources and tags

| Tag | Meaning |
|---|---|
| **[cl]** | Rex public changelog, `https://www.superlogical.com/rex/changelog`, read 2026-12-11. It covers releases from Mac 0.1.0-preview.4 (2026-09-09) to Windows 0.1.1-preview.53 (2026-12-09). |
| **[doc]** | Rex public docs (`llms-full.txt`; a local copy from 2026-12-10 is `scratchpad/rex-llms.txt`), or Apple developer documentation JSON fetched 2026-12-11. |
| **[news]** | Press coverage, with the URL and date given in the row. |
| **[rel]** | A rival app's GitHub release notes (GitHub API, 2026-12-11) or its public What's New page. |
| **[inf]** | Inferred or proposed. Not stated by the source. |

Rex was observed only through its public site, docs, changelog and press. Its binaries were not downloaded,
opened or decompiled. X/Twitter and the Rex films need a login or JavaScript and were not used.

**Cost column.** This is the CPU, GPU or RAM a feature adds while the app is idle or running.

- **0** means no cost while idle: the work is event-driven or runs in the render server.
- **ε** means a one-off cost per event.
- **⚠** marks a conflict with the "lightest CPU / GPU / RAM" rule.

Effort uses the earlier scale: S ≤ 2 days, M ≈ 1 week, L > 1 week.

---

## 1. Rex: what shipped since our last pass, and how the island can use it

### 1.1 Timeline (what matters to us)

| Date | Release | What changed |
|---|---|---|
| 2026-10-05 | Mac 0.1.0-preview.10 | Program Status Protocol (OSC 7501) introduced, with status badges on tabs. `rex do` Lua scripting. **[cl]** |
| 2026-10-12 | Mac preview.13 | Settings → Notifications: sounds, macOS notifications and Dock badges for programs that finish, fail or need attention. The Dock menu lists activity by session. **[cl]** |
| 2026-10-15 | Mac preview.15 | "Given the broad adoption of OSC7501, Rex no longer guesses program status from screen output". `rex.after` / `rex.every` in `rex do` scripts. **[cl]** |
| 2026-10-19 | Mac preview.16 | Tab and pane hover cards show messages, progress and sub-agent activity. "Sounds and notifications now follow the main program's status instead of each sub-agent's". **[cl]** |
| 2026-10-30 | Mac preview.24 | **Mute Tab** stops that tab's notifications, sounds and Dock badge count. Notification Center entries "clear when you look at their pane, when the program moves on". The Activity popup moves with ↑↓, ⌃N/⌃P and ⌃J/⌃K. **[cl]** |
| 2026-11-02 | Mac preview.25 | **Activity by priority**: Blocked, Failed, Done, Working, Idle. Closing a working, blocked or unread tab asks first. **[cl]** |
| 2026-11-05 | Mac preview.26 | No Done notification when you cancel an agent with Esc. Working dots light in turn even under Reduce Motion. **[cl]** |
| 2026-11-16 | Mac preview.31 / Server preview.20 | Every setting is scriptable: `rex do client.setting.interface.panes.density value=compact`. A working program's latest message shows in a capsule. Blocks gain the `ports` method and the `ports_changed` event, which we already use. **[cl]** |
| 2026-11-18 | Mac preview.32 | `rex do client.tab.mute window_id=<id> muted=true`. **[cl]** |
| 2026-11-24 | Mac preview.34 | **Mark as Unread** (`client.tab.unread`, ⌥⌘U): "gets the unread dot and counts in Activity and the Dock badge, but never plays a sound or sends a notification". "Sub-agents of a coding agent no longer play sounds or send notifications". New setting: Animate blocked tabs. **[cl]** |
| 2026-11-25 | Server preview.25 | **Program Resume Protocol (OSC 7577)** with built-in rules for claude, codex and opencode. New `program_resume_records` API method. **[cl] [doc]** |
| 2026-11-26 | Windows preview.41 | "The Done sound no longer plays when a Claude Code background task finishes while Claude Code is still working". **[cl]** |
| 2026-11-30 | Windows preview.44 | Activity rows show the program's status message and the pane that reported it. "A blocked tab you've already seen no longer goes back to showing as working". **[cl]** |
| 2026-12-02 | Mac 0.1.0-preview.39 | Remote hosts that are not reachable say **Waiting**, with an hourglass. Return opens the highlighted Activity row. **[cl]** |
| 2026-12-03 | Server 1.0.0, Mac 1.0.0-preview.3, iOS 1.0.0 | **Public, waitlist removed.** The Quick terminal is no longer experimental. Glass-first pane material, offered on macOS 27.2. `rex open`, `rex cp`, `rex forward`. `client.undo_close`. **[cl]**; [ai-tldr](https://ai-tldr.dev/releases/superlogical-rex-available-to-everyone/) |
| 2026-12-04 | Server 1.0.2-preview.1 | `rex send --submit`: paste and Enter as one input, made for coding agents. **[cl]** |
| 2026-12-07 → 09 | Windows 0.1.1-preview.51 → .53 | Key-sequence hints. Explorer "Open in Rex". **Tab shortcut keycaps shown while holding modifiers**. `rex://` links (scheme not documented yet). A **Max FPS** setting. A tray icon. **[cl]** |

Other context: Flavio Copes, *A deep dive into Rex*, 2026-11-30, updated 2026-12-03
([link](https://flaviocopes.com/rex/)). It reports that the Windows client is in alpha, with a public release
expected in early 2027. It also documents the self-describing API (`rex api list / describe / call`,
`/api/help`, `/llms.txt`) and WebSocket data streams at `/api/data`.

### 1.2 Integration surfaces we do not use yet [doc]

1. **Terminal events already in our stream, not parsed.** `dyn_core::rex` handles `process_changed`,
   `program_status_*`, `ports_changed`, `child_exited` and the session and block events. The same
   `rex events --json --all` line stream also carries:
   - `terminal.progress_report` (`state`, `progress`): ConEmu **OSC 9;4**, which installers, package managers
     and some agents emit. Rex maps it to the root status record only until a real OSC 7501 arrives.
   - `terminal.desktop_notification` (`title`, `body`): OSC 9 / OSC 777 notifications.
   - `terminal.bell`, `terminal.title_changed`, `terminal.clipboard_written`, and
     `terminal.program_resume_changed` (`records` without commands; the commands come only through
     `program_resume_records`).
   - `client_connection_changed` (`client_id`, `connection_state`).
2. **Client actions.** These run in a Rex app. They need the app open with **Settings → General → Client
   Info → Remote Control** on.
   - `client.tab.unread{block_id?, window_id?, unread?}` and `client.tab.mute{window_id?, muted?}`.
   - `client.quick_terminal.toggle`, `client.notice.dismiss`, `client.navigate.back` / `.forward`,
     `client.url.open`.
   - `client.setting.notifications.activity.*`.
   - `rex -C <device> do …` targets one client, such as the iPhone.
3. **Being a Rex client.** A connection sends a `hello` message with a `client` field (name, version, label).
   It can then:
   - receive `client_prompt_requested` (the `rex.ui.input` / `rex.ui.pick` prompts) and answer with
     `client.reply` (`{"text"}`, `{"ids"}` or `{"cancelled":true}`). "The server sends a prompt to every
     connected app that can show it … The first answer ends it on all of them";
   - publish its own `actions` (`client.keymap{actions}`) so that `client.perform` and `rex -C <label> do`
     can call it.

   The `hello` framing on the control socket is **not** in the public docs (only "the `client` field of its
   `hello` message"), so a spike with `rex api describe` on the owner's Mac comes first.
4. **Input.** `rex send --submit -b <block> 'text'`, and `rex send-key`.
5. **OSC 7501 feature query.** `OSC 7501 ; ? ST` answers `states=…:kinds=…`. Our `22nd-notify` could use it
   to decide whether to also emit OSC 7501 when it runs inside Rex.

### 1.3 Rex ideas for the island, ranked

| # | Idea | What the user gets | How | Plat | Effort | Cost |
|---|---|---|---|---|---|---|
| R1 | **Agent hook carries `$REX_BLOCK`.** Agent cards then click through to the exact Rex pane and **dedupe** against the Rex OSC 7501 card for the same block. | Today a Claude Code session in Rex can raise both an agent ask or done card (from hooks) and a Rex status card. Agent rows have no click ("the hooks never say which terminal", HANDOFF Dev tab). | The hook process inherits Claude Code's environment, and with it Rex's `REX_BLOCK` (Server 1.0.0 replaced `REX_SESSION` with `REX_BLOCK`). Add `--rex-block` to the agent hook payload, as `command-done` already has. Agent row click → `rex-focus:`. In the arbiter, one keyed slot per block: the agent card wins for `blocked kind=permission` (it has Allow / Deny), and the Rex card is suppressed. | both | S | 0 |
| R2 | **Notification hygiene from Rex's changelog.** | Fewer false or duplicate cards. | Copy these rules into `dyn_core::rex` / `agent`: (a) only the main program's record sounds or shows a card, not sub-agents (nested ids `a/b` → only the root, unless blocked); (b) a working → idle change caused by Esc or Ctrl+C is **not** Done; (c) a background task finishing while the agent still works is not Done; (d) "seen" state persists across relaunch (store `(block, record id, updated_at)` of seen Done / Error, bounded LRU); (e) a card retracts when its record moves on or the user views the pane (`session_view_changed`); (f) a blocked record already seen does not fall back to working. | both | S | 0 |
| R3 | **Parse the events we already receive.** OSC 9;4 progress, OSC 9/777 notifications, bell. | Progress rings and "done" for tools that never speak OSC 7501 (winget, systemd, CI wrappers, older agents). A terminal notification becomes an island banner instead of a macOS banner. | Extend `rex::parse_event`. Map `progress_report{state:1,progress}` to the Running row bar (only when no OSC 7501 record exists, per the spec). Map `desktop_notification` to a Dev banner, rate-limited to 1 every 3 s per block and attributed "Rex · <session>", as the protocol advises. Map `bell` to a Rex #10 attention bounce only when the block is not on screen. | both | S | 0 (same stream) |
| R4 | **"Later" and "Mute" on Rex cards.** | Rex's inbox model. "Later" dismisses the island card and marks the pane unread in Rex, so the dot and Dock badge stay but nothing re-alerts. "Mute" silences a noisy tab in both apps. | `rex do client.tab.unread block_id=<b> unread=true` and `rex do client.tab.mute window_id=<w> muted=true`, both with `--autostart=false`. Our island honours its own per-window mute set. If Remote Control is off, the error tells you to turn it on (Rex's error points to Settings → General): hide the buttons and show a one-line hint in Studio › Developer. | both | S | ε |
| R5 | **Dev tab "by priority"**, as Rex's default Activity. | The same mental model as Rex: Blocked → Failed → Done → Working → Idle, session name under the title, the latest message in a capsule, ↑↓ / ⌃N / ⌃P / ⌃J / ⌃K, and Return opens the row. | `dyn_style::dev_page::sections()` gets one ordering. Keyboard handling already exists in keyboard mode. "Include idle" is off. | both | S | 0 |
| R6 | **Stale and Waiting states.** | Remote host down → its rows dim with an hourglass "Waiting" (Rex 0.1.0-preview.39) rather than lying "working". An agent with no hook event for 10 min → "No updates". | `rex hosts --json` `reached`, plus the watcher's back-off state, already exist. Set a per-row `stale_since`, then 60 % opacity, an hourglass glyph and secondary text. Apple's equivalent is ActivityKit `staleDate` → `activityState == .stale` [doc]. | both | S | 0 |
| R7 | **Rex Quick Terminal coexistence + a button.** | Rex's Quick Terminal (stable since 2026-12-03) drops from the top edge over the island. | Detect the drop by the window. Rex is a closed app, so check `CGWindowList` once on the hotkey or activation event rather than polling. Or watch `rex events --all` client action events, which include "client connection and action events" (preview.9) [cl]. Tuck the island (top-edge auto-hide path) while the drop is visible. Add a Dev-tab button that runs `rex do client.quick_terminal.toggle`. | both | S | ε |
| R8 | **Rex prompts answered in the island.** Register as a Rex client app. | `rex.ui.input` / `rex.ui.pick` prompts from users' Lua actions and agents' scripts appear in the island: a filter pill and rows with `⌘1…` hints (Rex #8). The first answer wins everywhere, by Rex's own design. The island's actions also become callable: `rex -C "22nd Dynamic" do timer.start seconds=300`. | Keep one control-socket connection per watched server (we already keep one `rex events` child), with `hello{client:{name:"22nd Dynamic",label,version}}` and `client.keymap{actions:[…]}`. Handle `client_prompt_requested` → island prompt → `client.reply`, and `client_prompt_ended` → close. **Spike first:** the hello framing is undocumented, and prompts need API revision ≥ 17 [doc]. | macOS first, then Windows | M–L | 0 idle (one socket, blocking read) |
| R9 | **Reply to a waiting agent.** | `blocked kind=question` (not permission) → a "Reply…" field on the card → `rex send --submit -b <block> "<text>"`. | Only on a user's explicit Enter, never automatic, and only to a block that is blocked at that moment. Show the target ("→ claude · api") before sending. Never offer it for `kind=auth`. | both | M | ε |
| R10 | **Keycap hints while holding a modifier** (Rex Windows preview.53, Rex #9). | In keyboard mode, holding ⌘ (Mac) or Alt (Windows) for 0.5 s shows keycaps `1…5` on the tabs and `Space` / `←` / `→` on the transport. | Use the existing keyboard mode. Badges are small capsule layers, faded in on a 0.15 s ease. | both | S | ε |
| R11 | **Program Resume awareness.** | After a reboot the Dev tab shows "3 agent sessions can resume", which opens Rex. | `terminal.program_resume_changed` (records without commands) is enough for a count. Never read the commands (they can hold secrets [doc]). | both | S | 0 |
| R12 | **Coexist with `rex skill setup`.** | Rex installs its own Claude Code hook (Windows too since Server preview.26) and a Codex session-start hook. | Our Studio › Agents installer must **merge** into `hooks` arrays and never replace them. Uninstall removes only our entries. Add a test that keeps a foreign `rex` hook entry. | both | S | 0 |
| R13 | `rex://` deep links for focus (Rex Windows preview.53). | Faster focus than spawning the CLI. | Wait until the scheme is documented, then prefer `open rex://…` / `ShellExecute`. | both | S (later) | ε |

Rex lessons for our own look, from the same changelog:

- Rex still warns about **"the GPU usage of the Glass panes"** (Mac preview.38) and keeps glass panes off by
  default. That supports our rule: glass only on the island shell, never on inner cards.
- Rex for Windows added a **Max FPS** cap. Our motion is compositor-driven, so it needs no cap. But Windows'
  `IDCompositionDevice` already throttles, so there is nothing to add.

---

## 2. Apple 2025–2026: what changed, and what the island should adopt

### 2.1 What is new (verified)

| Item | Facts | Source |
|---|---|---|
| **iPhone Live Activities in the Mac menu bar** (macOS 26) | Activities from a nearby iPhone show collapsed in the menu bar. Click shows the expanded view, which opens the app via iPhone Mirroring. Opt-out: System Settings "Allow Live Activities from iPhone". "Live Activities that appear in the Menu bar use unchanged compact, minimal, and expanded presentations." | Apple newsroom 2025-06-09; [support 120684](https://support.apple.com/en-kz/120684); [9to5Mac 2025-06-16](https://9to5mac.com/2025/06/16/macos-26-live-activities-work-even-if-your-iphone-is-on-ios-18/); ActivityKit *Creating custom views for Live Activities* **[doc]** |
| **ActivityKit on the Mac** | The ActivityKit framework lists **macOS 27.3**: Mac apps can now start their own Live Activities in the menu bar. | `developer.apple.com/documentation/activitykit` platforms **[doc]**, fetched 2026-12-11 |
| **iPhone 18 Pro: two compact activities side by side** | "iPhone 18 Pro displays two simultaneous Live Activities in the Dynamic Island. Each visible activity uses the compact leading and trailing presentations with **reduced width**. On other devices, both activities appear in the minimal presentation." The press reports up to three tasks to toggle between. | ActivityKit *Displaying live data* **[doc]**; [MacRumors 2026-09-09](https://www.macrumors.com/2026/09/09/iphone-18-pro-features-smaller-dynamic-island/) |
| **iOS 27: Live Activities in landscape** | Compact and minimal activities stay visible when the phone rotates. | [MacRumors 250-item list 2026-06-10](https://macrumors.com/2026/06/10/apple-lists-250-changes-ios-27-and-more/); [Mac Observer](https://www.macobserver.com/?p=495565) |
| **Scheduled and stale Live Activities** (iOS 26) | `request(…, alertConfiguration:, startDate:)` schedules an activity, which must alert when it starts. `staleDate` → `.stale`. `relevanceScore` orders activities. An activity runs up to 8 h and is removed ≤ 4 h after it ends. | ActivityKit *Displaying live data* **[doc]** |
| **Liquid Glass slider** (macOS 27 Golden Gate, iOS 27) | System Settings › Appearance: one slider from most clear to most opaque, with 3 detents (clear / **medium default** / opaque). It is also offered during setup. It covers the Dock, widgets, Now Playing bars, sidebars and toolbars. Glass also "diffuses complex content more effectively". No public read API is mentioned. | [9to5Mac 2026-09-22](https://9to5mac.com/2026/09/22/macos-27-gives-you-more-control-over-liquid-glass/); [MacRumors 2026-06-09](https://macrumors.com/2026/06/09/macos-golden-gate-liquid-glass/) |
| **Glass depth** (iOS 27 / macOS 27) | "A darkened edge and brighter specular highlights add depth". macOS 27 uses HDR in the system UI. Window corners are tighter and consistent. Glass "adapts to Reduce Transparency and Increase Contrast". | [iDrop News 2026-06-11](https://www.idropnews.com/news/apple-fixes-liquid-glass-ios-27-macos-golden-gate/265049/); TidBITS 264-item list ([2026-06-11](https://tidbits.com/2026/06/11/all-264-items-on-apples-wwdc26-sweating-the-details-slide/)) |
| **New keyboard volume / brightness OSD** (macOS 27.2) | Appears **under the matching menu-bar icon**. A **segmented** bar, where each segment is one key press. One larger icon on the left, no end icons. | [MacRumors 2026-09-21](https://www.macrumors.com/2026/09/21/macos-27-2-slider-design/) |
| **Glass API** (macOS 26) | `NSGlassEffectView`: `style` (`.regular` / `.clear`), `tintColor`, `cornerRadius`, **`effectIsInteractive`**, `contentView`. `NSGlassEffectContainerView.spacing`. SwiftUI only: `glassEffectID`, `glassEffectUnion`, `GlassEffectTransition.matchedGeometry` / `.materialize`. | AppKit / SwiftUI docs JSON **[doc]** |
| **SF Symbols 7** (macOS 26) | `DrawOnSymbolEffect` / `DrawOffSymbolEffect` (`byLayer`, `wholeSymbol`, `individually`; Draw Off `reversed`). `NSImage.SymbolVariableValueMode.draw` (Variable Draw: drawn length shows the value). `NSImage.SymbolColorRenderingMode.gradient` (automatic gradient from one colour). Magic Replace keeps shared enclosures and runs draw off / on. | WWDC25 337 ([link](https://developer.apple.com/videos/play/wwdc2025/337/)); docs JSON **[doc]** |
| **Controls and Focus** | `ControlWidget` (Control Center, menu bar) is on **macOS 26**. `SetFocusFilterIntent` (react to Focus changes, without Full Disk Access) is on macOS 13+. Both need an App Intents / WidgetKit Swift target. | docs JSON **[doc]** |
| **Windows "Agents on taskbar"** | Live progress on hover, an attention badge for approvals, and a toast when done. Release Preview build 26200.8313, 2026-04-17. Third-party apps can use `Windows.UI.Shell.Tasks` (`AppTaskInfo`, `AppTaskContent`, `AppTaskState` marked experimental). It needs a **packaged** app with the `com.microsoft.apptaskprovider` AppExtension. | [Pureinfotech](https://pureinfotech.com/windows-11-ai-agent-support-taskbar-search/); [Microsoft Learn](https://learn.microsoft.com/windows/apps/api-reference/compliance/windows-ui-shell-tasks) |

Not confirmed, so not used: a notch-based Siri on macOS 27. Siri lives in Spotlight on the Mac
([MacStories](https://www.macstories.net/news/macos-27-golden-gate-the-macstories-overview/)).

### 2.2 What to adopt, with values and implementation notes

| # | Adopt | Concrete behaviour and values | macOS | Windows | Effort | Cost |
|---|---|---|---|---|---|---|
| A1 | **Check the HUD replacement against macOS 27.2's new OSD** | Its position (under the menu-bar icon) and design changed. Confirm our suppression still hides it and that we don't show two HUDs. Then offer **"Segmented"** as a volume / brightness bar style: 16 segments (one per key step), 2 pt gaps, filled = primary white, empty = white 18 %, one 18 pt glyph on the leading side; ⌥⇧ quarter steps fill a segment by quarters. Fill changes are instant per press, with no tween, as Apple does [inf]. | `dyn-mac-hud` check on 27.2 first. The bar is one `CAShapeLayer` path rebuilt per value change. | D2D bar per value change, or 16 sprite visuals with opacity | S | ε |
| A2 | **Follow the system Liquid Glass slider; add our own "Glass opacity" slider elsewhere** | macOS 27: when `NSGlassEffectView` is used, don't stack our own dim or tint on top. The view should follow the user's system slider; verify on 27.x. macOS < 26 and Windows: a Studio slider with 3 detents, Clear 0.25 / Medium 0.55 / Opaque 0.85 tint α over the backdrop. Medium is the default, as Apple's. Under Reduce Transparency → opaque. | Setting only; drop extra dim layers on 26+ | `HostBackdropBrush` tint α is one brush property | S | 0 |
| A3 | **Two compact activities side by side ("dual compact")**, as on iPhone 18 Pro | When two glanceable activities run (for example media + timer, or agent working + download), show both in reduced-width compact form instead of a detached bubble. On notch Macs: leading wing = activity A (glyph + short value), trailing wing = activity B. On the floating pill: two halves with a 1 px divider at 20 % white. Width per half = (250 − 8) / 2, each with `concentric` insets (G9). Tapping a half opens that page. The third and later activities cycle every 4 s ("tick between", WWDC23 10194). Keep the detached bubble for older-iPhone-like "minimal" when one activity is not glanceable. | Layout only (`dyn-style::layout`) | Same | M | 0 |
| A4 | **SF Symbols 7 effects** (extends G5) | **Draw On** for HUD and alert arrival glyphs (`byLayer`, ≈ 0.4 s system timing). **Draw Off `reversed`** on dismiss. **Variable Draw** for the download ring and timer ring glyphs (`variableValueMode = .draw`, value 0–1). **Gradient** rendering for coloured status glyphs (Done green, Error red). Magic Replace for mute ⇄ unmute. | `NSImageView.addSymbolEffect(DrawOn…)`, `NSImageSymbolConfiguration(variableValueMode:)`, `(colorRenderingMode:)`. macOS 26+; older systems keep today's effects. | Emulate Draw On with `CompositionGeometry.TrimEnd` 0 → 1 on a `CompositionSpriteShape`: glyph outline → `ID2D1Geometry` → `CompositionPath` via `IGeometrySource2DInterop`, once per glyph, cached. Variable Draw = `TrimEnd = value`. Gradient = `CompositionLinearGradientBrush` (±12 % lightness). | S mac / S–M win | 0 (render server / DWM) |
| A5 | **Stale state** (`staleDate`) | Any activity whose source stopped updating (R6): 60 % content opacity, glyph → `hourglass`, subtitle "Waiting" or "No updates". It never auto-dismisses while stale. | Shared `dyn-core` timestamp + `dyn-style` look | Same | S | 0 |
| A6 | **Scheduled activities** | `22nd-notify schedule --at 15:00 --title … [--alert]`: a card that appears at a time, which must alert (Apple requires an alert for scheduled starts). Calendar already does this for meetings; this opens it to scripts. | One timer per scheduled item, no polling | Same | S | 0 |
| A7 | **Compact over fullscreen** (iOS 27 landscape lesson) | In fullscreen apps, instead of hiding everything, keep a **minimal** 34 pt circle for blocked agents, timer done and an incoming call. Media and indicators stay hidden. Per-app override (O7). | `fullscreen` path + `Kind` whitelist | Same | S–M | 0 |
| A8 | **Interactive glass** (`effectIsInteractive`) | On macOS 26+, let the system draw the glass press response on the island glass. Then our G6 platter / glow applies only to buttons, not the shell. | One property. A/B it against G7 (bulge): keep one, not both. | n/a (keep G6 radial brush) | S | 0 |
| A9 | **Avoid menu-bar Live Activities** | macOS 26 puts iPhone activities in the menu bar, and macOS 27.3 adds Mac apps' activities there too. Extend O5 (menu-bar collision avoidance): read the frontmost app's menus (`kAXMenuBarAttribute`) **and** the status-item extras (`AXExtrasMenuBar` of the SystemUIServer / ControlCenter processes [inf]). Wings fold when they would cover either. | AX query per frontmost-app change only | n/a | M | ε |
| A10 | **Control Center control + Focus filter** (macOS) | A "22nd Dynamic" control: toggle island, Keep Awake, start a 25 min focus timer. A Focus filter: per Focus, mute peeks, cards and sounds. This is the official way to know the Focus, with no Full Disk Access (L6 needs FDA). | A small Swift target (WidgetKit + App Intents) in the bundle, talking to the app over `dyn-ipc`. Adds Xcode to the Mac build. | Windows: Focus / DND via WNF (L6) | L | 0 |
| A11 | **Publish our timer as a Mac Live Activity** | For users who hide the island on 27.3+. | Needs a widget extension; skip for now | n/a | L | 0 |
| A12 | **Windows App Tasks** | Mirror agent and Rex tasks into Windows' taskbar task UI. | n/a | Needs MSIX packaging and an experimental API. Watch, don't build. | L | 0 |
| A13 | **HDR specular rim** (macOS 27 HDR UI) | A brighter rim highlight in EDR. | `CALayer.wantsExtendedDynamicRangeContent` on a small rim layer | n/a | S | **⚠** switches the display into EDR and costs power; skip or keep it opt-in |

Already covered earlier and not repeated here: springs (G1), the axis stagger (G2), numeric roll (G4), the
press platter (G6), materialize (G13), the native glass merge (G11), the low-power motion budget (G15).

---

## 3. Rival notch and island apps, late 2025–2026: UX we still lack

| App (release, date) | What is new | Do we have it? |
|---|---|---|
| **Atoll 3.1.0** (2026-11-30) [rel] | **Onboarding**: "shows what Atoll does, explains each permission before asking, and lets you choose the standard or minimalistic layout". Settings "reads like System Settings". | No onboarding (to-do §4) |
| **Atoll 3.0.0** (2026-11-28) [rel] | Settings **export / import** ("API keys, sign-ins and private data are never included"). The source picker "explains what each source supports. Unsupported controls are dimmed instead of hidden". Animation speed 1–2×; under Reduce Motion "a short fade". "Keep a shortcut-opened notch open until you press the shortcut again". Widgets step aside for the macOS 27 Siri overlay. Idle work moved from polling to notifications. | Export / import: no. Source capability hints: no. The rest is covered or in G1. |
| **FluentFlyout 2.17.0** (2026-12-03) [rel] | **In-app Changelog window** that "opens automatically when settings is opened in a new version". A media-app badge on the album art. | No What's New |
| **boring.notch 2.8-rc.0 → rc.2** (2026-09-23 → 10-10) [rel] | **In-app bug report** (GitHub issue form pre-filled with app and OS version). In-app language selector. Update channels. Settings regrouped into sections (Notch, Appearance, Media, … Shortcuts, About). The notch can follow the active display. | Bug report: no. Language: yes (i18n). Channels: check the updater. |
| **crest 1.4.2 → 1.4.4** (2026-12-01 → 12-09) [rel] | **Settings → Resources**: "how much memory, processor and graphics card Crest takes now, and what costs the most". "Settings say which Windows setting keeps Glass and Transparency off". A **"Springy notch"** toggle (bounce off). First-run setup in its own window, asking about Windows banners. | No |
| **MewNotch 2.3.1 / 2.4.0** (2026-10-18 / 10-19) [rel] | External display styles Notch / Island / HUD-only, with offset and size sliders. "Reduced idle memory ~20%". | Partly (floating pill) |
| **NotchNook 1.6.x** (2026-09 → 11-27) [rel] | Battery activity on transitions only. A Liquid Glass "focus pill" on the timer wheels with haptics. A changelog with video. An **interactive demo** in Settings. | Battery: yes. The rest: no. |
| **DynamicNotch 1.6.4** (2026-11-03) [rel] | Horizontal and diagonal swipe dismiss with an elastic corner-radius stretch. **Gesture conflict resolution**: scrubbing a progress bar never triggers a dismiss. | Gestures: yes. Check the conflict rule. |

### UX items, ranked

| # | Item | Values / behaviour | Mac | Win | Effort | Cost |
|---|---|---|---|---|---|---|
| U1 | **What's New** after an update | It opens once, the first time the island expands or Studio opens on a new version, never over a fullscreen app. It is a Studio sheet that reuses the updater's release notes (`dyn-update` already fetches them), with 3–5 bullets, a "See all" link and a "Don't show again" toggle. The island shows a one-time compact card "Updated to x.y · What's new" (dwell 3.5 s, click opens the sheet). | S | S | S | 0 |
| U2 | **Onboarding: explain before asking** | Four steps in one Studio-styled window. (1) Hello: the island morphs idle → expanded once. (2) Permissions, each a row with **why** + Grant + Skip, state checked live (Accessibility, Bluetooth, Calendar, Notifications, audio capture for the mixer; Windows: notification access, location for weather or a typed city). (3) Layout: Standard / Minimal + Glass preset with live mini-islands (Rex #11); on macOS 27 the glass step says "follows System Settings › Appearance". (4) Developer, optional: Rex detected? Install agent hooks? Re-runnable from Studio › About. | M | M | M | 0 |
| U3 | **Studio search** (Rex pattern) | A search field at the top of the sidebar. Each row carries `title + keywords` (for example "transparency, blur, vibrancy"). Results list `Page › Group › Row`, and Return jumps to the row and flashes it once (the glint). This is the base for settings-as-actions (Rex #7) and the palette (Rex #8). | M | M | M | 0 |
| U4 | **Resources row** (crest) | Studio › About › "This app uses: CPU 0.1 %, RAM 38 MB, GPU —". Sampled once a second **only while that page is visible**: macOS `task_info` / `proc_pid_rusage`, Windows `GetProcessMemoryInfo` + `GetProcessTimes`, GPU via `D3DKMTQueryStatistics` or left out. It proves the "lightest" promise. | S | S | S | ε only while visible |
| U5 | **Settings export / import** (no secrets) | JSON of `config.json` minus tokens, calendar URLs and paths, with a version stamp; a file dialog. This is O3 from the earlier note, now confirmed by Atoll 3.0. | S | S | S | 0 |
| U6 | **Source capability hints** | In the output and source pickers, unsupported controls are **dimmed with a tooltip** ("Spotify for Windows doesn't report shuffle") rather than hidden (Atoll 3.0). | S | S | S | 0 |
| U7 | **In-app bug report** | About › "Report a problem…" opens the GitHub issue form with app version, OS version, build and enabled features pre-filled. Logs are never attached automatically. | S | S | S | 0 |
| U8 | **Hotkey-opened island stays open until the hotkey is pressed again** (option) | Atoll 3.0. It fits our keyboard mode: Esc still closes. | S | S | S | 0 |
| U9 | **Gesture conflict rule** | A swipe that starts on a scrubber, slider or timer wheel never dismisses or switches tabs (DynamicNotch 1.6.4). | S | S | S | 0 |
| U10 | **Glass blocked by a system setting** (crest) | When Reduce Transparency (macOS) or Transparency effects off (Windows) forces solid, Studio's Glass page says so, with a button that opens that system pane. | S | S | S | 0 |
| U11 | **Interactive demo / preview in Studio** | A "Preview" button per feature that plays a fake HUD, card, agent ask or Rex blocked card (we already have `--demo-*` flags; expose them). | S | S | S | 0 |

---

## 4. Everything ranked by user value ÷ effort

Value: H / M / L. Platform: **B** = both, **M** = macOS, **W** = Windows. ⚠ = conflicts with the "lightest" rule.

| Rank | Item | Value | Effort | Plat | Notes |
|---|---|---|---|---|---|
| 1 | **R1** Agent hook sends `$REX_BLOCK` → click to pane, plus dedupe against the Rex card | H | S | B | Removes double cards today |
| 2 | **A1** Check the HUD replacement on macOS 27.2's new OSD, plus a segmented bar style | H | S | M (style B) | Risk of double HUDs on 27.2 |
| 3 | **R2** Rex's notification hygiene rules (sub-agents, Esc, background task, seen-persist, retract on view) | H | S | B | Pure `dyn-core` |
| 4 | **R3** Parse `progress_report` / `desktop_notification` / `bell` from the existing stream | M–H | S | B | Zero cost |
| 5 | **U1** What's New after update | M–H | S | B | Updater already has the notes |
| 6 | **R4** "Later" (`client.tab.unread`) and "Mute" (`client.tab.mute`) on Rex cards | M–H | S | B | Needs Rex Remote Control |
| 7 | **A2** Follow the system glass slider (macOS 27); 3-detent opacity slider elsewhere | M–H | S | B | Zero cost |
| 8 | **R5** Dev tab by priority + message capsule + keyboard nav | M | S | B | |
| 9 | **A4** SF Symbols 7 Draw On/Off, Variable Draw rings, gradient glyphs | M | S / S–M | B | Windows uses `TrimEnd` |
| 10 | **R6 + A5** Stale / Waiting state for Rex hosts, agents and any activity | M | S | B | |
| 11 | **U2** Onboarding that explains each permission before asking | H | M | B | First run |
| 12 | **U4** Resources row (own CPU / RAM, sampled only while visible) | M | S | B | Proof of "lightest" |
| 13 | **R7** Rex Quick Terminal coexistence + toggle button | M | S | B | |
| 14 | **A3** Dual compact (two reduced-width compacts, iPhone 18 Pro) | M–H | M | B | Replaces many bubble cases |
| 15 | **R12** Merge-safe hook install beside `rex skill setup` | M | S | B | Prevents breakage |
| 16 | U5 Settings export / import | M | S | B | |
| 17 | U3 Studio search (+ action ids) | M | M | B | Base for Rex #7 / #8 |
| 18 | R8 Rex client: prompts in the island + `rex -C "22nd Dynamic" do …` | H (Rex users) | M–L | B | Spike the `hello` framing first |
| 19 | U6 / U9 / U10 / U8 small UX rules | M | S each | B | |
| 20 | R10 Keycap hints while holding a modifier | L–M | S | B | |
| 21 | A7 Minimal presentation over fullscreen | M | S–M | B | |
| 22 | A6 Scheduled cards via `22nd-notify schedule` | L–M | S | B | |
| 23 | U7 In-app bug report · U11 Studio previews | L–M | S | B | |
| 24 | A8 `effectIsInteractive` experiment | L–M | S | M | Pick it or G7, not both |
| 25 | R9 Reply to a waiting agent (`rex send --submit`) | M | M | B | Explicit Enter only |
| 26 | A9 Menu-bar collision incl. Live Activities | M | M | M | Extends O5 |
| 27 | R11 Program Resume count | L | S | B | |
| 28 | A10 Control Center control + Focus filter | M | L | M | Adds a Swift target |
| 29 | A11 / A12 Mac Live Activity · Windows App Tasks | L | L | M / W | Watch only |
| 30 | A13 HDR specular rim | L | S | M | **⚠** EDR power |

**⚠ conflicts with the lightest rule.**

- A13 (EDR) is a direct conflict.
- U4 is only acceptable as written, sampling while its page is visible.
- R7 must not poll the window list.
- R8 is fine only as one blocking socket per server, with no keep-alive timer below 30 s.
- Nothing else here adds per-frame or idle work.

## 5. Open questions for the owner

- **R4 / R8 need Rex's Remote Control on.** Is it acceptable to ask users to turn it on (Studio hint), or
  should these stay hidden until it is detected (a `client.list` entry whose action list includes
  `client.tab.unread`)?
- **A1.** Which macOS is the Mac on? Rex's notes mention 27.2. If it is 27.2+, the HUD check is the first hand
  check.
- **A3 vs the split bubble.** Should dual compact replace the bubble whenever both activities are glanceable
  (Apple's newest behaviour), or be an option?
- **A10.** Adding a Swift target (WidgetKit + App Intents) changes the Mac build. Worth it for Focus without
  Full Disk Access?

## Sources

- **Rex**:
  - changelog: https://www.superlogical.com/rex/changelog (read 2026-12-11; entries 2026-09-09 → 2026-12-09)
  - docs: https://www.superlogical.com/rex/docs (local `llms-full.txt` copy, 2026-12-10). Pages used: Lua Events
    (terminal events table); Server API Methods (`client.reply`, `client.perform`, `client.keymap`,
    `client.set_label`); Program Status Protocol (OSC 7501; OSC 9;4 mapping); Program Resume Protocol
    (OSC 7577); Actions reference (`client.tab.unread`, `client.tab.mute`, `client.quick_terminal.toggle`);
    CLI `rex send --submit`
  - releases index: https://releases.sh/superlogical
  - Flavio Copes, "A deep dive into Rex" (2026-11-30, updated 2026-12-03): https://flaviocopes.com/rex/
  - ai-tldr, "Rex available to everyone" (2026-12-03): https://ai-tldr.dev/releases/superlogical-rex-available-to-everyone/
- **Apple**:
  - ActivityKit: https://developer.apple.com/documentation/activitykit (macOS 27.3)
  - Displaying live data with Live Activities: https://developer.apple.com/documentation/activitykit/displaying-live-data-with-live-activities
  - Creating custom views for Live Activities: https://developer.apple.com/documentation/activitykit/creating-custom-views-for-live-activities
  - Glass views: https://developer.apple.com/documentation/appkit/nsglasseffectview ,
    https://developer.apple.com/documentation/appkit/nsglasseffectcontainerview ,
    https://developer.apple.com/documentation/swiftui/glass ,
    https://developer.apple.com/documentation/swiftui/glasseffecttransition
  - SF Symbols 7 API: https://developer.apple.com/documentation/symbols/drawonsymboleffect ,
    https://developer.apple.com/documentation/appkit/nsimage/symbolvariablevaluemode ,
    https://developer.apple.com/documentation/appkit/nsimage/symbolcolorrenderingmode
  - WWDC25 337 What's new in SF Symbols 7: https://developer.apple.com/videos/play/wwdc2025/337/
  - Controls and Focus: https://developer.apple.com/documentation/swiftui/controlwidget (macOS 26) ,
    https://developer.apple.com/documentation/appintents/setfocusfilterintent
  - Live Activities on Mac: https://support.apple.com/en-kz/120684 ,
    https://9to5mac.com/2025/06/16/macos-26-live-activities-work-even-if-your-iphone-is-on-ios-18/
  - macOS 27.2 OSD (2026-09-21): https://www.macrumors.com/2026/09/21/macos-27-2-slider-design/
  - Liquid Glass slider (2026-09-22): https://9to5mac.com/2026/09/22/macos-27-gives-you-more-control-over-liquid-glass/
  - Liquid Glass in Golden Gate (2026-06-09): https://macrumors.com/2026/06/09/macos-golden-gate-liquid-glass/
  - iOS 27 / macOS 27 glass fixes (2026-06-11): https://www.idropnews.com/news/apple-fixes-liquid-glass-ios-27-macos-golden-gate/265049/
  - TidBITS WWDC26 264 items (2026-06-11): https://tidbits.com/2026/06/11/all-264-items-on-apples-wwdc26-sweating-the-details-slide/
  - MacRumors 250 changes (2026-06-10): https://macrumors.com/2026/06/10/apple-lists-250-changes-ios-27-and-more/
  - iPhone 18 Pro island (2026-09-09): https://www.macrumors.com/2026/09/09/iphone-18-pro-features-smaller-dynamic-island/
  - macOS 27 overview: https://www.macstories.net/news/macos-27-golden-gate-the-macstories-overview/
- **Windows**:
  - Agents on taskbar: https://pureinfotech.com/windows-11-ai-agent-support-taskbar-search/
  - App Tasks API: https://learn.microsoft.com/windows/apps/api-reference/compliance/windows-ui-shell-tasks
- **Rivals** (GitHub release notes via API, 2026-12-11):
  - https://github.com/Ebullioscopic/Atoll/releases (v3.0.0 2026-11-28, v3.0.1 / v3.1.0 2026-11-30)
  - https://github.com/TheBoredTeam/boring.notch/releases (v2.8-rc.0…rc.2, 2026-09-23 → 10-10)
  - https://github.com/andrealo20/crest/releases (v1.4.2 2026-12-01, v1.4.3 2026-12-06, v1.4.4 2026-12-09)
  - https://github.com/unchihugo/FluentFlyout/releases (v2.17.0 2026-12-03)
  - https://github.com/monuk7735/mew-notch/releases (2.3.1 / 2.4.0, 2026-10-18 / 19)
  - https://github.com/jackson-storm/DynamicNotch/releases (1.6.4 2026-11-03, 1.6.5 2026-11-26)
  - NotchNook What's New: https://getnotchnook.com/whats-new (1.6.3 → 1.6.21, 2026-09 → 11-27)
  - Alcove changelog (https://tryalcove.com/changelog) did not render its entries and was not used.
