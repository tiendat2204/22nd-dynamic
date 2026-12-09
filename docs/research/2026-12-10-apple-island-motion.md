# Apple Dynamic Island + Liquid Glass motion: gap analysis, and the merged Apple + Rex polish list (2026-12-10)

Research only. No code was changed. Companion to `docs/research/2026-12-10-rex-ui.md` (the Rex brief); its item
numbers are quoted as **Rex #n**.

Project priority applies to every recommendation: smooth, and the lightest CPU / GPU / RAM. Everything here runs on
the compositor (Core Animation render server, DWM). The only CPU work allowed is per *event* (state change, mouse
move, key), never per frame.

## 0. Sources and tags

| Tag | Meaning |
|---|---|
| **[hig]** | Apple Human Interface Guidelines, *Live Activities* (`developer.apple.com/design/human-interface-guidelines/live-activities`) and *Materials*. Fetched 2026-12-10. |
| **[doc]** | Apple developer documentation: SwiftUI `Spring` / `Animation`, ActivityKit *Displaying live data with Live Activities*, *Applying Liquid Glass to custom views*, `GlassEffectContainer`, `NSGlassEffectView`, `NSGlassEffectContainerView`, `ContentTransition.numericText(countsDown:)`. |
| **[wwdc]** | WWDC transcripts: WWDC23 10158 *Animate with springs*; WWDC23 10157 *Wind your way through advanced animations in SwiftUI*; WWDC23 10194 *Design dynamic Live Activities*; WWDC25 219 *Meet Liquid Glass*; WWDC25 356 *Get to know the new design system*. |
| **[ms]** | Microsoft Learn: Composition *Spring animations*, *Natural motion animations*, `SpringScalarNaturalMotionAnimation.Period`. |
| **[obs]** | Observed behaviour of the real iPhone island / macOS 26, from memory of using it. Not measured frame by frame. |
| **[inf]** | Inferred or proposed value. Tune by eye. |
| **[mem]** | Known from Apple API surface but not re-verified this session (network to developer.apple.com was flaky). |

The prompt asked for "WWDC22 *Design dynamic Live Activities*". That session is **WWDC23 10194**. WWDC22 had no
island design session; Apple's 2022 material is the HIG page (new 2022-09-23, artwork/specs updated 2022-11-03) and
the *Spotlight on: The Dynamic Island* news article (`developer.apple.com/news/?id=mis6swzt`, qualitative only).

**There are no published frame-by-frame measurements of the island.** Searches found only qualitative write-ups
(uxdesign.cc *Apple's Dynamic Island animations dissected into 4 principles*, paywalled; Daring Fireball's "organic"
description; MacRumors) and community recreations with guessed values (for example a SwiftUI gist using
`spring(response: 0.7, dampingFraction: 0.7)`; web/Flutter "gooey" clones using blur + colour-matrix metaballs).
Apple does not publish the island's own spring constants. All island timing below that is not tagged [hig]/[doc]
is [obs]/[inf]. §6 gives a measurement protocol if the owner wants hard numbers.

---

## 1. What we have today (read from the code)

| Area | Current value / technique | Where |
|---|---|---|
| Springs | SMOOTH 0.38 s / bounce 0 (collapse, idle); SNAPPY 0.42 / 0.12 (expand, press release); BOUNCY 0.5 / 0.25 (activity pop). ζ = 1 − bounce, ω = 2π / d. | `crates/dyn-style/src/spring.rs`, `layout.rs::Mode::spring` |
| macOS spring | `CASpringAnimation(perceptualDuration:bounce:)`, duration = `settlingDuration`; velocity carried via analytic `SpringTrack` → `initialVelocity`; one `Group` springs body, glass, black, rim, clip and content roots. | `app/src/motion.rs` |
| Windows spring | `SpringScalarNaturalMotionAnimation`, `Period = d / 2π` (treated as 1/ω), `DampingRatio = ζ`, per-axis scalars, predicted `InitialVelocity`. | `app-win/src/motion.rs` |
| Content transition | Out 0.12 s, in 0.30 s after 0.08 s, scale 0.96, blur 6 pt **macOS only** (CA `filters` gaussian, removed at rest). | `timing::CONTENT`, `motion.rs::content_in/out` |
| Shared-element morph | Artwork + title FLIP between compact and expanded on the shape spring, content lag 25 ms (1.5 frames). | `dyn-style/src/morph.rs` |
| Press | Scale 0.92, opacity 0.7, down 0.08 s, release SNAPPY. Prev / play / next, tabs, gear. | `timing::PRESS` |
| Attention | Icon scale 1.12 then BOUNCY back, on arrival / kind change. | `timing::ATTENTION` |
| Number change | Whole value pushes out up/down, 0.18 s, coalesced 0.05 s. | `timing::ROLL` |
| Geometry | Idle 110×30, compact 250×34, activity 290×36 (capsules, r = h/2); expanded 420×(178+28[+28+18]) r 36; bubble 30; compact art r 7 (concentric with the cap); expanded art 64 r 14. | `layout.rs` |
| Split | Metaball path (fixed element list) springs the neck between island and bubble; gap 8, neck breaks at 6. Path spring on macOS; Windows has `app-win/src/split.rs`. | `dyn-style/src/split.rs` |
| Glass | macOS 26 `NSGlassEffectView` (own continuous radius at rest), else `NSVisualEffectView`; Windows `HostBackdropBrush` + tint + dim. Rim gradient hairline (accent 30 %), one-pass glint on expand / pop, drop shadow (r 8, y 2, α 0.3). | `glass.rs`, `look.rs` |
| Accessibility | Reduce Motion → 0.2 s fades, no glint/bounce; Reduce Transparency → solid. | `spring.rs::motion`, HANDOFF |

---

## 2. Apple, precisely

### 2.1 Springs (SwiftUI / UIKit / Core Animation)

- **Model** [wwdc 10158]: a spring is a *perceptual* `duration` plus `bounce` (−1…1). Mass 1, stiffness
  `(2π / duration)²`, damping `4π(1 − bounce) / duration` for bounce ≥ 0, i.e. **ζ = 1 − bounce**; negative bounce
  is overdamped (ζ = 1 / (1 + bounce)). Same model as `dyn_style::Spring` (good: no change needed).
- **Presets** [doc]: `Animation.smooth(duration: 0.5, extraBounce: 0)`, `.snappy(duration: 0.5, extraBounce: 0)`,
  `.bouncy(duration: 0.5, extraBounce: 0)` — **all three default to 0.5 s** (declarations read from the docs JSON).
  Bounce: smooth 0; snappy "small amount" = **0.15**; bouncy "higher amount" = **0.3** [mem; WWDC23 10158 demos the
  exact trio `duration 0.5` with bounce 0 / 0.15 / 0.3 and calls 0.15 "brisk", 0.3 "noticeable bounciness"].
- "Be cautious about values higher than around **0.4**" [wwdc 10158].
- **Default spring**: `spring(response: 0.5, dampingFraction: 0.825, blendDuration: 0)` [doc]; since iOS 17,
  `withAnimation {}` with no argument is a spring [wwdc 10158]. `interactiveSpring` = response 0.15, damping 0.86,
  blend 0.25 [mem] — for drag-follow.
- **Retargeting**: "a spring animation uses the velocity it had when it was retargeted as the initial velocity"
  [wwdc 10158]. We already do this on both platforms.
- **Completion**: use the perceptual duration for user-facing follow-ups, not the settling duration [wwdc 10158].
  (Our `morph::settle` waits for full settle to start the marquee — fine, it is not user-blocking.)
- **Keyframes don't retarget** [wwdc 10157]; use springs for anything interactive, keyframes / phases only for
  one-shot attention sequences (e.g. a `LinearKeyframe` hold, then `SpringKeyframe(…, spring: .bouncy)`).

Numbers, ours vs Apple (overshoot = e^(−πζ/√(1−ζ²)); 1 % settle ≈ 6.6–7 / (ζω)):

| | d | bounce | ζ | overshoot | ~settle |
|---|---|---|---|---|---|
| Apple smooth | 0.50 | 0 | 1.00 | 0 | 0.53 s |
| Apple snappy | 0.50 | 0.15 | 0.85 | 0.6 % | 0.63 s |
| Apple bouncy | 0.50 | 0.30 | 0.70 | 4.6 % | 0.76 s |
| ours SMOOTH | 0.38 | 0 | 1.00 | 0 | 0.40 s |
| ours SNAPPY | 0.42 | 0.12 | 0.88 | 0.3 % | 0.51 s |
| ours BOUNCY | 0.50 | 0.25 | 0.75 | 2.8 % | 0.71 s |

Our island is ~20–25 % faster and a bit stiffer than Apple's presets. The real island reads as "a living organism,
with a deliberate elasticity" [wwdc 10194] — visibly softer and more elastic than our current tuning [obs].

### 2.2 Dynamic Island geometry [hig unless tagged]

| Item | Apple value |
|---|---|
| Island corner radius | **44 pt**, "its rounded corner shape matches the TrueDepth camera" (continuous corners) |
| Compact (one activity) | leading + trailing, each 52.33×**36.67** (6.1") / 62.33×36.67 (6.7"); whole island **230 / 250 pt** wide |
| Minimal (two activities) | **36.67–45 × 36.67** — one attached to the island, one **detached, circular or oval** by content width |
| Expanded | **371 / 408 pt** wide × **84–160 pt** tall |
| Expanded height rule | short = "clearly retains a capsule shape with continuous curves"; tall = "rectangular with rounded edges"; **avoid an in-between height** |
| Margins | "even margin … all the way around the edge … including the corners"; nested rounded rect radius = **outer radius − margin** (`ContainerRelativeShape`); nonrounded content: blur it mentally and make the blurred outline concentric |
| Background | black, opaque; no custom background colour |
| Key line | in dark contexts a key line surrounds the island; **tint it to match the content** |
| Text | "large, heavier-weight text — a medium weight or higher" |
| Lock Screen margin | 14 pt (not the island) |

Our compact 250×34 already matches Apple's 250×36.67 class. Our bubble (30) is smaller than Apple's minimal (36.67,
i.e. the island height). Our expanded radius 36 is softer than Apple's 44 at a similar height (206 vs ≤ 160).

### 2.3 Presentations and behaviour

- **Compact** when one activity runs; **minimal** (attached + detached circle) when two run [hig]. Multiple sessions in
  one compact: "tick between the display of them" [wwdc 10194].
- **Tap** opens the app at the right scene; **touch and hold** shows the expanded presentation [hig].
- **Alerts**: an update with an alert configuration lights the screen, plays a sound and **shows the expanded
  presentation in the island** (banner on devices without one) [hig, doc]. Prefer "expand the island to present that
  information" over a push [wwdc 10194]. The island removes an activity **immediately** when it ends [hig].
- **Swipe** [obs]: a horizontal swipe on the island hides the activity (collapses to the camera pill or minimal); a
  swipe the other way brings it back.
- **Press** [obs]: the island swells slightly under the finger before it opens or expands; the release springs.
- "The app swoops up into the Dynamic Island" on leaving the app [wwdc 10194] — the island *absorbs* things.

### 2.4 Content motion

- **Max 2 s** for system and custom animations in Live Activities, besides the extend/contract transition [hig].
  No animation on Always-On reduced luminance [hig, doc].
- In Live Activities the system **ignores your animation modifiers and uses system timing**. "Text views animate
  content changes with **blurred content transitions**, and the system animates content transitions for images and
  SF Symbols. … views fade in and out" when added/removed [doc].
- Allowed vocabulary: **content replace** (default), **numeric text** for counts, custom transitions from **scale,
  opacity and movement** [hig].
- "Animate existing elements to their new positions rather than removing them and animating them back in"; to avoid
  collisions, fade out and re-enter instead; in lists move only the moved item, fade the rest [hig].
- `numericText(countsDown:)`: "a nonstandard transition tailored to numeric characters that count up or down" [doc].
  Visible behaviour [obs]: only changed digits move; each changed digit slides vertically (up when counting up)
  with a blur and a slight scale, monospaced digits keep the row from jittering, a short right-to-left stagger.
- **Shape leads, content follows** [obs]: on expand the black shape starts first, compact content blurs and shrinks
  out almost at once, expanded content blurs/scales in while the shape is still overshooting. On collapse the
  expanded content leaves first and compact content resolves near the end.
- **Axis stagger** [obs/inf]: expand reads as "widen, then drip down" — the height lags the width slightly; collapse
  reverses (height retracts first). This is a large part of the "organic" feel.
- **Shadow** [obs]: the expanded island casts a soft dark shadow over content (visible on light wallpapers); the
  compact island has effectively none.

### 2.5 SF Symbols effects [mem: AppKit `NSImageView.addSymbolEffect(_:options:animated:)`, `setSymbolImage(_:contentTransition:)`]

| Effect | Use | macOS |
|---|---|---|
| Bounce (up/down, by layer) | arrival, confirmation | 14+ |
| Pulse | ongoing state (recording, live) | 14+ |
| Variable colour (iterative / cumulative, reversing) | connecting, searching, signal | 14+ |
| Scale up/down; Appear / Disappear | emphasis, show/hide | 14+ |
| **Replace** (down-up, up-up, off-up; "magic replace" morphs badges/slashes in 15+) | play ⇄ pause, mute ⇄ unmute | 14+ |
| Wiggle, Rotate, Breathe | attention, progress, alive | 15+ |
| Draw On / Draw Off | strokes drawn in | 26 |

All run in the render server — zero CPU per frame on our side.

### 2.6 Liquid Glass (macOS 26 Tahoe / iOS 26)

From WWDC25 219 / 356 and the *Materials* HIG unless tagged:

- **Lensing**: defines its edge by bending / concentrating light, not scattering it.
- **Materialization**: glass objects appear "by gradually modulating the light bending and lensing", not by a fade.
- **Gel flex + touch illumination**: on interaction the material "flexes and energizes with light"; "the glow
  spreads" from under the fingertip through the element and onto nearby glass. `Glass.interactive()` gives custom
  views the same reaction [doc].
- **Specular highlights** "respond to geometry", travel around the silhouette during transitions (lock / unlock)
  and, on iPhone, to device motion.
- **Adaptive shadow**: more opaque over text, lighter over solid light backgrounds.
- **Size-dependent thickness**: bigger glass "casts deeper, richer shadows, has more pronounced lensing and
  refraction, and a softer scattering of light".
- **Regular vs Clear**; Clear needs a dimming layer; never mix them. **Tint only for emphasis** of primary elements.
- **Light/dark**: small elements flip with the background; large ones adapt but don't flip.
- **Concentricity** [wwdc 356]: three shape kinds — *fixed* (constant r), *capsule* (r = h/2), *concentric*
  (**r = parent r − padding**), with a *fallback radius* when standalone. "Corners that feel too pinched or flared"
  mean a shape should be concentric.
- **Merging**: `GlassEffectContainer(spacing:)` / AppKit **`NSGlassEffectContainerView`** "merges descendant glass
  effect views together when they are within a specified proximity"; larger spacing = earlier blending; animating
  views apart/together "morphs" them [doc]. This is Apple's own gooey split.
- **Accessibility**: Reduce Transparency → frostier; Increase Contrast → black/white + contrasting border; **Reduce
  Motion disables the elastic properties**.

---

## 3. Gap analysis

Effort: **S** ≤ 2 days, **M** ≈ 1 week, **L** > 1 week. Platform notes: CA = Core Animation, WUC =
Windows.UI.Composition.

### G1 Spring pacing (Apple presets) — S

- Apple: 0.5 s presets, snappy 0.15, bouncy 0.3; island elastic. Ours: 0.38 / 0.42 / 0.5, bounce 0 / 0.12 / 0.25.
- **Adopt** (all inside the polish spec's ±0.08 s / ±0.05 bounce allowance):

  | Token | Now | Apple-feel |
  |---|---|---|
  | SMOOTH (collapse) | 0.38 / 0 | **0.45 / 0** |
  | SNAPPY (expand, press release) | 0.42 / 0.12 | **0.50 / 0.15** (= `.snappy`) |
  | BOUNCY (activity pop, attention) | 0.50 / 0.25 | **0.50 / 0.30** (= `.bouncy`) |
  | new INTERACTIVE (drag, swipe follow) | — | **0.25 / 0** (≈ `interactiveSpring`) |

- Ship it as Rex #4's **Animation style**: *Snappy* = today's values, *Natural* = the Apple column, *Off* = fades.
  One token switch, no new code paths. Update `presets_are_apple_timing` and the CONTENT / marquee settle tests.
- macOS: unchanged code (`CASpringAnimation(perceptualDuration:bounce:)`). Windows: unchanged (`Period`, `ζ`).
- **Verify on Windows** (S): Microsoft's docs define `Period` as "the time for the spring to complete a single
  oscillation" [ms]; `app-win/src/motion.rs` treats it as the time constant 1/ω, from how the default settles.
  Record both apps side by side at 0.5 s (`DYN_SLOW`-style factor on Windows) to confirm the mapping before tuning.

### G2 Axis-staggered morph ("widen, then drip") — S–M

- Apple [obs]: height lags width on expand; height leads on collapse. Ours: one spring for the whole rect.
- **Adopt** [inf]: expand width 0.46 / 0.15, height 0.52 / 0.15 started 0.02 s later; collapse height 0.42 / 0,
  width 0.46 / 0. Corner radius follows `min(radius_for, h/2)` each frame — it is already derived from bounds in the
  path / rounded-rect geometry.
- macOS: split the group's `bounds` animation into `bounds.size.width` and `bounds.size.height` key paths (CA
  supports CGRect field key paths) with their own `CASpringAnimation`s; `carry_velocity` is already per component, so
  velocity stays continuous. `position` keeps the anchor (top-centre) so no extra track is needed. The glass view's
  frame must follow the same two springs (it already rides the group).
- Windows: free — `Size.X` and `Size.Y` are already separate scalar NaturalMotion animations; give them different
  `Natural`s and a `DelayTime` on Y.
- Respect Reduce Motion (single fade, no stagger).

### G3 Blurred content transitions on Windows — M (optional)

- Apple: text and content transitions blur [doc]. macOS has it (6 pt); Windows only scales + fades.
- WUC can blur only through a `CompositionEffectBrush` (GaussianBlur) whose source is a
  `CompositionVisualSurface` of the content visual. In Rust there is no Win2D: implement `IGraphicsEffect` +
  `IGraphicsEffectSource` + `IGraphicsEffectD2D1Interop` by hand (CLSID_D2D1GaussianBlur, `BlurAmount`, border
  mode HARD), declare `"Blur.BlurAmount"` animatable at `CreateEffectFactory`, then animate it with a scalar.
- Cost: an offscreen pass per transitioning content root, only for the ~0.3 s of the transition; swap back to the
  plain visual at rest (as macOS drops its filter). Not "cheap", but bounded.
- If skipped: raise Windows' scale contrast a touch (0.94 instead of 0.96) so the missing blur is less noticeable.

### G4 Per-digit numeric roll (`numericText`) — M

- Apple: only changed digits roll, blurred, direction by sign. Ours: the whole value pushes (`ROLL` 0.18 s).
- **Adopt** [inf]: monospaced digits (already `mono_digits` for clock / times); per changed digit: travel
  ±0.55 × line height, opacity 0 at the ends, scale 0.8 at the ends, blur 3 pt at the ends (macOS), SNAPPY
  (0.35 s at Natural pacing, cap 0.4 s), stagger 0.025 s from the least significant digit. Up = value rising.
  Coalesce as today. Under Reduce Motion: cross-fade the changed digits only.
- Where: idle clock, timer countdown (counts down), volume / brightness / battery %, elapsed / remaining, System
  Monitor values.
- macOS: one `CATextLayer` (or `NSTextField` layer) per digit slot; changed slot gets an outgoing and incoming
  sublayer animated via `position.y` spring + opacity + `filters` blur, removed on completion. Zero per-frame CPU.
- Windows: text is D2D-drawn into surfaces. Render a **digit atlas** once per style (0–9 + `:` `%` `.`) into one
  surface; each slot is a `SpriteVisual` with a `CompositionSurfaceBrush` whose `Offset`/`TransformMatrix` picks the
  glyph. Rolling = spring the sprite's `Offset.Y` + opacity. No re-render on change; no blur (or G3's brush).

### G5 Symbol effects — S (macOS) / S–M (Windows)

- Apple: SF Symbol effects for arrival, state and replace. Ours: custom scale attention; play/pause swap.
- **Adopt**: play ⇄ pause and mute ⇄ unmute = **Replace (down-up)**; activity arrival = **Bounce** (replaces
  `ATTENTION` on macOS 14+); AirPods / Bluetooth connecting = **Variable colour iterative**; mic / camera dots and
  "working" = **Pulse** (or Breathe on 15+); timer done = **Wiggle** (15+); Rex #10 "blocked" = Bounce.
- macOS: `NSImageView.addSymbolEffect` / `setSymbolImage(_:contentTransition:)` — system-run. Keep our scale
  fallback for older systems and for non-symbol art.
- Windows (Segoe Fluent Icons in D2D surfaces): emulate. Replace = outgoing scale 1 → 0.6 + fade, incoming 0.6 → 1
  on SNAPPY; Bounce = existing `ATTENTION`; Pulse/Breathe = `ScalarKeyFrameAnimation` on opacity 1 → 0.5,
  `IterationBehavior::Forever`, 1.2 s (runs in DWM, zero CPU); Variable colour = three layered glyph sprites with
  phase-offset opacity loops. Composition cannot animate symbol *layers* inside one glyph — split glyphs into
  sprites where needed.

### G6 Apple / Liquid Glass press feedback — S

- Apple Now Playing [obs]: glyph shrinks a little and a **circular highlight platter** fades/grows in behind it.
  Liquid Glass [wwdc 219]: press **illuminates from the contact point**, glow spreads. Ours: shrink 0.92 + dim 0.7.
- **Adopt** [inf]: glyph scale 0.90, no dim; platter = white α 0.14 circle (1.6× glyph), scale 0.8 → 1 and α 0 →
  0.14 in 0.08 s on down, out on SNAPPY on release; plus a radial **glow** centred on the pointer, α 0 → 0.18, radius
  0 → 1.5× control over 0.25 s, then fades 0.3 s. Increase Contrast: platter only.
- macOS: `CALayer` circle + `CAGradientLayer` (`type = .radial`, start point = pointer), animated opacity / transform.
- Windows: `CompositionRadialGradientBrush` (`EllipseCenter`, `EllipseRadius`, stop alphas animatable) on a sprite
  clipped to the control's circle. Both: CPU only on mouse-down / up.

### G7 Island press bulge, tap vs hold — S

- Apple [obs, hig]: the island swells under the finger; tap = open app, hold = expand.
- **Adopt** [inf]: mouse-down on idle / compact / activity → the island grows by 3 % (bounds +3 %, not a transform,
  so the rim stays crisp) on INTERACTIVE; release springs back on BOUNCY. Keep hover-to-open (Mac norm). Click keeps
  its current action; press-and-hold 0.35 s on compact with hover-open off = expand (Apple's long-press).

### G8 Alert presentation — M (merges with Rex #1)

- Apple: alert-worthy updates show the **expanded presentation** briefly [hig, doc]. Ours: transient Activity pill
  (290×36) for everything.
- **Adopt**: two tiers. *Indicator* (volume, brightness, charging tick) = today's activity pill. *Alert* (timer done,
  AirPods connected with battery, Rex "blocked / done / error", shelf AirDrop received) = a short **capsule card**
  ~380×84 (Apple's short expanded height; stays a capsule, r = h/2) on BOUNCY, dwell 3.5 s [inf], collapse on SMOOTH;
  hover pauses the dwell; click opens the relevant page. Heights: either ≤ 84 capsule or the full card, never in
  between [hig].
- Both platforms: a new mode/state in `dyn-style::layout` + timers that already exist (dwell = one dispatch_after /
  timer, no frame work).

### G9 Concentric geometry and sizes — S

- **Adopt**:
  - `dyn_style::layout::concentric(parent_r, inset) = max(parent_r − inset, min_r)` with a fallback radius, used for
    every element that sits in a corner (Rex tab track, shelf tiles in corners, alert-card art).
  - Expanded radius **36 → 42** [inf; Apple 44 at ≤ 160 pt tall, ours is taller]. Check the tab capsule's 6 pt top
    margin against the corner after the change (keep the even 6 pt margin all round the corner).
  - Bubble **30 → 34** (= compact height, as Apple's minimal = island height), oval up to **1.23×** wide (Apple
    36.67–45) for wider content such as `12:04`.
  - Even margins: compact content inset from the cap = (h − art)/2 is already concentric; keep that rule for the
    activity pill and the new alert card.
- Windows corners stay circular (squircle cannot be sprung in WUC; see HANDOFF "Windows corners").

### G10 Shadow and thickness that scale with size — S

- Apple: expanded island casts a deeper shadow [obs]; bigger glass = thicker look [wwdc 219]. Ours: one fixed shadow.
- **Adopt** [inf]: compact/idle/activity r 6, y 2, α 0.18; expanded/alert r 24, y 10, α 0.35; bubble as compact.
  Spring `shadowRadius`, `shadowOffset`, `shadowOpacity` with the shape group (and rim intensity +10 % when
  expanded, the "thicker" edge).
- macOS: animatable CA shadow props; `shadowPath` already springs, so the cost stays low. Windows: `DropShadow`
  `BlurRadius`, `Offset`, `Opacity` are animatable — NaturalMotion scalars on the same spring.
- Adaptive shadow (darker over text) needs backdrop sampling — skip on both.

### G11 Native Liquid Glass merge for the split (macOS 26) — S–M experiment

- Apple: `NSGlassEffectContainerView` merges nearby `NSGlassEffectView`s with real lensing in the bridge. Ours: our
  metaball path masks the glass.
- **Try**: island glass + bubble glass in one container with spacing ≈ `split::GAP` (8). Keep our metaball for the
  black / notch look, Reduce Transparency, and macOS < 26. Risk: the container's morph may only animate under AppKit /
  SwiftUI layout, not under our CA springs — test with `DYN_SLOW=5`. Windows: nothing equivalent; keep metaball.

### G12 Pointer-reactive specular — S–M (merges with Rex #2)

- Apple: highlights move with geometry / device motion. Macs have no gyro; the pointer is the natural light source.
- **Adopt** [inf]: while hovered, the rim's bright spot slides along the top edge to the pointer's x (spring
  INTERACTIVE), α +0.1 over the base rim; settles back to centre on leave. Rename the setting "Specular highlights"
  (Rex #2). Off under Reduce Motion / Increase Contrast.
- macOS: move a `CAGradientLayer` mask's position per mouse-move event (implicit / spring animation). Windows: a
  `CompositionRadialGradientBrush` in the rim with `EllipseCenter` bound by `ExpressionAnimation` to a
  `CompositionPropertySet` value that is sprung (`StartAnimation` on the property set) per mouse event. Throttle
  events to ~30 Hz; CPU stays ≈ 0 when the pointer is away.

### G13 Glass "materialize" — S

- Apple: glass appears by ramping lensing, not a fade. AppKit cannot animate lensing strength.
- **Adopt**: new glass surfaces (bubble, alert card) always emerge **from the island** (scale 0.6 → 1 from the
  island edge, blur 8 → 0 on macOS, opacity over the first 40 %) — never a free-standing fade. The split already does
  this; apply to HUD and alert card too.

### G14 Swipe gestures — M

- Apple [obs]: horizontal swipe hides / restores an activity.
- **Adopt**: two-finger horizontal swipe on compact → dismiss to bubble / restore (follow the fingers with
  INTERACTIVE, release with velocity on SNAPPY, rubber-band 0.55 beyond the limit); in expanded → next / previous tab.
- macOS: `scrollWheel:` with `phase` / `momentumPhase`, precise deltas — CPU per event only. Windows: `WM_MOUSEHWHEEL`
  for precision touchpads; `InteractionTracker` needs CoreWindow-style pointer redirection that Win32 HWNDs don't
  get cheaply — drive the same springs from the messages instead.

### G15 Battery / low-power motion budget — S

- Apple: no animation in Always-On reduced luminance [hig]. Equivalent for us: **Low Power Mode** (macOS
  `NSProcessInfo.isLowPowerModeEnabled`) and **Energy saver** (Windows `PowerManager::EnergySaverStatus`).
- **Adopt**: pause the equalizer loops, glint and pointer specular; springs become SMOOTH-only (no bounce). Fits the
  CPU/GPU priority directly.

### What Composition can't do cheaply (summary)

| Want | WUC status |
|---|---|
| Blur a content subtree | Only via `CompositionVisualSurface` → hand-written `IGraphicsEffect` GaussianBlur `CompositionEffectBrush` (offscreen pass). |
| Liquid Glass lensing / refraction of the desktop | Not possible: `HostBackdropBrush` returns an already-blurred backdrop; `CompositionBackdropBrush` sees only our own tree. Fake thickness with rim gradients and an inner shadow. |
| Spring a path (squircle corners, metaball neck) | `PathKeyFrameAnimation` only (no spring, no velocity). Rounded-rect geometry springs; squircles don't. |
| Spring a `Vector2` in windows-rs 0.62 | Boxing to `IReference<Vector2>` missing; per-axis scalars (equivalent for linear springs). |
| SF Symbol effects / per-layer glyph animation | None; emulate with sprites + springs / keyframe loops. |
| Per-glyph text animation | Text is D2D in surfaces; use a glyph atlas + surface-brush offsets. |
| Touchpad gesture tracking on the compositor | `InteractionTracker` needs pointer redirection unavailable to plain Win32; drive springs from window messages. |
| Pointer-following light | Possible and cheap via property set + `ExpressionAnimation` (radial gradient brush); `PointLight` exists but barely shows on dark glass. |

---

## 4. Apple + Rex polish, prioritized

Ranked by value per effort, under "smooth + lightest". Rex numbers point to `2026-12-10-rex-ui.md` §5.

| # | Item | Sources | Value | Effort | Platform notes |
|---|---|---|---|---|---|
| 1 | **Animation style Snappy / Natural (Apple 0.45·0 / 0.5·0.15 / 0.5·0.3) / Off** | G1 + Rex #4 | High | S | Tokens only; verify Windows `Period` mapping first |
| 2 | **Shadow + rim thickness scale with size** (r 6→24, y 2→10, α 0.18→0.35) | G10 | High | S | CA shadow props / `DropShadow` scalars on the shape spring |
| 3 | **Apple press: glyph 0.90 + platter + pointer glow** | G6 + Rex §1.6 | High | S | `CAGradientLayer` radial / `CompositionRadialGradientBrush` |
| 4 | **Rex tab track + raised capsule that springs between tabs** | Rex #3 + G9 | High | S–M | Capsule `Offset.X` spring; concentric with the card |
| 5 | **Concentric helper, expanded r 42, bubble 34 (oval ≤ 1.23×), no in-between heights** | G9 | Med–High | S | Pure `dyn-style`; Windows stays circular |
| 6 | **Axis-staggered morph (width leads, height drips)** | G2 | High | S–M | CA width/height key paths; WUC already per axis |
| 7 | **Symbol effects: replace play/pause, bounce arrival, pulse dots, wiggle timer-done** + Rex attention bounce / shine | G5 + Rex #10 | Med–High | S (mac) / S–M (win) | macOS native; Windows sprite emulation + forever keyframe loops |
| 8 | **Per-digit numeric roll** (clock, timer, %, times, monitor) | G4 | High | M | CA digit layers / WUC digit atlas + surface-brush offsets |
| 9 | **Specular highlights setting + pointer-following rim spot** | G12 + Rex #2 | Med | S–M | Per-mouse-event only, throttled 30 Hz |
| 10 | **Alert presentation (short capsule card, 3.5 s dwell) + Rex status vocabulary** | G8 + Rex #1 | High | M | New mode in `dyn-style::layout`; no frame work |
| 11 | **Island press bulge (+3 %) and press-and-hold to expand** | G7 | Med | S | Bounds, not transform (crisp rim) |
| 12 | **Low-power motion budget** (pause loops, glint, specular; no bounce) | G15 | Med (CPU) | S | `isLowPowerModeEnabled` / `EnergySaverStatus` |
| 13 | **Materialize from the island** for HUD / alert / bubble (scale 0.6→1 + blur) | G13 | Med | S | Blur macOS only |
| 14 | **Native glass merge for the split (macOS 26 experiment)** | G11 | Med | S–M | Keep metaball for black / notch / < 26 / Windows |
| 15 | **Swipe gestures** (dismiss / restore, tab switch) + Rex activity list ticking | G14 + Rex #6 | Med | M | `scrollWheel` phases / `WM_MOUSEHWHEEL`; no InteractionTracker |
| 16 | **Windows blurred content transitions** | G3 | Low–Med | M | Hand-written `IGraphicsEffect`; offscreen only during the 0.3 s |

Later (from the Rex brief, unchanged): block icons (Rex #5), Glass page with Auto/Light/Dark previews (Rex #11),
settings-as-actions, palette, key hints, Lua (Rex #7–9, #16).

## 5. Test and token notes

- Every new value goes into `crates/dyn-style` with a test that pins its intent (e.g. Natural SNAPPY bounce ≤ 0.2,
  BOUNCY ≤ 0.4 per WWDC guidance, alert dwell < Apple's activity lifetime, numeric roll ≤ 0.4 s and < 2 s Apple cap).
- `timing::CONTENT` test (`in_delay + in_duration ≤ SNAPPY.duration + 0.05`) still passes at Natural pacing
  (0.38 ≤ 0.55). `morph::settle(SNAPPY 0.5/0.15)` ≈ 0.68 s stays under `MARQUEE.dwell` 1.5 s.
- Reduce Motion keeps overriding everything (fades, no stagger, no bulge, no specular travel), matching Apple's
  "Reduce Motion disables the elastic properties".

## 6. If hard numbers are wanted: measuring the real island

1. Film an iPhone 14 Pro+ screen with a 240 fps camera (screen recording is capped at 60 fps), fixed tripod.
2. Trigger: long-press expand of a Timer Live Activity; release; AirPods connect alert; two activities (split).
3. Frame-step; record island width, height and content opacity per frame.
4. Fit `dyn_style::Spring::state_at` (duration, bounce, start delay) per axis by least squares — the crate already
   has the analytic model. This gives the width/height stagger (G2), content delay, and overshoot directly.

## Sources

- Apple HIG, Live Activities: https://developer.apple.com/design/human-interface-guidelines/live-activities
- Apple HIG, Materials: https://developer.apple.com/design/human-interface-guidelines/materials
- ActivityKit, Displaying live data with Live Activities: https://developer.apple.com/documentation/activitykit/displaying-live-data-with-live-activities
- SwiftUI `Animation.smooth/.bouncy(duration:extraBounce:)`, `Spring`, `spring(response:dampingFraction:blendDuration:)`: https://developer.apple.com/documentation/swiftui/animation , https://developer.apple.com/documentation/swiftui/spring
- SwiftUI `ContentTransition.numericText(countsDown:)`: https://developer.apple.com/documentation/swiftui/contenttransition/numerictext(countsdown:)
- Applying Liquid Glass to custom views: https://developer.apple.com/documentation/swiftui/applying-liquid-glass-to-custom-views
- `GlassEffectContainer`: https://developer.apple.com/documentation/swiftui/glasseffectcontainer
- `NSGlassEffectView`, `NSGlassEffectContainerView`: https://developer.apple.com/documentation/appkit/nsglasseffectview , https://developer.apple.com/documentation/appkit/nsglasseffectcontainerview
- WWDC23 10158 Animate with springs: https://developer.apple.com/videos/play/wwdc2023/10158/
- WWDC23 10157 Wind your way through advanced animations in SwiftUI: https://developer.apple.com/videos/play/wwdc2023/10157/
- WWDC23 10194 Design dynamic Live Activities: https://developer.apple.com/videos/play/wwdc2023/10194/
- WWDC25 219 Meet Liquid Glass: https://developer.apple.com/videos/play/wwdc2025/219/
- WWDC25 356 Get to know the new design system: https://developer.apple.com/videos/play/wwdc2025/356/
- Spotlight on: The Dynamic Island: https://developer.apple.com/news/?id=mis6swzt
- Microsoft, Composition spring animations: https://learn.microsoft.com/windows/apps/develop/composition/spring-animations
- Microsoft, `SpringScalarNaturalMotionAnimation.Period`: https://learn.microsoft.com/uwp/api/windows.ui.composition.springscalarnaturalmotionanimation.period
- Qualitative / community (not used for numbers): https://uxdesign.cc/apples-dynamic-island-animations-dissected-into-4-principles-b3bfdf546d9a ,
  https://daringfireball.net/2022/09/the_iphones_14_pro , https://gist.github.com/haneenmahd/c1a176b32f9da498af37faddaa80752d
