# 22nd Dynamic for Windows — Design

Date: 2026-12-08
Status: approved — owner: "làm đủ luôn theo DynamicRust" (full parity with the macOS app)

## Intent

The same Dynamic Island as the macOS build, on Windows 11: Apple-smooth springs, the
lightest possible CPU / GPU / RAM. Built around DynamicRust's Windows backends
(GPL-3.0, copying allowed by the owner; `THIRD_PARTY_NOTICES.md` is left to the owner),
with our own island engine. Testable on the dev machine (this Windows box).

## Goals

- Island states and motion identical in feel to macOS: idle pill, compact (now playing /
  lyric pill), expanded, transient activity (volume, charging, Bluetooth) — spring morphs,
  interruptible, running on the compositor.
- ~0% app CPU idle *and* while animating; RAM target ≤ 30 MB working set.
- Feature set (v1): now playing from every app (GSMTC) with artwork, accent tint,
  controls, progress, seek; synced lyrics (shared `dyn-lyrics`); Web Browsing Mode +
  music guard; volume / charging / Bluetooth activities; scroll-for-volume, hover delay,
  click / middle-click; fullscreen auto-hide; idle clock + battery + CPU/RAM; camera / mic
  dots; ghost mode; single instance; start with Windows; tray icon.
- Same settings model and `config.json` schema as macOS (shared crate), so Studio
  semantics match.

- Full parity with the macOS app: **Studio settings window**, expanded tabs **Media /
  Shelf (file drop) / Focus timer**, tray icon with Studio / Quit.

## Non-goals

- Windows 10 (no documented blurred backdrop for Win32 windows). Win11 22000+ only.
- DynamicRust extras the macOS app doesn't have: Apps / Clipboard tabs, notification
  banners, dock, visualizer, FPS/engine knobs.
- Replacing the Windows volume flyout — DynamicRust doesn't either; the island shows a
  volume activity when the volume changes.

## Anti-goals

- A per-frame CPU render loop for the shape (DynamicRust's 240–360 Hz timer).
- WPF / WinUI 3 / WebView2 (measured 100 MB – 1 GB).
- Using the names "Rustamic" / "Dynamic Rust" or their logo.

## Approaches

| | Approach | Trade-off | Picked |
|---|---|---|---|
| A | Windows.UI.Composition visual layer: shape springs (`SpringNaturalMotionAnimation`) run in DWM; D2D/DirectWrite on a WARP device draws text/art into composition surfaces only when content changes | 0.000% app CPU idle and animating, 12–21 MB (measured on this machine); WinRT boilerplate from Rust | **Yes** |
| B | DynamicRust style: D2D + DComp, CPU-stepped springs per frame | Most code to copy; 4.7–22% CPU while animating, judder when the UI thread stalls | No |
| C | wgpu / WinUI 3 / WebView2 | No native acrylic, or 100+ MB | No |

Picked A: the only option that is both Apple-smooth (compositor springs, same model as
Core Animation on macOS) and the lightest.

## Architecture

```
crates/dyn-core, dyn-media (pure parts), dyn-lyrics   shared, already build on Windows
crates/dyn-settings   NEW: config model + i18n moved out of app/src/settings (shared by app + app-win)
crates/dyn-win        NEW: Windows backends → dyn_core::Event (adapted from DynamicRust)
  media.rs     GSMTC sessions → NowPlaying (+ artwork bytes), commands, session pick
  audio.rs     IAudioEndpointVolume monitor / set / mute, default output + Bluetooth kind
  power.rs     battery % / charging (GetSystemPowerStatus + power broadcast)
  bluetooth.rs BT audio connect / disconnect (IMMNotificationClient + name heuristics)
  privacy.rs   camera / mic in use (CapabilityAccessManager ConsentStore + registry watch)
  load.rs      CPU / RAM sampler (2 s, only while enabled)
  fullscreen.rs SHQueryUserNotificationState / foreground rect check
app-win               NEW binary "22nd Dynamic.exe"
  main.rs      single instance (named mutex), DispatcherQueue, message loop, tray
  window.rs    WS_POPUP | WS_EX_NOREDIRECTIONBITMAP | TOPMOST | TOOLWINDOW | NOACTIVATE,
               fixed size (largest state), DPI-aware, click-through outside the island
               (WM_NCHITTEST → HTTRANSPARENT), ghost mode = WDA_EXCLUDEFROMCAPTURE
  compose.rs   Compositor + DesktopWindowTarget; visual tree: backdrop (HostBackdropBrush
               + tint) clipped by a CompositionRoundedRectangleGeometry; rim/glint;
               content sprites; spring helpers (Size, Offset, CornerRadius, Opacity)
  render.rs    WARP D3D11 → D2D device → CompositionGraphicsDevice; DirectWrite text and
               WIC artwork into CompositionDrawingSurfaces; device-lost recovery
  island.rs    modes / layout / hover / input — mirrors app/src/island.rs logic
  controller.rs event fold — mirrors app/src/controller.rs (guard, art gate, lyric clock)
  tray.rs      tray icon + menu (Studio…, toggles, Quit)
  studio/      Studio window: Win32 common controls (dark mode, Mica backdrop) laid out
               like the macOS Studio (Glass / Island / Lyrics / Media / System / About),
               bound to `dyn-settings`; created on demand, destroyed on close (no RAM idle)
  widgets/     Shelf (IDropTarget + list of pinned paths, open / drag out / remove) and
               Focus timer (presets, countdown, finish sound) — same behaviour as macOS
```

Mac `app` switches to `dyn-settings` (mechanical move; checked with `scripts/check-macos.sh`).
Workspace: `app`, `dyn-system`, `dyn-hud` build only on macOS, `app-win`, `dyn-win` only on
Windows (`#![cfg]` stubs so `cargo check --workspace` works on both).

## Visual / motion (same numbers as macOS)

- Sizes in DIPs × DPI scale: idle 110×30 (grows for status text), compact 250×34 (lyric
  pill 160–520), activity 290×36, expanded 420×(178 + 28 tab row + 28 lyric row); top gap 6.
- Springs: SwiftUI `.smooth` (0.5 s, bounce 0) collapse, `.snappy` (0.5, 0.15) expand,
  `.bouncy` (0.5, 0.3) activity → `SpringNaturalMotionAnimation` DampingRatio / Period
  converted from (duration, bounce).
- Glass: host backdrop (system acrylic blur) + preset tint + dim; rim gradient, glint
  sweep on expand; shadow via DropShadow on the shape visual. Transparency effects off /
  Battery Saver → solid tinted pill.
- Text crossfade / slide per Lyrics → Transition, done with compositor animations on
  two text sprites (no redraw per frame). Progress bar = linear keyframe on Scale.X for
  the remaining time; redraw only on seek / track change.

## Decided by the owner

- Windows 11 only. Build around DynamicRust's code, own engine. Copy allowed (GPL-3.0).
- Same settings / behaviour as macOS ("làm hết"), full parity incl. Studio, Shelf, Timer.
- Builder's call: Studio uses native Win32 controls (dark + Mica) rather than DynamicRust's
  in-island custom-drawn Studio — fastest to build, zero cost while closed.

## Risks

1. Host backdrop hit-tests as opaque: click-through handled by WM_NCHITTEST against the
   current island rect (updated at each mode change).
2. Device lost (hybrid GPU): RenderingDeviceReplaced → recreate surfaces, redraw.
3. DPI change / multi-monitor: re-layout on WM_DPICHANGED / display change.
4. GSMTC quirks (browser tabs, Chromium two-stage artwork): use DynamicRust's session
   picking + our art gate.

## Left to the builder

Exact module split inside `app-win`, tray menu wording (i18n keys), test names.

## Done when

`cargo test` for shared crates + `dyn-win` pure parts pass; `cargo run -p app-win`
shows the island on this machine; measured idle CPU ≈ 0% and RAM ≤ 30 MB; macOS
type-check still clean.
