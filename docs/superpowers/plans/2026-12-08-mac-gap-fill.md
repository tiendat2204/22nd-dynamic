# macOS Gap Fill Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement HANDOFF items 1–10 and the Studio→island wiring so the next Mac session is test-only.

**Architecture:** Every decision rule goes into a platform-neutral crate (`dyn-core`, `dyn-media`, `dyn-lyrics` — all three build and test on Windows) with unit tests. `app` (AppKit, macOS-only) gets thin wiring that is type-checked from Windows with `scripts/check-macos.sh`.

**Tech Stack:** Rust 1.100 (edition 2021), objc2 / AppKit, Core Animation. Zig (`pip install ziglang`) as the C compiler for `ring` when checking the macOS target from Windows.

**Spec:** `docs/superpowers/specs/2026-12-08-mac-gap-fill-design.md`. Behaviour reference: DynamicRust (GPL-3.0), local clone at `C:/Users/Admin/AppData/Local/Temp/claude/s/063297950846/scratchpad/ref/DynamicRust` (files named per task). Ported code keeps an attribution comment and an entry in `THIRD_PARTY_NOTICES.md`.

## Global Constraints

- Idle CPU stays ~0%: no new repeating timers. Only one-shot `dispatch_after` with a generation counter.
- Lyric offset sign everywhere: **positive = lyrics appear later** (matches `dyn_core::active_line` and DynamicRust `eff_pos = pos - offset`).
- Copying code from DynamicRust is allowed (owner decision 2026-12-08; both projects GPL-3.0). Each copied/adapted block gets a comment `// Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), <file>, modified 2026-12-08` and `THIRD_PARTY_NOTICES.md` lists DynamicRust with its NOTICE text (required by its NOTICE: keep copyright, state changes + date).
- Never use the names "Rustamic" / "Dynamic Rust" or their logo in UI strings.
- New user-visible strings go through `settings::t` with en / vi / zh entries in `app/src/settings/i18n.rs`.
- Every task ends green on: `cargo test -p dyn-core -p dyn-media -p dyn-lyrics` and `bash scripts/check-macos.sh` (clippy `-D warnings`, macOS target, all targets).
- Commit after each task; message style `feat(scope): …` / `fix(scope): …`, ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. Guarded music must never outlive reality: a guarded Spotify track that the user paused while a browser clip was frontmost — the island keeps showing it "playing" only until the track's duration ends (or 10 min for unknown duration). Test: `guard_expires_at_track_end` (Task 4).
2. Seek from the island then a late now-playing sample with the *old* position: the lyric must not jump back. Test: `seek_then_stale_sample_within_threshold_is_ignored` (Task 3).
3. Two consecutive tracks from the same album share artwork: art must reappear after 2.2 s, not stay blank. Test: `same_album_same_art_accepted_after_grace` (Task 5).
4. Mouse wheel (non-precise) with tiny deltas (0.1) must still step volume once per notch. Test: `wheel_steps_once_per_event` (Task 2).
5. A lyric file where every line is a credit or "♪" must count as "no lyrics", not a list of empty lines. Test: `only_credits_and_notes_is_empty` (Task 6).

---

### Task 1: macOS type-check script from Windows

**Files:**
- Create: `scripts/check-macos.sh`
- Modify: `docs/HANDOFF.md` (Notes section: one bullet on the script)

**Interfaces:**
- Produces: `bash scripts/check-macos.sh [clippy|check]` (default `clippy`) — exits non-zero on any error/warning.

- [ ] **Step 1: Write the script.** It must: locate zig (`zig` on PATH, else `python -m ziglang` package dir `zig.exe`); write into `${TMPDIR:-/tmp}/dyn-zigcc/` a Python wrapper `zcc.py` that drops `--target=…`, `-target X`, `-arch X`, `-mmacosx-version-min…` from argv and calls `zig cc -target aarch64-macos <rest>`; a `zcc.cmd` (Windows) or `zcc` sh shim calling it; and a `zar` shim calling `zig ar`. Then run, with `DYN_MEDIA_SKIP_HELPER_BUILD=1`, `CC_aarch64_apple_darwin=<shim>`, `AR_aarch64_apple_darwin=<ar shim>`:
  `cargo clippy --workspace --all-targets --target aarch64-apple-darwin -- -D warnings` (or `cargo check …` for `check`). On macOS hosts the script just runs plain `cargo clippy --workspace --all-targets -- -D warnings`.
- [ ] **Step 2: Run it.** `bash scripts/check-macos.sh` → ends with `Finished`, exit 0.
- [ ] **Step 3: Commit** `chore: macOS type-check from Windows via zig`.

---

### Task 2: Scroll accumulator (item 1, logic)

**Files:**
- Create: `crates/dyn-core/src/input.rs`
- Modify: `crates/dyn-core/src/lib.rs` (`pub mod input;`)

**Interfaces:**
- Produces:
  - `pub const SCROLL_STEP_PT: f64 = 26.0;`
  - `#[derive(Debug, Default)] pub struct ScrollAccumulator`
  - `pub fn feed(&mut self, dy: f64, precise: bool, momentum: bool) -> i32` — signed volume steps (+ = up).
  - `pub fn reset(&mut self)` — called at gesture begin.

Rules: momentum events → 0 and no accumulation. Non-precise (wheel) → exactly `dy.signum()` step per event (0 for dy == 0), remainder cleared. Precise → if remainder and `dy` have opposite signs, remainder = 0 first; add `dy`; steps = `(acc / 26).trunc()`; keep the rest.

- [ ] **Step 1: Failing tests** in `input.rs`:
```rust
#[test] fn trackpad_accumulates_26pt_per_step() { let mut a = ScrollAccumulator::default();
  assert_eq!(a.feed(10.0, true, false), 0); assert_eq!(a.feed(10.0, true, false), 0);
  assert_eq!(a.feed(10.0, true, false), 1); assert_eq!(a.feed(60.0, true, false), 2); }
#[test] fn momentum_ignored() { let mut a = ScrollAccumulator::default();
  assert_eq!(a.feed(100.0, true, true), 0); assert_eq!(a.feed(20.0, true, false), 0); }
#[test] fn wheel_steps_once_per_event() { let mut a = ScrollAccumulator::default();
  assert_eq!(a.feed(0.1, false, false), 1); assert_eq!(a.feed(-3.0, false, false), -1);
  assert_eq!(a.feed(0.0, false, false), 0); }
#[test] fn reversal_drops_remainder() { let mut a = ScrollAccumulator::default();
  assert_eq!(a.feed(20.0, true, false), 0); assert_eq!(a.feed(-20.0, true, false), 0);
  assert_eq!(a.feed(-10.0, true, false), -1); }
#[test] fn reset_clears() { let mut a = ScrollAccumulator::default();
  a.feed(25.0, true, false); a.reset(); assert_eq!(a.feed(2.0, true, false), 0); }
```
- [ ] **Step 2:** `cargo test -p dyn-core input` → FAIL (module missing).
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test -p dyn-core` → PASS.
- [ ] **Step 5: Commit** `feat(core): scroll accumulator for trackpad volume`.

---

### Task 3: Lyric clock + effective offset (items 4, 5, logic)

**Files:**
- Create: `crates/dyn-core/src/clock.rs`
- Modify: `crates/dyn-core/src/lib.rs` (`pub mod clock;`, `AudioState::default_is_bluetooth`)

Reference: DynamicRust `src/ui.rs` `estimate_pos_at` (~L1285) and snap rule (~L1637); `effective_lyrics_offset` (~L616).

**Interfaces:**
- Produces:
  - `pub const LYRIC_SNAP_SECS: f64 = 0.35;`
  - `#[derive(Debug, Clone)] pub struct LyricClock` with `pub fn new() -> Self`
  - `pub fn observe(&mut self, track_key: &str, sample_pos: f64, rate: f64, playing: bool, duration: f64, now: Instant)`
  - `pub fn seek(&mut self, pos: f64, now: Instant)`
  - `pub fn position(&self, now: Instant) -> f64` — `anchor + elapsed*rate` while playing, frozen when paused, clamped to `[0, duration]` when `duration > 0`.
  - `pub fn effective_lyric_offset(global_s: f64, bluetooth_s: f64, on_bluetooth: bool, per_track_s: f64) -> f64` = `(if on_bluetooth { bluetooth_s } else { global_s }) + per_track_s` (Bluetooth *replaces* the global base, as DynamicRust does).
  - `impl AudioState { pub fn default_is_bluetooth(&self) -> bool }` — default output's `kind == AudioDeviceKind::Bluetooth`.

`observe` rule: `predicted = self.position(now)`. Snap (anchor = sample) when track key changed, `!playing`, previously not playing, `sample > predicted`, or `predicted - sample > 0.35`. Otherwise (backward jitter ≤ 0.35 s) re-anchor at `predicted`. Always store rate / playing / duration / key.

- [ ] **Step 1: Failing tests** (`t0 = Instant::now()`, `s(x) = Duration::from_secs_f64(x)`):
```rust
#[test] fn advances_while_playing() { let mut c = LyricClock::new();
  c.observe("k", 10.0, 1.0, true, 200.0, t0); assert!((c.position(t0 + s(1.0)) - 11.0).abs() < 1e-9); }
#[test] fn forward_sample_followed() { /* observe 10@t0, observe 11.2@t0+1 → position(t0+1)=11.2 */ }
#[test] fn small_backward_jitter_ignored() { /* observe 10@t0; observe 10.8@t0+1 → position(t0+1)=11.0, position(t0+2)=12.0 */ }
#[test] fn big_backward_jump_snaps() { /* observe 10@t0; observe 5@t0+1 → 5.0 */ }
#[test] fn track_change_snaps() { /* observe "a" 100@t0; observe "b" 0.5@t0+1 → 0.5 */ }
#[test] fn paused_is_frozen() { /* observe 30, playing=false → position(t0+5)=30 */ }
#[test] fn seek_then_stale_sample_within_threshold_is_ignored() {
  /* observe 10@t0; seek(60, t0+1); observe 59.8@t0+1.1 (stale-ish) → position(t0+1.1) == 60.1 */ }
#[test] fn clamped_to_duration() { /* observe 199.5, duration 200 → position(t0+5) = 200 */ }
#[test] fn offset_bluetooth_replaces_global() {
  assert!((effective_lyric_offset(0.1, 0.22, false, 0.05) - 0.15).abs() < 1e-9);
  assert!((effective_lyric_offset(0.1, 0.22, true, 0.05) - 0.27).abs() < 1e-9); }
#[test] fn default_bluetooth_detection() { /* AudioState with default_output Some(2), outputs [ {1,BuiltInSpeaker}, {2,Bluetooth} ] → true; default 1 → false; None → false */ }
```
- [ ] **Step 2:** `cargo test -p dyn-core clock` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test -p dyn-core` → PASS.
- [ ] **Step 5: Commit** `feat(core): monotonic lyric clock and effective offset`.

---

### Task 4: Playing-music guard (item 2, logic)

**Files:**
- Create: `crates/dyn-media/src/guard.rs`
- Modify: `crates/dyn-media/src/lib.rs` (`pub mod guard; pub use guard::MusicGuard;`)

Reference: DynamicRust `src/media.rs` `PlayingMusicGuard` (~L520–560). Noise criteria stay `noise::is_noise` (already stricter than DynamicRust's guarded rule: any browser item < 60 s or without artist is noise).

**Interfaces:**
- Consumes: `crate::is_noise(&NowPlaying) -> bool`, `NowPlaying::{track_key, position_now}`.
- Produces: `#[derive(Debug, Default)] pub struct MusicGuard`; `pub fn filter(&mut self, next: Option<NowPlaying>) -> Option<NowPlaying>`; `pub fn is_holding(&self) -> bool`.

Rules for `filter` (used only when Web Browsing Mode is on):
- `Some(n)` not noise: if `n.is_playing` → hold `n`; else if held has the same `track_key` → drop the hold. Return `Some(n)`.
- `Some(n)` noise, or `None`: if the hold is alive return a clone of the held item (its `elapsed/timestamp` make `position_now` extrapolate); otherwise drop it and return `None`.
- Alive: `duration >= 15` → `position_now() < duration`; else age since `timestamp` < 600 s.

- [ ] **Step 1: Failing tests** (helper `np(bundle, title, artist, duration, elapsed_ago_secs, playing)` building `timestamp = now - elapsed_ago`):
```rust
#[test] fn clip_does_not_replace_playing_music() { /* filter(spotify playing 200s) ; filter(chrome "x #shorts" 30s) → Some(title=spotify) */ }
#[test] fn none_while_guarded_keeps_music() { /* hold spotify; filter(None) → Some(spotify) */ }
#[test] fn guard_expires_at_track_end() { /* spotify duration 200, elapsed 10, timestamp 195 s ago; then noise → None, is_holding()==false */ }
#[test] fn unknown_duration_expires_after_ten_minutes() { /* duration 0, timestamp 601 s ago → None */ }
#[test] fn pause_drops_guard() { /* hold spotify; filter(spotify paused) → Some(paused); filter(noise) → None */ }
#[test] fn real_browser_music_replaces_hold() { /* hold spotify; filter(chrome "Bohemian Rhapsody"/"Queen Official" 355s playing) → that */ }
#[test] fn nothing_held_noise_is_none() { /* filter(chrome noise) → None */ }
```
- [ ] **Step 2:** `cargo test -p dyn-media guard` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test -p dyn-media` → PASS.
- [ ] **Step 5: Commit** `feat(media): keep playing music when a browser clip takes over`.

---

### Task 5: Stale-artwork gate (item 6, logic)

**Files:**
- Create: `crates/dyn-media/src/artgate.rs`
- Modify: `crates/dyn-media/src/lib.rs` (`pub mod artgate; pub use artgate::{ArtworkGate, ArtDecision};`)

Reference: DynamicRust `src/media.rs` `ThumbnailTracker` + `tracks_may_share_artwork` (~L359–465). The 4.5 s retry window there exists because Windows polls; on macOS the adapter streams changes, so only the 2.2 s grace is needed, re-checked once by the controller.

**Interfaces:**
- Produces:
  - `pub const STALE_GRACE: Duration = Duration::from_millis(2200);`
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub enum ArtDecision { Keep, Show(String), Clear }`
  - `#[derive(Debug, Default)] pub struct ArtworkGate`
  - `pub fn observe(&mut self, prev: Option<&NowPlaying>, next: &NowPlaying, track_changed: bool, now: Instant) -> ArtDecision`
  - `pub fn recheck_at(&self) -> Option<Instant>` — when a same-album stale id becomes acceptable (controller schedules one `dispatch_after` for it).

Rules: on `track_changed`: stale = current id (taken), `allow_after = shares_art(prev, next).then(now + STALE_GRACE)` where shares_art = same non-empty album or same non-empty artist (case-insensitive, trimmed). Then for `next.artwork_id`: `None` → `Clear` if track changed else `Keep`; equals stale and (`allow_after` is None or `now < allow_after`) → `Clear` if track changed else `Keep`; differs from current → becomes current, stale cleared, `Show(id)`; else `Keep`.

- [ ] **Step 1: Failing tests:**
```rust
#[test] fn new_art_shown() { /* first observe with id "a" → Show("a"); same again → Keep */ }
#[test] fn unrelated_track_stale_art_rejected_forever() { /* A(artist X,id a) → B(artist Y, id a, changed) → Clear; observe B again at +5s → Keep; recheck_at()==None */ }
#[test] fn same_album_same_art_accepted_after_grace() { /* A(album Z,id a) → B(album Z,id a, changed @t0) → Clear; recheck_at()==Some(t0+2.2s); observe B @t0+2.3s → Show("a") */ }
#[test] fn fresh_art_after_change_shown() { /* A id a → B id b changed → Show("b") */ }
#[test] fn missing_art_on_change_clears() { /* A id a → B None changed → Clear */ }
```
- [ ] **Step 2:** `cargo test -p dyn-media artgate` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test -p dyn-media` → PASS.
- [ ] **Step 5: Commit** `feat(media): stale artwork gate on track change`.

---

### Task 6: Lyric cleanup (item 9)

**Files:**
- Create: `crates/dyn-lyrics/src/clean.rs` (credit / notice detection, ported from DynamicRust `src/lyrics.rs` L611–702 with attribution comment)
- Modify: `crates/dyn-lyrics/src/lrc.rs` (apply cleanup in `parse_lrc`), `crates/dyn-lyrics/src/providers.rs` (delete NetEase-only `is_credit_line`, keep its test cases moved to `clean.rs`), `crates/dyn-lyrics/src/service.rs` (disk cache key), `crates/dyn-lyrics/src/lib.rs`, `THIRD_PARTY_NOTICES.md` (DynamicRust entry: name, author AndrewNg (AndrewQng), URL, GPL-3.0, "credit-line tag lists ported 2026-12-08")

**Interfaces:**
- Produces: `pub fn is_credit_or_notice_line(text: &str) -> bool` (clean.rs); `pub(crate) fn cache_key(track_key: &str, duration: f64) -> String` (service.rs) = `format!("{track_key}\u{1f}{}", duration.round() as i64)`; `pub const WORD_TAIL_SECS: f64 = 0.6;` (lrc.rs).

`parse_lrc` changes: (a) credit/notice lines are dropped for every provider; (b) a line with no alphanumeric char (e.g. "♪", "...", "---") becomes an empty break line (then the existing break rules apply); (c) for a single-timestamp line with enhanced word tags, end = last word stamp + 0.6 s; if the next non-empty line starts more than `BREAK_MIN_GAP` after that end, insert an empty break at end; (d) if no non-empty line remains, return empty.

- [ ] **Step 1: Failing tests:**
```rust
// clean.rs
#[test] fn credit_lines() { for t in ["作词 : X","作曲：Y","Written by: A","Lyrics by: B","Producer：C","编曲 : D","纯音乐，请欣赏"] { assert!(is_credit_or_notice_line(t), "{t}"); }
  for t in ["Love: is all you need","Hello world","Baby: come back"] { assert!(!is_credit_or_notice_line(t), "{t}"); } }
// lrc.rs
#[test] fn credits_dropped_for_any_provider() { texts(parse_lrc("[00:01.00]作词 : X\n[00:05.00]Hello")) == ["Hello"] }
#[test] fn music_note_becomes_break() { texts(parse_lrc("[00:01.00]A\n[00:10.00]♪\n[00:20.00]B")) == ["A","","B"] }
#[test] fn word_timing_gap_inserts_break() { let l = parse_lrc("[00:01.00]<00:01.00>Hello <00:02.00>world\n[00:20.00]Next");
  starts(&l) == [1.0, 2.6, 20.0]; texts(&l) == ["Hello world","","Next"] }
#[test] fn only_credits_and_notes_is_empty() { assert!(parse_lrc("[00:01.00]作词 : X\n[00:02.00]♪\n").is_empty()) }
// service.rs
#[test] fn cache_key_includes_rounded_duration() { assert_eq!(cache_key("k",215.4), cache_key("k",215.0)); assert_ne!(cache_key("k",215.0), cache_key("k",230.0)); }
```
- [ ] **Step 2:** `cargo test -p dyn-lyrics` → new tests FAIL.
- [ ] **Step 3:** Implement; disk cache `get`/`put` in `Worker::resolve` use `cache_key(&job.key, job.duration)` (memo keeps `job.key`).
- [ ] **Step 4:** `cargo test -p dyn-lyrics` → all PASS (existing tests included).
- [ ] **Step 5: Commit** `feat(lyrics): credit/♪ cleanup for all providers, word-timing gaps, duration cache key`.

---

### Task 7: Controller wiring for items 2, 4, 5, 6

**Files:**
- Modify: `app/src/controller.rs`, `app/src/settings/config.rs`

**Interfaces:**
- Consumes: `MusicGuard::filter`, `ArtworkGate::{observe, recheck_at}`, `LyricClock::{observe, seek, position}`, `effective_lyric_offset`, `AudioState::default_is_bluetooth`.
- Produces (config): `Lyrics.bluetooth_offset_s: f64` (default 0.22, clamped to `OFFSET_RANGE`), `Lyrics.auto_bluetooth_offset: bool` (default true), `Lyrics::offset_for(&self, artist: &str, title: &str, on_bluetooth: bool) -> f64` (replaces the old `offset_for(track_key)`; uses `config::track_key(artist, title)` for the per-track map). Doc comment of `global_offset_s` fixed to "Positive = lyrics appear later."
- Produces (controller): `pub fn on_settings(cfg: &Config)` (filled in Task 11; create it empty here only if needed).

Changes:
- `State`: add `guard: MusicGuard`, `art_gate: ArtworkGate`, `clock: LyricClock`, `stale_art: Option<(String, Retained<NSImage>)>`; remove `lyrics_offset`.
- `on_now_playing`: `np = if web_filter { guard.filter(np) } else { np }`; compute `track_changed`; run `art_gate.observe(prev, n, track_changed, Instant::now())`: `Show(id)` → decode bytes if present, else reuse `stale_art` when its id matches; `Clear` → stash current image+id into `stale_art`, clear artwork/accent; `Keep` → unchanged. If `recheck_at()` is `Some(t)`, one generation-guarded `island::dispatch_after` re-runs the gate with the current `now` at `t`. Feed `clock.observe(track_key, n.position_now(), n.playback_rate, n.is_playing, n.duration, now)`.
- `schedule_lyrics` and `refresh`: position = `clock.position(Instant::now())`; offset = `settings::read(|c| c.lyrics.offset_for(&n.artist, &n.title, c.lyrics.auto_bluetooth_offset && audio_is_bt))`.
- `action("seek:…")`: also `clock.seek(secs, now)`.

- [ ] **Step 1:** Implement the config change; update existing config tests in `config.rs` that call `offset_for` and add `bluetooth_offset_default_and_clamp` (default 0.22; 9.0 clamps to 5.0; NaN → 0.22).
- [ ] **Step 2:** Implement controller changes.
- [ ] **Step 3:** `bash scripts/check-macos.sh` → clean. `cargo test -p dyn-core -p dyn-media -p dyn-lyrics` → PASS.
- [ ] **Step 4: Commit** `feat(app): music guard, artwork gate, monotonic lyric clock, Bluetooth lyric offset`.

---

### Task 8: Island input — scroll, hover delay, middle click (items 1, 7, 8)

**Files:**
- Modify: `app/src/island.rs`, `app/src/settings/config.rs` (default `hover_delay_ms` 120 → 90)

**Interfaces:**
- Consumes: `dyn_core::input::ScrollAccumulator`, `settings::read`.

Changes:
- `Island` gets `scroll: RefCell<ScrollAccumulator>` and `hover_gen: Cell<u64>`.
- `scrollWheel:` → if `e.phase()` contains `NSEventPhase::Began` → `reset()`; `steps = feed(e.scrollingDeltaY(), e.hasPreciseScrollingDeltas(), e.momentumPhase() != NSEventPhase::None)`; fire `volume-up` / `volume-down` `steps.abs()` times.
- `hover(true)`: if `!island.hover_open` → nothing. Else bump `hover_gen`, `dispatch_after(hover_delay_ms / 1000.0, …)` that expands only if the generation is unchanged and `mouse_inside()`. A delay of 0 expands immediately. `hover(false)`: bump `hover_gen`, then existing collapse logic.
- Add `otherMouseDown:` → `e.buttonNumber() == 2` → `fire("toggle")`.

- [ ] **Step 1:** Implement; update the config default test if one asserts 120.
- [ ] **Step 2:** `bash scripts/check-macos.sh` → clean.
- [ ] **Step 3: Commit** `feat(island): trackpad volume steps, hover-open delay, middle-click play/pause`.

---

### Task 9: Lyric line in the compact notch island (item 3)

**Files:**
- Modify: `app/src/island.rs`

**Interfaces:**
- Produces: `const COMPACT_LYRIC_ROW: CGFloat = 22.0;`, `fn compact_lyric_visible(&self) -> bool` = notch display && `settings.lyrics.enabled` && media present && current lyric non-empty.

Changes: `CompactView` gets a `lyric: Retained<NSTextField>` (12 pt medium, alpha 0.9, tail truncation, alignment from `lyrics.align`). When visible, `size_for(Some(n), Compact)` = `(n.width + 2·46, n.height + COMPACT_LYRIC_ROW)` and radius 14; the label sits in the bottom row (`x = 12`, `width = size.width − 24`, `height = 16`, `y = 3`). `render_content` updates it with the same transition as the floating pill text. `set_display` re-applies `Compact` when visibility flips (same pattern as `lyrics_changed`).

- [ ] **Step 1:** Implement.
- [ ] **Step 2:** `bash scripts/check-macos.sh` → clean.
- [ ] **Step 3: Commit** `feat(island): lyric row under the notch in compact mode`.

---

### Task 10: Display changes + single instance (item 10)

**Files:**
- Create: `app/src/single.rs`
- Modify: `app/src/island.rs`, `app/src/main.rs`

**Interfaces:**
- Produces: `pub fn acquire() -> Result<std::fs::File, std::io::Error>` (single.rs; locks `~/Library/Application Support/22nd Dynamic/instance.lock` with `File::try_lock`, creating the directory); `pub fn set_geometry(&self, geo: Geometry)` (Island; `geo` becomes `Cell<Geometry>`); `fn panel_frame(geo: &Geometry) -> NSRect` (shared by `build` and `set_geometry`).

Changes: `main()` calls `single::acquire()` before `NSApplication`; on `TryLockError::WouldBlock` print "22nd Dynamic is already running" and exit 0; keep the `File` alive for the process (`std::mem::forget` or a static). Observe `NSApplicationDidChangeScreenParametersNotification`; debounce 0.3 s with a generation counter; then `screen::detect(mtm, fake_notch)` and `island.set_geometry(geo)` which moves the panel (`setFrame_display`) and re-applies the current mode without animation.

- [ ] **Step 1:** Implement.
- [ ] **Step 2:** `bash scripts/check-macos.sh` → clean.
- [ ] **Step 3: Commit** `feat(app): follow display changes; single instance lock`.

---

### Task 11: Studio settings → island and controller

**Files:**
- Modify: `app/src/main.rs`, `app/src/island.rs`, `app/src/controller.rs`, `app/src/settings/i18n.rs`

**Interfaces:**
- Produces: `pub fn apply_settings(&self, cfg: &Config)` (Island); `pub fn on_settings(cfg: &Config)` (controller). `main.rs` calls both once after install and in `settings::subscribe`.

Mapping (everything else in `Config` stays unwired and is listed in HANDOFF):
- `glass.dim` → `glass_dim` and re-fade of the black layer; `glass.preset.tint()` → `NSGlassEffectView.setTintColor` when that class is in use; `rim_light` → rim visible; `glint` → skip `sweep`; `rim_intensity` → rim container opacity; `shadow` → body layer shadow (opacity 0.35, radius 12, offset (0,−3)) on/off.
- `accent`: named → fixed rgb in `refresh`; `AlbumArt` → current artwork tint.
- `island.show_clock` → idle clock text empty when off.
- `lyrics.enabled` off → no lyric requests, `lyric = None`, `has_lyrics = false`. `lyrics.transition` + `transition_speed` → `push_transition` (Fade = `kCATransitionFade`, Slide = push from top, Wipe = `kCATransitionMoveIn` from right, Instant = no animation), duration `0.32 / transition_speed`.
- `media.web_browsing_mode` → `web_filter`.
- `system.replace_system_hud` → start `HudInterceptor` swallowing only when on; restart on change. `charging_activity` / `bluetooth_activity` gate `on_power` / `on_bluetooth`. `island.fullscreen_autohide` gates `Event::Fullscreen` suppression.
- Strings: "Focus done" → `t("island.focus_done")` (en "Focus done", vi "Hết giờ tập trung", zh "专注完成").
- Not wired (needs a layout rework, recorded in HANDOFF): `island.scale`, `show_battery`, `show_cpu_ram`, `privacy_dots`, `ghost_mode`, `auto_hide_top_edge`, `lyrics.pill_lines`, `pill_width`, `show_icon`.

- [ ] **Step 1:** Implement.
- [ ] **Step 2:** `bash scripts/check-macos.sh` → clean.
- [ ] **Step 3: Commit** `feat(app): wire Studio settings into the island`.

---

### Task 12: HANDOFF checklist + final verification

**Files:**
- Modify: `docs/HANDOFF.md`, `docs/superpowers/specs/2026-12-08-mac-gap-fill-design.md` (item 4: Bluetooth offset *replaces* the global base; Studio wiring: scale and the other unwired fields deferred)

- [ ] **Step 1:** Replace "Next (agreed plan, not started)" with "Done on Windows, needs Mac test" — one checklist line per item 1–10 and per wired setting, each naming the exact action and expected result (e.g. "Two-finger scroll 26 pt over the island → volume HUD +1/16; momentum after lift-off does nothing").
- [ ] **Step 2:** Run `cargo test -p dyn-core -p dyn-media -p dyn-lyrics` and `bash scripts/check-macos.sh`; paste the summary lines into HANDOFF Status.
- [ ] **Step 3: Commit** `docs: handoff checklist for Mac testing`.
