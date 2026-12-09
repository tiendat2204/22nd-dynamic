# Round 3 — split island, liveliness, height, accessibility — design

Date: 2026-12-10 · Status: approved by owner ("oke làm đi" on the proposed set 1, 2, 4, 5, 7, 9)

Evidence (git-ignored scratch, `.superpowers/sdd/2026-12-09-motion-glass-polish/`): `r3-recon-mac.md`,
`r3-recon-win.md`, `r3-research.md`. Rounds 1–2 rules still bind (Apple-first, Rex-inspired; compositor/render-server
motion only, no per-frame CPU; idle ~0 %; notch pure black; nothing < 10 pt; no values duplicated across apps).

## Goals
1. **Tab row never jumps** on an expanded page switch that changes height (macOS root cause: tab bar placed at the
   pages' bottom-up `y = h` instantly while the bottom edge springs). Windows is unaffected (top-left layout).
2. **Expanded height follows content.** `layout::page_height(page, state)` in dyn-style (media with/without lyric
   row, "Not playing", shelf empty/full, timer) feeds `size_for` on both apps; shelf empty↔full re-applies; the
   shape spring carries the change. Apple's 84–160 pt band is a target for content density, not forced: the island
   has a tab row Live Activities don't (ruling; tighten only where it's free).
3. **Split island (Dynamic Island "two activities").** A pure arbiter (`dyn_core`) keeps a *primary* (attached) and
   *secondary* (detached bubble) activity instead of one last-wins slot — e.g. media + charging/AirPods/timer. The
   bubble merges/splits with a gooey neck:
   - macOS: one `CAShapeLayer` metaball path (pill + circle + bridge, fixed element count) springing on the render
     server, used as the island/bubble mask and notch-black fill; bubble gets the island material.
   - Windows: the bubble stays a separate visual; a black "bridge neck" visual driven by one `ExpressionAnimation`
     from the springing island/bubble properties, plus bubble squash-stretch.
   Shared pure geometry (`dyn_style::split`): bubble rect, gap, neck width as a function of separation.
4. **Activity liveliness.** Icon attention bounce (BOUNCY scale, once on arrival / kind change, Reduce Motion: none);
   rolling-number value (push transition up/down by direction); HUD fill keeps its spring (SMOOTH for HUD).
   macOS uses `variableValue` speaker/brightness symbols.
5. **Secondary controls dim until near** (Rex hover-reveal): gear, unselected tabs, shelf AirDrop/Clear rest at
   Tertiary, fade to Primary within ~150 ms when the pointer is in their band; cancellable; off under Increase
   Contrast. Tokens in dyn-style.
6. **Accessibility.** Increase Contrast / Windows High Contrast: higher Label ramp (1.0/.78/.58/.34), stronger
   rim + 1 pt stroke, more opaque glass, no glint; live on change. Screen readers: macOS accessibility labels for
   every icon-only control, progress as a slider (value + increment/decrement), activity pill/bubble labelled;
   Windows minimal UIA provider (`WM_GETOBJECT`) with an accessible name and a live-region event for HUD changes.

## Non-goals
Rex selection pulse/sheen, recessed cards, Retina tuning (no Retina display here), full UIA fragment tree.

## Left to the builder
Exact neck curve and spring per platform; bounce amplitude (≤ 1.15); page heights within ±8 pt of the recon's
natural sizes.
