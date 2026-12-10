<p align="center">
  <img src="packaging/icon/AppIcon-1024.png" width="128" alt="22nd Dynamic app icon">
</p>

<h1 align="center">22nd Dynamic</h1>

<p align="center">
  A native Dynamic Island for macOS and Windows, built for people who code.<br>
  Written in Rust. Animated by the system compositor. Quiet when nothing is happening.
</p>

<p align="center">
  <a href="https://github.com/tiendat2204/22nd-dynamic/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/tiendat2204/22nd-dynamic?display_name=tag&sort=semver"></a>
  <a href="https://github.com/tiendat2204/22nd-dynamic/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/tiendat2204/22nd-dynamic/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="macOS 14+" src="https://img.shields.io/badge/macOS-14%2B-black?logo=apple">
  <img alt="Windows 11" src="https://img.shields.io/badge/Windows-11-0078D4">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-native-orange?logo=rust">
  <a href="LICENSE"><img alt="License: GPL-3.0" src="https://img.shields.io/badge/license-GPL--3.0-blue"></a>
</p>

<p align="center">
  <a href="https://github.com/tiendat2204/22nd-dynamic/releases/latest"><b>Download</b></a> ·
  <a href="https://tiendat.work/22nd-dynamic">Website</a> ·
  <a href="#build-from-source">Build from source</a>
</p>

<p align="center">
  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/now-playing-expanded-dark.webp"><img src="docs/screenshots/now-playing-expanded-light.webp" width="720" alt="Expanded island playing a demo track: artwork, title, progress, controls and synced lyrics"></picture>
</p>

## What it is

22nd Dynamic turns the top of your screen into a live, glanceable surface. It shows what is playing, what your
AI agents are doing, when your build finished and when your next meeting starts, then gets out of the way. It is
written in Rust and talks to each platform directly: `objc2` and Core Animation on macOS, `windows-rs` and
`Windows.UI.Composition` on Windows. Animations run on the render server or the compositor, not on a per-frame CPU
loop, so an idle island costs close to nothing. There is no Electron and no web view.

<table>
  <tr>
    <td align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/notch-compact-dark.webp"><img src="docs/screenshots/notch-compact-light.webp" width="380" alt="Black compact island merged with the notch, showing the current lyric"></picture><br><sub>Notch mode: black, merged with the notch</sub></td>
    <td align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/notch-expanded-dark.webp"><img src="docs/screenshots/notch-expanded-light.webp" width="380" alt="Expanded island growing out of the notch"></picture><br><sub>Notch mode, expanded</sub></td>
  </tr>
  <tr>
    <td align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/now-playing-compact-dark.webp"><img src="docs/screenshots/now-playing-compact-light.webp" width="380" alt="Compact pill under the menu bar on a display without a notch"></picture><br><sub>Floating pill on displays without a notch</sub></td>
    <td align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/split-island-dark.webp"><img src="docs/screenshots/split-island-light.webp" width="380" alt="Compact media pill with a charging bubble split off beside it"></picture><br><sub>Split island: a second activity as a bubble</sub></td>
  </tr>
  <tr>
    <td align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/agent-ask-dark.webp"><img src="docs/screenshots/agent-ask-light.webp" width="380" alt="Claude Code asking to run a two-line command, with Always Allow, Deny and Allow"></picture><br><sub>AI agent asks: Allow / Deny from the island</sub></td>
    <td align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/long-command-dark.webp"><img src="docs/screenshots/long-command-light.webp" width="380" alt="Card saying cargo build finished after 3 minutes 34 seconds"></picture><br><sub>Long command finished (Rex or any shell)</sub></td>
  </tr>
  <tr>
    <td align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/calendar-join-dark.webp"><img src="docs/screenshots/calendar-join-light.webp" width="380" alt="Meeting card for Design standup starting in 1 minute, with a Join button"></picture><br><sub>Next meeting with Join</sub></td>
    <td align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/mixer-apps-dark.webp"><img src="docs/screenshots/mixer-apps-light.webp" width="380" alt="Output picker on its Apps view with a volume slider per app"></picture><br><sub>Per-app volume mixer</sub></td>
  </tr>
  <tr>
    <td align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/widget-shelf-dark.webp"><img src="docs/screenshots/widget-shelf-light.webp" width="380" alt="Shelf tab holding four files, with AirDrop and Clear"></picture><br><sub>Shelf</sub></td>
    <td align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/widget-timer-dark.webp"><img src="docs/screenshots/widget-timer-light.webp" width="380" alt="Focus timer tab set to 25 minutes"></picture><br><sub>Focus timer</sub></td>
  </tr>
  <tr>
    <td align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/ai-usage-ring-dark.webp"><img src="docs/screenshots/ai-usage-ring-light.webp" width="380" alt="Idle island with the clock and an orange AI usage ring at 86 percent"></picture><br><sub>AI usage ring</sub></td>
  </tr>
</table>

## Highlights

| | macOS | Windows |
|---|:-:|:-:|
| **Now playing** for any app that reports to the system, with artwork, accent tint and controls | ✓ | ✓ |
| **Synced lyrics** (LRCLIB, then NetEase), including music videos in the browser | ✓ | ✓ |
| **Split island**: a second activity buds off as a bubble and merges back with a gooey neck | ✓ | ✓ |
| **HUDs** for volume, brightness and keyboard backlight (macOS); volume, brightness, Caps / Num Lock and USB (Windows) | ✓ | ✓ |
| **Shelf**: drop files on the island, drag them back out, share with AirDrop (macOS) or the Share sheet (Windows) | ✓ | ✓ |
| **Focus timer**, **downloads** progress, **Keep Awake**, **weather** (Open-Meteo, by city) | ✓ | ✓ |
| **System monitor**: battery and charging, CPU and memory, camera and microphone in use, AirPods and Bluetooth audio | ✓ | ✓ |
| **Next meeting** with a countdown and a **Join** button (Zoom, Meet, Teams, Webex and more) | ✓ | not yet ¹ |
| **Per-app volume mixer** in the output picker | ✓ (14.4+) | ✓ |
| **AI-agent status** for Claude Code and Codex, with **Allow / Deny** from the island | ✓ | ✓ ² |
| Agent status for Gemini CLI, Cursor and GitHub Copilot CLI | ✓ | ✓ ² |
| **AI usage ring** for Claude and Codex, with reset countdown | ✓ | ✓ (text) |
| **Rex** terminal integration: running commands, blocks waiting for you, done or failed | ✓ | — |
| **Long command finished** cards from your shell (zsh, bash, fish, PowerShell) | ✓ | ✓ |
| **Studio** settings window with live apply; English, Tiếng Việt, 中文 | ✓ | ✓ |
| **Accessibility**: Increase Contrast, Reduce Motion, Reduce Transparency and VoiceOver (macOS); High Contrast and Narrator (Windows) | ✓ | ✓ |

¹ Windows only gives calendar access to packaged apps. The zip build shows the switch greyed out.
² The Windows agent path has been type-checked but tested less than macOS.

<p align="center">
  <img src="docs/screenshots/studio-island.png" width="420" alt="Studio, Island page">
  <img src="docs/screenshots/studio-system.png" width="420" alt="Studio, System page">
</p>

## Why it exists

22nd Dynamic is designed and developed by [Trieu Tien Dat](https://tiendat.work). Two things shaped it:

- **Rex**, the terminal and workspace whose interface, motion and status vocabulary set the design bar. Rex is a
  design reference only; no Rex code is used.
- **Developers' workflows.** Agents asking for permission, builds that run for minutes, meetings that start while you
  are deep in a diff. The island surfaces those moments so you can stay in your editor.

It is written in Rust for performance. Springs are handed to Core Animation (macOS) and the DWM compositor (Windows);
text and artwork are redrawn only when they change; system observers are event-driven, not polled. Measured on the
development machines with release builds: idle CPU 0.0 % on macOS; on Windows 0.026 % of one core with a 13 MB
working set and a 0.4 MB executable.

## Install

Download the latest release from [GitHub Releases](https://github.com/tiendat2204/22nd-dynamic/releases/latest)
or [tiendat.work/22nd-dynamic](https://tiendat.work/22nd-dynamic).

### macOS

Requires macOS 14 Sonoma or later (Apple silicon or Intel). Liquid Glass needs macOS 26; older systems get a
vibrancy fallback. Per-app volume needs macOS 14.4 or later.

1. Open `22nd-Dynamic-0.2.0.dmg` (universal) and drag **22nd Dynamic** into **Applications**.
2. The build is not notarized, so macOS blocks the first launch. Either right-click the app in Finder, choose
   **Open** and confirm (on recent macOS: **System Settings › Privacy & Security › Open Anyway**), or run:
   ```sh
   xattr -dr com.apple.quarantine "/Applications/22nd Dynamic.app"
   ```

The app lives in the menu bar, not the Dock. Open Studio and quit from its menu bar item.

### Windows

Requires Windows 11 (build 22000 or later).

1. Unzip `22nd-Dynamic-windows-x64-0.2.0.zip` anywhere and run `22nd Dynamic.exe`. No installer, no administrator
   prompt.
2. The build is not code-signed, so SmartScreen may warn you. Click **More info › Run anyway**.

Settings live in `%APPDATA%\22nd Dynamic\config.json`; the log is in `%LOCALAPPDATA%\22nd Dynamic\logs\`.

### Updates

From 0.3.0 the app checks GitHub for a newer release at launch and once a day (Studio › About › **Check for
updates automatically**, on by default; **Check Now** any time). A new version shows a card on the island once:
**Later** or **Update**. Studio › About can also **Skip This Version**.

- **macOS:** Update downloads the DMG, checks its signature, swaps the app in place and reopens it. When the app's
  folder is not writable (for example `/Applications` owned by an administrator account), the verified DMG opens
  instead: drag the app to Applications.
- **Windows:** Update opens the release page (installing in place is not done yet).

Every download must carry a valid [minisign](https://jedisct1.github.io/minisign/) signature (`<file>.minisig`)
made with the release key; its public half is built into the app
([`crates/dyn-update/update-signing.pub`](crates/dyn-update/update-signing.pub)). An unsigned or tampered file is
refused and deleted; there is no fallback to checksums. The check sends only a plain request with the
`User-Agent` `22nd-Dynamic/<version>`; nothing from the release notes is ever run.

Version 0.2.0 has no updater: install 0.3.0 by hand once, later versions update themselves.

## Permissions

Now playing needs no permission. Every feature below is off until you turn it on, and asks only then.

| Permission | Used for |
|---|---|
| **Accessibility** (macOS) | Taking over the volume, brightness and keyboard-backlight keys for the HUD |
| **Automation** (macOS) | Controlling music apps and reading which browser tab plays, for lyrics of music videos |
| **Bluetooth** (macOS) | Showing AirPods and headphones when they connect |
| **Calendars** (macOS) | Next meeting and Join. Your calendar stays on your Mac; no account sign-in |
| **Audio capture** (macOS 14.4+) | Per-app volume. Audio is scaled and played back, never recorded or saved |
| **Keychain item** `Claude Code-credentials` | AI usage, only with "Use Claude sign-in" on. The token stays in memory and is never logged |
| **Network** | Lyrics (LRCLIB, NetEase), weather (Open-Meteo) and AI usage (Anthropic's usage endpoint). Nothing else |

Agent hooks and the notify bridge talk to the app over a local socket (macOS) or a per-user named pipe (Windows).
There is no network listener.

## For developers

### AI agents

**Studio › Agents** turns agent status on and installs the hooks. **Install Hooks…** shows a diff of each file it
will change (`~/.claude/settings.json`, Codex's config, and Gemini CLI, Cursor or Copilot CLI files when present)
and writes a timestamped backup next to each one before applying. **Uninstall Hooks…** removes only its own
entries.

When Claude Code or Codex asks for permission, the island shows the full command with **Allow**, **Deny** and, for
a single narrow rule, **Always Allow**. Buttons arm after 0.7 s so a stray click cannot answer. If you do nothing,
the request falls back to the terminal prompt after the timeout. Gemini CLI, Cursor and Copilot report status only.

Brand logos identify each tool and can be turned off in **Studio › Agents › Show brand logos**.

### Long-command cards

**Studio › System › Developer › Shell integration** copies a snippet for zsh, bash or fish (PowerShell on Windows;
sources in [`assets/shell/`](assets/shell)). Paste it into your shell's startup file. Commands that run longer than
**Ran longer than** show a card when they finish, unless the terminal is in front. The snippet calls `$DYN_NOTIFY_BIN`; the copied
version sets it to the `22nd-notify` bridge inside the app. On macOS, move the app to Applications first.

With Rex running (macOS), the island also follows Rex blocks directly: commands running, blocks waiting for you,
done or failed. Clicking a card focuses the block.

### Scripts

`22nd-notify` ships inside the app (`22nd Dynamic.app/Contents/MacOS/22nd-notify`, or beside the exe on Windows):

```sh
22nd-notify send --title "Deploy" --body "staging is live" --status done
```

It exits with status 1 when the island is not running.

## Build from source

You need Rust (stable, 1.88+). macOS needs the Xcode Command Line Tools (`xcode-select --install`). Windows needs
the MSVC toolchain and Visual Studio Build Tools with the **Desktop development with C++** workload.

```sh
git clone https://github.com/tiendat2204/22nd-dynamic.git
cd 22nd-dynamic
cargo test --workspace
```

**macOS**

```sh
cargo run -p twentysecond-dynamic             # run from the tree (some permissions are unavailable outside a bundle)
ARCH=native packaging/bundle.sh               # .app for this Mac → target/bundle/22nd Dynamic.app
packaging/make-dmg.sh                         # universal .app + DMG → target/22nd-Dynamic-<version>.dmg
```

Set `CODESIGN_IDENTITY="Developer ID Application: …"` to sign with a real identity; the default is ad-hoc.
Useful flags: `--demo`, `--fake-notch`, `--expanded`, `--page=shelf|timer|system`, `--demo-split`, `--demo-track-change`, `--demo-calendar`, `--demo-mixer`, `--demo-agent`, `--demo-command[=fail]`, `--demo-no-media --demo-quota`. The demo track is made up and its artwork is `assets/demo/artwork.jpg`.

**Windows**

```powershell
cargo run -p app-win --release
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1   # → dist\22nd-Dynamic-windows-x64-<version>.zip
```

**Cross-checks** (no linking): `scripts/check-windows.sh` type-checks and lints the Windows crates from macOS or
Linux; `scripts/check-macos.sh` does the same for macOS. Both use zig as the C compiler.

**App icon**: the source is the hand-written `packaging/icon/AppIcon.svg`. After editing it, run
`packaging/icon/build.sh` on a Mac to regenerate `packaging/icon/AppIcon-1024.png`, `packaging/AppIcon.icns` and
`app-win/res/app.ico`.

A `v*` tag runs [`.github/workflows/release.yml`](.github/workflows/release.yml), which builds the DMG and the zip,
with SHA-256 checksums, into one GitHub Release.

## Architecture

One workspace builds both apps. Feature crates send events through `dyn-core` and never touch a UI toolkit.
`dyn-*` crates are shared, `dyn-mac-*` are macOS only and `dyn-win-*` are Windows only.

| Crate | Role |
|---|---|
| `app` | macOS app: panel, notch detection, Core Animation layer tree, springs, Liquid Glass, Studio |
| `app-win` | Windows app: panel, Composition visual tree, Direct2D / DirectWrite text, tray icon |
| `crates/dyn-core` | Shared types, event contract, activity arbiter, pure logic (calendar, quota, Rex, mixer) |
| `crates/dyn-style` | Design tokens: springs, timings, type, layout, rim and glass, brand marks |
| `crates/dyn-settings` | `config.json` model and the en / vi / zh string table |
| `crates/dyn-widgets` | Focus timer and Shelf logic |
| `crates/dyn-media` | macOS now playing through a bundled MediaRemote helper, AppleScript fallback |
| `crates/dyn-lyrics` | Synced lyrics: LRCLIB and NetEase clients, LRC parser, disk cache |
| `crates/dyn-weather` | Open-Meteo client |
| `crates/dyn-quota` | Claude and Codex usage feeder |
| `crates/dyn-rex` | Rex event-stream watcher |
| `crates/dyn-ipc` | Local socket / named pipe listener, hook parsing, hook installer |
| `crates/dyn-notify` | The `22nd-notify` bridge for agent hooks, shell snippets and scripts |
| `crates/dyn-mac-system` | macOS observers: power, load, camera / mic, audio, Bluetooth, calendar, per-app volume |
| `crates/dyn-mac-hud` | macOS HUD key capture through `CGEventTap` |
| `crates/dyn-win-media` | Windows now playing through the system media transport controls |
| `crates/dyn-win-system` | Windows observers: power, load, camera / mic, audio, Bluetooth, mixer, downloads |
| `crates/dyn-win-notify` | Windows notification banners |
| `crates/dyn-win-studio` | Windows Studio window: native Win32 controls, dark mode, Mica |

## Status

This is an early release. The macOS app is the primary platform and gets the most hands-on testing. The Windows
build is less tested; some paths, including agent approvals, have only been type-checked. Please
[open an issue](https://github.com/tiendat2204/22nd-dynamic/issues) when something looks wrong.

## Credits and licence

22nd Dynamic — © 2026 Trieu Tien Dat. Original work, free software under the
[GNU General Public License v3.0](LICENSE); see [NOTICE](NOTICE). Some parts adapt code or data from third-party
projects, which remain under their own licences; their copyright lines and full licence texts are in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

Code or data adapted from:

| Project | Licence | Used for |
|---|---|---|
| [mediaremote-adapter](https://github.com/ungive/mediaremote-adapter) | BSD-3-Clause | Bundled macOS now-playing helper |
| [MeetingBar](https://github.com/leits/MeetingBar) | Apache-2.0 | Meeting-link patterns and ranking (ported to Rust, modified) |
| [Atoll](https://github.com/Ebullioscopic/Atoll) | GPL-3.0 | macOS per-app volume taps |
| [FineTune](https://github.com/ronitsingh10/FineTune) | GPL-3.0 | Tap cleanup and audio-capture permission |
| [codex-island](https://github.com/ericjypark/codex-island) | MIT | Reading Claude Code's stored credentials |
| [ccusage](https://github.com/ccusage/ccusage) | MIT | 5-hour session blocks |
| [Simple Icons](https://github.com/simple-icons/simple-icons) | CC0-1.0 | Claude, Gemini, Cursor and Copilot marks |
| [lobe-icons](https://github.com/lobehub/lobe-icons) | MIT | Codex mark |

Thanks also to the projects that informed the design: [DynamicRust](https://github.com/AndrewQng/DynamicRust),
[Crest](https://github.com/andrealo20/crest) and [Bloom](https://github.com/SehajveerSingh2005/bloom),
[boring.notch](https://github.com/TheBoredTeam/boring.notch), [NotchDrop](https://github.com/Lakr233/NotchDrop),
[deej](https://github.com/omriharel/deej), [CodexBar](https://github.com/steipete/CodexBar),
[claude-island](https://github.com/farouqaldori/claude-island), [CodeIsland](https://github.com/wxtsky/CodeIsland),
[OpenAI Codex](https://github.com/openai/codex), **Rex** for interface, motion and status vocabulary, and Apple's
Human Interface Guidelines for spring presets and geometry.

**Trademarks.** Brand logos belong to their owners and are used only to identify the tools they represent. Turn
them off in **Studio › Agents › Show brand logos**. Not affiliated with Apple, Anthropic, OpenAI, Google, Anysphere,
GitHub or Superlogical. "Dynamic Island" is a trademark of Apple Inc., used here only to describe the style of
interface.

## Author

**Trieu Tien Dat** · [tiendat.work](https://tiendat.work)
