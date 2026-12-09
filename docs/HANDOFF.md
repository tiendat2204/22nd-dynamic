# Handoff — 2026-12-09

## Status

Working on macOS (dev box: Mac mini M4, no notch, external displays).
`cargo clippy --workspace --all-targets -- -D warnings` clean, 406 tests pass (1 ignored);
`bash scripts/check-windows.sh` clean.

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

## Motion & glass polish — 2026-12-09

Spec `docs/superpowers/specs/2026-12-09-motion-glass-polish-design.md`, plan
`docs/superpowers/plans/2026-12-09-motion-glass-polish.md`. Reference: Apple HIG / the real
Dynamic Island; Rex only inspired the rim and glass.

### What changed
- **Shared tokens.** All motion, layout, text and look values live in `crates/dyn-style`
  (no `cfg(target_os)`, unit-tested); `app/` and `app-win/` only consume them.
- **Springs** retuned, with velocity carried across interruptions (hover in/out mid-morph
  reverses without a kink) on both platforms. macOS: one spring group moves the shape, glass,
  black layer, rim, content clip and content roots. The glass covers the on-screen and the
  target shape in flight and is trimmed to the shape once settled. Windows: velocity is
  predicted per (visual, property) and passed to `SetInitialVelocity`.
- **Content transitions** like iOS: outgoing content shrinks to 0.96 and fades fast, incoming
  content grows in a beat after the shape opens. Blur is macOS-only.
- **Press feedback** on prev / play / next, the tabs and the gear (scale 0.92, dim 0.7,
  spring back with `SNAPPY`). The progress bar has none.
- **Rim and glint.** The rim is tinted 30 % towards the artwork accent while media shows and is
  white otherwise. A soft diagonal glint runs along the top edge on expand and when an activity
  pops in (not on every volume step). macOS 26 gives the glass its own continuous corner radius
  at rest, so the Liquid Glass edge lenses there.
- **Drop shadow** (Windows, new) follows the morph. Settings changes (tint, dim, rim, shadow)
  and the tab highlight fade instead of jumping, on both platforms.
- **Accessibility.** Reduce Motion (macOS `accessibilityDisplayShouldReduceMotion`, Windows
  Animation effects off) turns springs into short cross-fades with no glint and no bounce.
  Reduce Transparency / Transparency effects off gives a solid fill. Both are picked up live.
- **macOS fixes.** Expanded text no longer vanishes on the first frame of a collapse: content
  lives in a never-resized `clip` view, masked to the shape only while it moves. The progress
  fill glides with one linear animation per seek / play state. Under Reduce Motion the fill no
  longer shows at full width during the collapse cross-fade.
- **Settings v2.** Glass defaults changed. Saved v1 values that still equal the old default
  move to the new one; hand-tuned values are kept (see below).

### Final token values (`crates/dyn-style`)
| Token | Value |
|---|---|
| `Spring::SMOOTH` (collapse, idle) | 0.38 s, bounce 0 |
| `Spring::SNAPPY` (expand, press release) | 0.42 s, bounce 0.12 |
| `Spring::BOUNCY` (activity pop) | 0.5 s, bounce 0.25 |
| `timing::CONTENT` | out 0.12 s; in 0.30 s after 0.08 s; scale 0.96; blur 6 pt (macOS) |
| `timing::PRESS` | scale 0.92, opacity 0.7, down 0.08 s |
| `timing::REDUCED_FADE` | 0.2 s (Reduce Motion cross-fade) |
| `timing::RIM_FADE` / `RIM_FADE_DELAY` | 0.25 s / 0.05 s (rim, tint, tab highlight, settings fades) |
| `look::RIM` | stops top→bottom (0, 0.55) (0.25, 0.18) (0.75, 0.18) (1, 0.30); width 1 pt |
| `look::RIM_ACCENT_MIX` | 0.30 (accent share; white without media) |
| `look::GLINT` | band 35 % of width (≥ 60 pt), peak 0.6, delay 0.12 s, 0.9 s, tilt 0.35 rad |
| `look::SHADOW` | radius 8, offset y 2, opacity 0.3, fade 0.2 s |
| `look::SOLID_FALLBACK` | (0.08, 0.08, 0.09), opaque |
| Glass defaults (`dyn-settings`) | Liquid, dim 0.40 (Crystal 0.20, Frosted 0.35, Smoked 0.82), rim on, glint on, `rim_intensity` 0.6, shadow on |
| Settings migration v1 → v2 | Liquid + dim 0.55 → 0.40; `rim_intensity` 0.7 → 0.6; any other value kept |

### Tuning
Change the values in `crates/dyn-style` (`spring.rs`, `timing.rs`, `look.rs`) and both apps follow.
The tests there pin the intent (bounds, peak ≤ 0.6, spring ζ), not only the numbers, so update
them alongside. The spec allows springs to move by ±0.08 s / ±0.05 bounce. Glass defaults live
in `crates/dyn-settings/src/config.rs`; if one changes again, bump `CONFIG_VERSION` and extend `migrate`.

### Dev aids
- `DYN_SLOW=5` (macOS): every animation and its delays run 5× slower. `dispatch_after` timers
  that are not tied to an animation are not slowed.
- `DYN_A11Y=motion,transparency` (macOS, either or both): forces Reduce Motion / Reduce
  Transparency on, because the System Settings switches can't be scripted. It can't switch an
  option off.
- `bash scripts/check-windows.sh [clippy|check]` type-checks and lints `app-win` and the
  `dyn-win-*` crates from a Mac (`x86_64-pc-windows-gnu`, no linking). It needs
  `rustup target add x86_64-pc-windows-gnu` and zig as the C compiler: zig on `PATH`, or
  `pip install --user ziglang` (on Homebrew Python, `--break-system-packages`). Status:
  works, clean at the end of this polish. MSVC-only paths (resources, link args) are not covered.

### Hand-check — macOS (owner)
Seen by hand with screenshots (`--demo`, `--fake-notch`, `DYN_SLOW` 1 and 5, `DYN_A11Y`,
release build on a 1× display): expand / collapse, fast reversals, activity pop, tab switch,
Reduce Motion / Transparency, notch black merge, idle CPU 0.0 %. Still to check:
1. Real pointer: hover in and out quickly mid-morph, so the shape reverses with no kink.
   Brushing across the island doesn't open it.
2. Real clicks and drags in Expanded: prev / play / next / tabs / gear shrink and spring back
   (`PressButton` with AppKit's tracking loop); seek drag tracks the pointer; the shelf drop
   target works. Clicks just beside the island reach the app below.
3. White and dark wallpaper: compact and expanded text stay legible; the rim is visible but
   quiet on white.
4. Glint: one soft diagonal pass along the top edge on expand and on a volume HUD pop. It
   should not run down the sides, and further volume steps don't re-sweep. Too subtle to judge
   from 1× stills.
5. Accent rim: with media, the rim is faintly tinted in compact and on the expanded Media page,
   and white on idle, HUD, Shelf / Timer.
6. Real System Settings ▸ Accessibility ▸ Display: Reduce motion and Reduce transparency,
   toggled while the app runs, apply at once and switch back.
7. Lyric line changes at rest (Slide / Wipe): the sliding text stays inside its row and never
   draws outside the island.
8. Real media playing for a few minutes: the progress fill glides without visible jumps on the
   2 Hz tick; idle CPU stays about 0 %.
9. Retina display, `NSVisualEffectView` fallback (macOS < 26) and the Size setting ≠ 1.0. None of
   these were available.

### Hand-check — Windows (owner)
Type-checked only (`check-windows.sh`); never run on Windows.
1. Hover to expand, then leave and come back before it settles. The shape reverses with no kink
   or jump.
2. Shadow: soft, in every glass mode, follows the morph exactly. Check that it draws outside the
   island (LayerVisual `DropShadow` not clipped to its bounds) and whether the 6 DIP float gap
   cuts the top. Check for no dark fringe from the black caster, with blur and with the solid
   fallback; if there is one, use a `CompositionMaskBrush` or an inset caster.
3. Content: outgoing content shrinks a little and fades fast; incoming grows 96 → 100 % about
   the island centre a beat after the shape starts. Compact → Expanded → Compact fast reverses
   with no flash. Text is crisp at rest.
4. Press and hold prev, play/pause, next, each tab and the gear: each shrinks to about 92 %, dims,
   and springs back on release. Dragging off releases it, and dragging back presses it again.
   The tab highlight isn't disturbed.
5. Glint: on expand and when the volume HUD pops in, one soft diagonal band along the top edge
   only, peak about 0.6. Further volume steps don't re-sweep.
6. Accent rim: tinted about 30 % in compact and on the expanded Media page with media, and
   white elsewhere.
7. Studio: Shadow fades in and out (about 0.2 s). Tint preset, glass dim, rim on/off and rim
   intensity fade (about 0.25 s).
8. Pill or idle text width changes and the lyric row toggling: content slides with the shape
   and lands on whole pixels.
9. Settings ▸ Accessibility ▸ Visual effects, while running. Animation effects off: shape
   jumps, content cross-fades about 0.2 s, no glint or bounce, presses only dim; back on
   restores springs. Transparency effects off: solid pill, glass back when on; Energy Saver does
   the same. If the `UISettings` events don't fire, look for a "22nd Dynamic:" line in the log.
10. Corners are still circular (see the section above). Idle CPU stays about 0 %.

### Deferred minors (worth a follow-up)
- **Motion (both):**
  - Shared velocity has the wrong sign for the non-dominant component on a third-shape retarget.
  - macOS: the content pivot uses the final-size centre during expand (≤ 3 pt drift); a
    same-direction request ignores a changed `t`.
- **Windows content / press:**
  - Content clip and glyph sizes snap while the container springs (rare).
  - The velocity `TRACKS` map never shrinks.
  - Under Reduce Motion: an incoming scale pop on a fast toggle; a reversal hitch when the
    content is half-faded; Reduce Motion doesn't cover the lyric slide/wipe, the equalizer or
    the dots fade.
  - The outgoing content's `CenterPoint` drifts 1–2 px.
  - Press opacity is sprung with bounce (clamped).
- **macOS look:**
  - The glint lights the top half including the upper sides. Check by eye (hand-check 4).
  - An animated glass preset change cross-fades the whole `NSGlassEffectView` subtree.
  - `widgets/` and `studio.rs` have their own uncached SF Symbol helpers.
- **Tidy:**
  - Weak or change-detector tests: `switches_can_be_read`, `content_ease`, `press_and_fade`,
    glint / content timing tests that could be const asserts, loose zeta clamp bounds.
  - `timing::CONTENT_OUT` / `CONTENT_IN` / `CONTENT_IN_DELAY` are unused since `CONTENT`; remove them.
  - The controller's `None` branch doesn't reset `Display.rate`.
- **Windows corners:** squircle needs an animatable path (see above).

## Next

1. **Owner hand checks:** the macOS and Windows lists above, then the older gap-fill and Windows
   checklists.
2. Pick from the deferred minors above.
3. Owner: add the DynamicRust entry to `THIRD_PARTY_NOTICES.md`.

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
  `--studio [section]`, `--widget-preview=shelf|timer`, env `DYN_DEBUG=1`, `DYN_SLOW`, `DYN_A11Y` (macOS, see above). Windows debug builds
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
