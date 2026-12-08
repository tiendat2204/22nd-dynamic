# Handoff — 2026-12-08

## Status

Working on macOS (dev box: Mac mini M4, no notch, external displays).
`cargo clippy --workspace --all-targets -- -D warnings` clean, 146 tests pass.

Done and seen running:
- Island UI: springs (CASpringAnimation), Liquid Glass + Rex-style rim/glint,
  notch black merge (tested with `--fake-notch`), activity mode + minimal bubble.
- Now playing (all apps via mediaremote-adapter), artwork, accent tint, controls.
- Synced lyrics (LRCLIB → NetEase), expanded lyric row.
- Tabs: media / shelf / focus timer.

Built, not yet hand-tested: Studio window, shelf drag-drop + AirDrop,
charging / AirPods activities, HUD key replacement, fullscreen auto-hide, seek bar.

## Next (agreed plan, not started)

Gap analysis vs. DynamicRust (behaviour reference only — reimplement, don't paste):

1. Trackpad scroll → volume: accumulate 26 pt per step, ignore momentum (`island.rs` scrollWheel).
2. "Playing music guard": browser clips must not replace a playing Spotify track.
3. Lyrics in compact mode on notch Macs.
4. Lyric offset: Bluetooth default 0.22 s + per-track offsets (settings already has fields).
5. Monotonic lyric clock (0.35 s jump threshold).
6. Stale-artwork guard on track change (2.2 s / 4.5 s).
7. Hover-open delay ~90 ms.
8. Middle-click play/pause.
9. Lyric cleanup: "♪" lines, credit lines for all providers, gaps from word timings, cache key with duration.
10. Re-detect screen on display change; single-instance lock.

Also: wire Studio settings into the island (glass preset/dim, accent, hover, lyrics,
web browsing mode, HUD/charging/Bluetooth toggles, island strings via `settings::t`).

## Notes

- macOS-only: `app` and the `dyn-*` system crates link AppKit/CoreAudio/IOKit and will
  not build on Windows/Linux. `dyn-core` and `dyn-lyrics` are platform-neutral.
- From Windows/Linux, `bash scripts/check-macos.sh` runs clippy (`-D warnings`) for the macOS
  target without a Mac (zig as C compiler; `pip install ziglang`). Type-check only — it does not link or run.
- GitHub Actions is blocked by an account billing lock (not a code failure).
- The `rtk` shell hook filters cargo output; use `rtk proxy cargo …` to see raw output.
- Dev flags: `--demo`, `--demo-activity`, `--expanded`, `--fake-notch`, `--page=media|shelf|timer`,
  `--studio [section]`, `--widget-preview=shelf|timer`, env `DYN_DEBUG=1`.
