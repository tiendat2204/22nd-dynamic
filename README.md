<p align="center">
  <img src="packaging/icon/AppIcon-1024.png" width="128" alt="22nd Dynamic app icon">
</p>

<h1 align="center">22nd Dynamic</h1>

<p align="center">
  A native Dynamic Island for macOS. Written in Rust, animated by Core Animation, dressed in Liquid Glass.
</p>

<p align="center">
  <a href="https://github.com/tiendat2204/22nd-dynamic/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/tiendat2204/22nd-dynamic?display_name=tag&sort=semver"></a>
  <a href="https://github.com/tiendat2204/22nd-dynamic/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/tiendat2204/22nd-dynamic/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="macOS 14+" src="https://img.shields.io/badge/macOS-14%2B-black?logo=apple">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-objc2-orange?logo=rust">
  <a href="LICENSE"><img alt="License: GPL-3.0" src="https://img.shields.io/badge/license-GPL--3.0-blue"></a>
</p>

<p align="center">
  <img src="docs/screenshots/now-playing-expanded.png" width="600" alt="Expanded island showing the track that is playing, with artwork, progress and controls">
</p>

<table>
  <tr>
    <td align="center"><img src="docs/screenshots/now-playing-compact.png" width="380" alt="Compact glass pill"><br><sub>Compact pill (no-notch display)</sub></td>
    <td align="center"><img src="docs/screenshots/notch-compact.png" width="380" alt="Black compact island merged with the notch"><br><sub>Notch mode: black, merged with the notch</sub></td>
  </tr>
  <tr>
    <td align="center"><img src="docs/screenshots/notch-expanded.png" width="380" alt="Expanded island growing out of the notch"><br><sub>Notch mode, expanded</sub></td>
    <td align="center"><img src="docs/screenshots/demo-expanded.png" width="380" alt="Expanded island in demo mode"><br><sub>Expanded, Liquid Glass with rim light</sub></td>
  </tr>
</table>

## Highlights

**Shipping in the app today**

- **Apple-grade motion.** Morphs between compact and expanded with `CASpringAnimation`, using SwiftUI's `snappy` / `smooth` spring parameters. Springs are interruptible and run on the WindowServer, not on a per-frame CPU loop.
- **Liquid Glass with a rim light.** Uses `NSGlassEffectView` on macOS 26 and falls back to `NSVisualEffectView` on older systems. A thin gradient rim, brightest on the top edge, outlines the island, and a glint sweeps along it on expand.
- **Notch-aware.** On Macs with a notch, the compact island is pure black and merges into the hardware notch. It only turns to glass when it expands. On other displays it is a floating glass pill.
- **Now playing for every app.** Spotify, Apple Music, browsers, anything that reports to the system's Now Playing (works on macOS 15.4+). Shows artwork, title, artist and progress, with play/pause, next, previous and seek.
- **Small and idle-cheap.** A single native binary, no Electron and no web view; the DMG is a few megabytes. Animations are handed to Core Animation, so the app sits near 0% CPU when idle.

**In progress**

The items below are either built as library crates but not yet wired into the app, or still being developed. They are not in releases yet.

| Feature | Status |
|---|---|
| Synced lyrics (LRCLIB, then NetEase as a fallback), with disk cache and offset | crate done (`dyn-lyrics`), not wired yet |
| System monitor: battery, charging, CPU/RAM, camera/mic in use | crate done (`dyn-system`), not wired yet |
| Volume / brightness / keyboard-backlight HUD replacement | crate in progress (`dyn-hud`) |
| Charging and AirPods / Bluetooth activities | in development |
| Studio settings: glass presets, accent colors, EN / VI / 中文 | in development |
| File shelf with AirDrop | in development |
| Focus timer | in development |

## Requirements

- macOS 14 Sonoma or later. Apple silicon and Intel are both supported (universal build).
- Liquid Glass needs macOS 26 or later. Older systems get the vibrancy fallback.

## Install

1. Download `22nd-Dynamic-<version>.dmg` from [Releases](https://github.com/tiendat2204/22nd-dynamic/releases/latest).
2. Open it and drag **22nd Dynamic** into **Applications**.
3. Release builds are ad-hoc signed, not notarized, so macOS blocks the first launch. Do one of these:
   - Right-click the app in Finder, choose **Open**, then confirm **Open**. (On recent macOS you may need to go to **System Settings → Privacy & Security** and click **Open Anyway**.)
   - Or clear the quarantine flag in Terminal:
     ```sh
     xattr -dr com.apple.quarantine "/Applications/22nd Dynamic.app"
     ```

22nd Dynamic runs as a menu bar accessory, so there is no Dock icon. Quit it from its menu bar item.

## Permissions

| Permission | Why | When it is asked |
|---|---|---|
| **Accessibility** | To capture the volume, brightness and keyboard-backlight keys so the island can replace the system HUD | When the HUD feature is turned on |
| **Automation** (Apple Events) | To control music apps and jump to the browser tab that is playing | The first time it talks to each app |
| **Bluetooth** | To show AirPods and other headphones when they connect | When the Bluetooth activity is turned on |

Each permission is only needed by its own feature. Now playing works without any of them.

## Build from source

You need Rust (stable, 1.85+) and the Xcode Command Line Tools (`xcode-select --install`). The full Xcode app is not needed.

```sh
git clone https://github.com/tiendat2204/22nd-dynamic.git
cd 22nd-dynamic

packaging/bundle.sh                 # universal .app → target/bundle/22nd Dynamic.app
ARCH=native packaging/bundle.sh     # host architecture only, faster
ARCH=native packaging/make-dmg.sh   # .app + DMG → target/22nd-Dynamic-<version>.dmg
packaging/icon/build-icns.sh        # regenerate the app icon (packaging/AppIcon.icns)
```

Set `CODESIGN_IDENTITY="Developer ID Application: …"` to sign with a real identity. By default the bundle is ad-hoc signed.

### Dev flags

Run the binary directly (`cargo run -p twentysecond-dynamic -- <flags>`) or pass the flags to the bundle (`open "target/bundle/22nd Dynamic.app" --args <flags>`):

| Flag | Effect |
|---|---|
| `--fake-notch` | Simulates a notch on displays that don't have one, so you can work on notch mode on any Mac |
| `--demo` | Shows a fixed demo track instead of live Now Playing data (useful for screenshots) |
| `--expanded` | Starts with the island expanded |

## Architecture

22nd Dynamic is one process: an `NSApplication` with the accessory activation policy, driven from Rust through [`objc2`](https://github.com/madsmtm/objc2). AppKit and Core Animation run on the main thread. Background workers (media stream, lyrics fetches, system observers) send messages back to the main queue.

| Crate | Role |
|---|---|
| `app` | The app binary: window and panel setup, screen and notch detection, the island layer tree, springs, glass and rim |
| `crates/dyn-core` | Shared types and the event contract between the feature crates and the app. Feature crates never touch AppKit |
| `crates/dyn-media` | Now playing for every app through a bundled MediaRemote helper, with an AppleScript fallback |
| `crates/dyn-lyrics` | Synced lyrics: LRCLIB and NetEase clients, LRC parser, timing, disk cache |
| `crates/dyn-system` | Event-driven system observers: power and charging, CPU/RAM, camera/mic in use, audio outputs and volume, Bluetooth audio, fullscreen detection |
| `crates/dyn-hud` | Volume / brightness / keyboard-backlight HUD replacement through `CGEventTap` |

```mermaid
flowchart LR
  subgraph Sources
    M[dyn-media<br/>now playing]
    L[dyn-lyrics<br/>LRCLIB · NetEase]
    S[dyn-system<br/>battery · CPU · mic]
    H[dyn-hud<br/>media keys]
  end
  M & L & S & H -->|dyn-core events| C[app controller<br/>activity arbiter]
  C --> I[Island<br/>CALayer tree]
  I --> G[Liquid Glass + rim light]
  I --> SP[CASpringAnimation]
```

The design doc is in [`docs/superpowers/specs/2026-12-08-22nd-dynamic-design.md`](docs/superpowers/specs/2026-12-08-22nd-dynamic-design.md).

## Roadmap

After the in-progress features above:

- Calendar and reminders
- Camera mirror
- Lock screen presence
- Script widgets (your own shell scripts as live activities)
- Developer ID signing, notarization and automatic updates

## License

22nd Dynamic is free software under the [GNU General Public License v3.0](LICENSE).

### Third-party

- [mediaremote-adapter](https://github.com/ungive/mediaremote-adapter) by Jonas van den Berg and contributors, BSD-3-Clause. It is vendored in `crates/dyn-media/vendor/` and bundled inside the app as the now-playing helper.

Full license texts are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

---

<sub>Not affiliated with Apple. "Dynamic Island" is a trademark of Apple Inc. and is used here only to describe the style of interface.</sub>
