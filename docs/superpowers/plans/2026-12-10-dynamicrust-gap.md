# DynamicRust gap fill — 2026-12-10

Owner: "oke làm đi, có thể thì copy code về làm cho nhanh, sau khi xong tôi sẽ ghi bản quyền sau".
Source: DynamicRust v1.7.2 (GPL-3.0), behaviour reference + copy allowed. Every copied/adapted block carries
`// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), <file>, modified 2026-12-10`. THIRD_PARTY_NOTICES.md is the owner's.
Gap analysis: DynamicRust has dead config for dock / quick apps / clipboard / taskbar auto-hide (not implemented there) → not done.
Not done: engine knobs (Hz/FPS/RAM mode), font settings, Linux, Spotify Like (OAuth+Premium), browser extension.

## Features (M = macOS, W = Windows)
| # | Feature | Platforms | Wave |
|---|---|---|---|
| 1 | Per-song lyric offset nudge [− offset +] in the island (writes per_track_offsets) | M W | 2 |
| 2 | Audio output device picker in the expanded media page | M W (IPolicyConfig) | 2 |
| 3 | Drag the island anywhere (multi-monitor), magnetic snap, position presets, lock position | M (non-notch) W | 2 |
| 4 | Shuffle / Repeat buttons, hidden when unsupported | M W | 2 |
| 5 | Karaoke lyric transition + 3-line expanded lyric area | M W | 2 |
| 6 | YouTube lyrics: SponsorBlock MV alignment, lyrics by video id (Unison/TTML), NetEase YRC word timing, slowed/sped-up retiming | shared dyn-lyrics (+ video-id plumbing per platform) | 1 |
| 7 | HUDs: brightness (W), Caps/Num Lock (W, M), USB connect/remove (W) | M W | 1 (backends) → 2 (UI glyphs) |
| 8 | Keep expanded (pin) | M W | 2 |
| 9 | System Monitor page (CPU %, RAM) | M W | 2 |
| 10 | Tray Show/Hide island, Reset to defaults, 12/24 h clock, show NetEase translation lines | M W | 2 |
| 11 | Notification banners: Windows toasts + social tabs (IG/FB/Messenger/Zalo/Discord), duration setting | W | 1 (backend) → 2 (banner UI) |
| 12 | Audio-driven visualizer (WASAPI loopback FFT) driving the EQ bars, style setting | W | 1 (backend) → 2 (UI) |
| 13 | Runners-up: media-session switcher, Ctrl-hover click-through, wavy progress style, notch shape on Windows | M W | 3 |

## Rules
- Pure logic in shared crates with tests; platform glue thin. `bash scripts/check-macos.sh` green whenever shared crates or app/ change.
- Settings: new fields in crates/dyn-settings (serde default, clamp, i18n en/vi/zh) + Studio rows on both platforms.
- Idle CPU stays ~0: no new repeating timers except while a feature is visibly active (visualizer only while playing + visible).
- Before reporting, each agent merges current local `main` into its branch and resolves conflicts.
