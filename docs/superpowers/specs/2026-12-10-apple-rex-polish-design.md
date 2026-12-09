# Apple + Rex polish, and ideas from other islands — design (2026-12-10)

Owner direction (2026-12-10): once the DynamicRust gap plan (`plans/2026-12-10-dynamicrust-gap.md`) is merged,
keep developing toward **Apple's Dynamic Island / Liquid Glass feel + Rex's UI**, and take the best ideas from
other dynamic-island apps. Code may be copied from licence-compatible repos (DynamicRust, crest, boring.notch,
Atoll, mew-notch, DynamicNotch, NotchDrop, DynamicNotchKit, Notchmeister, FluentFlyout…); **no attribution
comments in code** — the owner adds licences/credits at the end. Each agent lists what it copied (repo + file) in
its report; the lead collects them in `docs/research/copied-sources.md` for the owner.

Research behind this: `docs/research/2026-12-10-rex-ui.md`, `2026-12-10-apple-island-motion.md` (G1–G16),
`2026-12-10-other-islands.md` (top 15).

Non-negotiables (unchanged): compositor-driven motion, no per-frame CPU loops (CPU work only per event), idle ≈ 0 %
CPU; both platforms; Reduce Motion / Reduce Transparency / High Contrast respected; `scripts/check-macos.sh` green.

## Wave A — backends from other islands (starts now, crates only)

No `app*/src/island.rs` edits; controllers get minimal no-op hooks like earlier backend waves.

| # | Feature | Mac | Win | Source to copy |
|---|---|---|---|---|
| A1 | Download live activity: watch the Downloads folder for partial files (`.crdownload`, `.part`, `.download`, `.opdownload`), emit progress/finish | FSEvents | ReadDirectoryChangesW | crest `downloads.rs`, Atoll |
| A2 | More system events: output device changed, mic mute toggled, battery low (≤20/10 %) / full, charging watts, online/offline | CoreAudio, IOKit, NWPathMonitor | MMDevice, IAudioEndpointVolume (capture), power, NLM | crest, boring.notch |
| A3 | Keep Awake (toggle + "for 1 h") | IOPMAssertion | PowerSetRequest | Atoll / crest |
| A4 | Global hotkey to toggle the island (configurable, default ⌥⌘I / Alt+Win+I) | Carbon RegisterEventHotKey | RegisterHotKey | crest |
| A5 | Weather glance: Open-Meteo, no key, typed city (geocoding API), opt-in, refresh 30 min only while enabled | shared crate `dyn-weather` | same | boring.notch / Atoll |
| A6 | Windows: no double notification — optional per-app "hide Windows' own banner" (HKCU ShowBanner), opt-in, fully restored when turned off; OTP code detection + Copy action on banners | — | dyn-win-notify | crest `banners.rs` |
| A7 | Windows: optional "Replace Windows volume/brightness flyout" (hide native OSD, guard restores it if we crash), opt-in, default off | — | dyn-win-system | crest `osd.rs` |

Testing rule for A6/A7: never leave the owner's machine changed — anything toggled in a live test is restored
before the agent finishes (verify by reading the value back).

## Wave B — Apple + Rex polish (after the DynamicRust final wave merges)

B0 (one agent, shared crates, quick) then B-mac and B-win in parallel (each owns its app folder).

**B0 shared tokens/settings** (`dyn-style`, `dyn-settings`, `dyn-win-studio`, i18n):
- `motion.style` Snappy / Natural (default) / Off (G1, Rex #4). Natural = Apple presets: collapse 0.45 s bounce 0;
  expand 0.5 s / 0.15; pop 0.5 s / 0.3. Snappy = current tokens. Off = 0.2 s fades (= Reduce Motion path).
- Low-power budget flag (G15): under Low Power Mode / Energy Saver → no glint, no pointer specular, bounce 0.
- Shadow/rim curve vs island size (G10): radius 6→24, y 2→10, opacity 0.18→0.35.
- Concentric radius helper + sizes (G9): expanded r 36→42, bubble 30→34.
- Press tokens (G6, G7): glyph 0.90 + highlight disc; island swell 3 %; hold ≥ 0.35 s expands.
- Alert card geometry (G8): ~380×84, dwell 3.5 s, hover pauses; state vocabulary working/blocked/done/error (Rex).
- Digit-roll layout helper (G4), symbol-effect timing table (G5), materialize scale 0.6→1 (G13).
- `motion.specular` toggle (G12, Rex #2).
- **Windows `Period` check**: a test/probe measuring Composition NaturalMotion settle time to decide whether
  `Period` is 1/ω (current) or a full oscillation (MS docs); retune `app-win/src/motion.rs::period` if needed.

**B-mac / B-win** — implement on each platform:
1. Motion style + low-power budget wired to every spring.
2. Shadow/rim that grow with the shape (same spring).
3. Press feedback: glyph shrink + highlight disc + pointer glow; island swell; press-and-hold expands.
4. Rex tab track: recessed track, raised capsule springing between tabs (concentric with the card).
5. Concentric radii / new sizes.
6. Expand = width leads, height drips (separate axis springs; Windows already per-axis).
7. Symbol effects: play/pause replace, bounce on arrival, pulse, wiggle on timer end; Rex attention bounce + shine.
8. Per-digit number roll (timer, volume %, battery %, clock).
9. Pointer-following specular on the rim (per mouse event, ≤ 30 Hz).
10. Alert presentation card + Rex status vocabulary for activities/banners.
11. HUD / alert / bubble materialize from the island.
12. macOS 26 only: `NSGlassEffectContainerView` merge experiment for island + bubble (behind a dev flag).
13. Windows only: blurred content transition (GaussianBlur effect only during the 0.3 s transition) — optional.

## Wave C — UI for Wave A + interaction ideas (after Wave B)

Per platform (B-mac/B-win owners continue): track-change "Up Next" peek; download activity; system-event toasts
(A2) with glyphs; Keep Awake toggle (tray/menu + System page); hotkey + keyboard control while open (←/→ seek ±10 s,
Space play/pause, Esc close, Tab switch pages); weather glance on idle pill / expanded; two-stage hover (bulge,
then open on dwell/click) + Mac trackpad haptics; swipe gestures with rubber-band (open/close, skip, tabs, cycle
activities); open the Shelf when a file drag nears the island; Windows Share sheet for Shelf items.

Later (not scheduled): calendar next-meeting, onboarding/What's New, clipboard history, screen-recording dot,
AI-agent status, notify CLI, per-app mixer, multi-display follow.

## Process

Parallel worktree agents (owner asked), each: TDD for pure logic, clippy `-D warnings`, `cargo check --workspace
--all-targets`, `bash scripts/check-macos.sh`, live run on Windows of its own instance only (never touch the owner's
media/volume/apps; restore `config.json`), merge local `main` before reporting. Lead reviews, merges to `main`,
runs the full suite, pushes. Mac visuals are type-checked only; the owner tests on the Mac.
