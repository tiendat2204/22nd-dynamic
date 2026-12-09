# Motion & Glass Polish Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make the island feel Apple-native and premium on macOS and Windows — everything moves together on interruptible springs, lighter glass, accent-tinted rim, real shadow — tuned from one shared token crate.

**Architecture:** New pure-data crate `crates/dyn-style` owns every spring, timing, layout size, text role, colour and rim/glint/shadow recipe, plus the analytic spring maths used to carry velocity when a spring is retargeted. `app/` (Core Animation) and `app-win/` (Windows.UI.Composition) become adapters that read tokens and hand all motion to the render server / compositor. Settings get a v2 migration so existing installs see the new defaults.

**Tech Stack:** Rust 2021 workspace; objc2 0.6 / objc2-quartz-core (CASpringAnimation, CABasicAnimation, CIFilter blur); windows 0.62 (SpringScalarNaturalMotionAnimation, DropShadow, CompositionPathGeometry, UISettings).

**Spec:** `docs/superpowers/specs/2026-12-09-motion-glass-polish-design.md`

## Global Constraints

- Apple HIG / real Dynamic Island is the primary reference; Rex only inspires rim/glass. Must not read as a Rex clone.
- Animations run on the render server / compositor only. No CADisplayLink, no per-frame timers, no per-frame path rebuilds for island motion. Idle CPU stays ~0%.
- `dyn-style`: no `cfg(target_os)`, no objc2/windows types, unit-tested. Values outside it may not be duplicated between `app/` and `app-win/`.
- Springs (final): `SMOOTH` 0.38 s / bounce 0 (collapse), `SNAPPY` 0.42 s / 0.12 (expand), `BOUNCY` 0.5 s / 0.25 (activity). Tune by eye within ±0.08 s / ±0.05 bounce; record final values in `dyn-style`.
- Content transition scale 0.96; blur macOS only.
- Rim: accent mixed 70% toward white (30% accent); neutral white when no media shown; sides 0.6 of top/bottom; default `rim_intensity` 0.6. Glint: diagonal, peak ≤ 0.6, top edge only, on expand and new activity.
- Press feedback scale 0.92, spring back with `SNAPPY`.
- Reduce Motion (macOS `accessibilityDisplayShouldReduceMotion`, Windows `UISettings.AnimationsEnabled == false`): springs → short cross-fades, no glint, no bounce. Reduce Transparency (macOS) / "Transparency effects" off (Windows `AdvancedEffectsEnabled == false`): solid material.
- Settings: config version 1 → 2; saved values equal to the old default move to the new default; hand-tuned values kept. `rim_intensity` keeps meaning and range. `lyrics.transition_speed` scales lyric transitions only.
- Notch Macs: compact/idle stays pure black and merges with the hardware notch.
- macOS 14+ (NSVisualEffectView fallback), macOS 26 Liquid Glass; Windows 11.
- Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Work on `main`; do not push.
- Use `rtk proxy cargo …` when raw cargo output is needed (the rtk hook summarises it).

## Review Focus

1. **Hover in → out → in within 150 ms** (retarget mid-spring): no jump, no velocity reversal snap; the shape continues from where it is. → velocity tests in Task 1, hand check in Task 9.
2. **Notched Mac, compact/idle:** stays pure black and merged after the glass/rim/shadow changes (`--fake-notch`). → Task 5 step, Task 9.
3. **Reduce Motion toggled while the app runs:** next transition uses fades, without restart. → Task 5 / Task 8 observer steps.
4. **Config files:** v1 file with untouched defaults migrates; v1 with hand-tuned `dim` 0.3 keeps 0.3; a v2 file is never re-migrated; a garbage file still yields defaults. → Task 2 tests.
5. **Legibility on a white wallpaper with lighter glass:** Liquid total darkening stays ≥ 0.45 on both platforms. → Task 1 `liquid_darkening_floor` test.

---

### Task 0: Windows type-check from macOS

**Files:**
- Create: `scripts/check-windows.sh`

**Interfaces:**
- Produces: `bash scripts/check-windows.sh` → runs `cargo clippy -p app-win -p dyn-win-media -p dyn-win-system -p dyn-win-studio --target x86_64-pc-windows-gnu -- -D warnings` with zig as the C compiler. Used as the Windows gate by Tasks 1, 7, 8.

- [ ] **Step 1:** `python3 -m pip install --user ziglang` (same tool `scripts/check-macos.sh` uses). Mirror that script: set `CC_x86_64_pc_windows_gnu` / `AR_x86_64_pc_windows_gnu` to wrappers calling `python3 -m ziglang cc -target x86_64-windows-gnu` / `ar`.
- [ ] **Step 2:** Run `bash scripts/check-windows.sh` on current `main`. Expected: exits 0, or fails only on a build script that needs a Windows SDK tool (`embed-resource` → `rc.exe`). If so, set `EMBED_RESOURCE_SKIP`-style env or skip via `--cfg` only for this check; document the limitation at the top of the script.
- [ ] **Step 3:** If no zig route works within ~20 minutes, stop: write in the script header that Windows is verified only by CI/owner, and continue. Commit `chore: type-check Windows crates from macOS`.

### Task 1: `dyn-style` token crate (no visible change)

**Files:**
- Create: `crates/dyn-style/Cargo.toml` (deps: `dyn-settings` for `PillWidth`/`Glass`/`Accent`), `crates/dyn-style/src/lib.rs`, `src/spring.rs`, `src/timing.rs`, `src/look.rs`, `src/text.rs`, `src/layout.rs` (moved), `src/glass.rs` (moved)
- Move: `app-win/src/layout.rs` → `crates/dyn-style/src/layout.rs` (keep its tests); `app-win/src/defaults.rs` `GlassLook` + `TINT_ALPHA_SCALE` → `crates/dyn-style/src/glass.rs`
- Modify: `Cargo.toml` (workspace dep), `app/Cargo.toml`, `app-win/Cargo.toml`, `app/src/motion.rs:22-45`, `app-win/src/motion.rs:52-76`, `app/src/island.rs` (constants `:75-85`, rim stops `:348-374`, glint `:405-441`, shadow `:574-577,:886-891`, fonts `:613-739`, fade/transition timings `:1129,:1150,:1252,:1484,:1654`, equalizer `:1695`), `app/src/widgets/mod.rs:32`, `app-win/src/island.rs`, `app-win/src/compose.rs:182-216`, `app-win/src/transition.rs`

**Interfaces:**
- Produces (all `pub`, re-exported at crate root):
  - `struct Spring { duration: f64, bounce: f64 }` with consts `SMOOTH`, `SNAPPY`, `BOUNCY` — **in this task keep today's values (0.5/0, 0.5/0.15, 0.5/0.3)**; Task 3 changes them.
  - `Spring::omega(self) -> f64` (= 2π/duration), `Spring::zeta(self) -> f64` (1−b, or 1/(1+b) for b<0)
  - `Spring::state_at(self, t: f64, from: f64, to: f64, v0: f64) -> (f64 /*pos*/, f64 /*vel per s*/)` — analytic damped-oscillator solution (under-, critically and over-damped branches).
  - `struct SpringTrack { spring: Spring, start: f64 /*secs*/, from: f64, to: f64, v0: f64 }` with `fn retarget(&self, now: f64, new_to: f64, spring: Spring) -> SpringTrack` (from = current pos, v0 = current vel) and `fn initial_velocity_ratio(&self) -> f64` (= v0 / (to − from), 0 when distance ≈ 0 — the unit CASpringAnimation.initialVelocity wants).
  - `enum Motion { Spring(Spring), Fade { duration: f64 } }`, `fn motion(spring: Spring, reduce_motion: bool) -> Motion` (reduce → `Fade { duration: 0.2 }`).
  - `mod timing`: `CONTENT_OUT: f64 = 0.10`, `CONTENT_IN: f64 = 0.28`, `CONTENT_IN_DELAY: f64 = 0.10`, `BLACK_FADE: f64 = 0.22`, `BLACK_FADE_DELAY: f64 = 0.12`, `RIM_FADE: f64 = 0.25`, `PAGE_IN: f64 = 0.22`, `PAGE_OUT: f64 = 0.08`, `BUBBLE_IN/OUT`, `DOTS`, `SUSPEND`, `TEXT_TRANSITION: f64 = 0.32`, `EQ_PERIODS: [f64; 4]`, `fn text_transition(speed: f64) -> f64` (moved from `app-win/src/transition.rs`). Values = today's.
  - `mod look`: `struct RimSpec { stops: [(f64 /*pos 0=top*/, f64 /*alpha*/); 4], width: f64 }` + `const RIM: RimSpec` (today's stops, top-first order); `struct GlintSpec { band_ratio: f64, band_min: f64, peak: f64, delay: f64, duration: f64, tilt: f64 }` + `const GLINT` (today: 0.35, 60, 0.95, 0.12, 0.9, tilt 0); `struct ShadowSpec { radius: f64, offset_y: f64 /*down positive*/, opacity: f64, fade: f64 }` + `const SHADOW` (8, 2, 0.3, 0.2); `fn rim_color(accent: Option<(f64,f64,f64)>, showing_media: bool) -> (f64,f64,f64)` (returns white in this task; Task 5 implements the 30% mix); `TIMER_ORANGE`, `LYRIC_ACCENT_MIX: f64 = 0.35`, `SOLID_FALLBACK`.
  - `mod text`: `enum TextRole { Clock, Compact, Title, Artist, Source, Times, Lyric, Activity }`, `struct TextStyle { size: f64, weight: Weight, alpha: f64, mono_digits: bool }`, `enum Weight { Regular, Medium, Semibold }`, `fn style(role: TextRole) -> TextStyle` with today's values (title 15 semibold .96, artist 13 medium .6, source 11 regular .45, times 11 mono .55, clock 12 mono .9, compact 12 medium .9, lyric 13 semibold .85, activity 12 semibold .9).
  - `mod layout`: everything now in `app-win/src/layout.rs` (Mode, Page, Rect, SizeInput, sizes, rects, ProgressPlan…), plus `const EXPANDED`, `PANEL`, `TAB_ROW`, `LYRIC_ROW`, `BUBBLE`, `FLOAT_GAP`. `Mode::spring()` returns `dyn_style::Spring`.
  - `mod glass`: `GlassLook::from_settings(&Glass)`, `TINT_ALPHA_SCALE`, `fn darkening(&GlassLook) -> f32` (no longer test-only).
- Adapters: `app/src/motion.rs` and `app-win/src/motion.rs` keep only platform code (`Spring::make` → free fn `ca_spring(spring, key)`, `natural_motion`) and use `dyn_style::Spring`. macOS notch-specific size math stays in `app/src/island.rs` but uses the `dyn_style::layout` constants.

- [ ] **Step 1: Write failing tests** in `crates/dyn-style/src/spring.rs`:
  - `state_at_starts_at_from`: `state_at(0.0, 10.0, 20.0, 0.0) == (10.0, 0.0)` for all three presets.
  - `state_at_settles`: for each preset, `|pos − to| < 0.01·|to−from|` at `t = 1.2 * duration` and `|vel| < 0.05·|to−from|/duration`.
  - `smooth_never_overshoots`: sample t in 0..1 s step 1 ms, `pos <= to + 1e-9` for `SMOOTH`, from 0 to 1.
  - `bouncy_overshoots`: max pos over 0..1 s > 1.0 for `BOUNCY`.
  - `retarget_keeps_position_and_velocity`: track SNAPPY 0→100 started at 0; at now=0.1 retarget to 0; new track's `from` equals old pos at 0.1 (±1e-9) and `v0` equals old vel at 0.1 (±1e-9).
  - `initial_velocity_ratio_zero_distance`: track with `to == from` → `0.0`.
  - `reduce_motion_is_fade`: `motion(Spring::BOUNCY, true) == Motion::Fade { duration: 0.2 }`; `motion(s, false) == Motion::Spring(s)`.
  - In `glass.rs`: `liquid_darkening_floor`: `darkening(&GlassLook::from_settings(&Glass::default())) >= 0.45`.
- [ ] **Step 2:** `cargo test -p dyn-style` → fails to compile (crate missing pieces).
- [ ] **Step 3:** Create crate, move `layout.rs` / `GlassLook` with their tests, implement `spring.rs`, add `timing`, `look`, `text` with today's values.
- [ ] **Step 4:** `cargo test -p dyn-style` → all pass (moved layout tests included).
- [ ] **Step 5:** Point both apps at `dyn-style`; delete the duplicated constants/presets in `app/` and `app-win/`. Run `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `bash scripts/check-windows.sh` (if Task 0 succeeded). Expected: all green; test count ≥ 314 + new.
- [ ] **Step 6:** Launch `target/release/22nd-dynamic` (build `-p twentysecond-dynamic --release`), hover in/out: looks identical to before. Quit it (kill the app and the `mediaremote-adapter.pl` helper).
- [ ] **Step 7:** Commit `refactor: shared dyn-style tokens for motion, layout, text and glass`.

### Task 2: Settings v2 — lighter defaults + migration

**Files:**
- Modify: `crates/dyn-settings/src/config.rs:19,36-55,70-79,394-440`

**Interfaces:**
- Produces: `CONFIG_VERSION = 2`; `GlassPreset::Liquid.default_dim() == 0.40`; `GlassPreset::Liquid.tint().3 == 0.70`; `Glass::default().rim_intensity == 0.6`; `fn migrate(c: &mut Config, from_version: u32)` (private) called in `from_json` **before** `clamp()` (clamp overwrites `version`).

- [ ] **Step 1: Failing tests** in `config.rs` tests:
  - `v1_defaults_migrate`: JSON `{"version":1,"glass":{"preset":"liquid","dim":0.55,"rim_intensity":0.7}}` → `dim == 0.40`, `rim_intensity == 0.6`, `version == 2`.
  - `v1_hand_tuned_kept`: same with `dim: 0.3, rim_intensity: 0.9` → unchanged.
  - `v1_other_preset_dim_kept`: `preset: "smoked", dim: 0.82` → `0.82`.
  - `v2_not_remigrated`: `{"version":2,"glass":{"dim":0.55}}` → `0.55`.
  - `missing_version_is_v1`: no `version` key with `dim 0.55` → `0.40`.
  - existing `garbage → default` test still passes.
- [ ] **Step 2:** `cargo test -p dyn-settings` → new tests fail.
- [ ] **Step 3:** Implement: read raw `version` from the JSON `Value` (absent → 1); after `lenient`, if `< 2` replace values exactly equal (`== `, they were serialised verbatim) to old defaults (Liquid dim 0.55, rim 0.7). Update new defaults. Update `crates/dyn-style` `liquid_darkening_floor` still ≥ 0.45 on Windows (0.70·0.15 tint, 0.40 dim → ≈0.46); if it drops below, raise Liquid dim to 0.42 and note it.
- [ ] **Step 4:** `cargo test --workspace` → pass.
- [ ] **Step 5:** Commit `feat(settings): v2 — lighter Liquid glass and rim defaults, migrate untouched values`.

### Task 3: macOS — everything follows the spring, velocity carried, Apple spring values

**Files:**
- Modify: `crates/dyn-style/src/spring.rs` (final preset values), `app/src/motion.rs`, `app/src/island.rs` (`apply` `:1100-1160`, glass/black `:587-609`, rim container `:388-404`, shadow `:574-577,:882-891`, glint `:414`, dots `:1228-1235`)

**Interfaces:**
- Consumes: `Spring`, `SpringTrack`, `ShadowSpec`, `timing::*` from Task 1.
- Produces: `motion::spring_change(layer, spring, frame, radius)` keeps its signature but internally keeps a per-layer-key `SpringTrack` table (`HashMap<(usize /*layer ptr*/, &'static str), SpringTrack>` on the main thread, time from `CACurrentMediaTime`) and sets `initialVelocity = track.initial_velocity_ratio()`. `motion::fade_opacity(layer, to, duration, delay)` for animated opacity.

- [ ] **Step 1:** Set presets to `SMOOTH 0.38/0`, `SNAPPY 0.42/0.12`, `BOUNCY 0.5/0.25`; update the preset test and `app-win` NaturalMotion period test values (period = d/2π ticks: 0.38→604 789, 0.42→668 451, 0.5→795 775).
- [ ] **Step 2:** `cargo test -p dyn-style -p app-win` → pass after updating expected values.
- [ ] **Step 3:** In `apply`: glass view, black layer, rim container/edge/mask, shadow path, content container frames all go through `spring_change` with the mode's spring (no `setFrame` inside the disabled-actions block for these). Content stays pixel-aligned at rest (snap final frames to backing scale).
- [ ] **Step 4:** Shadow: `shadowPath` built from a continuous-corner path with the same `maskedCorners` as the body (bottom-only on notch); opacity animated with `ShadowSpec.fade`; drop the dead radius 12 / offset −3 at `:575-576`.
- [ ] **Step 5:** Disable implicit actions on glint and dot layers (`setActions` with `NSNull` for `position`, `bounds`, `hidden`, `opacity`, or wrap in `CATransaction.setDisableActions(true)`).
- [ ] **Step 6:** `cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` → green.
- [ ] **Step 7: Hand check** (release build, both floating and `--fake-notch`): with Debug ▸ Slow Animations unavailable, temporarily multiply durations ×5 via an env var `DYN_SLOW=5` read in `motion.rs` (keep it; documented, debug-only effect). Verify: no gap between shape and glass during collapse; hover in/out/in within 150 ms continues smoothly; notch compact is pure black and merged.
- [ ] **Step 8:** Commit `feat(mac): glass, rim, shadow and content follow the spring; carry velocity`.

### Task 4: macOS — iOS-style content transitions

**Files:**
- Modify: `crates/dyn-style/src/timing.rs`, `app/src/motion.rs`, `app/src/island.rs:1140-1160` (content crossfade), `:1484` (page fade)

**Interfaces:**
- Produces: `dyn_style::timing::ContentTransition { out_duration: 0.12, in_duration: 0.30, in_delay: 0.08, scale: 0.96, blur: 6.0 }` const `CONTENT`; `motion::content_out(layer, &ContentTransition)` and `motion::content_in(layer, &ContentTransition)` (opacity + `transform.scale` + `filters` CIGaussianBlur `inputRadius`, all in one `CAAnimationGroup`; blur removed from `filters` on completion so text stays crisp at rest).

- [ ] **Step 1:** Test in `dyn-style`: `content_in_ends_before_spring_settles`: `CONTENT.in_delay + CONTENT.in_duration <= Spring::SNAPPY.duration * 1.0 + 0.05`.
- [ ] **Step 2:** Implement the group animations; replace the old `fade()` calls for content and pages. Reduce Motion path (Task 5) will skip scale/blur.
- [ ] **Step 3:** clippy + tests green; hand check with `DYN_SLOW=5`: outgoing shrinks/blurs, incoming grows in, text sharp at rest; idle CPU in Activity Monitor ~0% after 5 s.
- [ ] **Step 4:** Commit `feat(mac): content transitions fade, scale and blur with the spring`.

### Task 5: macOS — glass, rim, glint retune + Reduce Motion / Transparency

**Files:**
- Modify: `crates/dyn-style/src/look.rs`, `app/src/island.rs:331-443` (rim/glint), `:587-609` (glass), `app/src/app.rs` or controller (accessibility observer)
- Create: `app/src/accessibility.rs`

**Interfaces:**
- Produces: `look::rim_color(accent, showing_media)` = `mix(accent, WHITE, 0.70)` when `showing_media && accent.is_some()`, else white; `look::RIM` new stops `[(0.0, 0.55), (0.25, 0.18), (0.75, 0.18), (1.0, 0.30)]` (sides = 0.6 × bottom); `look::GLINT` new `{ peak: 0.6, tilt: 0.35, … }`; `accessibility::reduce_motion() -> bool`, `accessibility::reduce_transparency() -> bool`, and an observer on `NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification` that re-applies the current state.
- Consumes: the resolved accent already passed around as `accent: Option<rgb>` in `island.rs` (from `Accent::rgb()` or artwork tint).

- [ ] **Step 1: Tests** in `look.rs`: `rim_color_white_without_media` (`rim_color(Some((1.,0.,0.)), false) == (1.,1.,1.)`), `rim_color_mixes_30_percent` (`rim_color(Some((1.,0.,0.)), true) == (1.0, 0.7, 0.7)`), `rim_sides_are_60_percent` (`RIM.stops[1].1 == 0.6 * RIM.stops[3].1`), `glint_peak_capped` (`GLINT.peak <= 0.6`).
- [ ] **Step 2:** `cargo test -p dyn-style` → fail, implement, pass.
- [ ] **Step 3:** Glass: on macOS 26 set `NSGlassEffectView.cornerRadius` to the shape radius (spring it with the body) and use continuous corners; keep body clipping only for the NSVisualEffectView fallback. Rim colours from `rim_color`; animate colour changes over `RIM_FADE`. Glint: tilted gradient (`startPoint`/`endPoint` by `tilt`), masked to the top edge only (mask = rim mask ∩ top half), fired on expand and new activity.
- [ ] **Step 4:** Reduce Motion: every `spring_change` goes through `dyn_style::motion(spring, reduce_motion())`; `Fade` → set final frame without animation and cross-fade content over the duration; no glint. Reduce Transparency: use the solid fallback colour instead of glass. Both re-applied live from the observer.
- [ ] **Step 5:** clippy + tests green. Hand check: Blue accent → faint blue rim while media plays, white on clock; toggle System Settings ▸ Accessibility ▸ Display ▸ Reduce motion / Reduce transparency while running → next transition obeys; `--fake-notch` compact still pure black (rim/glass hidden in black state as today).
- [ ] **Step 6:** Commit `feat(mac): Liquid Glass edge, accent rim, softer diagonal glint, accessibility`.

### Task 6: macOS — small life

**Files:**
- Modify: `app/src/island.rs:1437-1450` (progress), `:1327` (tab tint), `:516-518` (preset changes), media button / tab hit handling (find via `layout::Control` use in `app/src/island.rs` / `app/src/controller.rs`)

**Interfaces:**
- Consumes: `dyn_style::layout::ProgressPlan` (already used by Windows) for linear progress.
- Produces: `motion::press(layer, down: bool)` — down: scale to 0.92 + opacity 0.7 over 0.08 s ease-out; up: `SNAPPY` spring back to 1.

- [ ] **Step 1:** Progress: animate the fill linearly to the next tick's value using `ProgressPlan` (same plan as Windows) instead of stepping every 0.5 s; paused → no animation.
- [ ] **Step 2:** Press feedback on prev/play/next and tabs; tab highlight colour and settings-driven tint/dim/rim changes animate over `RIM_FADE`.
- [ ] **Step 3:** Cache SF Symbol images by (name, size, weight) instead of rebuilding each render (`island.rs:1421,1461`).
- [ ] **Step 4:** clippy + tests green; hand check: progress glides, buttons press, changing preset in Studio cross-fades; Activity Monitor idle ~0% CPU.
- [ ] **Step 5:** Commit `feat(mac): gliding progress, press feedback, animated settings`.

### Task 7: Windows — springs everywhere, velocity, drop shadow, animated settings

**Files:**
- Modify: `app-win/src/motion.rs`, `app-win/src/compose.rs:58-75,151-216,296-313`, `app-win/src/island.rs:159,1196,1211-1215,1297,1342-1347`

**Interfaces:**
- Consumes: `Spring`, `SpringTrack`, `ShadowSpec`, `RIM`, `GLINT`, `rim_color` from `dyn-style`.
- Produces: `motion::spring_to` sets `InitialVelocity` from a `SpringTrack` table keyed by (visual ptr, property) — NaturalMotion `InitialVelocity` is in units/s, so pass `v0` directly; `compose::set_shadow(enabled)` using a `DropShadow` on a `LayerVisual` that hosts the shape (BlurRadius = 2 × `SHADOW.radius`, Offset y = `SHADOW.offset_y`, Opacity spring/fade), honouring `glass.shadow`.

- [ ] **Step 1:** Content rects (`frame()` at `island.rs:159`, `:1196`) spring `Offset`/`Size` with the mode spring instead of `Set*`; snap final values to device pixels.
- [ ] **Step 2:** Drop shadow following the shape springs; settings changes (rim on/off + intensity, tint, dim, tab highlight) animate with `ScalarKeyFrameAnimation`/`ColorKeyFrameAnimation` over `RIM_FADE`; rim colour from `rim_color`; rim stops and diagonal top-edge glint from `RIM` / `GLINT`.
- [ ] **Step 3:** `cargo test --workspace` (layout/glass tests are in `dyn-style`, run on macOS) + `bash scripts/check-windows.sh` → green (or note "Windows unverified" if Task 0 fell back).
- [ ] **Step 4:** Commit `feat(win): springs for content, velocity carry, drop shadow, animated settings`.

### Task 8: Windows — transitions, press, accessibility, corners

**Files:**
- Modify: `app-win/src/island.rs:177-191,1163,1200`, `app-win/src/input.rs` (press), `app-win/src/compose.rs:95-113,151-153`
- Create: `app-win/src/accessibility.rs`

**Interfaces:**
- Consumes: `timing::CONTENT` (scale and timings; `blur` ignored on Windows), `motion(spring, reduce)`.
- Produces: `accessibility::animations_enabled() -> bool`, `accessibility::transparency_enabled() -> bool` (`UISettings`), with `AnimationsEnabledChanged`/`AdvancedEffectsEnabledChanged` handlers re-applying state.

- [ ] **Step 1:** Content out/in: opacity + `Scale` (centre point set) with `CONTENT` timings, cubic ease-out (0.2, 0, 0, 1).
- [ ] **Step 2:** Press feedback on `Control::{Prev, Toggle, Next}` and tabs: `Scale` 0.92 + opacity 0.7 on down, `SNAPPY` spring back on up.
- [ ] **Step 3:** Accessibility: animations off → `Motion::Fade`, no glint; transparency off → solid fallback (reuse the Energy-Saver path at `compose.rs:95-113`).
- [ ] **Step 4:** Corners: try a squircle `CompositionPathGeometry` **only at rest** for `Expanded` (radius 36); during motion keep `CompositionRoundedRectangleGeometry` (animatable). Swap on spring completion (`CompositionScopedBatch::Completed`). If the swap is visible or the D2D `IGeometrySource2D` interop is not workable, keep rounded rects and record that in `docs/HANDOFF.md`.
- [ ] **Step 5:** tests + `check-windows.sh` green. Commit `feat(win): content transitions, press feedback, accessibility, continuous corners at rest`.

### Task 9: Hand pass + handoff

**Files:**
- Modify: `docs/HANDOFF.md`, `README.md` (Liquid Glass / rim description)

- [ ] **Step 1:** macOS release build; check floating and `--fake-notch`, at `DYN_SLOW=1` and `5`: expand/collapse, rapid hover, activity pop, lyrics, tab switch, Reduce Motion/Transparency, white and dark wallpaper legibility, idle CPU ~0%. Fix anything found (own commit each).
- [ ] **Step 2:** HANDOFF: what changed, final token values, Windows hand-check list (shadow, transitions, press, accessibility toggles, corners), and whether `check-windows.sh` works.
- [ ] **Step 3:** `cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` → green. Commit `docs: handoff for motion and glass polish`.

## Parallelism

Task 0 and Task 2 can run alongside Task 1. After Task 1: macOS chain 3 → 4 → 5 → 6 and Windows chain 7 → 8 run in parallel (separate files; both touch `dyn-style` only in Task 3/4/5 — macOS chain owns those edits; Windows chain consumes). Task 9 last.
