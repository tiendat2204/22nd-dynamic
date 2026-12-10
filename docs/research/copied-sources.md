# Copied / adapted sources — for the owner's licence & credit pass

History: the table below was first written from what the agents reported, before the owner's rewrite. All code
that existed at commit `be03a89` (2026-12-10) and earlier was rewritten by the owner; rows for that code are now
marked **reference — rewritten by the owner**. The licence pass of 2026-12-10 (see `THIRD_PARTY_NOTICES.md`)
classified every row:

- **A — code or data adapted** (after `be03a89`): listed in `THIRD_PARTY_NOTICES.md` §1 with copyright line and
  licence text. Evidence checked against upstream (read-only):
  - mediaremote-adapter: vendored unmodified under `crates/dyn-media/vendor/` (BSD-3-Clause; bundled, so the notice
    is required regardless of the rewrite).
  - MeetingBar: 37 of 40 provider URL patterns sampled from `MeetingProvider.swift` appear verbatim in
    `crates/dyn-core/src/meeting_link.rs`; 17 test URLs from `MeetingLinkDetectorTests.swift` reused; function
    shape follows `MeetingLinkDetector.swift` (`ranked`, `cleanupOutlookSafeLinks`, `cleanupClariCopilotLinks`).
  - Simple Icons / lobe-icons: path data in `crates/dyn-style/src/brand.rs` matches upstream `icons/*.svg` (16.40.0)
    and `packages/static-svg/icons/codex.svg` byte for byte.
  - Atoll / FineTune: no shared lines (Swift → Rust), but `mixer/tap.rs`, `mixer/mod.rs`, `dyn-core/src/mixer.rs`
    follow `AppVolumeTap.swift` / `PerAppVolumeManager.swift` step by step (process tap muted when tapped, private
    stacked aggregate, ramped gain in the IO proc, teardown order); `mixer/permission.rs` mirrors
    `AudioRecordingPermission.swift` (same dlopen path, two SPI symbols, 0/1 preflight); orphan cleanup follows
    `OrphanedTapCleanup.swift`. Kept in A conservatively.
  - codex-island / ccusage: no shared lines; `parse_claude_credentials` (hex-dump decode + `claudeAiOauth`
    selection) and `active_block` (5-hour block rules) say "ported from" in their doc comments. Small and close to
    the data format; kept in A conservatively (MIT notice).
- **B — inspiration / reference** (thank-you line only): CodexBar (endpoint, header and field names only),
  claude-island and CodeIsland (hook-bridge design, no code), deej, NotchDrop, OpenAI Codex (format only), Rex,
  Apple HIG, and every pre-`be03a89` row (DynamicRust, crest + Bloom, boring.notch).

| Source (licence) | What | Where in 22nd Dynamic |
|---|---|---|
| DynamicRust — github.com/AndrewQng/DynamicRust (GPL-3.0) — **B: reference — rewritten by the owner** | Media/GSMTC backend, browser noise/guard, lyrics (YRC, Unison/TTML by video id, SponsorBlock, retiming, credit filters), audio/volume/Bluetooth/battery, notifications (toasts + social tabs), spectrum visualizer, system HUDs (brightness, Caps/Num Lock, USB), drag/snap/presets, pin, System Monitor, output picker, shuffle/repeat, karaoke, behaviour of many settings | `crates/dyn-win-media`, `crates/dyn-win-system`, `crates/dyn-win-notify`, `crates/dyn-lyrics`, `crates/dyn-media`, `app-win/`, parts of `app/` |
| crest — github.com/andrealo20/crest (GPL-3.0; some files from Bloom, github.com/SehajveerSingh2005/bloom, GPL-3.0) — **B: reference — rewritten by the owner** | `src-tauri/src/banners.rs` (registry helpers, ShowBanner bookkeeping), `src-tauri/src/osd.rs` (hide/restore native flyout, guard process), `src/features/notices/otp.ts` + tests (ported to Rust), `src-tauri/src/downloads.rs` (download tracker, ReadDirectoryChangesW watcher), `power.rs` (Keep Awake guard thread); `sysevents.rs` ideas only | `crates/dyn-win-notify`, `crates/dyn-win-system`, download/keep-awake backends |
| MeetingBar — github.com/leits/MeetingBar @ c8deee4 (Apache-2.0; no NOTICE file in the repo) — **A** | `MeetingBar/Meetings/MeetingProvider.swift` (provider URL regexes), `MeetingLinkDetector.swift` (candidate ranking, SafeLink / Google redirect / Clari unwrapping, HTML-notes stripping); test cases from `MeetingBarLogicTests/MeetingLink*Tests.swift`. Changed: ported to Rust / `regex` (lookahead checked by hand, possessive `*+` → `*`, back-reference split in two), no custom regexes / authuser / icons. Apache-2.0 §4: ship its licence text and say the files were modified | `crates/dyn-core/src/meeting_link.rs` |
| boring.notch — TheBoredTeam (GPL-3.0) — **B: reference — rewritten by the owner** | DragDetector logic (global drag watch → open Shelf) | `app/src/input.rs`, `crates/dyn-style/src/gesture.rs` (DragWatch) |
| NotchDrop — github.com/Lakr233/NotchDrop (MIT) — **B** | Idea only: two-stage hover bulge + haptic pacing | `app/src/input.rs`, `app/src/gestures.rs` |
| Atoll — github.com/Ebullioscopic/Atoll (GPL-3.0) — **A** | `DynamicIsland/audio/PerAppVolume/AppVolumeTap.swift` (process tap + private stacked aggregate, gain ramp in the IO proc, teardown order), `managers/PerAppVolumeManager.swift` (tap only adjusted apps, helper bundle-id roll-up, playing-first ordering, rebuild on output change) — ported to Rust | `crates/dyn-mac-system/src/mixer/{mod,tap}.rs`, `crates/dyn-core/src/mixer.rs` |
| FineTune — github.com/ronitsingh10/FineTune (GPL-3.0, © 2026 Ronit Singh) — **A** | `Audio/Engine/OrphanedTapCleanup.swift` (destroy our leftover aggregates at launch), `Audio/Permission/AudioRecordingPermission.swift` (TCC `TCCAccessPreflight` / `TCCAccessRequest` via dlopen) — ported to Rust | `crates/dyn-mac-system/src/mixer/{tap,permission}.rs` |
| deej — github.com/omriharel/deej (MIT) — **B** | Idea only: Windows audio sessions grouped per process executable (`pkg/deej/session_finder_windows.go`); our code is written from the Core Audio docs. EarTrumpet was not used (licence). | `crates/dyn-win-system/src/mixer.rs` |
| CodexBar — github.com/steipete/CodexBar (MIT, © 2026 Peter Steinberger) — **B** (API knowledge only) | Claude OAuth usage request (`/api/oauth/usage`, `Authorization: Bearer`, `anthropic-beta: oauth-2025-04-20`) and the response mapping (`five_hour` → session, `seven_day` with `seven_day_oauth_apps` fallback, `utilization` + `resets_at`); 429 / Retry-After handling | `crates/dyn-core/src/quota.rs` (`parse_claude_usage`), `crates/dyn-quota/src/sources.rs` (`UreqHttp`), `crates/dyn-quota/src/lib.rs` (backoff) |
| codex-island — github.com/ericjypark/codex-island (MIT, © 2026 Eric Park) — **A** | Reading Claude Code's Keychain item `Claude Code-credentials` with `/usr/bin/security find-generic-password … -w` (no ACL prompt), hex-dump decoding, `claudeAiOauth.accessToken` selection; Codex window placement by length | `crates/dyn-core/src/quota.rs` (`parse_claude_credentials`, `parse_codex_line`), `crates/dyn-quota/src/sources.rs` (`KeychainToken`) |
| ccusage — github.com/ccusage/ccusage (MIT, © 2025 ryoppippi) — **A** | 5-hour session blocks (`identifySessionBlocks`: start floored to the hour, 5 h length, gap rule, active block), `message.id:requestId` dedup | `crates/dyn-core/src/quota.rs` (`active_block`, `claude_usage_entry`) |
| OpenAI Codex — github.com/openai/codex (Apache-2.0) — **B** | Format reference only (`TokenCountEvent.rate_limits`, `RateLimitWindow { used_percent, window_minutes, resets_at }`); no code copied, so no NOTICE needed | `crates/dyn-core/src/quota.rs` (`parse_codex_line`) |
| Simple Icons — github.com/simple-icons/simple-icons 16.40.0 (CC0-1.0) — **A** | SVG path data of `claude`, `googlegemini`, `cursor`, `githubcopilot` (Simple Icons dropped OpenAI's marks). The marks are trademarks of their owners, used nominatively to identify the tool; Studio › Agents › "Show brand logos" turns them off | `crates/dyn-style/src/brand.rs` |
| LobeHub lobe-icons — github.com/lobehub/lobe-icons, npm `@lobehub/icons-static-svg` 1.107.0 (MIT, © 2023 LobeHub; keep the copyright + licence notice) — **A** | SVG path data of the `codex` mark (OpenAI's Codex; even-odd fill). Trademark of OpenAI, used nominatively; trademark caution: owner to confirm before a public release (Simple Icons removed OpenAI marks on request) | `crates/dyn-style/src/brand.rs` (`CODEX_PATH`) |
| farouqaldori/claude-island (Apache-2.0, © 2025 Farouq Aldori, no NOTICE file) — **B** | Design reference only, no code copied: hook-bridge approach (forward hook JSON over a local socket, block on `PermissionRequest`), event list, long permission-hook timeout. If code is ever ported, keep the Apache-2.0 licence text and state changes | `crates/dyn-ipc`, `crates/dyn-notify` |
| wxtsky/CodeIsland (MIT, © 2026 wxtsky) — **B** | Design reference only, no code copied: compiled bridge with a short connect timeout, Codex `[features] hooks = true` edit that keeps the rest of `config.toml` | `crates/dyn-ipc/src/install.rs`, `crates/dyn-notify` |
| Rex (closed source, Superlogical) — **B** | Design reference only (observed UI, public docs); no code | `docs/research/2026-12-10-rex-ui.md` |
| Apple HIG / WWDC — **B** | Design reference only (spring presets, geometry) | `docs/research/2026-12-10-apple-island-motion.md` |

Not used (licence): Azr (PolyForm-Noncommercial), Fuyu / Sapphire (AGPL — ideas only), closed apps (NotchNook, Alcove,
DynamicLake Pro, Droppy, TopNotch, NotchBox, Isle, Notchify).
