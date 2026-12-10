# To-do — 22nd Dynamic

State on 2026-12-11 (wave 3 done): `main` @ `f117da6`, pushed. 1848 tests pass on Windows, clippy `-D warnings` clean,
`bash scripts/check-macos.sh` clean. **Everything from the 2026-12-11 polish wave on macOS is type-checked only.**
Details and full hand-check lists: `docs/HANDOFF.md`.

## 0. Polish wave 2026-12-11 — test first

Research behind it: `docs/research/2026-12-11-{perf-audit,uiux-audit,rex-apple-next,two-activities-focus}.md`.

- [ ] **Mac, first:** HANDOFF "Polish wave 2026-12-11 — mac" item 1 — macOS 27.2+ HUD: only one HUD shows (incl. switching output during the 250 ms self-check)
- [ ] Mac: walk HANDOFF "Polish wave 2026-12-11" sections — mac, pairmac (`--demo-pair`; notch `12:04` overflow ~2 pt, timer tile → ring pop, art shifts ~4 pt), cards (Mac side), focus, onboard, pages (picker footer)
- [ ] Mac: Focus filter spike (HANDOFF "— focus"): capture the real `appintentsmetadataprocessor` command from a throwaway Xcode build, check `perform()` reaches the app; else fall back to an App Intents extension
- [ ] Windows: walk HANDOFF sections — island, cards, pages, pairwin, perf, focus, onboard
- [ ] Windows: real pointer hover/click on each side of a pair (synthetic input couldn't drive it)
- [ ] Windows: Do Not Disturb on → send a toast with `DYN_DEBUG=1`, note the logged `SHQueryUserNotificationState`; island must stay quiet
- [ ] Windows: a Facebook banner was seen in a test instance that had notifications off — the worker code honours `notifications.enabled`, so check whether it reproduces with notifications off in Studio
- [ ] Windows: fullscreen app hides the island (now via the shell's fullscreen signal); a real toast still shows within ~2.5 s (self-write window) or ≤ 30 s fallback
- [ ] Rex (real server): Remote Control probe shows Later/Mute; refusal → Studio hint, re-probe after 30 s / 60 s …; `rex do -e` output peek; block → tab lookup (`parse_view_windows`)
- [ ] Windows: Dev tab keyboard (↑/↓, ⌃P/⌃N, Return) with real focus; AirPods / battery alert cards (earbuds glyph, trailing %)
- [ ] Windows: visualizer CPU while music really plays (not measured — nothing was playing)

### Wave 3 (2026-12-11) — test

Second audit: `docs/research/2026-12-11-uiux-audit-2.md`. HANDOFF sections: w3win, w3mac, studio, rexnext, portfix, motion2.

- [ ] Mac: walk HANDOFF "— w3mac" (VoiceOver per pair side via `PairAxView`, notch art glide jitter, update card Later = hover ×), "— studio" (search index builds pages off screen — riskiest; onboarding dots), "— rexnext", "— portfix"
- [ ] Mac: lyric pill — fixed-width / same-size title ↔ lyric switch relayouts (fixes 7f4c464, 6ae0a0c, 4335646)
- [ ] Mac: likely still has Windows' motion2 issues — text-only HUD width, card ↔ pill hard cut, pair timer ring rebase (HANDOFF "— motion2")
- [ ] Windows: pointer specular with a real mouse (now one prebuilt glide per move); default-output switch (spectrum); Narrator on pair sides; real GSMTC session (15 s resync)
- [ ] Windows: Studio search (Vietnamese without tones), export refuses the live config.json, import while dragging the island keeps the move
- [ ] Windows: first-run setup window shows on a normal launch (the agent's hidden launch kept it hidden)
- [ ] Rex: Quick Terminal tuck with real Rex (window floats / titled "Quick Terminal" from the top edge); `22nd-notify schedule --at/--in`, list, cancel; missed card ≈3 s after launch
- [ ] Windows: taller banner replacing a banner — card empty ~4 frames before the new body (accepted trade-off; judge by eye)

### Left from the wave

- [x] Windows Studio "Second activity" row — wave 3 (studio)
- [x] Mac: alert-card trailing slot, action cards, empty shelf drop zone, per-side VoiceOver press — wave 3 (w3mac)
- [x] Both: elapsed time on agent / Rex sides — wave 3 (rexnext)
- [x] Windows: UIA pair sides as two Invoke elements — wave 3 (w3win)
- [x] Mac Studio Remote Control hint updates live — wave 3 (studio)
- [ ] Known minor: two seeks within ~0.3 s in Wipe mode can flash the superseded lyric once
- [ ] Known minor: Windows "Not Playing" page, update-card height (first audit, partly fixed)
- [ ] Known minor: Shelf "+N" pill not on Mac; settings export doesn't detect a hard link to config.json
- [ ] Skipped: Rex program resume count (Rex exposes no source)

## 1. Test on the Mac (first)

- [x] `git pull` → `cargo test --workspace` (app unit tests have never run on a Mac). — 819 pass on the Mac (2026-12-10)
- [ ] `cargo run -p twentysecond-dynamic` and walk the HANDOFF lists, in order (first pass 2026-12-10, partial — see `.superpowers/sdd/2026-12-09-motion-glass-polish/todo-handpass-report.md`):
  - [ ] "DynamicRust gap fill" — Hand-check macOS (9 items) — 1, 5 pass; 2, 6, 9 partial; rest not run
  - [ ] "Apple + Rex polish (macOS)"
  - [ ] "Wave C (macOS)" and "Wave C input (macOS)"
  - [ ] Older lists still unchecked: round 3, round 2, round 1, macOS gap fill
- [ ] Highest-risk spots flagged by reviewers:
  - [x] Hotkey opens island → keys work → **Esc gives the keyboard back** to the previous app (also when the island closes another way) — pointer route checked; volume-key route not run
  - [ ] Swipe with Size ≠ 100 % keeps the size (log `sublayerTransform` with `DYN_DEBUG=1`) — passes on 1×; Retina not run
  - [ ] Digit roll: vertical alignment vs the label, roll direction in each label, crisp at Size ≠ 100 % — direction + crisp pass (2×, 1.15); label overlay and compact timer not run
  - [ ] Alert card on notch and floating screens; same-kind notices replace the card
  - [ ] Native SF Symbol effects not cut short on volume ticks; rim specular follows the pointer
  - [ ] Download ring starts at 12 o'clock, spins only while needed (no idle animation)
  - [ ] Shortcut recorder in Studio stops on Esc / save / Studio closing — records the current shortcut without toggling; rest not run
  - [ ] YouTube in a browser: Automation prompt once, lyrics then match the video
  - [ ] `--glass-merge` (macOS 26): bubble glass placement — fix in (165a343: the island glass kept a square split reach with no mask; `--demo-split --glass-merge` shows a round island + round bubble glass), hand check pending (merge / separate motion)
  - [ ] Natural-scrolling on/off: swipe direction is right — off passes (synthetic); on not run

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

- [ ] macOS: hover-open (90 ms) expands the pill before a two-finger swipe starts — fix in (hover-open waits ≥ 300 ms where a swipe acts; any scroll / fingers landing cancels it, `gestures::hover_on_scroll`), hand check with a real trackpad pending
- [x] macOS: Shelf and Timer pages are not localised (English under vi); Studio vi subtitles truncated — routed through i18n (`widgets::strings`), descriptions wrap fully (checked in vi)
- [x] macOS: Timer 5m / 15m / 25m / 50m chips and VoiceOver labels (`accessibility::label`) are still English — chips read `timer.chip` ("25m" / "25p" / "25分", both apps), VoiceOver labels are `a11y.*` keys in en/vi/zh and follow a language switch (island tabs, gear, pin, transport, shuffle / repeat / output, timer, shelf)
- [x] macOS: System page showed "—" for 1–2 s after opening — first CPU / RAM sample after 0.25 s, last sample kept (checked: values at < 1 s)
- [ ] macOS: one unexplained volume HUD at 0 during a swipe test (hand pass, not reproduced) — no swipe → volume path found; guard added (a 0 HUD re-reads the live volume, none if unknown). Watch for it in the next pass
- [ ] macOS: expanded 3-line lyric area sits low (next line ~10 pt above the bottom edge; hand pass minor 7)

- [x] Windows: first toast of each app still shows twice when "hide system banner" is on; if the app crashes with it on, banners stay hidden until the option is turned off (no guard) — fixed (type-checked, needs a Windows check): apps hidden before are hidden again up front (`banner-apps.txt`); an app met for the first time keeps Windows' banner for that one toast and the island skips it; `--banner-guard <pid>` process restores on any end, a start with a left-over ledger restores first
- [x] Windows: volume key at 0 % / 100 % still shows the native flyout when replacing it — fixed (type-checked, needs a Windows check): while replacing, a low-level keyboard hook swallows up at 100 % / down at 0 % (not when muted) and shows the island HUD at the end
- [x] Windows: opening the right-click menu / Share sheet may close an island opened by the hotkey — menus and the sheet hold the island (`keys::hold`, `dyn_core::hold`); on their end keyboard mode resumes if the keyboard is back, else pinned/hovered stays, else close (Windows hand check pending)
- [x] Windows: drag-near zone is a heuristic (mouse capture + left button); no zone while auto-hidden — capture + UIA drag WinEvents start it, the real button state (0.2 s re-read) ends it, OLE `DragEnter` confirms a file drag; tucked by auto-hide it grows from the reveal band; none while hidden for a fullscreen app (by design) (Windows hand check pending)
- [x] Windows: clock digits drawn per character (kerning lost) — each rolling glyph now sits at its pen position from one DirectWrite layout of the whole string (cluster metrics, `dyn_style::roll::cluster_advances`); tabular figures kept (hand check pending)
- [x] ~~Windows: blurred content transition skipped~~ — won't do — ruling round 1 (fade + scale only): windows 0.62 has no ready blur effect; a compositor blur needs a hand-written `IGraphicsEffectD2D1Interop` Gaussian blur plus a `CompositionVisualSurface` redirect of each content root (an offscreen pass per frame while it runs, a swap back at rest for crisp text) — more GPU cost and risk than the ruling allows
- [x] Windows: no YouTube search fallback for video id (only when the tab exposes it); Unison hits are sparse — browser sessions now ask as a video (`LyricsService::request_video`, both apps): without an id, LRCLIB/NetEase text search on the cleaned title (uploader channel dropped, both "A - B" readings scored, ±60 s MV length); matching folds Vietnamese tones and reads 「」 titles; Unison gets split song/artist (hand check pending)
- [x] macOS: Keep Awake cup and weather glance only on the floating pill, not on notch displays — now in wings beside the notch (cup leads, weather trails; hand check pending)
- [x] ~~macOS: bubble doesn't "materialize" yet~~ — stale: macOS materializes the split bubble both ways since 9757031 (`island.rs` `layout_split` → `polish::materialize`, scale 0.6 → 1 + blur from the edge facing the island)
- [x] Windows: split bubble doesn't "materialize" — now scale 0.6 ↔ 1 about the edge facing the island on split and merge (`Island::materialize_bubble`, its body visual, not the root the neck binds); round under reduce motion (hand check pending)
- [x] Both: Rex status vocabulary not yet used for downloads on macOS — shared `dyn_style::download` (working in system blue, Done card "Downloaded" over the file); hand check pending
- [ ] Deferred minors listed in HANDOFF (round 3, round 2, round 1)

## 4. Next features (not started)

- [x] Calendar: next meeting with countdown + Join — built (branch `feat-calendar`), **hand check pending** (HANDOFF › Calendar); Windows needs a packaged build to read the calendar
- [ ] Onboarding (explain each permission) + What's New after updates
- [ ] Clipboard history (opt-in on macOS)
- [ ] Screen-recording dot
- [x] AI-agent status (Claude Code / Codex), notify CLI for scripts — `dyn-ipc` + `22nd-notify`, ask card with Allow / Deny, brand marks, Studio › Agents install / uninstall hooks (macOS seen running with a scratch HOME; hand check pending on both, Windows type-checked only; see HANDOFF)
- [x] Per-app volume mixer, both platforms (output picker › Apps; macOS 14.4+ process taps, Windows audio sessions); hand check pending — see HANDOFF "Per-app volume mixer"
  - [x] macOS levels remembered across restarts (`media.app_levels`, 50 apps, LRU) + Studio "Reset all"; Windows relies on its own session memory; hand check pending — HANDOFF "Per-app volume mixer › Remembered levels"
- [ ] Focus/DND, call activity, multi-display follow
- [x] AI quota ring + reset countdown (Claude Code / Codex; Studio › System › AI usage, off by default) — built on `feat-quota`, hand check pending (HANDOFF › AI quota)
- [x] Developer: Rex terminal (commands running, block waiting for you / done / error, click focuses it) and "long command finished" (Rex + shell snippets in `assets/shell/`), Studio › System › Developer — hand check pending on the Mac; Windows: long-command card only, needs `22nd-notify command-done` from the agents lane (HANDOFF "Developer")
- [ ] Lua `init.lua` config/scripting (Rex-style): keys, actions, event hooks
- [ ] Ideas list: `docs/research/2026-12-10-other-islands.md`, `docs/research/2026-12-10-apple-island-motion.md`

## 5. Owner

- [x] Licences/credits: `NOTICE` (© 2026 Trieu Tien Dat, GPL-3.0), `THIRD_PARTY_NOTICES.md` rewritten (adapted code/data with upstream copyright lines + MIT / Apache-2.0 / BSD-3 / CC0 texts, acknowledgements, trademarks, crate licence table), README credits, Cargo `authors`, Info.plist `NSHumanReadableCopyright`, Windows VERSIONINFO, Studio About rows (2026-12-10). A/B classification in `docs/research/copied-sources.md`
- [ ] Owner: review the items flagged in the licence-pass report (2026-12-10) and decide on attribution; optional legal review
- [ ] Owner: trademark check for the OpenAI Codex mark (lobe-icons) before a public release
- [ ] Per-file SPDX headers: skipped (no reliable way to tell wholly original files)
