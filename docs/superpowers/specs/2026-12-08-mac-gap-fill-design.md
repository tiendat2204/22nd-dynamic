# macOS gap fill (HANDOFF items 1–10 + Studio wiring) — Design

Date: 2026-12-08
Status: approved by owner ("bạn làm hết task cho mac đi, mai lên chỉ test trên mac")
Size: small change per item, done as one batch.

## Intent

Finish every macOS task listed in `docs/HANDOFF.md` while the owner is on a Windows
machine, so the next Mac session is test-only. Behaviour follows DynamicRust
(GPL-3.0, same licence as this repo) as reference; code is written for this
codebase's structure.

## Constraints

- No Mac available: the app cannot be linked or run. Verification on Windows is:
  - `cargo test -p dyn-core -p dyn-lyrics` (and any other crate that builds on Windows),
  - `cargo zigbuild`/`cargo check --target aarch64-apple-darwin` + clippy for the
    whole workspace (type-check only), with `DYN_MEDIA_SKIP_HELPER_BUILD=1`.
- Therefore: every piece of decision logic lives in a platform-neutral crate
  (`dyn-core`, `dyn-lyrics`, or a pure module) with unit tests. AppKit code is
  thin wiring only.
- Idle CPU stays ~0%: no new polling timers.

## Approaches

| | Approach | Trade-off | Picked |
|---|---|---|---|
| A | Pure logic in `dyn-core`/`dyn-lyrics` + thin AppKit wiring | Testable on Windows now; small extra API surface in core | **Yes** |
| B | Implement directly in `app` (AppKit files) | Fewer files; nothing testable until Mac | No |

Picked A because the Mac is unavailable until tomorrow and only tests catch logic bugs.

## Items

1. **Trackpad scroll → volume.** `dyn_core::input::ScrollAccumulator`: precise
   (trackpad) deltas accumulate, one volume step per 26 pt; momentum-phase events
   ignored; non-precise wheel = one step per notch; direction reversal resets the
   remainder. `island.rs` `scrollWheel:` feeds it and fires `volume-up/down` per step.
2. **Playing-music guard.** Pure guard (in `dyn-media` noise module if it builds on
   Windows, else `dyn-core`): remembers the last *playing, non-noise* track. When web
   browsing mode is on and the system now-playing switches to a browser clip that is
   noise (incl. any unattributed browser video while guarded music plays, and the
   60 s short-clip limit when guarded vs 45/60 s otherwise), the controller keeps
   showing the guarded track with an extrapolated position. Guard expires at track
   end (duration ≥ 15 s), after 10 min for unknown duration, or when the real source
   pauses / changes track.
3. **Lyrics in compact mode on notch Macs.** Compact notch island grows a row *under*
   the notch with the current lyric line (title during instrumental breaks), honoring
   `lyrics.enabled` and `align` (`pill_width` deferred).
4. **Lyric offset.** New `lyrics.bluetooth_offset_s` (default 0.22, clamped like the
   other offsets) *replaces* the global offset while the default output is
   Bluetooth/AirPods (as DynamicRust does), plus per-track offsets
   (fields exist). **Sign is unified**: today `config.rs` says "positive = earlier"
   but `dyn_core::active_line` says "positive = later". Settle on: user-facing offset
   positive = lyrics later (audio delay); one function `effective_offset(..)` in
   core, tested.
5. **Monotonic lyric clock.** `dyn_core::lyrics::LyricClock`: position never goes
   backwards for backward jitter < 0.35 s; a backward jump ≥ 0.35 s (or a seek
   from the island) resets it. Used by `schedule_lyrics` and the progress bar.
6. **Stale-artwork guard.** On track change, artwork whose id equals the previous
   track's is treated as stale: hidden immediately, the new one accepted when it
   arrives. When the two tracks share album or artist, the old cover is accepted again
   after 2.2 s (re-checked once); for unrelated tracks it stays rejected (as DynamicRust).
   The rejected id survives quick repeated skips. Pure
   state machine in core, timing driven by `dispatch_after` (no polling).
7. **Hover-open delay.** Default `island.hover_delay_ms` → 90. Expand only if the
   pointer is still inside after the delay (generation-cancelled `dispatch_after`).
   `hover_open = false` disables hover expansion (click still opens).
8. **Middle-click** on the island = play/pause (`otherMouseDown:` button 2).
9. **Lyric cleanup** in `dyn-lyrics`: drop "♪"-only lines, drop credit lines
   (作词/作曲/编曲/Lyrics by/Composed by … ) for every provider not just one,
   insert empty gap lines from word timings where a long instrumental pause exists,
   cache key includes rounded duration.
10. **Display changes + single instance.** Re-run `screen::detect` and relayout on
    `NSApplicationDidChangeScreenParametersNotification`. Single instance via an
    exclusive `flock` on a lock file in Application Support; second launch exits
    (and asks the first to open Studio is out of scope).

**Studio wiring.** `settings::subscribe` in `main.rs` pushes config into island and
controller: glass preset/dim/rim/glint, accent (named or album art), hover on/delay,
scale, clock, lyrics enabled/offsets/transition, web browsing mode, HUD replacement,
charging & Bluetooth activity toggles, fullscreen autohide; island strings via
`settings::t`.

*Amended during implementation:* island scale, shadow and the other layout-dependent
fields (battery, CPU/RAM, privacy dots, ghost mode, top-edge auto-hide, pill
lines/width/icon) are deferred — they need layout rework.

## Non-goals

- New features beyond HANDOFF. Windows port (separate design).

## Left to the builder

Exact file split inside each crate, test names, i18n keys for new strings.

## Done when

Unit tests pass on Windows, macOS-target check + clippy (`-D warnings`) clean, and
`docs/HANDOFF.md` has a per-item manual test checklist for the Mac session.

## Addendum 2026-12-08 — remaining Studio settings (owner: "follow DynamicRust, do it all")

- **Ghost mode** → panel `sharingType = none` (hidden from screenshots / sharing).
- **Shadow** → soft drop shadow behind the glass island (not in notch-black modes).
- **Battery / CPU & RAM** → shown in the idle pill next to the clock (CPU/RAM sampled
  every 2 s only while the setting is on). Notch displays: the idle island is hidden
  inside the notch, so nothing extra shows there.
- **Camera & mic dots** → green (camera) / orange (mic) dot just right of the island.
- **Size (scale)** → floating pill only; the notch island must match the hardware notch.
- **Auto-hide at top edge** → floating pill (idle and now playing) tucks above the screen
  edge, a thin sliver stays; hovering a ≥160 pt edge band reveals it (as DynamicRust).
- **Lyric pill** (floating compact): *icon* shows/hides artwork beside the lyric; *width*
  Auto = spring-stretch to the line (160–520 pt), Fixed = set width; *lines* 1–3 = current
  line plus the next ones, pill grows in height.
