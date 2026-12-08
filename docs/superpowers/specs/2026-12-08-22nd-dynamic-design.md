# 22nd Dynamic — Design

Date: 2026-12-08
Status: approved ("làm luôn")

## Intent

A native macOS Dynamic Island written in Rust. Used three ways at once: the owner's
daily driver, a public release, and a portfolio piece. Polish bar is "feels like Apple's
real Dynamic Island". Feature set follows DynamicRust (AndrewQng) as a *feature
reference only* — no code is copied; everything is written from scratch. Visual language
for **animation and glass** follows the Rex terminal app; everything else (layout, features,
settings structure) follows DynamicRust.

## Goals

- Apple-grade motion: spring morphs between compact / minimal / expanded, interruptible.
- Rex-style glass: Liquid Glass material + animated rim light (edge strip, glint sweep).
- ~0% idle CPU; animations run on WindowServer via CoreAnimation, not a per-frame CPU loop.
- macOS 14+ (glass falls back to `NSVisualEffectView` below macOS 26).

## Non-goals

- Windows / Linux.
- Reading other apps' notifications (no public macOS API).
- DynamicRust's Windows-only engine knobs (target Hz, RAM mode, font rendering mode).

## Anti-goals

- Copying any DynamicRust source, its name ("Rustamic", "Dynamic Rust") or logo.
- Copying Rex's proprietary assets (themes.json, icons). We reimplement the *look*.
- A CPU raster loop that redraws every frame (what DynamicRust macOS does today).

## Approaches considered

| | Approach | Trade-off | Picked |
|---|---|---|---|
| A | Rust + objc2 driving native AppKit / CoreAnimation | Native springs + real Liquid Glass, near-0 CPU; lots of unsafe objc2, hand-built components | **Yes** |
| B | Rust GPU renderer (wgpu + vello + parley) | Full pixel control; own spring engine, text/blur below native quality, no real Liquid Glass | No |
| C | Rust core + SwiftUI shell (UniFFI) | Fastest UI; stops being a Rust project | No |

Picked A: only option that keeps Rust and still uses Apple's own animation + glass engine.

## Decided by the owner

- Name: **22nd Dynamic**. Repo: github.com/tiendat2204/22nd-dynamic (public).
- From Rex: only animation + glass. Everything else per DynamicRust.
- Notch Macs: compact state is **pure black and merges with the hardware notch**;
  expanded state becomes glass with the Rex rim. Non-notch displays: always glass pill.
- v1 = DynamicRust's macOS-meaningful features + the additions below.

## Visual / motion spec

- **Island body**: rounded "continuous" capsule `CAShapeLayer`/`CALayer` with `cornerCurve = continuous`.
  Notch mode: black, top corners concave-flared into the screen edge like the hardware notch.
- **Glass**: `NSGlassEffectView` (macOS 26+), fallback `NSVisualEffectView` (`.hudWindow`, `.behindWindow`).
  Presets (from DynamicRust): Liquid, Crystal, Frosted, Smoked — map to tint/opacity of the glass.
- **Rim light (Rex-style)**: 1px gradient stroke layer around the shape, brighter on top edge;
  a glint (narrow bright gradient) sweeps along the rim on expand / new activity.
- **Springs**: SwiftUI-equivalent parameters converted for `CASpringAnimation`:
  mass 1, stiffness `(2π / duration)²`, damping `4π(1 − bounce) / duration`.
  Expand: `snappy` (duration 0.5, bounce 0.15). Collapse: `smooth` (duration 0.5, bounce 0).
- **Merge/split**: two activities → main island + detached "minimal" glass bubble that
  splits from / merges into the island (Liquid Glass droplet feel).
- Icons: SF Symbols. Font: SF Pro, monospaced digits for numbers.
- Accent: 8 accent colors + "album art" tint (dominant saturated hue of artwork).

## Architecture

Single process, `NSApplication` with `.accessory` activation policy (no Dock icon) + menu bar item.

```
src/
  main.rs            app bootstrap, run loop
  app/               AppDelegate, status item, window/panel management, screen + notch detection
  island/            island view: layer tree, presentation state machine, springs, rim, glass
  activity/          Activity trait + priority arbiter (compact / minimal / expanded)
  features/
    media/           now playing (mediaremote-adapter helper, osascript fallback), artwork, tint
    lyrics/          LRCLIB + NetEase fetch, LRC parse, timing, disk cache (pure Rust, unit tested)
    audio/           CoreAudio output devices + volume
    system/          battery, CPU/RAM, camera/mic in-use, fullscreen detection
    hud/             volume/brightness/keyboard-backlight HUD replacement (event tap)
    timer/           focus timer
    shelf/           file drop shelf + AirDrop
    bluetooth/       AirPods / Bluetooth connect activity
  settings/          config (JSON in ~/Library/Application Support/22nd Dynamic/), Studio window, i18n EN/VI/ZH
```

Threading: AppKit on main thread. Background workers (lyrics fetch, media stream, polling-free
system observers) send messages to main via a channel + `dispatch_async` to main queue.

### Activity model (Apple Live Activities)

Each feature registers activities with a priority. Arbiter picks:
- 0 activities → idle (notch: invisible/black merge; non-notch: small pill with clock).
- 1 → compact leading/trailing views beside the notch.
- 2+ → highest priority compact, second becomes minimal bubble.
- Hover / click → expanded view of the top activity. Transient activities (HUD, charging,
  Bluetooth connect) auto-dismiss after a timeout.

## Feature list (v1)

From DynamicRust:
- Now playing: all apps via MediaRemote (helper process, works on macOS 15.4+), controls,
  seek, artwork tint, Web Browsing Mode filter, double-click jump to app / browser tab.
- Synced lyrics: LRCLIB → NetEase fallback, disk cache with TTL, offset, 1–3 line pill,
  transitions, expanded 3-line lyrics stage.
- Audio output switcher, scroll-to-change volume.
- Clock, battery, CPU/RAM, camera/mic in-use dots.
- Focus timer, file drop shelf.
- Fullscreen auto-hide, Ghost Mode (`sharingType = none`; documented limits on macOS 15+),
  hover open, instant collapse on leave. Non-notch: drag, magnetic snap, top-edge auto-hide.
- Studio settings: glass presets, accent colors, language EN/VI/中文, launch at login,
  menu bar icon.

Additions (from boring.notch / Atoll / NotchDrop / mew-notch / Apple):
- Activity model above.
- System HUD replacement (volume, brightness, keyboard backlight). Needs Accessibility.
- Charging activity. Bluetooth / AirPods connect activity. Swipe gestures for tracks.

Later (not v1): calendar & reminders, camera mirror, lock screen, script widgets.

## Distribution

`.app` bundle built by a script (no Xcode project). Ad-hoc signed for dev; Developer ID +
notarization when the owner has an Apple Developer account. Sparkle-style updates later.

## Left to the builder

Exact pixel sizes, padding, rim gradient stops, timeouts, polling fallbacks, crate choices
beyond objc2 family.

## Dev environment note

Dev machine is a Mac mini (no notch). A `--fake-notch` flag / setting draws a simulated
notch region so notch mode can be built and screenshotted.
