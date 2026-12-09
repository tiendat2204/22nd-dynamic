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

## macOS gap fill — merged to `main` 2026-12-08, needs a Mac test

Plan: `docs/superpowers/plans/2026-12-08-mac-gap-fill.md`. Verified on Windows only:
`cargo test -p dyn-core -p dyn-media -p dyn-lyrics` → 16 + 39 + 65 (+1 doc) pass;
`bash scripts/check-macos.sh` (clippy `-D warnings`, macOS target, all targets) clean.
**Never linked or run.** `app` unit tests (config offsets) compile but have not run: run
`cargo test --workspace` on the Mac first.

Checklist (do in order; each line = action → expected):

0. **First: clicks pass through.** Launch, switch apps once (Cmd-Tab), then click a browser
   tab / title bar ~100 pt below the top centre and right next to the floating pill → the
   click reaches that app (the island never eats clicks outside its own shape). Enter and
   leave a fullscreen app → island hides / comes back. First launch asks for Accessibility
   (Replace system HUD is on by default) — expected, not a bug.

1. **Scroll → volume.** Two-finger scroll ~26 pt over the island → volume HUD moves one
   1/16 step per 26 pt; lift fingers mid-flick → the glide adds nothing. Mouse wheel →
   one step per notch.
2. **Music guard** (Studio → Media → Web Browsing Mode on). Play Spotify, then open a
   YouTube Short / TikTok in Chrome with sound → island keeps Spotify + lyrics. Press
   pause / next / middle-click on the island → **Spotify** reacts (sent via AppleScript),
   not the clip. Close the clip tab → Spotify stays. Quit Spotify → island lets go at once.
   Spotify track ends while the clip still plays → island lets go (one-shot re-check).
   Known limit: pausing Spotify from its own window while the clip is the system
   now-playing app is invisible to the island until the track ends.
   Toggling Web Browsing Mode in Studio re-filters what is playing immediately.
3. **Compact lyric under the notch** (`--fake-notch` on the Mac mini). Song with synced
   lyrics, pointer away → compact island grows a 22 pt row under the notch with the current
   line; instrumental breaks show the song title (no height jump); it shrinks back for a
   song without lyrics or when Lyrics are disabled in Studio.
4. **Lyric offset.** Studio → Lyrics → Global offset +1.0 s → lines change ~1 s *later*.
   AirPods as output → Bluetooth offset (default 0.22 s, Studio → Lyrics → Bluetooth
   sync / Bluetooth offset) replaces the global one; switching output re-times at once.
5. **Monotonic clock.** Watch a lyric line change: it never flickers back to the previous
   line. Seek with the progress bar → lyric jumps immediately and does not snap back
   (samples ignored 1.2 s after a seek). Seek back 1 s in Spotify itself → lyric follows.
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
- Media: Web Browsing Mode. System: Replace system HUD (on by default, as DynamicRust;
  turning it off stops swallowing keys and the Accessibility prompt), Charging
  activity, Bluetooth activity. Language → "Focus complete" / "Not Playing" text.
- Text transitions (title and lyric) follow Lyrics → Transition (default Fade; titles
  used to slide).

Also wired (2026-12-08, following DynamicRust):
- Glass → Shadow: soft shadow under the glass island (not under the notch-black one, not
  when tucked); it follows the springs. Clicking the shadow halo does nothing.
- Island → Ghost mode: take a screenshot / share the screen → island absent.
- Island → Battery / CPU & RAM: idle floating pill shows "12:30  ⚡85%  CPU 12% · RAM 50%"
  and widens to fit (CPU/RAM sampled every 2 s only while on). Notch idle island stays
  hidden in the notch.
- Island → Camera & mic indicators: open FaceTime / Photo Booth → green dot right of the
  island; a call app using the mic → orange dot.
- Island → Size 0.85–1.25: floating pill and its expanded view scale (hover/click areas
  too). Notch displays ignore it (must match the hardware notch).
- Island → Auto-hide at top edge (floating; as DynamicRust): idle *and* now-playing pill
  tuck up leaving a 4 pt sliver; hover a ≥160 pt band at the top edge → pill slides down
  (even with Open on hover off); activities and the expanded island always show.
- Lyrics (floating compact pill while a line is showing): Width Auto → pill springs to each
  line's width (160–520 pt), Fixed → set width; Lines 2–3 → current + next lines, taller
  pill; Show icon off → no artwork, text uses the room; Align applies.

Everything in Studio is now wired.

## Windows build — branch `windows`, merged to `main` 2026-12-09

Plan: `docs/superpowers/plans/2026-12-08-windows.md`, spec `docs/superpowers/specs/2026-12-08-windows-design.md`.
Windows 11 22000+. Run: `cargo run -p app-win --release` (bin `22nd-dynamic-win`); package:
`powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1` → `dist\`.
Measured on the dev laptop (release): idle 0.026 % of one core, working set 13 MB (private 12 MB);
compact lyric pill 0.04 %, expanded + playing 0.10 %. Exe 0.4 MB.

Verified live on Windows: now playing + artwork + accent, synced lyrics + transitions, controls,
music guard, volume HUD (external change + scroll), hover open, tab switching, Focus timer to
"Focus complete", Shelf drop (debug), Studio from the tray with live-apply, tray menu, clean quit.
Still to check by hand on Windows:
1. Tray icon tooltip (pin the icon out of the overflow flyout first).
2. Auto-hide at top edge with a real mouse: move to the top centre → pill slides down; clicks beside it reach the app below.
3. Double-click the island → source app comes to front; prev / next / seek; gear → Studio.
4. Fullscreen video (F11 in a browser, a game) → island hides; leaving fullscreen → back.
5. Ghost mode on → island absent from a screenshot (Win+Shift+S).
6. Studio: Size 0.85 / 1.25, Launch at login (check Task Manager › Startup apps), language switch.
7. Drag a file from Explorer onto the island → Shelf; drag it back out to the desktop.
8. Unplug / plug the charger → charging activity; connect a Bluetooth headset → activity.

## Windows corners — squircle tried, rounded rects kept (2026-12-09, motion/glass polish Task 8)

The island on Windows keeps `CompositionRoundedRectangleGeometry` (circular corners) at rest as
well as in motion. The polish plan allowed a continuous-corner (squircle) `CompositionPathGeometry`
only at rest, swapped in when the spring settles (`CompositionScopedBatch::Completed`) and swapped
back before the next spring, because only the rounded rect can be sprung. The interop works on
paper: windows 0.62 has `IGeometrySource2DInterop` and `CompositionPath::Create(IGeometrySource2D)`,
so a D2D path in an `#[implement]` object is buildable. But the swap would be visible. At the
expanded radius (36 DIPs), an iOS-style continuous corner differs from the circular arc by about
4 DIPs (6 px at 150 %). Each settle and each start of a morph would make the corners pop under the
bright rim hairline. The same geometry is also shared by the clip, the drop-shadow caster, the rim
and the glint, and the hit region is cut to the rounded rect. Squircle corners on Windows need a
shape that can be animated: a path keyframe animation (which loses the spring and its velocity) or
a geometry Composition can spring. Left as a follow-up.

## Next

1. **Mac (tomorrow):** `git pull`, `cargo test --workspace`, then the macOS checklist above.
   The macOS app only gained shared crates (`dyn-settings`, `dyn_core::tint`) and moved
   `app/src/main.rs` → `app/src/app.rs`; behaviour should be unchanged from the gap-fill checklist.
2. **Windows hand checks** above.
3. **Then: UI/UX + animation polish modelled on Rex** (owner roadmap: DynamicRust parity first,
   Rex polish second) — design it as its own project once both builds pass their checklists.
4. Owner: add the DynamicRust entry to `THIRD_PARTY_NOTICES.md`.

## Notes

- macOS-only: `app`, `dyn-mac-system` and `dyn-mac-hud` link AppKit/CoreAudio/IOKit and will
  not build on Windows/Linux. `dyn-core`, `dyn-media` and `dyn-lyrics` build and test anywhere.
- Code adapted from DynamicRust (GPL-3.0) carries an "Adapted from DynamicRust" comment;
  `THIRD_PARTY_NOTICES.md` entry still to be added by the owner.
- From Windows/Linux, `bash scripts/check-macos.sh` runs clippy (`-D warnings`) for the macOS
  target without a Mac (zig as C compiler; `pip install ziglang`). Type-check only — it does not link or run.
- GitHub Actions is blocked by an account billing lock (not a code failure).
- The `rtk` shell hook filters cargo output; use `rtk proxy cargo …` to see raw output.
- Dev flags: `--demo`, `--demo-activity`, `--expanded`, `--fake-notch`, `--page=media|shelf|timer`,
  `--studio [section]`, `--widget-preview=shelf|timer`, env `DYN_DEBUG=1`. Windows debug builds
  also read `DYN_SCALE=1.5` (fake DPI scale) and `DYN_INSTANCE=<tag>` (second instance); release ignores them.
- Windows binary: `app-win` builds `22nd-dynamic-win` (`target\release\22nd-dynamic-win.exe`; process name
  `22nd-dynamic-win`), distinct from the macOS `app` bin `22nd-dynamic` so `cargo build --workspace` has no
  output-filename collision. `scripts\build-windows.ps1` packages it as `22nd Dynamic.exe`.
- Windows release builds (no console) log to `%LOCALAPPDATA%\22nd Dynamic\logs\22nd-dynamic.log` (`app-win/src/log.rs`):
  stderr is redirected there with `SetStdHandle`, a startup line (time, version, Windows build, pid) is written, and a panic
  hook logs panics before the abort. Rotated to `.log.1` past 1 MiB. Debug builds keep the console.
- Windows: scroll-to-volume needs "Scroll inactive windows when I hover over them" (Settings ›
  Bluetooth & devices › Mouse, on by default); otherwise the wheel goes to the focused window.
- Windows: auto-hide at the top edge watches the reveal band with Raw Input (registered only
  while the setting is on) instead of covering it with a window, so clicks there reach the app
  below. The Studio hides the macOS-only rows (Replace system HUD, Fake notch).
