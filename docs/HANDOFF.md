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

## Done on Windows 2026-12-08 — needs a Mac test (branch `mac-gap-fill`)

Plan: `docs/superpowers/plans/2026-12-08-mac-gap-fill.md`. Verified on Windows only:
`cargo test -p dyn-core -p dyn-media -p dyn-lyrics` → 16 + 39 + 65 (+1 doc) pass;
`bash scripts/check-macos.sh` (clippy `-D warnings`, macOS target, all targets) clean.
**Never linked or run.** `app` unit tests (config offsets) compile but have not run: run
`cargo test --workspace` on the Mac first.

Checklist (do in order; each line = action → expected):

1. **Scroll → volume.** Two-finger scroll ~26 pt over the island → volume HUD moves one
   1/16 step per 26 pt; lift fingers mid-flick → the glide adds nothing. Mouse wheel →
   one step per notch.
2. **Music guard** (Studio → Media → Web Browsing Mode on). Play Spotify, then open a
   YouTube Short / TikTok in Chrome with sound → island keeps Spotify + lyrics. Pause
   Spotify from its own window → island shows it paused. Spotify track ends while the
   clip still plays → island lets go.
3. **Compact lyric under the notch** (`--fake-notch` on the Mac mini). Song with synced
   lyrics, pointer away → compact island grows a 22 pt row under the notch with the current
   line; it shrinks back when the lyric is empty or Lyrics are disabled in Studio.
4. **Lyric offset.** Studio → Lyrics → Global offset +1.0 s → lines change ~1 s *later*.
   AirPods as output → 0.22 s Bluetooth offset replaces the global one (no Studio row yet:
   edit `bluetooth_offset_s` / `auto_bluetooth_offset` in config.json).
5. **Monotonic clock.** Watch a lyric line change: it never flickers back to the previous
   line. Seek with the progress bar → lyric jumps immediately and does not snap back.
6. **Stale artwork.** Skip from an album track to an unrelated artist → old cover never
   shows on the new track (placeholder until the new one arrives). Skip to the next
   track of the same album → cover reappears within ~2.2 s.
7. **Hover delay.** Brush the pointer across the island quickly → it does not open.
   Rest on it → opens after ~90 ms. Studio → Island → Open on hover off → hover does
   nothing; a single click opens it.
8. **Middle click** on the island → play/pause.
9. **Lyric cleanup.** A Chinese song from NetEase or LRCLIB → no "作词 : …" / "Written
   by" lines; "♪" lines show as blank breaks; long instrumental gaps clear the lyric.
10. **Displays + single instance.** Plug/unplug or rearrange an external display → island
    moves to the right screen top. Launch the app a second time → second copy prints
    "22nd Dynamic is already running" and exits.

Studio wiring — change each and watch the island live:
- Glass preset (tint, macOS 26+ only), Glass opacity (dim), Rim light on/off, Rim
  intensity, Glint on/off (sweep on expand).
- Accent: named colour → progress bar/lyric tint fixed; "Album art" → artwork tint.
- Island: Clock on/off (idle pill), Hide in full screen, hover settings (item 7).
- Lyrics: enabled on/off, transition (Fade / Slide / Wipe / Instant) + speed.
- Media: Web Browsing Mode. System: Replace system HUD (**now off by default**: turn on
  to swallow volume/brightness keys; Accessibility prompt appears only then), Charging
  activity, Bluetooth activity. Language → "Focus done" text.

Not wired yet (need layout work): Glass shadow, Island size (scale), Battery, CPU & RAM,
Camera & mic dots, Ghost mode, Auto-hide at top edge, Lyrics pill lines / width / icon,
Studio row for the Bluetooth offset.

## Next

- Test the checklist above on the Mac; fix what breaks; merge `mac-gap-fill` → `main`.
- Windows version: research done 2026-12-08 (Windows.UI.Composition springs on DWM,
  D2D/DirectWrite (WARP) only on content change; backends adapted from DynamicRust).
  Full design not written yet.

## Notes

- macOS-only: `app`, `dyn-system` and `dyn-hud` link AppKit/CoreAudio/IOKit and will
  not build on Windows/Linux. `dyn-core`, `dyn-media` and `dyn-lyrics` build and test anywhere.
- Code adapted from DynamicRust (GPL-3.0) carries an "Adapted from DynamicRust" comment;
  `THIRD_PARTY_NOTICES.md` entry still to be added by the owner.
- From Windows/Linux, `bash scripts/check-macos.sh` runs clippy (`-D warnings`) for the macOS
  target without a Mac (zig as C compiler; `pip install ziglang`). Type-check only — it does not link or run.
- GitHub Actions is blocked by an account billing lock (not a code failure).
- The `rtk` shell hook filters cargo output; use `rtk proxy cargo …` to see raw output.
- Dev flags: `--demo`, `--demo-activity`, `--expanded`, `--fake-notch`, `--page=media|shelf|timer`,
  `--studio [section]`, `--widget-preview=shelf|timer`, env `DYN_DEBUG=1`.
