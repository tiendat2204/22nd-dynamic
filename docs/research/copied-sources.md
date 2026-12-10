# Copied / adapted sources — for the owner's licence & credit pass

Code was copied or ported without attribution comments (owner's instruction, 2026-12-10); this list is what the
agents reported so the owner can add `THIRD_PARTY_NOTICES.md` entries and any required NOTICE files.

| Source (licence) | What | Where in 22nd Dynamic |
|---|---|---|
| DynamicRust — github.com/AndrewQng/DynamicRust (GPL-3.0) | Media/GSMTC backend, browser noise/guard, lyrics (YRC, Unison/TTML by video id, SponsorBlock, retiming, credit filters), audio/volume/Bluetooth/battery, notifications (toasts + social tabs), spectrum visualizer, system HUDs (brightness, Caps/Num Lock, USB), drag/snap/presets, pin, System Monitor, output picker, shuffle/repeat, karaoke, behaviour of many settings | `crates/dyn-win-media`, `crates/dyn-win-system`, `crates/dyn-win-notify`, `crates/dyn-lyrics`, `crates/dyn-media`, `app-win/`, parts of `app/` |
| crest (GPL-3.0; some files adapted from Bloom, GPL — keep both credits) | `src-tauri/src/banners.rs` (registry helpers, ShowBanner bookkeeping), `src-tauri/src/osd.rs` (hide/restore native flyout, guard process), `src/features/notices/otp.ts` + tests (ported to Rust), `src-tauri/src/downloads.rs` (download tracker, ReadDirectoryChangesW watcher), `power.rs` (Keep Awake guard thread); `sysevents.rs` ideas only | `crates/dyn-win-notify`, `crates/dyn-win-system`, download/keep-awake backends |
| MeetingBar — github.com/leits/MeetingBar @ c8deee4 (Apache-2.0; no NOTICE file in the repo) | `MeetingBar/Meetings/MeetingProvider.swift` (provider URL regexes), `MeetingLinkDetector.swift` (candidate ranking, SafeLink / Google redirect / Clari unwrapping, HTML-notes stripping); test cases from `MeetingBarLogicTests/MeetingLink*Tests.swift`. Changed: ported to Rust / `regex` (lookahead checked by hand, possessive `*+` → `*`, back-reference split in two), no custom regexes / authuser / icons. Apache-2.0 §4: ship its licence text and say the files were modified | `crates/dyn-core/src/meeting_link.rs` |
| boring.notch — TheBoredTeam (GPL-3.0) | DragDetector logic (global drag watch → open Shelf) | `app/src/input.rs`, `crates/dyn-style/src/gesture.rs` (DragWatch) |
| NotchDrop (MIT) | Idea only: two-stage hover bulge + haptic pacing | `app/src/input.rs`, `app/src/gestures.rs` |
| Atoll — github.com/Ebullioscopic/Atoll (GPL-3.0) | `DynamicIsland/audio/PerAppVolume/AppVolumeTap.swift` (process tap + private stacked aggregate, gain ramp in the IO proc, teardown order), `managers/PerAppVolumeManager.swift` (tap only adjusted apps, helper bundle-id roll-up, playing-first ordering, rebuild on output change) — ported to Rust | `crates/dyn-mac-system/src/mixer/{mod,tap}.rs`, `crates/dyn-core/src/mixer.rs` |
| FineTune — github.com/ronitsingh10/FineTune (GPL-3.0) | `Audio/Engine/OrphanedTapCleanup.swift` (destroy our leftover aggregates at launch), `Audio/Permission/AudioRecordingPermission.swift` (TCC `TCCAccessPreflight` / `TCCAccessRequest` via dlopen) — ported to Rust | `crates/dyn-mac-system/src/mixer/{tap,permission}.rs` |
| deej — github.com/omriharel/deej (MIT) | Idea only: Windows audio sessions grouped per process executable (`pkg/deej/session_finder_windows.go`); our code is written from the Core Audio docs. EarTrumpet was not used (licence). | `crates/dyn-win-system/src/mixer.rs` |
| Rex (closed source, Superlogical) | Design reference only (observed UI, public docs); no code | `docs/research/2026-12-10-rex-ui.md` |
| Apple HIG / WWDC | Design reference only (spring presets, geometry) | `docs/research/2026-12-10-apple-island-motion.md` |

Not used (licence): Azr (PolyForm-Noncommercial), Fuyu / Sapphire (AGPL — ideas only), closed apps (NotchNook, Alcove,
DynamicLake Pro, Droppy, TopNotch, NotchBox, Isle, Notchify).
