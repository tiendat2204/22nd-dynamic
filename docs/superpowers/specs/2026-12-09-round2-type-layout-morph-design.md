# Round 2 — type, layout, colour, morph (Apple-first, Rex-inspired) — design

Date: 2026-12-09 · Status: approved by owner ("duyệt làm tất cả")

Follows `2026-12-09-motion-glass-polish-design.md` (round 1: motion & glass). Same intent: the island must
feel Apple-native and premium on macOS and Windows; Rex is secondary inspiration.

Evidence (in `.superpowers/sdd/2026-12-09-motion-glass-polish/`, git-ignored scratch):
`round2-audit.md` (12 ranked issues with file:line and exact values), `round2-apple-guidance.md` (HIG rules,
[V]erified / [I]nferred), `round2-rex-observed.md` (Rex motion frames).

## Goals (owner approved all seven workstreams)

- **W0 — macOS reads layout from `dyn-style`.** Today `app/src/island.rs` hard-codes the media, tab and compact
  rects that `dyn_style::layout` already defines; build them from the tokens (one `flip` helper). Enabler: without
  it, token edits only move Windows.
- **W1 — Text ramp + type ladder.** `look::Label { Primary .92, Secondary .60, Tertiary .38, Quaternary .18 }`;
  every text/glyph alpha maps to one of these (audit #1). `TextStyle.tracking` (caps +0.5 pt; ≥20 pt −0.3 %).
  Weights Medium+ in the island; nothing below 10 pt.
- **W2 — Layout & concentric corners.** Compact wings balanced (art concentric with the cap, 8 pt gaps both sides,
  art radius 7 continuous) (#3); expanded media block centred on the art, source as a Tertiary caps eyebrow (#5);
  progress row 8 pt gaps both sides, track 4 pt → 7 pt on hover (spring), knob only while dragging (#6); tab row
  28×28 targets on a 32 pt pitch aligned to the 22 pt inset, selected tab = neutral capsule 28×24 white 0.12
  (Rex/Apple: neutral selection, accent for state) (#10); placeholder glyph ~44 % of tile, Tertiary on Quaternary (#11);
  micro-details #12 a–d.
- **W3 — Long titles.** Compact/lyric pills: 20 pt trailing fade mask instead of "…"; expanded title: marquee after
  1.5 s dwell, ~30 pt/s, 24 pt gap, fades both ends; marquee stops under Reduce Motion (fade mask only) (#4).
- **W4 — Shared-element morph.** Compact ↔ Expanded moves the *same* artwork and title from their compact rects to
  their expanded rects on the shape spring (Apple Live Activities: "enlarged compact", no remove-and-re-add), with
  the container leading and content following 1–2 frames later (Rex). Other content keeps the round-1 fade+scale.
  Reduce Motion → cross-fade.
- **W5 — Colour by state.** Paused: Secondary fill, EQ bars rest 3 pt Tertiary, art springs to 0.92 (#7);
  `look::accent_on_dark(rgb)` (HSL L ≥ 0.62, S ≤ 0.85) for fill, EQ bars, lyric mix (#8); dark-mode system colours
  `SYSTEM_ORANGE (1, .624, .039)`, `SYSTEM_GREEN (.188, .82, .345)` replace the mixed oranges/greens (#9).
- **W6 — Glass spike (macOS 26).** Try `NSGlassEffectContainerView` and/or animating `NSGlassEffectView.cornerRadius`
  with the frame so the glass truly follows the spring; if it works without gaps, replace oversize-and-trim; if not,
  record why and keep round 1. Throwaway until proven.

## Non-goals / anti-goals
Same as round 1 (no Rex clone, no per-frame CPU work except the marquee's single CA animation, no notch-merge
regression, no legibility loss, no token duplication between apps). Tab switching keeps a short cross-fade (Apple);
Rex's hard cut is not adopted. No new features.

## Decided
- Values: the audit's "Proposed" column is binding unless a task finds it visibly wrong (then tune and record).
- Windows gets W1/W2/W3/W5/W4 parity; W6 is macOS-only.
- Work lands on `main` locally (no push), in parallel worktrees as in round 1.

## Left to the builder
Exact marquee easing; how W4 hands the shared views between compact and expanded roots (re-parent vs. dedicated
morph layer); Windows equivalents for the fade mask (CompositionMaskBrush with a linear gradient).
