# Two activities at once, and a Focus filter (2026-12-11)

Research only. No project code was changed. This note follows `2026-12-10-apple-island-motion.md` (cited as
**G#** and **§2.x**) and `2026-12-11-rex-apple-next.md` (cited as **A#**, **L#**). Web sources were checked on
2026-12-10. Apple's pages were read through their documentation JSON. The tags are those of the earlier notes:
**[doc]** Apple documentation or HIG text, quoted; **[news]** press; **[forum]** developer forums; **[inf]**
inferred or proposed here.

**Short answers**

- **Q1.** Make **"one island, two slots"** the default. The island stays one shape. The activity that was
  already showing keeps the leading side. The second activity takes the trailing side as an attached *minimal*:
  a glyph or ring plus a short value (`12:04`, `42%`). On a notch Mac the two sides are the two wings beside the
  notch. On the floating pill and on Windows, the second activity is a trailing segment of the same 250 pt pill.
  This follows Apple's newest rule (iPhone 18 Pro, small cutout: two activities, both visible, reduced width).
  It shows more than today's icon-only bubble. It needs no detached surface, neck or metaball path. Keep the
  bubble as an option ("Bubble, iPhone 14–17 style").
- **Q2.** Put a `SetFocusFilterIntent` in a **small Swift static library linked into the main Rust binary**,
  with no extension and no Xcode project. The app is always running, so the system calls `perform()` in our
  process. At launch the app reads `.current`. Swift passes a small C struct to Rust through a registered
  callback. `Metadata.appintents` is produced in `packaging/bundle.sh` by `appintentsmetadataprocessor`, which
  needs full Xcode on the build Mac. A one-day Mac spike must prove that step first. A `DYN_FOCUS_SKIP_SWIFT_BUILD`
  stub keeps `scripts/check-macos.sh` working on Windows. Windows gets the same "quiet" model, fed by
  `FocusSessionManager.IsFocusActive` (documented), with best-effort Do Not Disturb detection.

---

## Q1. Two simultaneous activities

### 1.1 What Apple actually does (verified)

| Claim | Status | Source |
|---|---|---|
| One activity uses the **compact** presentation: a leading and a trailing element on either side of the camera, designed "to read as a single piece of information". Both link to the same screen. | **[doc]** | HIG *Live Activities* |
| Several activities use the **minimal** presentation, "up to three of them in the Dynamic Island. One appears attached to the Dynamic Island, while a second (and third, when supported) appear detached on one or both sides. Depending on its content size, a detached minimal presentation appears circular or oval." | **[doc]** HIG, current text (change log 2026-10-13: "Added guidance for limited width layouts") | HIG |
| Minimal should show live data, not a logo: "the Timer app's minimal Live Activity presentation displays the remaining time instead of a static icon." | **[doc]** | HIG |
| Sizes, portrait (pt): compact leading / trailing 52.33×36.67 (393 pt wide screens) or 62.33×36.67 (430 pt). Minimal 36.67–45 × 36.67. **Limited width 28×28.** macOS: "Use the provided iOS dimensions." | **[doc]** | HIG table |
| "**iPhone 18 Pro displays two simultaneous Live Activities in the Dynamic Island. Each visible activity uses the compact leading and trailing presentations with reduced width. On other devices, both activities appear in the minimal presentation.** One active Live Activity appears attached to the Dynamic Island, and the activity from another app appears detached from it." | **[doc] verified verbatim.** The A-table row in `rex-apple-next` is correct. | ActivityKit *Displaying live data with Live Activities* |
| The system can render activities "attached to or detached from the Dynamic Island in the compact presentation, in the minimal presentation, or **minimal and compact presentations with reduced width**". Reduced width happens "on iPhone in landscape orientation, on iPhone Duo, or on iPhone 18 Pro with two or more active Live Activities" (`isDynamicIslandLimitedInWidth`). | **[doc]** | same page |
| Priority *within one app*: the highest `relevanceScore` goes to the island. With equal or no scores, "the system shows the **first** Live Activity you started". | **[doc]** | same page |
| Priority *between apps*: "the system chooses". Apple publishes no rule. | **[doc]** (absence) | HIG, ActivityKit, MacRumors 2022-09-27 quoting the HIG |
| iPhone 18 Pro shows up to **three** activities. The third "is only ever a system activity, such as Now Playing or navigation" (code reading by pdfu). It needs a sensor region under 100 layout points. | **[news]** | MacRumors 2026-09-09 ×2, 2026-10-05 |
| With two activities on iPhone 18 Pro, "the second Live Activity" gets more information. For media + timer, "you'll actually see the remaining time… Before, it only showed a timer icon." | **[news]** | 9to5Mac 2026-09-22 |
| iOS 27: compact and minimal stay visible in landscape, where "they don't have room to grow in width". | **[doc]** WWDC26 session 223 | WWDC26 223 |
| Tap a compact or minimal view to open its app. Touch and hold to see that activity's expanded presentation. | **[doc]** | HIG, ActivityKit |

**Not verifiable.** There is no frame-by-frame analysis and no official drawing of the iPhone 18 Pro
two-activity layout. Nothing confirms whether activity A sits left of the camera and B right of it, or whether
one is still detached. MacRumors' leaked simulator video (2026-09-09) is described only as "toggling between
three". Daring Fireball (2026-09) says only that the island can now draw left of the old Face ID area. No source
gives the side, swap or transition rules. Apple's doc sentence ("each visible activity uses the compact leading
and trailing presentations with reduced width") is the strongest evidence. It says **each** activity keeps
both its own elements, so the two do not share one leading/trailing pair.

**The pattern behind Apple's rules [inf].** The deciding factor is **cutout width**. A wide cutout (iPhone
14–17) leaves no room either side, so both activities shrink to minimal and one is pushed out as a bubble. A
small cutout (under 100 pt) leaves room, so both stay inside as reduced-width compact. The floating pill has no
cutout at all, which is the extreme of the small-cutout case. A notch Mac has a wide cutout but a wide menu
bar. Its wings can take the same width the bubble takes today (see 1.4).

### 1.2 What we do today

- `dyn_core::activity::Arbiter::shown()` sorts by `(Kind::rank, recency)`. The top entry is **attached** and
  the second **detached**. Ranks: alert 8 > AgentAsk 7 > Notice 6 > banner / AgentWaiting 5 > playing media 4 >
  timer 3 > paused media = download / dev / Agent working = meeting 2 > transient 1. Everything below second
  place is alive but hidden.
- The detached slot is the **bubble**, `layout::BUBBLE` = 34. It is an oval up to 1.23× wide and sits
  `split::GAP` 8 right of the island. On macOS it joins the island through a metaball outline: a 23-element
  `CAShapeLayer` path springs the neck, and the island's material reaches past the bubble (`REACH`). Windows
  uses a black neck capsule driven by Composition expressions bound to the island and bubble visuals
  (`app-win/src/split.rs`, `NeckExpr`). The expressions are released when a merge settles. The bubble shows
  **only an icon**: art, the timer glyph or an activity glyph. It never shows digits.
- The notch compact island is `notch.width + 2×46`, with art in the left wing and the equalizer in the right.
  The Activity mode uses `+ 2×78`. With a bubble, the footprint is `notch + 92 + 8 + 34 = notch + 134`.

### 1.3 The options

| | Look | Apple fit | Info shown | Cost (per change, at rest) | Verdict |
|---|---|---|---|---|---|
| **(a) Detached bubble (today)** | A in full compact. B as an icon bubble beside it. | Half-faithful. Apple shrinks *both* to minimal on wide-cutout iPhones and keeps the icon-only look Apple dropped on 18 Pro. | B icon only | Split / merge: mask path spring (macOS), 5 bound expressions (Windows). At rest: one extra layer tree and a wider material on macOS. | Keep as an option |
| **(b) Left wing = A, right wing = B** (notch) | Each wing holds one activity. | Matches "each activity visible, reduced width", but only if each wing shows glyph + value. Breaks the HIG if A's art and B's value are read as one item. | Both, with values | No neck, no second shape. One island width spring when the wings resize. | Right for notch Macs if each wing is self-contained |
| **(c) Apple-exact minimal + detached** | A shrinks to minimal (glyph only) attached, B as a detached circle. | Exact for iPhone 14–17. | Two glyphs and **less** than today (A loses its title / art + eq) | Same as (a) plus an A content change | No. It throws away room a Mac has and Apple itself has moved past it. |
| **(d) Adaptive by display and kinds** | Rules per notch, floating, Windows and kind pair. | Can match the cutout rule. | Best | Two layouts to test | Use it only as "one rule, two geometries", not a rule per kind pair. |

Kind-pair cases checked against one rule. **Media + timer**: art + eq | ring + `12:04`. **Media + download**:
art | ring + `42%`. **Two agents**: the second agent session's mark + elapsed minutes. A third and more show as a
`×2` badge, with no cycling. **Agent working + media**: agent mark + elapsed | art + eq. No pair needs its own
layout, so (d)'s "rules by kinds" reduces to one table of per-kind slot contents (1.5).

### 1.4 Recommendation: one island, two slots

**Default:** side by side on every surface. **Option:** Studio › Island › *Second activity*: **Side by side**
(default) / **Bubble** (today's split, unchanged code). The bubble code already exists and costs nothing at
runtime when unused, so keeping it is cheap. Revisit after one release.

Why this is the default:
1. It is Apple's current direction for cutouts that leave room ([doc] 18 Pro rule). The floating pill has no
   cutout and the notch wings have as much room as the bubble takes now.
2. It shows strictly more: B gets its value, which is the 9to5Mac "remaining time" point and Apple's "show live
   data, not a logo".
3. It is cheaper and calmer. There is no separate shape, no neck and no metaball. Forming a pair is a
   **content-only change at constant width** on the floating pill.
4. The tap targets are larger: a 66–72 pt wide slot against a 34 pt circle.

#### Which activity goes where

- **The pair** is the arbiter's top two, `Shown { attached, detached }`. `dyn-core` needs no ranking change.
- **Sides are sticky** [inf, calm]. When the pair forms, the activity that was already on screen keeps the
  leading side and the newcomer takes the trailing side. This follows Apple's "the first Live Activity you
  started" tie rule. While both live, they never swap sides on rank ticks. For example, play / pause moves media
  between rank 4 and 2 against the timer's 3; today that would swap attached and detached.
  - When one member ends, the survivor becomes the single compact. Only its own trailing content (the eq, for
    example) fades back in. It does not slide.
  - When a third activity outranks a member, it replaces the **lower-ranked** member in that member's slot. The
    survivor stays where it is.
  - A pure function makes the rule testable: `dyn_core::activity::sides(prev: Option<Pair>, shown: Shown) -> Pair`.
- **These kinds never pair; they take the whole island:** alerts (HUD, FocusDone: level bar or text), Notice,
  Notification banners, AgentAsk, AgentWaiting cards and meeting cards. While one shows, the pair is hidden.
  Afterwards it returns **on the same sides**. This matches Apple's alerts, which expand the island and then
  settle back. Today a HUD leaves the secondary in the bubble. Under the new rule the HUD pill is alone, which is
  calmer and more Apple-like.
- **Transients** (charging, Bluetooth, device, AgentDone) next to an ongoing activity take the trailing slot
  for their short life, then the slot closes. Alone, they are attached as today.
- **Third and later:** hidden and alive, as in the arbiter today. No 4 s ticking (it costs a timer and pulls the
  eye). Several agent sessions of one tool fold into one slot with a `×n` badge.

#### What a slot shows

One slot is **glyph (20 pt) + value (up to 5 characters, monospaced digits)**. Without a value, it is the glyph
only.

| Kind | Glyph | Value | Updates |
|---|---|---|---|
| Media playing | art 20, radius 5 (concentric) | 3-bar eq instead of text | eq is a render-server loop (exists) |
| Media paused | art at 60 % alpha | none | none |
| Timer | ring Ø20, 2 pt stroke, accent | `12:04`; `65m` at 1 h or more | ring: one `strokeEnd` animation over the remaining time, re-based on pause. Digits: once a second. |
| Download | progress ring Ø20 + arrow 9 pt (`RING_D` / `RING_GLYPH_PT` exist) | `42%` | per progress event |
| Meeting | calendar glyph | `5m` | once a minute |
| Agent working / dev running | brand mark, or the terminal glyph | elapsed `3m` | once a minute (no spinner) |
| Transient | its glyph in its tint | `85%` (battery), none for Bluetooth | none |

On the floating pill the **leading** slot of a pair keeps its title or lyric text, because there is room (below).

#### Geometry

**Floating pill (macOS without a notch, external displays, and Windows):**

- The width stays **250**, so forming a pair causes **no shape spring**. The exception is a lyric pill with
  `PillWidth::Auto`, which springs to 250. The height is unchanged (34, or the lyric pill's 49 / 64).
- **Trailing segment**, right-aligned: `w_B = 34` with a glyph only, or `72` with glyph + value.
  - Insets 7 pt, concentric with the 17 pt cap: (34 − 20) / 2 = 7.
  - Layout: 7 + glyph 20 + gap 4 + value ≤ 34 + 7.
- **Divider:** a 1 px hairline, 16 pt tall, white at 15 %, at `x = 250 − w_B`. Floating only, because the notch
  itself divides the notch island.
- **Leading region:** `250 − w_B`. Art 22 at inset 6 (unchanged). The text runs from 36 to `250 − w_B − 8`,
  which is 134 pt with a value. The existing trailing fade handles overflow. The eq moves out, because the
  trailing side now belongs to B.
- Pure helpers in `dyn_style::layout`: `pair_rects(size, b_has_value) -> PairRects { lead_art, lead_text,
  divider, b_glyph, b_value }`. Both apps use them.

**Notch Mac:**

- **Wings:** `notch.width + 2×70` when either slot has a value, else `+ 2×46` (today's compact).
  - The wings stay symmetric, following the HIG "balanced layout".
  - The 70 is: outer inset 10 + glyph 20 + 4 + value 30 (`12:04` at 12 pt semibold, monospaced digits) + 6 from
    the notch edge. This keeps content "snug against the camera" [doc].
- **Mirrored order:** `[glyph value] notch [value glyph]`. The glyphs sit at the outer edges and the values hug
  the notch.
- **Footprint:** `notch + 140`, against `notch + 134` for today's island + bubble. That is the same menu-bar
  cost.
- **Media keeps its lyric row** below the notch (`COMPACT_LYRIC_ROW`) whichever side it is on. The 2×90 peek row
  is suppressed while paired, because a peek is a 3–4 s extra.

**Windows:** the same as the floating pill. The bubble and neck visuals stay unbound, with no expressions
running. The trailing segment is a `ContainerVisual` inside the island: a `SpriteVisual` for the glyph and the
value drawn into the existing text surface path. It redraws at most once a second, and only while a value
shows.

#### Motion (existing tokens)

- **Pair forms:**
  - A's trailing content (eq) runs `content_out` (0.12 s).
  - B runs `content_about(trailing edge)` in (0.30 s after 0.08 s, scale 0.96, blur 6 on macOS).
  - The divider fades with B.
  - If the width changes (Auto lyric pill → 250, or notch wings 46 → 70), it rides the shape spring already in
    `Mode::spring`.
  - B gets the `ATTENTION` bounce if it is the arrival (`Cues` already separates attached and bubble arrivals;
    rename `bubble` → `trailing`).
- **Pair dissolves:** the reverse. The survivor never slides.
- **Member replaced in place:** content cross-fade in the slot (`CONTENT`). Nothing travels across the island.
- **Value change:** `timing::ROLL` (push up / down 0.18 s), as for any number.
- **Reduce Motion:** `REDUCED_FADE` 0.2 s cross-fades. Width changes are applied under the fade with no spring
  and no bounce. **Reduce Transparency:** the divider becomes 25 % grey on the solid fill.

#### Interaction

- **Click** acts on the slot under the pointer, using the slot's own click: media opens the Media page, the
  timer the Timer page, a download reveals the file, an agent opens its pane (`rex-focus:` when known).
  The HIG says the two elements of *one* activity link to the same place. Here each slot is one activity.
- **Hover-to-expand** opens the page of the slot where the pointer entered. The tab row still switches.
  Apple's counterpart is touch-and-hold on one activity, which opens that activity's expanded view.
- **Press feedback** (`timing::PRESS`) scales the slot's content, not the whole island.
- **Hit test:** the divider position on the floating pill; the notch's centre line on notch Macs. The camera
  area is dead on notch Macs anyway.
- **VoiceOver / UIA:** two elements in leading → trailing order, for example "Now playing, Song — Artist" and
  "Timer, 12 minutes 4 seconds left". Each has its own press action.

#### Cost

| | Bubble (today) | Side by side |
|---|---|---|
| Shapes | island + bubble + neck (Windows) / metaball mask (macOS) | island only |
| Per split / merge | 23-element path spring on the render server (macOS); 5 expression animations bound, then released (Windows) | 1–3 opacity / transform animations; at most one width spring, often none |
| At rest | bubble layer tree on screen; material extends `REACH` past the island (macOS) | one hairline plus the slot layers inside the island |
| CPU per second | none | one text update per second **only** while a timer value shows. Ring, eq and fades run on the compositor. |

Everything runs on the compositor or render server. Nothing redraws per frame on our side. The only new
periodic work is setting a string once a second while a timer value is visible, which is already done for the
compact timer wing.

#### Code touch points (for the implementer)

- `dyn-core`: `sides()` plus a test (stickiness, third-replaces-lowest, survivor stays).
- `dyn-style::layout`: `pair_rects`, `notch_pair_wing()`, constants `PAIR_SEG_GLYPH = 34.0`,
  `PAIR_SEG_VALUE = 72.0`, `PAIR_WING = 70.0`, `PAIR_DIVIDER = (1 px, 16.0, 0.15)`.
  - Tests: the floating pair keeps the compact width; the 70 wing fits glyph + `12:04`; insets are concentric.
- `app/src/island.rs`: a `layout_pair` branch next to `layout_split`, chosen by the setting. Under the bubble
  setting, `layout_split` stays untouched.
- `app-win/src/island.rs`: a pair branch next to `layout_bubble`. With "side by side", `views.neck.set_on(false)`
  is always used.
- `split::Split::bubble` becomes `trailing`, and the Bubble variants are reused for slot content.
- `dyn-settings`: `island.second_activity = "side_by_side" | "bubble"` (serde default `side_by_side`).

---

## Q2. A Focus filter on macOS

### 2.1 What it is (verified)

- `SetFocusFilterIntent` is an **App Intents** protocol (`AppIntent + InstanceDisplayRepresentable`), on
  **macOS 13+**. The app declares `@Parameter`s. People add the filter in System Settings › Focus › *a Focus* ›
  Focus filters. The system calls `perform()` with that Focus's values when the Focus turns on. When the Focus
  turns off or the values go stale, it calls `perform()` again with the **defaults**. The app can query
  `MyFilter.current` at any time. [doc; WWDC22 10121]
- **Where `perform()` runs:** "If the app is running, you will receive a call to the perform method… If the
  app is not running, you can implement an extension." "If your app is only updating its own view in response
  to a Focus transition, then implementing perform just in the app would suffice." [WWDC22 10121] Apple's sample
  uses an App Intents extension plus App Groups, because it updates notifications and widgets while the app is
  in the background. [doc *Defining your app's Focus filter*]
- `appContext` / `FocusFilterAppContext(notificationFilterPredicate:)` silences the app's *own* user
  notifications by `filterCriteria`. We post none that matter, so we skip it.
- **It must be Swift.** App Intents are Swift protocols. Their metadata is extracted at build time from
  compiler "const values" by `appintentsmetadataprocessor` into `Metadata.appintents` in the bundle. A
  forum post by the WWDC22 speaker describes this pipeline. objc2 cannot declare one.
- **Static libraries are supported** as of WWDC25: "Now you can put them in Swift Packages and static
  libraries." [WWDC25 275] Before that, DTS said intents in *static frameworks* did not surface. [forum 759160]
- **Indie experience on macOS** [forum 856012, Nov 2026]: "the legacy Do Not Disturb / Focus observer… stopped
  reporting Focus… on macOS 27". `INFocusStatusCenter` needed the communication entitlement, which then
  triggers App Store warning ITMS-90894. The author's conclusion: "Focus Filters seem to be the preferred
  solution."

### 2.2 Choices for this repo

| | A. Swift static lib in the main binary (**recommended**) | B. App Intents extension (`.appex`) | C. Separate Swift helper app |
|---|---|---|---|
| Swift lives in | `crates/dyn-focus/swift/FocusFilter.swift`, compiled into `libdynfocus.a`, linked into `22nd-dynamic` | a `PlugIns/FocusFilter.appex` built with `xcodebuild` from a tiny project | `Contents/Helpers/…app` |
| Gets changes | `perform()` in our process. The app is an always-running `LSUIElement`. Changes missed while quit are caught up at launch via `.current`. | even while the app is quit | while the helper runs |
| Rust learns state | direct C callback | App Group `UserDefaults` + `notify_post` Darwin notification; Rust uses `notify_register_dispatch` | IPC (`dyn-ipc`) |
| Signing | none beyond today's (no entitlement known to be needed; hardened runtime fine; ad-hoc `-` works locally [inf]) | the extension **must be sandboxed**. App Groups need a Team-ID-prefixed group, so ad-hoc builds are awkward. | a second signed app |
| Build | `swiftc` from build.rs; metadata step in `bundle.sh` | an Xcode project in the repo | an Xcode project or SwiftPM, plus metadata |
| Weight | about 1 MB with the Swift runtime from the OS; no new process | one more process when the system spins it | a resident process ⚠ |

**Pick A.** We only change our own views and behaviour (the WWDC22 rule for "app only"). We are always running,
and A adds no process, no sandbox and no App Group. Keep B as the fallback if the spike shows the AppIntents
runtime will not dispatch into a Rust-started `NSApplication`.

### 2.3 Build integration (keeps `check-macos.sh` green)

New crate **`crates/dyn-focus`**, modelled on `dyn-media`'s `build.rs`:

```
crates/dyn-focus/
  build.rs                 # compiles swift/ when target_os = macos, host = macOS, no skip var
  swift/FocusFilter.swift  # IslandFocusFilter: SetFocusFilterIntent + @_cdecl FFI
  swift/protocols.json     # const-gather protocol list, copied from the spike's Xcode build
  src/lib.rs               # safe API: register(cb), current_async(); stub when not built
```

**`build.rs`**
- **Skip, and emit `cfg(dyn_focus_stub)`,** when any of these holds:
  - `CARGO_CFG_TARGET_OS != "macos"`;
  - `DYN_FOCUS_SKIP_SWIFT_BUILD` is set;
  - `HOST` is not `*-apple-darwin`, because zig has no `swiftc`. This last check makes the env var optional on
    Windows, but `check-macos.sh` still exports it, next to `DYN_MEDIA_SKIP_HELPER_BUILD=1`.
- Emit `cargo::rustc-check-cfg=cfg(dyn_focus_stub)` so clippy `-D warnings` stays clean. In the stub,
  `register()` is a no-op and `current_async()` reports "no filter".
- **Otherwise**, for each arch:

  ```
  xcrun --sdk macosx swiftc -parse-as-library -emit-library -static -O \
    -module-name DynFocus -target <arch>-apple-macos14.0 \
    -emit-const-values-path $OUT/DynFocus.swiftconstvalues \
    -Xfrontend -const-gather-protocols-file -Xfrontend swift/protocols.json \
    swift/FocusFilter.swift -o $OUT/libdynfocus.a
  ```

  Then emit `rustc-link-lib=static=dynfocus` and `framework=AppIntents`, plus the Swift runtime search paths:
  `/usr/lib/swift`, and `$(xcrun --show-sdk-path)/usr/lib/swift` with `-rpath /usr/lib/swift`. Also emit
  `rustc-env=DYN_FOCUS_CONSTVALUES=…` for `bundle.sh`.
- The `swift-rs` crate solves the same linking problem and is a reference if the paths get fiddly.

**`packaging/bundle.sh`**, after `lipo` and before `codesign`:
- Run `xcrun appintentsmetadataprocessor`. The arguments include:
  - `--binary-file "$OUT/Contents/MacOS/$BIN"`, `--module-name DynFocus`;
  - `--swift-const-vals-list <file listing the .swiftconstvalues>`;
  - `--compile-time-extraction --deployment-aware-processing`;
  - `--platform-family macOS --deployment-target 14.0`;
  - `--bundle-identifier io.github.tiendat2204.22nd-dynamic`;
  - `--output "$OUT/Contents/Resources"`.

  The output is `Contents/Resources/Metadata.appintents`. The tool's flags are **undocumented and change with
  Xcode**: Xcode 15 started always passing `--compile-time-extraction`, and builds failed without it [forum
  766501]. So copy the exact command from a reference build in the spike and pin it, with the Xcode build number
  checked by `xcodebuild -version`.
- **Full Xcode is required** on the build Mac (the tool is in `XcodeDefault.xctoolchain`). Command Line Tools
  alone will not do.
- **Release builds:** the processor reads Swift types from the binary, so do not strip Swift reflection
  metadata (`SWIFT_REFLECTION_METADATA_LEVEL=all` equivalent: no `-disable-reflection-metadata`), and keep the
  Rust release `strip` from removing `__swift5_*` sections. Check this in the spike. [forum 717313]
- Universal builds: compile Swift per arch. The metadata is arch-independent, so run the processor once on the
  universal binary or on the arm64 slice.

**Spike (Mac, about a day), before any of the above lands:**
1. In a throwaway Xcode app target, add the same `FocusFilter.swift` with module name `DynFocus`. Build it with
   `xcodebuild -verbose`. Save the `ExtractAppIntentsMetadata` command and the `*_const_extract_protocols.json`.
2. Link the static lib into the Rust app, run the captured command in `bundle.sh`, and install to
   `/Applications`. Check that the filter shows in System Settings › Focus, and that toggling Work Focus calls
   our callback while the app runs from `NSApp.run()` under objc2.
3. If step 2 fails at the runtime, not the metadata, fall back to option B.

**Rust side.** Swift `perform()` calls the registered
`extern "C" fn(*const FocusFilterState)`, where `#[repr(C)] struct FocusFilterState { active: bool, cards: u8,
peeks: bool, lyrics: bool, sounds: bool }`. Rust copies the struct and posts it to the main thread through the
controller's existing event path. The controller keeps a `Quiet` overlay:
`effective = settings ∧ quiet`. It **never writes** `settings.toml`. Studio shows one line: "Focus: filter
active — cards: important only".

### 2.4 What the filter controls (small, useful set)

Pure model `dyn_core::quiet::Quiet`, shared with Windows:

| Parameter (as shown in System Settings) | Values | Default when added | Effect |
|---|---|---|---|
| **Island cards** | All · Important only · None | Important only | *Important* means agent permission asks (they block work), timer done, a meeting starting now, battery critical. Everything else is held: notices for output / mic / network, download done, agent done / working pills, privacy cue pills. Held items are dropped, not queued. |
| **Track peeks** | On · Off | Off | Now-playing peeks on track change. |
| **Lyrics** | On · Off | On | Lyric pill / row. Off for "Presenting" or "Work" focus. |
| **Sounds** | On · Off | Off | Timer-done and other island sounds. |

What the filter deliberately does not do:
- Hide the island. Fullscreen auto-hide (`fullscreen_autohide`) already covers presenting.
- Change HUD replacement. It is a system control, not a distraction.
- Hold ongoing activities (media, timer, download ring). They are glanceable, not interruptions.

All parameters return to defaults when the Focus ends, because the system calls `perform()` with defaults.

### 2.5 Reading Focus without a filter (and why not)

- **`INFocusStatusCenter`** (macOS 12+): needs `NSFocusStatusUsageDescription` and a user prompt. In practice
  it also needs `com.apple.developer.usernotifications.communication`, a provisioning-profile entitlement meant
  for messaging and calling apps. Without it, `isFocused` stays `false` [forum 856012]. It gives a single bool
  ("focused and this app is not allowed"), not which Focus. Not worth it.
- **`~/Library/DoNotDisturb/DB/Assertions.json`** (L6, used by rival islands): needs **Full Disk Access**, is
  undocumented, and the post above reports the legacy observers dying on macOS 27. Not worth it.
- The filter is the only documented, prompt-free route, and it gives *per-Focus* intent, not just on/off.

### 2.6 Windows equivalent

- **What app-win uses today.** `dyn-win-notify` `windows_shows_banners()` calls `SHQueryUserNotificationState`
  and treats anything but `QUNS_ACCEPTS_NOTIFICATIONS` as "Windows holds banners". When Windows holds banners,
  **the island shows the toast itself** (`island_skips` → false).
  - That is correct for full screen and presentation mode (`QUNS_BUSY`, `QUNS_PRESENTATION_MODE`,
    `QUNS_RUNNING_D3D_FULL_SCREEN`).
  - If Do Not Disturb also maps there, **the island breaks through DND**, which is the opposite of what the user
    asked for.
  - Microsoft documents `QUNS_QUIET_TIME` only as "the first hour after a new user logs into his or her account
    for the first time", and no value is documented as DND. **Hand check needed:** turn DND on, send a toast,
    and log the QUNS value.
- **Focus sessions:** `Windows.UI.Shell.FocusSessionManager` has `IsSupported`, `IsFocusActive` and the
  `IsFocusActiveChanged` event (UniversalApiContract v15). Only `TryStartFocusSession` and `DeactivateFocus` are
  Limited Access Features; *reading* is not. A Focus session also turns on DND in Windows 11. This is the
  documented signal to use.
- **The DND toggle itself:** there is no documented API. The community routes are the WNF state
  (`WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED` via `NtQueryWnfStateData` / subscription, as in crest) or the
  CloudStore registry blob. Both are undocumented and may break. Use them only best-effort behind a fallback.
- **Plan:**
  - Feed `Quiet` from `IsFocusActive OR dnd_best_effort()`. Windows has no per-Focus parameters, so apply one
    Studio preset ("When Windows Focus or Do Not Disturb is on: Island cards = Important only, peeks off,
    sounds off"), on by default.
  - Fix the break-through: while quiet, the island holds non-important toasts. They stay in Action Center.
  - Only `QUNS_BUSY`, `QUNS_PRESENTATION_MODE` and `QUNS_RUNNING_D3D_FULL_SCREEN` keep today's "island shows it"
    path.
  - Cost: one event subscription. Zero per tick.

### 2.7 Risks and open questions

- That the AppIntents runtime dispatches `perform()` into a Rust-started `NSApplication`, rather than only into
  `NSApplicationMain` / SwiftUI apps, is **unverified**. This is spike step 2.
- `appintentsmetadataprocessor` is an undocumented interface. Pin it per Xcode version, and break the bundle
  build loudly (not silently) when the metadata is missing: check that `Metadata.appintents` exists before
  signing.
- Ad-hoc-signed local builds may or may not register filters. Developer ID builds should.
- Side-by-side Q1 geometry for iPhone 18 Pro is inferred from one doc sentence and press. If Apple publishes a
  drawing, re-check the sides and mirroring (1.4).

---

## Sources (checked 2026-12-10)

- Apple HIG, *Live Activities* (change log 2026-10-13 and 2025-12-16): https://developer.apple.com/design/human-interface-guidelines/live-activities
- ActivityKit, *Displaying live data with Live Activities* (iPhone 18 Pro, reduced width, relevanceScore): https://developer.apple.com/documentation/activitykit/displaying-live-data-with-live-activities
- `isDynamicIslandLimitedInWidth`: linked from the two pages above
- WWDC26 223 *Live Activities essentials*: https://developer.apple.com/videos/play/wwdc2026/223/
- WWDC23 10194 *Design dynamic Live Activities* ("tick between"): https://developer.apple.com/videos/play/wwdc2023/10194/
- MacRumors 2022-09-27, two Live Activities (HIG quote): https://www.macrumors.com/2022/09/27/iphone-14-pro-dynamic-island-two-live-activities/
- MacRumors 2026-09-09, smaller island, three activities: https://www.macrumors.com/2026/09/09/iphone-18-pro-features-smaller-dynamic-island/
- MacRumors 2026-09-09, leaked simulator video: https://macrumors.com/2026/09/09/leaked-video-shows-iphone-18-pro-dynamic-island/
- MacRumors 2026-10-05, third slot is system-only: https://www.macrumors.com/2026/10/05/iphone-18-pro-three-live-activities-dynamic-island/
- 9to5Mac 2026-09-22, second activity shows more (media + timer): https://9to5mac.com/2026/09/22/iphone-18-pros-best-dynamic-island-feature-is-one-apple-barely-mentioned/
- Daring Fireball 2026-09, iPhone 18 Pro island: https://daringfireball.net/2026/09/iphone_18_pro_dynamic_island
- `SetFocusFilterIntent` (macOS 13+): https://developer.apple.com/documentation/appintents/setfocusfilterintent
- *Defining your app's Focus filter* (extension + App Groups sample): https://developer.apple.com/documentation/appintents/defining-your-app-s-focus-filter
- WWDC22 10121 *Meet Focus filters*: https://developer.apple.com/videos/play/wwdc2022/10121/
- WWDC25 275 *Explore new advances in App Intents* (static libraries): https://developer.apple.com/videos/play/wwdc2025/275/
- Swift Forums, App Intents compiler pipeline (2022): https://forums.swift.org/t/what-are-the-compiler-technologies-that-support-the-app-intents-framework/59981
- Apple forums 766501 (`--compile-time-extraction`, custom swiftc): https://developer.apple.com/forums/thread/766501
- Apple forums 717313 (release builds, reflection metadata): https://developer.apple.com/forums/thread/717313
- Apple forums 759160 (intents in SPM / static frameworks, DTS): https://developer.apple.com/forums/thread/759160
- Apple forums 856012 (Nov 2026, macOS Focus status, macOS 27 observer break, filter preferred): https://developer.apple.com/forums/thread/856012
- Swift Package Index build log (Xcode 16.3 processor flags): https://swiftpackageindex.com/builds/A96D4CD8-CFFF-4E7E-AFF9-32F991066D1F
- `INFocusStatusCenter` (macOS 12+): https://developer.apple.com/documentation/intents/infocusstatuscenter
- `FocusSessionManager` (updated 2025-11-21): https://learn.microsoft.com/uwp/api/windows.ui.shell.focussessionmanager
- `QUERY_USER_NOTIFICATION_STATE`: https://learn.microsoft.com/windows/win32/api/shellapi/ne-shellapi-query_user_notification_state
- WNF / CloudStore DND routes: community only (npm `notification-state-ffi`, Microsoft Q&A); unverified, not fetched.
