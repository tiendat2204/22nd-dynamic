# To-do — 22nd Dynamic

State on 2026-12-10: `main` @ `35c3835`, pushed. 1235 tests pass on Windows, clippy `-D warnings` clean,
`bash scripts/check-macos.sh` clean. **The macOS app has only been type-checked — never run.**
Details and full hand-check lists: `docs/HANDOFF.md`.

## 1. Test on the Mac (first)

- [ ] `git pull` → `cargo test --workspace` (app unit tests have never run on a Mac).
- [ ] `cargo run -p twentysecond-dynamic` and walk the HANDOFF lists, in order:
  - [ ] "DynamicRust gap fill" — Hand-check macOS (9 items)
  - [ ] "Apple + Rex polish (macOS)"
  - [ ] "Wave C (macOS)" and "Wave C input (macOS)"
  - [ ] Older lists still unchecked: round 3, round 2, round 1, macOS gap fill
- [ ] Highest-risk spots flagged by reviewers:
  - [ ] Hotkey opens island → keys work → **Esc gives the keyboard back** to the previous app (also when the island closes another way)
  - [ ] Swipe with Size ≠ 100 % keeps the size (log `sublayerTransform` with `DYN_DEBUG=1`)
  - [ ] Digit roll: vertical alignment vs the label, roll direction in each label, crisp at Size ≠ 100 %
  - [ ] Alert card on notch and floating screens; same-kind notices replace the card
  - [ ] Native SF Symbol effects not cut short on volume ticks; rim specular follows the pointer
  - [ ] Download ring starts at 12 o'clock, spins only while needed (no idle animation)
  - [ ] Shortcut recorder in Studio stops on Esc / save / Studio closing
  - [ ] YouTube in a browser: Automation prompt once, lyrics then match the video
  - [ ] `--glass-merge` (macOS 26): bubble glass placement
  - [ ] Natural-scrolling on/off: swipe direction is right

## 2. Test on Windows by hand

- [ ] Real hotkey (Alt+Win+I) takes keyboard focus; ←/→/Space/Tab/Esc work; Esc returns focus
- [ ] Drag a real file from Explorer near the island → Shelf opens; drop works
- [ ] Shelf right-click → Share… / Show in folder
- [ ] Real toast → banner; click opens the source app; OTP toast → Copy code
- [ ] Caps / Num Lock, laptop brightness keys, plug/unplug USB → HUDs
- [ ] Music playing → visualizer bars follow the sound; idle CPU ≈ 0 in Task Manager
- [ ] Two-stage hover, swipes on a precision touchpad, press-and-hold, pointer specular (synthetic input couldn't test these)
- [ ] Opt-in: "Hide Windows' own banner" and "Replace Windows volume flyout" — turn on, use, turn off → system restored
- [ ] Narrator / High Contrast / DPI change / charger / Bluetooth (older round-3 list)

## 3. Known issues / follow-ups

- [ ] Windows: first toast of each app still shows twice when "hide system banner" is on; if the app crashes with it on, banners stay hidden until the option is turned off (no guard)
- [ ] Windows: volume key at 0 % / 100 % still shows the native flyout when replacing it
- [ ] Windows: opening the right-click menu / Share sheet may close an island opened by the hotkey
- [ ] Windows: drag-near zone is a heuristic (mouse capture + left button); no zone while auto-hidden
- [ ] Windows: clock digits drawn per character (kerning lost); blurred content transition skipped
- [ ] Windows: no YouTube search fallback for video id (only when the tab exposes it); Unison hits are sparse
- [x] macOS: Keep Awake cup and weather glance only on the floating pill, not on notch displays — now in wings beside the notch (cup leads, weather trails; hand check pending)
- [x] ~~macOS: bubble doesn't "materialize" yet~~ — stale: macOS materializes the split bubble both ways since 9757031 (`island.rs` `layout_split` → `polish::materialize`, scale 0.6 → 1 + blur from the edge facing the island)
- [ ] Windows: split bubble doesn't "materialize" (only HUD and alert do, `Island::materialize`); macOS has it
- [x] Both: Rex status vocabulary not yet used for downloads on macOS — shared `dyn_style::download` (working in system blue, Done card "Downloaded" over the file); hand check pending
- [ ] Deferred minors listed in HANDOFF (round 3, round 2, round 1)

## 4. Next features (not started)

- [ ] Calendar: next meeting with countdown + Join
- [ ] Onboarding (explain each permission) + What's New after updates
- [ ] Clipboard history (opt-in on macOS)
- [ ] Screen-recording dot
- [ ] AI-agent status (Claude Code / Codex), notify CLI for scripts
- [ ] Per-app volume mixer (Windows), Focus/DND, call activity, multi-display follow
- [ ] Lua `init.lua` config/scripting (Rex-style): keys, actions, event hooks
- [ ] Ideas list: `docs/research/2026-12-10-other-islands.md`, `docs/research/2026-12-10-apple-island-motion.md`

## 5. Owner

- [ ] Licences/credits: add entries to `THIRD_PARTY_NOTICES.md` from `docs/research/copied-sources.md` (DynamicRust, crest + Bloom, boring.notch, NotchDrop idea)
