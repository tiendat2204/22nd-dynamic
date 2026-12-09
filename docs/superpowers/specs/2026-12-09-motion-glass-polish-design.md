# Motion & glass polish (Apple-first, Rex-inspired) — design

Date: 2026-12-09 · Status: draft for owner approval

## Intent

The island works; it does not yet *feel* premium. The owner wants animation, glass and
smoothness on par with apps they admire (Rex, Apple's own Dynamic Island), on **both** macOS
and Windows. Apple's Human Interface Guidelines and the real Dynamic Island are the primary
reference; Rex (a native Swift terminal with a sampled rim light and Snappy/Natural springs)
is inspiration for glass and rim details only. The result must read as Apple-native, not as
a Rex clone.

## Goals

1. **One source of visual truth.** A new pure-data crate `crates/dyn-style` holds every
   spring, timing, layout size, text role, colour and rim/glint/shadow recipe. `app/` and
   `app-win/` keep only adapters (CASpringAnimation / NaturalMotion math, y-flip, font
   lookup). Tuning one number changes both apps.
2. **Everything moves together.** Glass, dim/black layer, rim, shadow and content follow the
   shape's spring. Nothing snaps to the target frame while the shape is still moving.
3. **Apple-feel springs.** Three presets, perceptual-duration + bounce like SwiftUI:
   - `smooth` (collapse, settle): ~0.38 s, bounce 0
   - `snappy` (expand): ~0.42 s, bounce ~0.12
   - `bouncy` (activity pop, Dynamic-Island-style): ~0.5 s, bounce ~0.25
   Interrupting a spring keeps the presentation value; macOS also carries velocity where
   CASpringAnimation allows (`initialVelocity`); Windows carries what NaturalMotion allows.
4. **Content transitions like iOS.** Outgoing content fades + scales to ~0.96 with a small
   blur; incoming does the reverse, timed off the shape spring (not fixed delays).
5. **Lighter, truer glass.** macOS 26: `NSGlassEffectView` gets its own continuous
   `cornerRadius` matching the shape (so Liquid Glass keeps its edge lensing); default tint
   and dim are reduced so the glass reads as glass, while staying legible over bright
   wallpapers. Older macOS and Windows keep their current materials with tuned tint.
6. **Better rim light (Rex-inspired, Apple-restrained).** Rim colour follows the existing
   `Accent` setting (named colour, or artwork colour when `AlbumArt`), mixed ~70% toward
   white so it is a tint, not a coloured border. When the island shows no media (clock,
   timer, HUD) the rim is neutral white. Top/bottom brightest, sides ~0.6; default strength
   0.6. Glint becomes a soft diagonal sweep, peak ≤ 0.6, only along the top edge, fired on
   expand and on a new activity (as today).
7. **Shadow that belongs.** Shadow path uses the same continuous-corner shape and corner mask
   as the body, and its opacity animates. Windows gets a drop shadow (it has none today and
   ignores `glass.shadow`).
8. **Continuous corners on Windows.** Replace the circular rounded-rect clip with a squircle
   path geometry so both apps have the same corner shape.
9. **Small life.** Progress bar animates linearly between ticks (no 0.5 s steps); media
   buttons and tabs get hover/press feedback (opacity + ~0.92 scale on press, spring back);
   settings changes (rim, tint, dim, tab highlight) animate instead of jumping.
10. **Accessibility.** Respect Reduce Motion (macOS `accessibilityDisplayShouldReduceMotion`,
    Windows `UISettings.AnimationsEnabled`): springs become short cross-fades, no glint, no
    bounce. Respect Reduce Transparency (macOS) by falling back to the solid material, and the Windows "Transparency effects" switch the same way.

## Non-goals

- No screen-capture based rim sampling (would need Screen Recording permission).
- No new features, tabs or widgets; no Studio window redesign (Studio may read new tokens).
- No big layout change: sizes stay close to today's; only small paddings/type tweaks.
- No Linux work.

## Anti-goals (failure even if it "works")

- Looks like Rex rather than Apple: coloured heavy rims, monochrome terminal palette, bouncy
  everything.
- Idle CPU rises above today's ~0%, or animations run per-frame on the CPU/main thread.
- Notch black-merge on notched Macs regresses (compact must stay pure black and merge).
- Text becomes harder to read over bright wallpapers.
- macOS and Windows drift apart again (values duplicated outside `dyn-style`).

## Constraints

- Animations stay on the render server / compositor (Core Animation, Windows.UI.Composition).
  No CADisplayLink / per-frame timers for island motion.
- macOS 14+ (NSVisualEffectView fallback) and macOS 26 Liquid Glass; Windows 11.
- Existing settings (`glass` presets, `rim_intensity`, `glass_dim`, `shadow`, lyric
  `transition_speed`) keep working; defaults may change.
- `dyn-style` is platform-neutral: no `cfg(target_os)`, no objc2/windows types, unit-tested.
- GPL-3.0; no code from Rex (closed source) — only observed values as inspiration.

## Approaches considered

| | Approach | Trade-off |
|---|---|---|
| **A (chosen)** | Shared `dyn-style` token crate first, then polish both apps against it | First step is a refactor with no visible change; afterwards one tuning point, no drift |
| B | Polish macOS `app/` directly, port to Windows later | Fastest visible result; Windows lags, values stay hand-copied |
| C | Fix each weakness in place, no restructuring | Least risk; never reaches a coherent "one system" feel |

Owner picked A on 2026-12-09, with the instruction to stay Apple-first and not over-style
toward Rex.

## Decided

- Approach A, `dyn-style` crate, Apple HIG / Dynamic Island as primary reference.
- Rim colour from the `Accent` setting (owner chose option 1 on 2026-12-09): ~30% accent
  over white; neutral white when no media is shown. Never from the screen behind.

Builder's calls (made by Claude after the builder check; owner may override):
- **Settings migration:** bump the config version; saved `dim` / `rim_intensity` (and any
  other changed default) that still equal the *old* default move to the new default;
  hand-tuned values are kept. This makes the new look visible on existing installs.
- **`rim_intensity` slider** keeps its meaning and range; only its default becomes 0.6.
- **Transition blur** is macOS only; Windows uses fade + scale (no effect brushes), to keep
  text crisp and GPU cost flat.
- **Glint** fires on expand and on a new activity, as the setting's doc says today.
- **`lyrics.transition_speed`** scales lyric transitions only, not the new springs/fades.
- **Windows** follows the system "Transparency effects" switch
  (`UISettings.AdvancedEffectsEnabled`) the way macOS follows Reduce Transparency.
- Work on `main`, verified by hand on this Mac (owner allowed launching the app); Windows
  verified by CI build/tests + owner's hand check later.

## Order of work

1. `dyn-style` crate: move spring presets, mode→spring map, layout (`app-win/src/layout.rs`
   is already pure and tested), fade/transition/equalizer timings, rim/glint/shadow specs,
   text roles, colours. Both apps read from it. Behaviour unchanged (tests prove it).
2. macOS motion: glass/black/rim/shadow/content follow the spring; velocity carry; content
   scale+blur transitions; shadow path + animated opacity; fix implicit actions on glint/dots.
3. macOS glass + rim + glint retune; Reduce Motion / Reduce Transparency.
4. macOS small life: progress interpolation, button/tab press feedback, animated settings.
5. Windows parity for 2–4: content springs, squircle clip, drop shadow, animated settings,
   press feedback, `AnimationsEnabled`.
6. Hand pass on macOS (notch + floating, slow-animation check), then update HANDOFF.

## Left to the builder

- Exact tuned numbers (spring durations/bounce, tint/dim alpha, rim strength, blur radius),
  chosen by eye within the ranges above; record final values in `dyn-style`.
- How to express squircle geometry on Windows (path builder vs. approximation).
- Whether content follows the shape by springing frames or by a scale transform on a
  container, per platform — whichever keeps text crisp.
- Test strategy for `dyn-style` (pure unit tests) and for adapters (existing tests stay green).
