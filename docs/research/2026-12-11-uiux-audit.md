# UI/UX audit — Windows island + Studio (2026-12-11)

Research only. No code was changed. Compared against Apple's Dynamic Island / Live Activities HIG and Liquid Glass
(`2026-12-10-apple-island-motion.md`) and Rex's UI (`2026-12-10-rex-ui.md`).

## Method

- `cargo build -p app-win` (debug, `main` @ `0075aca`), run as `DYN_INSTANCE=uiaudit` with `APPDATA` /
  `LOCALAPPDATA` pointed at a scratch folder (`scratchpad/uiux-appdata`). Notifications, updates, Rex, hot-process
  and the hotkey were switched off in that scratch config. `DYN_OPEN_DRY_RUN=1` and `DYN_OUTPUT_DRY_RUN=1` were set.
- Actions were sent with a helper that posts `WM_COPYDATA` only to **our own PID's** `22ndDynamic.Main` window.
  `--action=` was not used: `ui::send_action` picks the *first* message window of that class, so with two instances
  running it can reach the wrong one. Worth fixing on its own (see "Side findings").
- Screens were grabbed with `Graphics.CopyFromScreen` (physical pixels, 100 % DPI, 1920×1080 primary display). Strips
  are 40–120 ms apart and rendered as contact sheets (`*-sheet-*.png`; the frame number is in the corner).
- Most shots are over the owner's real desktop (a dark browser tab strip over light photos), which tests legibility
  well. A neutral light backdrop window was shown only briefly for the light-background test (56, 57).
- The non-demo run read the system's media session and outputs. Nothing was controlled: no media keys, no volume
  writes, and output switching was in dry-run.

**Not captured, and why:** agent ask card (needs the IPC pipe and agents on), AI quota ring (Windows has no demo
flag and turning it on reads the owner's `~/.claude` credentials), hot-process and privacy naming (Windows TODO),
OTP banner (notifications off on purpose), Windows light/dark theme and High Contrast (system settings belonging to
the owner; not switched), Reduce Motion.

Screenshots are in `C:/Users/Admin/AppData/Local/Temp/claude/s/063297950846/scratchpad/uiux/`:

| File | State |
|---|---|
| `01-idle-dark`, `z01-idle` | Idle clock pill |
| `02-compact-media`, `z02-compact`, `11-compact-karaoke`, `z11-compact` | Compact media / karaoke |
| `04-expanded-media`, `z04-expanded-top`, `z04-expanded-bottom` | Expanded media |
| `09-lyrics-3line`, `s-lyrics`, `24-sheet-karaoke` | 3-line lyrics, karaoke sweep and line step |
| `s-pages-1` (05 shelf empty, 06 timer, 07 system demo, 08 dev empty) | Pages |
| `58-shelf-items`, `59-timer-running`, `s-shelf-timer-peek` | Shelf with items, timer running, peek |
| `12-split`, `25-sheet-split` | Split bubble |
| `13-activity-volume`, `z13-activity`, `28-sheet-caps`, `29-sheet-bright`, `z29-bright-stale` | Activity HUDs |
| `s-alerts` (14-alert-*), `27-sheet-alert` | Alert cards: focus / working / blocked / error / bt / usb |
| `s-system-events` (30–39) | Notices, device, download |
| `s-dev-cards`, `s-dev-cards2` (40–45) | Command cards (done / failed / running), ports, calendar pill + card |
| `s-dev-page` (50 dev page, 51 system live, 53 empty compact) | Dev tab, live System page |
| `52-picker-output`, `53-picker-apps` | Output picker + mixer |
| `s-update-light` (55 update card, 56/57 light background) | Update card, glass over a light background |
| `20-sheet-expand`, `21-sheet-collapse`, `22-sheet-tab`, `29b-sheet-nowfake` | Motion: expand, collapse, tab switch, track change |
| `61-studio-*`, `s-studio` | Studio sections |

---

## What already works (keep it)

- **The tab track** is Rex's recessed pill with a raised capsule. The capsule slides between tabs while the content
  cross-fades and the height follows (`22-sheet-tab`). This is the best piece of motion in the app.
- **Expand** is shape-first: the shape leads, the art FLIPs and the content resolves while the spring settles
  (~320 ms, `20-sheet-expand`).
- **Expanded 3-line lyrics**: a dim previous line, a bold current line and a dim next line. The line step is a short
  spring scroll, and the karaoke sweep is smooth and word-timed (`24-sheet-karaoke`).
- **Alert cards** speak the Rex status vocabulary: "•••" grey working dots, blue "!" for attention, red ✕, a green
  check. The capsule radius is concentric with the icon disc (inset 14, disc r 28, card r 42), and arrival does a
  1.12× bounce that settles in ~360 ms (`27-sheet-alert`).
- **The segmented control** in the picker (Output | Apps) and the raised "waiting" row on the Dev page are good Rex
  surface layers.
- **Studio**: page titles with one-line descriptions, rows that wrap long text, and conditional rows that grey out
  under a parent toggle.

---

## Findings by screen

### Glass / every surface (highest impact)

- **Over light backgrounds the island stops being legible.** With Liquid on Windows, total darkening is about 0.46
  (`dyn_style::glass` table: tint α 0.105 + dim 0.40). Over a light wallpaper the island turns mid-grey,
  `#6f7279` (`56`, `57`). Measured contrast:
  - secondary "Spotify": **2.05:1**;
  - artist "M83": 2.87:1;
  - primary lyric and compact text: 4.3–4.4:1.

  Apple keeps the island opaque black, and Liquid Glass adds dimming behind text. The team's own rule
  (`rex-ui.md` §1.2) is text ≥ 4.5:1, body ≥ 7:1.
- **The secondary label fails even over dark backgrounds.** Secondary α 0.60 measures **3.54:1** on the expanded
  card (`04`), so the "Spotify" eyebrow, times and subtitles are under 4.5:1.
- **The lower half of the expanded card takes on the colour of whatever is behind it.** Olive or beige haze shows in
  the bottom-right corner of every expanded shot (`z04-expanded-bottom`), right where the lyric line sits.
  Shape-dependent "thickness" (G10) should mean *more* density on the big shape, not less.

### Idle / compact

- Idle (`z01-idle`) is clean: the clock is centred and bold, and the rim hairline is visible.
- **Compact media is good** (`z02-compact`). The art (r ≈ 7) is concentric with the cap, the text is bold and the
  equalizer is tinted with the art accent.
- **Karaoke compact is dim when the line has no fill.** `island.rs` ~3789 always paints the compact lyric at
  `KARAOKE_BASE` (45 % white) when Karaoke is chosen. The white fill overlay only runs when `sync_compact_fill` finds
  a fill that *fits*. So a long, scrolling line, or a line with no fill, stays at 45 % for its whole life
  (`z12-split` shows the dim state).
- **An empty compact pill.** After media was cleared (`now:none`, with the system session paused), the pill showed
  art + an empty text box + "····" (`53-after`). The expanded media page showed "Not Playing" next to the last
  track's artwork (`52-picker`, first attempt). The art looks stale; this needs a check against a real pause or stop.
- **The track title is centred when no lyric shows** ("Midnight City · M83", `29b`), while titles are meant to be
  left-aligned (`compact_align`). Worth checking: it reads like a lyric.

### Expanded media (`04`, `z04-*`)

- **The right side of the title block is empty.** Apple's expanded Now Playing keeps the waveform trailing the
  title. Here the compact's equalizer disappears on expand, which breaks continuity: the trailing element of compact
  should become the trailing element of expanded.
- **The header controls don't match the tabs.** The tabs sit in a recessed track, but pin, output and gear float
  bare on the right. The gear is *filled* while pin and output are outline glyphs. Rex keeps all the chrome quiet and
  in one style.
- **Shuffle and repeat show no on/off state.** Both are full white whether on or off; the demo has shuffle *on*.
  Apple tints the active state with a platter. Repeat-one shows its "1" badge, so only repeat is readable.
- **The title block is top-aligned to the art.** It is about 12 px short at the bottom; centring it on the 64 pt art
  would balance the row.
- **The lyric area sits low.** The next line is ~20 px above the edge while the previous line is 39 px under the
  transport row (`s-lyrics`). This matches the macOS to-do item "3-line lyric area sits low".

### Pages

- **Shelf, empty** (`05`):
  - "Clear" shows on an empty shelf;
  - the "Shelf" title repeats the selected tab;
  - the dashed drop zone uses r ≈ 16 with an ~18 pt inset, which is not concentric with the card corner.
- **Shelf with items** (`58`): only 5 of 8 tiles fit. The 5th, "cmd.ex…", is cut hard by the island edge, with no
  fade and no scroll affordance. The tiles are bare system icons of different sizes (calc.exe brings a grey square).
  Rex fades trailing content instead of cutting it.
- **Timer** (`06`, `59`):
  - The 25:00 / 17:33 digits are a light weight. Apple asks for "medium weight or higher" in the island.
  - The idle ring is drawn fully orange, so at rest it reads as "done".
  - While running, the 5m/15m/25m/50m chips stay, which is noise during a run.
  - With media playing, collapsing showed **no timer anywhere** (`59b`): no bubble beside the media pill. A running
    timer should take the minimal (bubble) slot.
- **System** (`51`): clean label / value / bar rows. The bottom margin is ~10 pt against ~21 pt at the sides; the
  battery bar runs into the bottom corner curve. The demo shows "—" for every value (expected, but a skeleton bar
  would read better).
- **Dev tab** (`50`):
  - The last row (`localhost:5173` + **Open**) is clipped by the bottom corner, with no fade.
  - Section headers are uppercase caps ("AGENTS"). Rex uses sentence-case 12 pt semibold ("Working", "Done").
  - Row leading icons mix a grey circle (Codex), a green check disc, a bare orange asterisk (Claude working), a grey
    rounded square (cargo), an orange dot-matrix square (pnpm) and a purple bolt. Rex uses one squircle tile shape
    with a status badge on the corner.
  - Titles mix mono (`cargo`, `localhost:5173`) and the UI font (`website`).
- **Dev tab, empty** (`08`): a good centred empty state; a small glyph above it would anchor it.

### Activity HUDs (`13`, `28`, `29`)

- **Bug: a stale label.** A brightness HUD that arrives within ~3 s of a Caps Lock HUD draws the old text
  "Caps Lock on" under its level value. You see "Caps Lock 40" for the HUD's whole life (`z29-bright-stale`).
  `render_activity` sets `a.text` to "" for level HUDs, so the leftover is in the text/value hand-off on a kind
  change. Check `a.text` / `a.value` (`DigitRow`) and the content transition snapshot.
- **The text HUD layout leaves a gap.** "Caps Lock on" is *right*-aligned in the right wing
  (`layout::activity_rects` text rect + `HAlign::Right`), leaving ~150 pt of empty black between the icon and the
  label. Apple leads the label after the icon (or centres a single label).
- **The volume HUD** (`z13`) is fine. The speaker glyph doesn't follow the level (it shows 1 wave at 62 %).

### Alert / notice cards (`s-alerts`, `s-system-events`)

- **Every card leaves the right half empty.** Apple alerts use leading + trailing slots (AirPods: art left, battery
  ring right; a timer: the time right). Candidates:
  - the battery % ring for AirPods;
  - "Done" / time for builds;
  - the level for battery-low;
  - a chevron or "Show" for downloads.
- **The same thing gets different icons.** "AirPods Pro · 80%" uses Segoe Earbuds `0xF4C0`, which reads as the
  letters "pq" at that size. The "AirPods Pro / Sound output" notice uses a speaker in a blue disc. The same glyph
  shows as the output button in the expanded header.

### Banner cards: ports, calendar, update (`43`, `45b`, `55`)

- **The action sits in the wrong place.** The primary action ("Open", "Join", "Update") is stacked under the text,
  and a × sits alone in the middle of the right edge. The trailing ~40 % is empty and the card grows to ~100–120 pt.
  Rex/Apple put the action trailing (a capsule button where the × is) and show the close control on hover only.
  That also brings these cards back to the 84 pt alert height (HIG: "avoid an in-between height").
- **The update card's body wraps** to an orphan ("springs.").

### Command cards (`s-dev-cards2`)

- **The title is in mono.** "cargo build" uses Cascadia Mono. Rex uses the UI font (semibold) for the program name
  and mono only for output or the path. The mixed fonts make the card look like a terminal paste.
- **The running card's icon doesn't match.** It has a bare terminal glyph, while Finished and Failed use coloured
  discs. Use the same tile in all three states, with the status as a badge.
- **The running card didn't rest.** It should rest as a pill after 6 s, but was still a full card at ~9 s (`42b`).
  The real pointer may have been near; worth a check.
- **While media plays, results only go to the bubble** (check / ✕ glyph, `s-dev-cards`). This is fine as Apple's
  minimal presentation. A failed command should still be promoted to the card once (an error is alert-worthy, G8).

### Split / bubble (`25-sheet-split`)

- Materializes from the island edge in ~2 frames, cleanly. The charging bubble shows only the glyph; at 34 pt it
  could carry "85" (oval up to 1.23×, already allowed by `BUBBLE_MAX_ASPECT`).

### Output picker + mixer (`52`, `53`)

- **No row has the accent "current output" well.** Every well is grey. `media_extras.rs` paints the accent only when
  `o.selected`, so the default device isn't being flagged as selected in the Windows device list (or isn't listed).
- **Device names are raw endpoint names** ("Speakers (Wuzhi Audio)", "Speakers (Steam Streaming Speakers)"). Strip
  the `Speakers (…)` wrapper; keep the type line below. Rows without a type line ("Steam Streaming Microphone") break
  the rhythm.
- **The "Sound settings" footer sits inside the bottom-left corner curve.** It needs the concentric inset.
- **The mixer** shows the exe name ("ytm-rs"), and its icon sits outside a well, unlike the Output view. Use the
  exe's FileDescription and put the icon in the same well.

### Studio (`61-*`, `s-studio`)

- **Native Win32 controls clash with the rounded custom cards and the custom switches:**
  - a square combobox ("Liquid", "Natural") with a 1 px white border;
  - the classic trackbar (a thin line with a blue thumb);
  - square push buttons ("Check Now", "Install Hooks…", "View on GitHub").
- **On/off is hard to read on this machine.** The ON switch takes the *system* accent. Here that is grey, so ON is a
  grey track with a dark knob and OFF is an outline with a white knob. When the system accent's saturation is low,
  use the app accent (config `accent: blue`) or `FALLBACK_ACCENT` (`switch.rs`).
- **The sidebar has no icons.** The [22nd] spec adopted macOS-style coloured rounded-square page icons; Windows shows
  text only.

### Motion

| Transition | Observation | Verdict |
|---|---|---|
| Expand (`20`) | Shape leads, art FLIPs, content resolves by ~320 ms. Frame #4: content laid out at full size is **clipped** on the right / bottom by the growing shape (the "-2:38" and transport row are cut). | OK; scale content in from the top centre (0.96 → 1) so nothing is cut |
| Collapse (`21`) | Frames #3–#5 (~120–200 ms): the compact lyric is already at its final top position while the shape is still ~150 pt tall, with the art hanging below it. #6–#7: the text overlaps the still-shrinking art. | **Glitch.** Apple: compact content resolves near the end |
| Tab switch (`22`) | Capsule slides, content cross-fades, height follows. | Good |
| Track change, compact (`29b`) | Frames #2–#3: old and new titles both fully legible on top of each other, with different alignments (left / centre). | **Glitch.** Out before in, or push + fade |
| Alert in (`27`) | Bounce 1.12 → 1, ~360 ms; the card shifts ~2 px while settling. | OK |
| Split (`25`) | Bubble grows from the island edge in ~220 ms. | Good |
| Lyric step (`24`) | Spring scroll with a ~3 px settle; karaoke starts while the line is still moving. | Good |

### Side findings (not UI)

- `app-win/src/ui.rs` `send_action` finds the first `22ndDynamic.Main` message window. With `DYN_INSTANCE` set, the
  message window class (or the action) should carry the tag, so `--action=` can't drive another running instance.
- A real click landed on the pin while the audit's island was expanded over the owner's browser tab strip, and
  `keep_expanded` was saved. The expanded island covers the browser tab strip at top centre, a frequent click
  target. Apple's island never covers interactive content for long; consider no hit-testing on the pin for ~300 ms
  after an expand that the user didn't start.

---

## Fixes ranked by visible impact ÷ effort

Effort: S ≤ ½ day, M ≈ 1–2 days, L > 2 days.

| # | Screen | What's wrong | Fix | File(s) | Effort |
|---|---|---|---|---|---|
| 1 | All (glass) | Liquid on Windows darkens only ~0.46: over light backgrounds secondary text is 2.05:1 and primary 4.4:1 | Per-shape density: compact ≥ 0.62 and expanded / cards ≥ 0.75 total darkening (raise the Windows dim floor for Liquid / Crystal / Frosted, keep the user dim as a delta). Add a soft dark scrim behind the expanded lyric area | `crates/dyn-style/src/glass.rs`, `app-win/src/compose.rs` | S |
| 2 | All text | Secondary α 0.60 is 3.5:1 even on dark | Island labels: Secondary 0.60 → 0.72, Tertiary 0.38 → 0.50 (≥ 4.5:1 on the dark glass) | `crates/dyn-style/src/look.rs` (`Label::alpha`) | S |
| 3 | Activity HUD | Stale "Caps Lock on" under a brightness level ("Caps Lock 40") | On a kind change clear `a.text` and reset the value `DigitRow` before drawing; check the content-transition snapshot | `app-win/src/island.rs` (`render_activity`) | S |
| 4 | Compact | Track change cross-fade shows two legible titles on top of each other | Old text out (0.12 s) before the new one in, or a 6 pt vertical push + fade; keep one alignment for title and lyric | `app-win/src/island.rs` (`text_transition`), `app-win/src/transition.rs` | S |
| 5 | Collapse | Compact text appears at its final spot while the shape is still tall; then overlaps the art | Delay compact text-in until the height spring is within ~1.3× compact height (or ride the art's morph); shape leads, content last | `crates/dyn-style/src/morph.rs`, `app-win/src/morph.rs`, `timing::CONTENT` | S–M |
| 6 | Compact karaoke | Line stuck at 45 % white when the fill doesn't fit or is absent | Use `KARAOKE_BASE` only while a fill is actually shown; else Primary | `app-win/src/island.rs` (~3789, `sync_compact_fill`) | S |
| 7 | Text HUD | "Caps Lock on" right-aligned, ~150 pt gap after the icon | Lead-align the label after the icon (or centre it) for text-only activities | `crates/dyn-style/src/layout.rs` (`activity_rects`), `island.rs` (align) | S |
| 8 | Dev tab | Last row and "Open" clipped by the bottom corner; no fade | Bottom inset = the concentric corner margin + a 12 pt fade mask at the scroll edge | `app-win/src/dev_page_view.rs`, `crates/dyn-style/src/dev_page.rs` | S |
| 9 | Shelf | 5th tile cut hard at the edge; Clear on an empty shelf; redundant "Shelf" title | Trailing fade + "+3" overflow pill (or scroll); hide Clear when empty; drop the page title (the tab says it) | `app-win/src/pages/shelf.rs`, `pages/layout.rs` | S |
| 10 | Expanded media | Header chrome floats (filled gear vs outline pin / output); empty trailing side; shuffle / repeat on-state invisible | Put pin / output / gear in a matching recessed track, all outline at 13 pt; move the equalizer to trail the title row (compact → expanded continuity); accent tint + platter for active shuffle / repeat | `crates/dyn-style/src/layout.rs` (`tab_track`, `media`), `app-win/src/island.rs` | S–M |
| 11 | Banner cards (ports / calendar / update) | Action stacked under the text, lone ×, ~100–120 pt tall, empty right | Action as a trailing capsule button, × on hover only; back to the 84 pt alert height | `app-win/src/banner_view.rs`, `crates/dyn-style/src/{calendar,update}.rs` | M |
| 12 | Alert cards | Right half empty; AirPods glyph reads "pq"; output notice uses another glyph | Trailing slot (battery ring / %, time, chevron); one AirPods / earbuds mark (Phosphor) for alert, notice and header | `crates/dyn-style/src/alert.rs`, `app-win/src/polish.rs`, `app-win/src/icons.rs` | M |
| 13 | Timer | Light-weight digits; idle ring full orange; preset chips during a run; no bubble while media plays | Medium weight digits, grey ring track at idle, swap the chips for pause / +1 min / stop while running; a running timer takes the bubble slot | `app-win/src/pages/timer.rs`, `app-win/src/system.rs` (bubble arbiter) | M |
| 14 | Command cards + Dev rows | Mono titles; bare glyph vs discs; mixed tile shapes | UI-font semibold program name, mono only for output; one squircle tile + status badge for every state and row (Rex) | `app-win/src/command_view.rs`, `app-win/src/dev_page_view.rs`, `crates/dyn-style/src/dev.rs` | M |
| 15 | Output picker | No accent well on the current output; raw "Speakers (…)" names; exe names in the mixer; footer in the corner curve | Fix the `selected` flag mapping (default endpoint id); strip the wrapper; FileDescription; concentric footer inset | `app-win/src/media_extras.rs`, `crates/dyn-win-system` (outputs / sessions) | S–M |
| 16 | System page | Bottom margin 10 vs 21 at the sides | `SYSTEM_BATTERY` 162 → 172 (and `SYSTEM` + 10): even margins | `crates/dyn-style/src/layout.rs` | S |
| 17 | Studio | Native square combobox / trackbar / buttons; ON switch grey under a grey system accent | Custom rounded (r 6) button / combo / slider drawn like the switch; low-saturation system accent → app accent | `crates/dyn-win-studio/src/{switch,field}.rs`, `win/` | M–L |
| 18 | Expand | Content clipped mid-spring (frame #4) | Content root scales 0.96 → 1 about the top centre and fades in at 40 % of the spring | `app-win/src/morph.rs` / `motion.rs` | S |
| 19 | Heights | 34 / 36 / 64 / 84 / ~100 / ~120 / 124 pt tiers | Three tiers: compact 34, short card 84 (capsule), tall card ≥ 140 (rounded rect) | `crates/dyn-style/src/layout.rs`, `alert.rs`, `agent.rs` | M |
| 20 | Compact / Not Playing | Empty pill with "····" after media stops; "Not Playing" beside stale artwork | Collapse to idle when there's no title; placeholder art (or none) on Not Playing | `app-win/src/controller.rs`, `island.rs` | S (verify first) |
