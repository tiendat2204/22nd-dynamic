# Handoff — 2026-12-10

## Status

Working on macOS (dev box: Mac mini M4, no notch, external displays).
`cargo clippy --workspace --all-targets -- -D warnings` clean, 562 tests pass (1 ignored);
`bash scripts/check-windows.sh` clean.

Done and seen running:
- Island UI: springs (CASpringAnimation), Liquid Glass + Rex-style rim/glint,
  notch black merge (tested with `--fake-notch`), activity mode + minimal bubble.
- Now playing (all apps via mediaremote-adapter), artwork, accent tint, controls.
- Synced lyrics (LRCLIB → NetEase), expanded lyric row.
- Tabs: media / shelf / focus timer.

Built, not yet hand-tested: Studio window, shelf drag-drop + AirDrop,
charging / AirPods activities, HUD key replacement, fullscreen auto-hide, seek bar.

## In-app updater — 2026-12-10

New crate `crates/dyn-update` (strict semver, release JSON, host allow-list, minisign verify with
`minisign-verify`, state machine + jittered schedule, `ureq` check/download, macOS install steps); macOS
`app/src/update.rs` (card, Studio › About › Software Update, install), Windows `app-win/src/update.rs`
(check, banner card, Studio, Update opens the release page). Signing: `packaging/sign-update.sh`,
`make-dmg.sh` signs when a key is found, `release.yml` signs the DMG and the zip in the publish job.

Decisions:
- Check: `GET https://api.github.com/repos/tiendat2204/22nd-dynamic/releases/latest`, no auth,
  `User-Agent: 22nd-Dynamic/<version>`, `If-None-Match` (in memory for the session), 20 s timeout,
  512 KB cap, no redirects. Drafts / pre-releases skipped. Launch + 20–60 s, then every 24 h ± 1 h on the
  wall clock (a 30-min tick, so sleep is fine). One check / install in flight.
- Assets by fixed name only: `22nd-Dynamic-<ver>.dmg`, `22nd-Dynamic-windows-x64-<ver>.zip`, each with
  `<name>.minisig`; the URL must be `https` on `github.com`, `objects.githubusercontent.com` or
  `release-assets.githubusercontent.com` (GitHub redirects release downloads there since 2025; checked
  with `curl -I` on the v0.2.0 asset) and end in that name. Redirects are followed by hand and re-checked.
- The signature's trusted comment must say `file:<asset name>` (minisign's default), so an older signed
  DMG cannot be replayed under a newer name. Size must equal the API's; caps 200 MB (DMG) / 100 MB (zip).
- macOS install: `~/Library/Caches/io.github.tiendat2204.22nd-dynamic/updates/<ver>/`, `hdiutil attach
  -nobrowse -readonly -noautoopen -mountpoint`, `CFBundleIdentifier` + `CFBundleShortVersionString` read
  with `plutil`, `ditto` to `<app>.new`, detach, then `/bin/sh -c <fixed script> sh <pid> <app> <new>
  <old>` (in its own process group) waits for the pid, renames old → `.old`, new → app (rolled back on
  failure), removes `.old`, clears quarantine on the new bundle only, `open`s it; the app quits.
- Card: `Activity::secondary` (additive) turns the alert card into the update card (Later + Update,
  wider: `dyn_style::update::card_rects`), Phosphor `arrow-circle-down` glyph, Kind::Notice slot.
  Download progress is the download ring pill ("Updating to 0.3.0 · 46%"), not on the card itself.
- Debug-assertion builds only: `DYN_UPDATE_API=http://127.0.0.1:<port>/…` (fake release),
  `DYN_UPDATE_AUTO_INSTALL` (press Update), `DYN_OPEN_DRY_RUN` (swap without `open`). Release builds
  ignore all three.

Tested: unit tests (semver, asset selection, host allow-list, signatures good / tampered / other key /
missing / garbage / wrong file / edited comment, release JSON from the real v0.2.0 response in
`crates/dyn-update/testdata/`, state machine, schedule, ureq against a local server incl. ETag/304,
redirects, caps; plist check, `ditto` staging and the relaunch script's swap on real folders).
End to end once on macOS: `CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true ARCH=native packaging/bundle.sh`,
the bundle copied to a scratch folder, a fake 0.3.0 DMG (same build, plist bumped, ad-hoc re-signed)
signed with the release key and served by `python3 -m http.server` → the app checked, downloaded the
signature and the DMG, verified, mounted, checked, staged, quit; the helper swapped the bundle (plist
0.3.0, `codesign --verify --deep --strict` ok, no `.new` / `.old` left). Not tested end to end: the
read-only-folder fallback (unit-tested pieces only), real GitHub redirects for a signed release (there is
none yet), Windows at all (type-checked with `scripts/check-windows.sh` only).

Hand-check (action → expected):

0. **Owner, once:** the signing key is at `~/.config/22nd-dynamic/update-signing/minisign.key` (0600,
   folder 0700, never in the repo). Put it in GitHub as the secret `UPDATE_SIGNING_KEY_B64`:
   ```sh
   base64 -i ~/.config/22nd-dynamic/update-signing/minisign.key | pbcopy
   ```
   then Settings › Secrets and variables › Actions › New repository secret, name
   `UPDATE_SIGNING_KEY_B64`, paste. Back the key file up somewhere safe: losing it means a new key and
   one more manual install for everyone. Without the secret the publish job warns and ships no `.minisig`
   (the updater then refuses that release and points to the release page).
1. **v0.2.0 users cannot auto-update** (0.2.0 has no updater): they install 0.3.0 by hand once.
2. `--demo-update` → card "22nd Dynamic 0.3.0 is available", notes line, Later / Update (vi / zh too);
   `--demo-update=progress` → ring pill "Updating to 0.3.0 · 46%". Later → card goes. Update (demo) →
   the ring fills, Studio says "Opened the release page for 0.3.0." (nothing downloaded).
3. Studio › About › Software Update: "Version 0.2.0", status "Not checked yet." → Check Now →
   "Checking…" → "You're up to date." (while 0.2.0 is latest). Toggle off → no launch / daily check.
4. After tagging 0.3.0 with the secret set: the release lists `.dmg.minisig` and `.zip.minisig`;
   `cargo run -q -p dyn-update --example update-sign -- verify <downloaded dmg>` → "verified".
5. Install 0.3.0 by hand, then publish 0.3.1: within a minute of launch the card shows once; Update →
   ring pill, the app quits and reopens as 0.3.1 from the same place. App in a root-owned folder → the
   DMG opens in Finder and the card says to drag it. Run via `cargo run` → Update opens the release page.
6. Skip This Version → no card for that version on later launches; Studio still offers it.
7. Windows: card as a banner with Update; Update installs in place (see below); Studio › About rows.

### Windows install in place — 2026-12-10, type-checked only (needs a Windows hand check)

Update on Windows now installs (`app-win/src/update.rs`; pure logic in `dyn_update::{archive, win}`, tested on
the Mac):

- **Download**: `22nd-Dynamic-windows-x64-<ver>.zip` + `.minisig` (fixed names, allowed hosts, 100 MB cap, size
  must equal the API's) into `%LOCALAPPDATA%\22nd Dynamic\updates\<ver>\` (earlier version folders there are
  removed first; only version-named folders), progress on the download pill ("Updating to 0.3.1 · 46%",
  `SystemState::show_update_progress`, shown even with `system.downloads` off). Signature: the same
  `verify::verify_file` + compiled-in key; the trusted comment must say `file:<that zip name>`.
- **Precondition** (else fallback): the running exe is `22nd Dynamic.exe`; its folder is a real folder (no
  reparse point) holding only plain files named in `win::PACKAGE_FILES` (the exe, `22nd-notify.exe`, LICENSE,
  NOTICE, THIRD_PARTY_NOTICES.md, README.md); a probe file can be created in it and in its parent. Fallbacks:
  `cargo run` → the release page; anything else (Program Files, extra files) → the verified zip's folder opens
  in Explorer, a "Unzip the update over 22nd Dynamic" pill, Studio status `update.status.folder`.
- **Extract** (`dyn_update::archive`, our own reader over flate2 + crc32fast, both already in Cargo.lock — no
  `zip` crate): central directory only; no ZIP64 / multi-disk / encryption / trailing data; stored + deflate only;
  every name UTF-8 under the one `22nd Dynamic/` folder, `/` only, no absolute, `..`, `.`, empty parts, `:`
  (drive letters, ADS), `\`, `<>"|?*`, control chars, trailing dot / space, device names (CON, NUL, COM1…);
  no case-insensitive duplicates or file/folder clashes; Unix symlinks / special files and the reparse-point
  attribute refused; caps 64 entries, depth 6, 128 MB per entry, 256 MB total, enforced on the inflated bytes;
  CRC-32 checked. It writes into `<install>.new-<pid>` (a sibling: same volume, so the swap is renames), which it
  creates itself (refused if the name exists), files with `create_new`, and removes on any error.
- **Check**: `<staged>\22nd Dynamic.exe` is a plain file whose version resource (`VS_FIXEDFILEINFO` product
  version and the `ProductVersion` string, both from `app-win/build.rs`) equals the release version.
- **Apply**: our exe is copied to `updates\<ver>\22nd-Dynamic-update-<pid>.exe` and started with
  `--apply-update <staged> <install> <pid>` via `CreateProcessW` (full path as the application, a command line
  built by `win::command_line` = MSVC / `CommandLineToArgvW` quoting, no inherited handles, detached, no cmd.exe /
  PowerShell); the app quits (settings flushed). The helper (`main.rs` checks the flag before anything else)
  accepts only absolute paths where `staged` is exactly `<install>.new-<pid>`; it waits ≤ 60 s for the pid
  (else nothing changes), refuses if `<install>.old-<pid>` exists, renames install → `.old-<pid>` and staged →
  install with `MoveFileExW` without REPLACE_EXISTING (40 tries × 250 ms for guard / notify / AV locks), starts
  the new exe (running after 4 s, or exited 0 = started); if it does not start: new → staged name, old back,
  old exe started; only then removes `.old-<pid>`'s package files and the folder if empty (an unknown file keeps
  it). Log: `%LOCALAPPDATA%\22nd Dynamic\logs\update.log`.
- Failures show an "Update failed" pill and the reason in Studio (new key `update.error.package`).
- Known limits: the GNU cross-check build has no version resource (MSVC / CI builds do), so a GNU-built exe
  can never pass the version check; leftover helper copies stay in `updates\` until the next update; the
  `.new-<pid>` folder stays beside the install after a rollback (it is the new version, kept for a look).

Hand check (Windows, owner) — needs two signed releases or a local fake (`DYN_UPDATE_API` in a debug-asserts
build, as on macOS; the zip signed with `packaging/sign-update.sh`):

1. Unzip 0.3.x to `%USERPROFILE%\Apps\22nd Dynamic`, run it, publish / serve a newer signed zip → card →
   Update → the download pill fills → the app quits and reopens as the new version within a few seconds;
   the folder holds the new files, no `.old-*` / `.new-*` sibling, `logs\update.log` ends `Updated { cleaned: true }`.
2. Put a `notes.txt` in the install folder → Update → Explorer opens `updates\<ver>` with the verified zip;
   nothing in the install folder changes.
3. Install under `C:\Program Files\22nd Dynamic` (admin unzip) → same Explorer fallback.
4. Tamper with the served zip (one byte) → "Update failed", Studio says the signature is invalid, the zip is gone.
5. Serve a zip whose exe is the old version → "Update failed" (package), no `.new-*` left.
6. Rollback: serve a zip whose exe exits 1 at once → the old version comes back and starts; `update.log` says
   `RolledBack`; `<install>.new-<pid>` holds the bad build.
7. SmartScreen / Defender: note whether the swapped exe prompts again on first launch (unsigned exe).

## Wave C (macOS) — UI for the Wave A backends, needs a Mac test

Type-checked only (`bash scripts/check-macos.sh` clean; pure rules in `app/src/glance.rs` and
`polish::notice_card` unit-tested on Windows). New files: `app/src/glance.rs` (pure),
`app/src/ring.rs` (download ring), `app/src/idle_glance.rs` (idle pill glyphs).

Hand-check (action → expected):

1. **Up Next peek.** Let a Spotify / Music track end (or skip from the app / media keys) with the
   island closed → the compact pill widens to "Title · Artist" for ~2.5 s, then shrinks back
   (springs both ways). Notch Mac (`--fake-notch`): the row under the notch shows it instead.
   No peek: when skipping with the island's own ⏭ / ⏮ (within 3 s), while expanded, in a
   fullscreen app / "Hide island", for the first track after launch, or when paused.
2. **Download pill.** Studio › System › Downloads on. Download a large file in Chrome / Safari
   → a pill with a blue ring around a small arrow, the file name, and "46%" rolling up (size
   unknown: a spinning arc and "12.3 MB"). Beside playing music it is the bubble. Two at once →
   "name +1". Cancel it → the pill goes. Finish → the green Done card ("Downloaded · Click to
   show in Finder"); click the card → Finder selects the file (file moved → opens Downloads).
   Check the ring starts at 12 o'clock and fills **clockwise** (layer y-up assumption), is
   crisp on Retina, and Reduce Motion stops the spin / arc spring.
3. **System alert cards** (Studio › System › Alerts). Switch output (AirPods ↔ speakers), mute
   / unmute the mic, Wi-Fi off / on, plug in a charger (watts), battery at 20 % / full → each
   is the alert card with its own title + subtitle, in en / vi / zh (System › Language). Over
   playing media the card takes the island; press a volume key during a card → the HUD wins,
   the notice waits in the bubble, comes back after.
4. **Keep Awake.** Status menu › Keep Awake → check mark; floating idle pill shows a small cup
   left of the clock (nothing to see on a notch display). `pmset -g assertions` lists it.
   Keep Awake for 1 Hour → that item checked, Studio › System › Keep awake reads "On until
   <time>" (clock setting 12 / 24 h). Studio switch / "For 1 hour" button do the same; the menu
   follows. Quit the app → assertion gone.
5. **Weather.** Studio › System › Weather on, City "Hanoi", Look up → within seconds the "Now"
   row reads "24°C · Partly Cloudy · H:26° L:18° · Hanoi" and the idle pill ends with the SF
   weather glyph + "24°". °C ↔ °F → row says "Looking up…" until the new fetch, then the new
   unit. Off → glyph and temperature leave the pill. Unknown city → stays "Looking up…".
6. **Shortcut recorder.** Studio › Island › Keyboard shortcut: click "⌥⌘I" → it says "Type
   shortcut…"; press ⌃⇧Space → saved, button shows it, the new shortcut toggles the island
   from another app. ⇧A alone → the row explains it needs ⌃/⌥/⌘ and keeps listening; Esc →
   stops, old shortcut kept; Delete → no shortcut (switch off). ⌘W while listening is recorded,
   not "close window". Click into another app while listening → typing there is unaffected.

## macOS gap fill — merged to `main` 2026-12-08, needs a Mac test

Plan: `docs/superpowers/plans/2026-12-08-mac-gap-fill.md`. Verified on Windows only:
`cargo test -p dyn-core -p dyn-media -p dyn-lyrics` → 16 + 39 + 65 (+1 doc) pass;
`bash scripts/check-macos.sh` (clippy `-D warnings`, macOS target, all targets) clean.
**Never linked or run.** `app` unit tests (config offsets) compile but have not run: run
`cargo test --workspace` on the Mac first.

Checklist (do in order; each line = action → expected):

0. **First: clicks pass through.** Launch, switch apps once (Cmd-Tab), then click a browser
   tab / title bar ~100 pt below the top centre and right next to the floating pill → the
   click reaches that app (the island never eats clicks outside its own shape). Enter and
   leave a fullscreen app → island hides / comes back. First launch asks for Accessibility
   (Replace system HUD is on by default) — expected, not a bug.

1. **Scroll → volume.** Two-finger scroll ~26 pt over the island → volume HUD moves one
   1/16 step per 26 pt; lift fingers mid-flick → the glide adds nothing. Mouse wheel →
   one step per notch.
2. **Music guard** (Studio → Media → Web Browsing Mode on). Play Spotify, then open a
   YouTube Short / TikTok in Chrome with sound → island keeps Spotify + lyrics. Press
   pause / next / middle-click on the island → **Spotify** reacts (sent via AppleScript),
   not the clip. Close the clip tab → Spotify stays. Quit Spotify → island lets go at once.
   Spotify track ends while the clip still plays → island lets go (one-shot re-check).
   Known limit: pausing Spotify from its own window while the clip is the system
   now-playing app is invisible to the island until the track ends.
   Toggling Web Browsing Mode in Studio re-filters what is playing immediately.
3. **Compact lyric under the notch** (`--fake-notch` on the Mac mini). Song with synced
   lyrics, pointer away → compact island grows a 22 pt row under the notch with the current
   line; instrumental breaks show the song title (no height jump); it shrinks back for a
   song without lyrics or when Lyrics are disabled in Studio.
4. **Lyric offset.** Studio → Lyrics → Global offset +1.0 s → lines change ~1 s *later*.
   AirPods as output → Bluetooth offset (default 0.22 s, Studio → Lyrics → Bluetooth
   sync / Bluetooth offset) replaces the global one; switching output re-times at once.
5. **Monotonic clock.** Watch a lyric line change: it never flickers back to the previous
   line. Seek with the progress bar → lyric jumps immediately and does not snap back
   (samples ignored 1.2 s after a seek). Seek back 1 s in Spotify itself → lyric follows.
6. **Stale artwork.** Skip from an album track to an unrelated artist → old cover never
   shows on the new track (placeholder until the new one arrives). Skip to the next
   track of the same album → cover reappears within ~2.2 s.
7. **Hover delay.** Brush the pointer across the island quickly → it does not open.
   Rest on it → opens after ~90 ms. Studio → Island → Open on hover off → hover does
   nothing; a single click opens it.
8. **Middle click** on the island → play/pause.
9. **Lyric cleanup.** A Chinese song from NetEase or LRCLIB → no "作词 : …" / "Written
   by" lines; "♪" lines show as blank breaks; long instrumental gaps clear the lyric.
10. **Displays + single instance.** Plug/unplug or rearrange an external display → island
    moves to the right screen top. Launch the app a second time → second copy prints
    "22nd Dynamic is already running" and exits.

Studio wiring — change each and watch the island live:
- Glass preset (tint, macOS 26+ only), Glass opacity (dim), Rim light on/off, Rim
  intensity, Glint on/off (sweep on expand).
- Accent: named colour → progress bar/lyric tint fixed; "Album art" → artwork tint.
- Island: Clock on/off (idle pill), Hide in full screen, hover settings (item 7).
- Lyrics: enabled on/off, transition (Fade / Slide / Wipe / Instant) + speed.
- Media: Web Browsing Mode. System: Replace system HUD (on by default, as DynamicRust;
  turning it off stops swallowing keys and the Accessibility prompt), Charging
  activity, Bluetooth activity. Language → "Focus complete" / "Not Playing" text.
- Text transitions (title and lyric) follow Lyrics → Transition (default Fade; titles
  used to slide).

Also wired (2026-12-08, following DynamicRust):
- Glass → Shadow: soft shadow under the glass island (not under the notch-black one, not
  when tucked); it follows the springs. Clicking the shadow halo does nothing.
- Island → Ghost mode: take a screenshot / share the screen → island absent.
- Island → Battery / CPU & RAM: idle floating pill shows "12:30  ⚡85%  CPU 12% · RAM 50%"
  and widens to fit (CPU/RAM sampled every 2 s only while on). Notch idle island stays
  hidden in the notch.
- Island → Camera & mic indicators: open FaceTime / Photo Booth → green dot right of the
  island; a call app using the mic → orange dot.
- Island → Size 0.85–1.25: floating pill and its expanded view scale (hover/click areas
  too). Notch displays ignore it (must match the hardware notch).
- Island → Auto-hide at top edge (floating; as DynamicRust): idle *and* now-playing pill
  tuck up leaving a 4 pt sliver; hover a ≥160 pt band at the top edge → pill slides down
  (even with Open on hover off); activities and the expanded island always show.
- Lyrics (floating compact pill while a line is showing): Width Auto → pill springs to each
  line's width (160–520 pt), Fixed → set width; Lines 2–3 → current + next lines, taller
  pill; Show icon off → no artwork, text uses the room; Align applies.

Everything in Studio is now wired.

## Windows build — branch `windows`, merged to `main` 2026-12-09

Plan: `docs/superpowers/plans/2026-12-08-windows.md`, spec `docs/superpowers/specs/2026-12-08-windows-design.md`.
Windows 11 22000+. Run: `cargo run -p app-win --release` (bin `22nd-dynamic-win`); package:
`powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1` → `dist\`.
Measured on the dev laptop (release): idle 0.026 % of one core, working set 13 MB (private 12 MB);
compact lyric pill 0.04 %, expanded + playing 0.10 %. Exe 0.4 MB.

Verified live on Windows: now playing + artwork + accent, synced lyrics + transitions, controls,
music guard, volume HUD (external change + scroll), hover open, tab switching, Focus timer to
"Focus complete", Shelf drop (debug), Studio from the tray with live-apply, tray menu, clean quit.
Still to check by hand on Windows:
1. Tray icon tooltip (pin the icon out of the overflow flyout first).
2. Auto-hide at top edge with a real mouse: move to the top centre → pill slides down; clicks beside it reach the app below.
3. Double-click the island → source app comes to front; prev / next / seek; gear → Studio.
4. Fullscreen video (F11 in a browser, a game) → island hides; leaving fullscreen → back.
5. Ghost mode on → island absent from a screenshot (Win+Shift+S).
6. Studio: Size 0.85 / 1.25, Launch at login (check Task Manager › Startup apps), language switch.
7. Drag a file from Explorer onto the island → Shelf; drag it back out to the desktop.
8. Unplug / plug the charger → charging activity; connect a Bluetooth headset → activity.

## Windows corners — squircle tried, rounded rects kept (2026-12-09, motion/glass polish Task 8)

The island on Windows keeps `CompositionRoundedRectangleGeometry` (circular corners) at rest as
well as in motion. The polish plan allowed a continuous-corner (squircle) `CompositionPathGeometry`
only at rest, swapped in when the spring settles (`CompositionScopedBatch::Completed`) and swapped
back before the next spring, because only the rounded rect can be sprung. The interop works on
paper: windows 0.62 has `IGeometrySource2DInterop` and `CompositionPath::Create(IGeometrySource2D)`,
so a D2D path in an `#[implement]` object is buildable. But the swap would be visible. At the
expanded radius (36 DIPs), an iOS-style continuous corner differs from the circular arc by about
4 DIPs (6 px at 150 %). Each settle and each start of a morph would make the corners pop under the
bright rim hairline. The same geometry is also shared by the clip, the drop-shadow caster, the rim
and the glint, and the hit region is cut to the rounded rect. Squircle corners on Windows need a
shape that can be animated: a path keyframe animation (which loses the spring and its velocity) or
a geometry Composition can spring. Left as a follow-up.

## Motion & glass polish — 2026-12-09

Spec `docs/superpowers/specs/2026-12-09-motion-glass-polish-design.md`, plan
`docs/superpowers/plans/2026-12-09-motion-glass-polish.md`. Reference: Apple HIG / the real
Dynamic Island; Rex only inspired the rim and glass.

### What changed
- **Shared tokens.** All motion, layout, text and look values live in `crates/dyn-style`
  (no `cfg(target_os)`, unit-tested); `app/` and `app-win/` only consume them.
- **Springs** retuned, with velocity carried across interruptions (hover in/out mid-morph
  reverses without a kink) on both platforms. macOS: one spring group moves the shape, glass,
  black layer, rim, content clip and content roots. The glass covers the on-screen and the
  target shape in flight and is trimmed to the shape once settled. Windows: velocity is
  predicted per (visual, property) and passed to `SetInitialVelocity`.
- **Content transitions** like iOS: outgoing content shrinks to 0.96 and fades fast, incoming
  content grows in a beat after the shape opens. Blur is macOS-only.
- **Press feedback** on prev / play / next, the tabs and the gear (scale 0.92, dim 0.7,
  spring back with `SNAPPY`). The progress bar has none.
- **Rim and glint.** The rim is tinted 30 % towards the artwork accent while media shows and is
  white otherwise. A soft diagonal glint runs along the top edge on expand and when an activity
  pops in (not on every volume step). macOS 26 gives the glass its own continuous corner radius
  at rest, so the Liquid Glass edge lenses there.
- **Drop shadow** (Windows, new) follows the morph. Settings changes (tint, dim, rim, shadow)
  and the tab highlight fade instead of jumping, on both platforms.
- **Accessibility.** Reduce Motion (macOS `accessibilityDisplayShouldReduceMotion`, Windows
  Animation effects off) turns springs into short cross-fades with no glint and no bounce.
  Reduce Transparency / Transparency effects off gives a solid fill. Both are picked up live.
- **macOS fixes.** Expanded text no longer vanishes on the first frame of a collapse: content
  lives in a never-resized `clip` view, masked to the shape only while it moves. The progress
  fill glides with one linear animation per seek / play state. Under Reduce Motion the fill no
  longer shows at full width during the collapse cross-fade.
- **Settings v2.** Glass defaults changed. Saved v1 values that still equal the old default
  move to the new one; hand-tuned values are kept (see below).

### Final token values (`crates/dyn-style`)
| Token | Value |
|---|---|
| `Spring::SMOOTH` (collapse, idle) | 0.38 s, bounce 0 |
| `Spring::SNAPPY` (expand, press release) | 0.42 s, bounce 0.12 |
| `Spring::BOUNCY` (activity pop) | 0.5 s, bounce 0.25 |
| `timing::CONTENT` | out 0.12 s; in 0.30 s after 0.08 s; scale 0.96; blur 6 pt (macOS) |
| `timing::PRESS` | scale 0.92, opacity 0.7, down 0.08 s |
| `timing::REDUCED_FADE` | 0.2 s (Reduce Motion cross-fade) |
| `timing::RIM_FADE` / `RIM_FADE_DELAY` | 0.25 s / 0.05 s (rim, tint, tab highlight, settings fades) |
| `look::RIM` | stops top→bottom (0, 0.55) (0.25, 0.18) (0.75, 0.18) (1, 0.30); width 1 pt |
| `look::RIM_ACCENT_MIX` | 0.30 (accent share; white without media) |
| `look::GLINT` | band 35 % of width (≥ 60 pt), peak 0.6, delay 0.12 s, 0.9 s, tilt 0.35 rad |
| `look::SHADOW` | radius 8, offset y 2, opacity 0.3, fade 0.2 s |
| `look::SOLID_FALLBACK` | (0.08, 0.08, 0.09), opaque |
| Glass defaults (`dyn-settings`) | Liquid, dim 0.40 (Crystal 0.20, Frosted 0.35, Smoked 0.82), rim on, glint on, `rim_intensity` 0.6, shadow on |
| Settings migration v1 → v2 | Liquid + dim 0.55 → 0.40; `rim_intensity` 0.7 → 0.6; any other value kept |

### Tuning
Change the values in `crates/dyn-style` (`spring.rs`, `timing.rs`, `look.rs`) and both apps follow.
The tests there pin the intent (bounds, peak ≤ 0.6, spring ζ), not only the numbers, so update
them alongside. The spec allows springs to move by ±0.08 s / ±0.05 bounce. Glass defaults live
in `crates/dyn-settings/src/config.rs`; if one changes again, bump `CONFIG_VERSION` and extend `migrate`.

### Dev aids
- `DYN_SLOW=5` (macOS): every animation and its delays run 5× slower. `dispatch_after` timers
  that are not tied to an animation are not slowed.
- `DYN_A11Y=motion,transparency` (macOS, either or both): forces Reduce Motion / Reduce
  Transparency on, because the System Settings switches can't be scripted. It can't switch an
  option off.
- `bash scripts/check-windows.sh [clippy|check]` type-checks and lints `app-win` and the
  `dyn-win-*` crates from a Mac (`x86_64-pc-windows-gnu`, no linking). It needs
  `rustup target add x86_64-pc-windows-gnu` and zig as the C compiler: zig on `PATH`, or
  `pip install --user ziglang` (on Homebrew Python, `--break-system-packages`). Status:
  works, clean at the end of this polish. MSVC-only paths (resources, link args) are not covered.

- **Paused art at launch (macOS).** AppKit resets the expanded art's backing-layer transform to
  identity once, when the view first syncs its geometry. So a scale set before that (paused at
  launch) snaps back to 1.0. `render_content` compares the model scale with the target on every
  call and re-applies it, so the next tick (2 Hz) restores 0.92. In `--demo` there is no tick, so
  it heals on the next render. A scale set after launch sticks. A root fix would move the scale to
  a holder layer's `sublayerTransform`.

### Hand-check — macOS (owner)
Seen by hand with screenshots (`--demo`, `--fake-notch`, `DYN_SLOW` 1 and 5, `DYN_A11Y`,
release build on a 1× display): expand / collapse, fast reversals, activity pop, tab switch,
Reduce Motion / Transparency, notch black merge, idle CPU 0.0 %. Still to check:
1. Real pointer: hover in and out quickly mid-morph, so the shape reverses with no kink.
   Brushing across the island doesn't open it.
2. Real clicks and drags in Expanded: prev / play / next / tabs / gear shrink and spring back
   (`PressButton` with AppKit's tracking loop); seek drag tracks the pointer; the shelf drop
   target works. Clicks just beside the island reach the app below.
3. White and dark wallpaper: compact and expanded text stay legible; the rim is visible but
   quiet on white.
4. Glint: one soft diagonal pass along the top edge on expand and on a volume HUD pop. It
   should not run down the sides, and further volume steps don't re-sweep. Too subtle to judge
   from 1× stills.
5. Accent rim: with media, the rim is faintly tinted in compact and on the expanded Media page,
   and white on idle, HUD, Shelf / Timer.
6. Real System Settings ▸ Accessibility ▸ Display: Reduce motion and Reduce transparency,
   toggled while the app runs, apply at once and switch back.
7. Lyric line changes at rest (Slide / Wipe): the sliding text stays inside its row and never
   draws outside the island. Lyric / title glyphs (incl. tall Vietnamese diacritics such as
   `Ể`, `Ỗ`) are not clipped at the label edge — `push_transition` sets `masksToBounds` on
   lyric labels.
8. Real media playing for a few minutes: the progress fill glides without visible jumps on the
   2 Hz tick; idle CPU stays about 0 %.
9. Retina display, `NSVisualEffectView` fallback (macOS < 26) and the Size setting ≠ 1.0. None of
   these were available.

### Hand-check — Windows (owner)
Type-checked only (`check-windows.sh`); never run on Windows.
1. Hover to expand, then leave and come back before it settles. The shape reverses with no kink
   or jump.
2. Shadow: soft, in every glass mode, follows the morph exactly. Check that it draws outside the
   island (LayerVisual `DropShadow` not clipped to its bounds) and whether the 6 DIP float gap
   cuts the top. Check for no dark fringe from the black caster, with blur and with the solid
   fallback; if there is one, use a `CompositionMaskBrush` or an inset caster.
3. Content: outgoing content shrinks a little and fades fast; incoming grows 96 → 100 % about
   the island centre a beat after the shape starts. Compact → Expanded → Compact fast reverses
   with no flash. Text is crisp at rest.
4. Press and hold prev, play/pause, next, each tab and the gear: each shrinks to about 92 %, dims,
   and springs back on release. Dragging off releases it, and dragging back presses it again.
   The tab highlight isn't disturbed.
5. Glint: on expand and when the volume HUD pops in, one soft diagonal band along the top edge
   only, peak about 0.6. Further volume steps don't re-sweep.
6. Accent rim: tinted about 30 % in compact and on the expanded Media page with media, and
   white elsewhere.
7. Studio: Shadow fades in and out (about 0.2 s). Tint preset, glass dim, rim on/off and rim
   intensity fade (about 0.25 s).
8. Pill or idle text width changes and the lyric row toggling: content slides with the shape
   and lands on whole pixels.
9. Settings ▸ Accessibility ▸ Visual effects, while running. Animation effects off: shape
   jumps, content cross-fades about 0.2 s, no glint or bounce, presses only dim; back on
   restores springs. Transparency effects off: solid pill, glass back when on; Energy Saver does
   the same. If the `UISettings` events don't fire, look for a "22nd Dynamic:" line in the log.
10. Corners are still circular (see the section above). Idle CPU stays about 0 %.

### Deferred minors (worth a follow-up)
- **Motion (both):**
  - Shared velocity has the wrong sign for the non-dominant component on a third-shape retarget.
  - macOS: the content pivot uses the final-size centre during expand (≤ 3 pt drift); a
    same-direction request ignores a changed `t`.
- **Windows content / press:**
  - Content clip and glyph sizes snap while the container springs (rare).
  - The velocity `TRACKS` map never shrinks.
  - Under Reduce Motion: an incoming scale pop on a fast toggle; a reversal hitch when the
    content is half-faded; Reduce Motion doesn't cover the lyric slide/wipe, the equalizer or
    the dots fade.
  - The outgoing content's `CenterPoint` drifts 1–2 px.
  - Press opacity is sprung with bounce (clamped).
- **macOS look:**
  - An animated glass preset change cross-fades the whole `NSGlassEffectView` subtree.
  - `widgets/` and `studio.rs` have their own uncached SF Symbol helpers.
- **Tidy:**
  - Weak or change-detector tests: `switches_can_be_read`, `content_ease`, `press_and_fade`,
    glint / content timing tests that could be const asserts, loose zeta clamp bounds.
  - The controller's `None` branch doesn't reset `Display.rate`.
- **Windows corners:** squircle needs an animatable path (see above).

## Round 2 — type, layout, colour, morph — 2026-12-09

Spec `docs/superpowers/specs/2026-12-09-round2-type-layout-morph-design.md`, plan
`docs/superpowers/plans/2026-12-09-round2.md`. Apple HIG first, Rex second. Windows has parity for
everything except the glass spike (macOS only).

### What changed
- **macOS reads layout from `dyn-style`** (W0). Media, tab and compact rects come from
  `dyn_style::layout` through one `flip(rect, h)` helper, so a token edit moves both apps.
- **Type** (W1). Every island text and glyph alpha is on the `look::Label` ramp. Caps text is
  tracked +0.5 pt; text ≥ 20 pt gets −0.3 % tracking. The weight is Medium or heavier and nothing is
  below 10 pt. The media source is a "SPOTIFY" eyebrow (Tertiary caps), left-aligned above the title.
- **Layout** (W2):
  - Compact: the art is concentric with the cap (radius 7, continuous), with 8 pt gaps on both sides.
  - Expanded: the title/artist block is centred on the art.
  - Progress row: 8 pt gaps, elapsed right-aligned and remaining left-aligned. A time too long for
    its 40 pt box ("100:00", "-123:45") widens away from the track (`media::fit_time`, both apps;
    macOS measures with `label_width`). The track grows 4 → 7 pt on hover (spring). The 12 pt
    knob is white, fades in and out over `PRESS.down` and shows only while dragging. The seek is
    sent once, on release, to the clamped position (both apps; the press only shows the knob).
  - Tabs: 28×28 targets on a 32 pt pitch from the 22 pt inset. A neutral 28×24 white-0.12 capsule
    springs behind the selected tab, but only while the tab row is already on screen. On expand
    (e.g. after a page change while collapsed) it is set at once, on both apps.
  - The placeholder glyph is 44 % of its tile, Tertiary on Quaternary, and never below 10 pt. The
    compact timer-only glyph is a fixed 12 pt (`layout::TIMER_GLYPH_PT`, both apps).
  - The activity bar runs from the icon to a mono level value ("62", fits "100"). The notch lyric
    row sits 7 pt off the bottom.
- **Long titles** (W3):
  - Compact title, lyric pill and notch lyric: a 20 pt trailing fade instead of "…", only while
    the text overflows.
  - Expanded title: a marquee only while it overflows. It rests 1.5 s, scrolls at 30 pt/s and
    repeats with a 24 pt gap. The leading fade shows only while it moves.
  - Reduce Motion: a static trailing fade, no scrolling.
  - It runs as one Core Animation / Composition keyframe animation, with no timer (idle CPU
    0.0 % while it scrolls).
  - The decisions are shared in `dyn_style::marquee`: the overflow slack, the loop plan, the
    leading-fade keys and the mask stops. One rule for both apps: the leading fade ramps over one
    fade width, capped at a quarter of the scroll. A fade is at most half the box, or a third with
    both ends. macOS measures the title with `label_width`, the same number as the pill sizing
    and the morph refs.
- **Shared-element morph** (W4). On Compact ↔ Expanded the artwork and title travel from their
  compact rects to their expanded rects on the shape's spring, carrying velocity. The container
  leads by `MORPH_CONTENT_LAG`. A reversal mid-flight turns smoothly and never shows two copies.
  Everything else keeps the round-1 fade + scale. Reduce Motion cross-fades in place.
  - The scalar maths is shared in `dyn_style::morph`: `Slot`, `Element`, `Step`, `slot_for`,
    `slot_scales`, `slot_corners`, `rebase`/`flip`, `lag`, `SHARED_FADE` and `settle`. It is tested
    on the Mac. The activity level text is `text::level_value`. macOS uses `dyn_style::layout::{Mode, Page}`.
- **Colour by state** (W5):
  - Paused: Secondary fill and EQ bars resting at 3 pt in Tertiary. Only the **expanded** art of
    paused media springs to 0.92 (`look::expanded_art_scale`, `ART_SCALE_SPRING` = SNAPPY, both
    apps). The compact tile, the bubble and the "Not playing" placeholder stay at 1.0. Under
    Reduce Motion macOS cross-fades the change and Windows sets it at once.
  - The fill, EQ and lyric use `accent_on_dark(accent)`, so black or brown artwork stays visible
    and white doesn't go neon. The accented fill and EQ are alpha 1.0, and white Primary without
    an accent (`look::progress_fill` / `eq_tint`, both apps).
  - Timer, wing, dots and charging use the dark-mode system orange and green.
- **Glass spike** (W6, macOS 26): not adopted, see below.

### Token values (`crates/dyn-style`)
| Token | Value |
|---|---|
| `look::Label` | Primary .92, Secondary .60, Tertiary .38, Quaternary .18 (white alpha) |
| `look::SYSTEM_ORANGE` / `SYSTEM_GREEN` | (1, .624, .039) / (.188, .82, .345); `TIMER_ORANGE` removed |
| `look::accent_on_dark(rgb)` | HSL: L ≥ `ACCENT_MIN_L` .62, S ≤ `ACCENT_MAX_S` .85, hue kept; non-finite input → white, components clamped to 0..1 |
| `look::TAB_CAPSULE_WHITE` | 0.12 |
| `look::PAUSED` | `eq_rest_h` 3.0, `art_scale` 0.92 (expanded art only: `expanded_art_scale`, spring `ART_SCALE_SPRING` SNAPPY) |
| `look::progress_fill` / `eq_tint` | playing: `accent_on_dark` at alpha 1.0, white Primary without an accent; paused: Secondary / Tertiary |
| `text::CAPS` / `tracking(size, caps)` | 11 pt Semibold, Tertiary, caps, +0.5 pt; caps +0.5, ≥ 20 pt −0.003 × size, else 0 |
| Role alphas | Clock, Compact, Title, Lyric, Activity → Primary; Artist, Times → Secondary; Source → `CAPS` |
| `layout::COMPACT_GAP` / `COMPACT_ART_RADIUS` | 8 / 7; art inset (h − 22)/2; Auto pill width = lead + text + 38 |
| `layout::NOTCH_LYRIC_BOTTOM` | 7 |
| `layout::CONTENT_INSET`, `TAB_TARGET`, `TAB_PITCH` | 22, 28, 32; `tab_rect(n)` = (22 + 32n, 0, 28, 28), `gear_rect()` = (370, 0, 28, 28) |
| `layout::TAB_CAPSULE` / `TAB_CAPSULE_RADIUS` | 28×24 / 12; `tab_capsule_rect(n)` = (22 + 32n, 2, 28, 24) |
| `layout::TAB_GLYPH_PT` / `GEAR_GLYPH_PT` | [14 (music), 13 (shelf), 13 (timer)] / 13 |
| `layout::PLACEHOLDER_GLYPH_RATIO` / `MIN_GLYPH_PT` | 0.44 / 10 (64 → 28, 22 → 10, bubble 20 → 10) |
| `layout::media` | `SOURCE` (100, 18, 290, 14), `TITLE` (100, 34, 290, 20), `ARTIST` (100, 56, 290, 18), `TIME_GAP` 8, `ELAPSED` (22, 102, 40, 14), `REMAINING` (358, 102, 40, 14) |
| `layout::TRACK_REST` / `TRACK_HOVER` | 4 / 7 (grows about its centre, radius h/2) |
| `layout::KNOB` | 12 (scrub knob diameter; white, fades over `PRESS.down`) |
| `layout::TIMER_GLYPH_PT` | 12 (compact timer-only glyph) |
| `layout::media::fit_time` | widens a time rect away from the track to the measured width |
| `marquee` | `SLACK` 0.5; ramp = min(fade / speed, scroll / 4); fade share ≤ ½ box (≤ ⅓ with both ends) |
| `layout::ACTIVITY_VALUE_W` | 30; value ends at w − 12, bar ends 8 pt before it |
| `timing::MARQUEE` | dwell 1.5 s, speed 30 pt/s, gap 24 pt, fade 20 pt |
| `timing::MORPH_CONTENT_LAG` | 1.5 frames at 60 Hz = 0.025 s |

### Platform differences
- **Morph hand-over.**
  - macOS flies layer snapshots ("ghosts", `app/src/morph.rs` + `island.rs`) of each mode's real
    view at its final size. The real views stay in their roots (AppKit draws a view only inside
    its ancestors) and come back at rest, pixel-exact.
  - Mid-flight changes (pause, a new title, new artwork) re-snapshot the ghost.
  - Windows (`app-win/src/morph.rs`) uses dedicated wrapper visuals per element. The wrapper
    `Offset` is the anchor and a FLIP `Scale` springs to 1, with no re-parenting. Unshared content
    fades in place.
  - Both: the title FLIP reference is the text width, and no duplicate can show by construction.
- **Multi-line lyric pills.** Windows fades each overflowing line on its own and keeps the
  Centre/Right alignment of the lines that fit. macOS has one `NSTextField` with no per-line
  layers, so multi-line Centre/Right pills **clip** the overflowing line instead of fading it.
  Single-line text and Left-aligned pills fade on both.
- **Marquee.** macOS scrolls a snapshot strip, because a wide label is clipped by its box. Windows
  animates the surface brush offset under a `CompositionMaskBrush` gradient.
- **Glass (macOS 26 spike, not adopted).** The Liquid Glass can follow the shape's spring only if
  it is updated every frame. While a spring runs, a `dispatch_after` 1/120 s loop copies the
  body's presentation `bounds.size` and `cornerRadius` onto the `NSGlassEffectView`. It leads 2
  frames on growth and sets the exact model values at the end.
  - That worked visually, but cost about 5–20 % of a core while morphing, ran off-vsync and froze
    on main-thread hitches. It was rejected under "no per-frame CPU for island motion".
  - `NSGlassEffectContainerView`, implicit/`NSAnimationContext` animation and CA hooks don't follow
    the spring (wrong timing, gaps).
  - So the round-1 oversize-and-trim stays, and the glass has its own corners only at rest. To
    revisit, use `NSView.displayLink` (macOS 14+) instead of a timer and measure with Instruments
    first.

### Hand-check — macOS (owner)
Seen by hand (release build, 1× display, `--demo`, `--expanded`, `--page=`, `--demo-activity`,
`--fake-notch`, `DYN_SLOW` 1 and 5, `DYN_A11Y=motion,transparency`, a temporary script hook for
modes, titles, accents and pause):
- the notch compact is pure black after the wing re-layout;
- 1-char, short, 200-char, CJK and Vietnamese titles in compact, the lyric pill and expanded: a
  fade and a marquee only when the text overflows;
- dark, brown and white accents;
- a morph reversed at about 80 ms, and pause/play toggled during a morph;
- the tab capsule;
- activity "100";
- Reduce Motion: a static fade;
- idle CPU 0.0 % at rest and while the marquee runs.

Still to check:
1. Real pointer on the progress bar: hover grows the track and leaving shrinks it; drag shows the
   knob, which follows; release (also off the bar) seeks there with no rubber-band; Escape / app
   switch mid-drag.
2. Real artwork, including very dark, brown and white covers: the fill, EQ and lyric stay
   visible, and the morph ghost matches the real art (snapshot fidelity was only checked with the
   placeholder).
3. Rapid real hover in/out over the island about 5 times: the art and title settle exactly on
   their rest rects, crisp, corners 7 / 14. Paused art (0.92) shows no ring on collapse.
4. Multi-line lyric pill (2–3 lines, Left / Centre / Right, icon on and off): the art is
   concentric; Left fades an overflowing line, Centre/Right clip it.
5. Long title with a real player: a track change mid-scroll restarts the dwell, and a
   pause/play recolour doesn't. Collapse stops the scroll at once.
6. `--fake-notch` lyric row with a long lyric: the fade sits at the right edge, 7 pt off the bottom.
7. Retina display: snapshot ghosts and marquee tiles are crisp (they follow `backingScaleFactor`).
8. Timer page: the disabled reset glyph is legible, and the caption and digits are tracked.
9. Seen after the final fixes: "100:00" / "-123:45" show in full. The paused expanded art is
   ~59 px against 64 px when playing, and the "Not playing" placeholder stays at 64 px.
10. **Fixed in round 3 (M1a).** Expanded page switch where the height changes (Timer ↔ Media with the lyric row): the tab row
   briefly jumps up about 20 pt and slides back. This is inherited from round 1 (seen on
   `ee52fd6` too); decide if it's worth fixing.
11. The round-1 list above still applies (items 1–9).

### Hand-check — Windows (owner)
Type-checked only (`check-windows.sh`). The morph's 17 pure tests also ran on macOS through a
scratch crate.
1. **Lyric pill, Auto width, 1/2/3 lines (`--demo`):**
   - no wrap and no "…" on the longest line;
   - the art is concentric (x = 13.5 at 2 lines, 21 at 3), with an 8 DIP text-to-EQ gap;
   - all three alignments: only an overflowing line fades, and short centred / right lines keep
     their alignment.
2. **Compact title:** the art has radius 7 with 8 DIP gaps. A 1-char, ~40-char, 200-char and CJK
   title: short ones have no fade; long ones have a soft 20 DIP fade, no "…" and no hard clip.
3. **Expanded media:**
   - The "SPOTIFY" eyebrow is caps, tracked and Tertiary.
   - The times hug the track with equal gaps; try "-62:03".
   - A long title rests 1.5 s, scrolls ~30 DIP/s, repeats 24 DIP behind with no seam jump, and
     has a leading fade only while moving.
   - A track change restarts the dwell; a pause/play recolour doesn't.
4. **Marquee stops** on collapse, Shelf/Timer and fullscreen suppress. Re-expanding restarts it
   after the dwell. Animation effects off: static fade. DPI / Size change and
   `--simulate-device-lost`: the fade and marquee survive, crisp.
5. **Progress:**
   - Hover springs the track 4 → 7 DIP about its centre, with round caps.
   - Press-drag shows the knob under the pointer. Release seeks there with no jump back; past the
     ends it clamps.
   - Alt+Tab mid-drag hides the knob.
   - Hover while the lyric row toggles keeps the track aligned.
6. **Tabs:**
   - The capsule is centred behind the selected glyph and springs between tabs; it jumps under
     Animation effects off.
   - The glyphs are centred in 28×28 targets, and the 14 pt note matches the 13 pt glyphs.
   - Press feedback is intact.
7. **Paused / playing, toggled quickly:**
   - The expanded art shrinks to 0.92 and back (SNAPPY) without jitter; the compact tile stays
     full size.
   - The fill goes from the accent to Secondary, and the EQ rests at 3 pt Tertiary.
   - Dark, brown or black artwork stays visible; white doesn't go neon.
8. **Placeholder, HUD, timer, shelf:**
   - The placeholder is a Tertiary note on a Quaternary tile (bubble 10 pt).
   - The HUD bar runs to a Secondary mono "62" / "100" and has round caps.
   - The timer caption is tracked caps, and the ring and wing are system orange.
   - A disabled reset is faint but legible.
   - Shelf: Clear dims to Tertiary when empty, and the × is 10 pt.
9. **Morph:**
   - Compact → Expanded with artwork: the art grows 22 → 64 and the title slides and grows. The
     shape leads by 1–2 frames. No fade-out/in and no doubled title.
   - Expanded → Compact: the reverse, and the marquee stops at once.
   - Hover out at ~80 ms reverses with velocity, with no jump.
   - Rapid in/out ×5 settles crisp on the rest rects.
   - Paused art stays centred mid-morph.
10. **Unshared content:**
    - Lyric pill on expand: the lyric fades out in place and the art travels (with the icon off,
      the art just fades in).
    - Timer-only compact: the glyph fades out and nothing morphs.
    - Expand with Shelf selected: the compact art and title fade where they are.
    - Animation effects off: a cross-fade in place with no corner pop.
    - Activity / Idle transitions leave no stray art or title.
    - The bubble art is still circular.
11. **Unverified Composition behaviour** to watch for:
    - `SetInitialValueBeforeDelay` on the wrapper `Scale` (frame 0 must be continuous);
    - the expression `CenterPoint` `this.Target.Size`;
    - root-clip-only image rounding;
    - the mask brush following the animated surface `Offset`;
    - `Absolute` gradient points in DIPs;
    - sub-channel springs on `Size.Y` / `CornerRadius.X`.
12. **Final-fix changes:**
    - The knob is white and fades in and out (no instant toggle).
    - A plain click on the bar seeks on mouse-up, not on press, and only once.
    - The timer-only compact glyph is 12 pt in the 22 DIP tile.
    - Expanding after a page change while collapsed: the capsule is already on the selected tab,
      with no slide.
    - Long times ("100:00", "-123:45") widen away from the track.
    - `cargo test -p app-win` has still never run on Windows. The moved marquee/morph maths now
      runs on the Mac in `dyn-style`.
13. The round-1 list above still applies.

### Deferred minors (round 2)
- **Both / tokens:**
  - `COMPACT_ART_TILE` (macOS) duplicates a private `dyn-style` cap.
  - `morph::change` stays per app (different signatures; the ordering differs, the visible result
    is the same).
  - Remaining drifts: the fill/EQ colour eases on macOS and is instant on Windows; the title
    morph reference is run width on macOS and point size on Windows; timer digits are Light on
    macOS and Regular on Windows.
  - The macOS 4 pt `LABEL_INSET` / 1 pt slack was measured on macOS 26 system fonts.
  - The Auto pill could clip a point if AppKit's padding changes.
- **macOS long titles / progress:**
  - The draw block captures a shared copy of the label.
  - The restart decision and `label_width` / `set_role_text` are untested.
  - The hover area is built while the track is grown.
  - The `KNOB` test is tautological.
  - Gating on "panel hidden" relies on mode/page.
- **macOS morph:**
  - The clip mask can drop ~25 ms before the ghost settles.
  - `spring_key` takes 8 arguments.
  - The title ghost's refs/frame are not recomputed on a text change mid-flight (transient only).
  - `morph_end` is not cleared on a jump.
- **macOS look:** a redundant timer `setTextColor`; a test hard-codes the 14 pt bar.
- **Windows apply:**
  - The charging value lost its "%" (the spec says "62").
  - The art `CenterPoint` uses the target size while `Size` springs.
  - `set_style` runs on every `set_frame`.
  - DirectWrite trailing tracking measures 0.5 DIP wide.
- **Windows long titles / progress:**
  - The animated `place_track` path doesn't re-snap `Size.X`.
  - A collapse mid-scroll snaps the offset.
  - The knob isn't pixel-snapped.
  - A late pre-seek position report can step the fill back once.
  - The island/morph-wiring tests are type-check only (the marquee maths is now tested in
    `dyn-style`).
- **Windows morph:**
  - The compact text alignment can break the left anchor (edge case).
  - `Step`/`content_move` type placement.
  - `corner_later` records the new radius before its keyframe fires, so there is a small jump if
    it is retargeted within ~0.2 s.
  - A hidden slot's `set_slot` may snap while it is still fading.
  - The outgoing lyric moves with the wrapper while it fades.
  - 12 vs 15 pt hinting gives a ~1 px mismatch mid cross-fade.
- **Inherited (round 1):** the tab row jumps up ~20 pt during an expanded page switch that
  changes height (macOS hand-check 9). **Fixed in round 3.**

## Round 3 — split island, liveliness, content height, hover reveal, accessibility — 2026-12-10

Spec `docs/superpowers/specs/2026-12-10-round3-alive-design.md`, plan
`docs/superpowers/plans/2026-12-10-round3.md`. Both apps, shared logic in `dyn-core` / `dyn-style`.
Windows is type-checked only (`check-windows.sh`); everything Windows below is unverified on a
real machine.

### What changed
- **Tab row never jumps** (macOS M1a). The tab bar and the pages are in the shape's spring group
  and their offsets cancel, so an expanded page switch that changes height keeps the tab row
  still. Windows lays out top-down and never had the jump.
- **Expanded height follows content** (M1 / W1). `layout::page_height(page, PageState)` feeds
  `size_for` on both apps (`SizeInput.page_state`; `None` = the old fixed heights). Shelf and timer
  pages are laid out top-down. The island re-fits when the shelf goes empty ↔ full and when media
  or the lyric row comes or goes. "Not playing" hides the times, track and transport.
- **Split island** (T1 / M2 / W2). A pure `dyn_core::activity::Arbiter` replaces the last-wins
  activity slot: an *attached* activity in the island and a *detached* one in a bubble beside it
  (e.g. media + charging, media + focus timer). The bubble splits out of and merges into the
  island's right end. It is hidden while Expanded (it merges in on expand and splits out on
  collapse) and while tucked.
- **Liveliness** (M3 / W3). The activity icon bounces once per arrival (`ATTENTION`). The level
  number rolls up or down by direction (`ROLL`). The HUD fill glides with SMOOTH. macOS draws
  speaker / brightness as `variableValue` SF Symbols. The speaker is slashed only when muted
  (both apps); mute reads "Volume muted", volume 0 unmuted "Volume 0%". A kind change (volume →
  brightness) jumps the number in; only same-kind ticks roll (both apps).
- **Hover reveal** (M3 / W3). The gear, the unselected tabs and the shelf AirDrop / Clear rest at
  Tertiary and fade to Primary over 0.15 s while the pointer is in their band (the tab row, plus
  the shelf header on the Shelf page). Fades are cancellable. Off under Increase / High Contrast.
- **Accessibility** (M3 / W3).
  - Increase Contrast (macOS) / High Contrast (Windows), live: the brighter Label ramp, no glint,
    no hover dimming.
  - macOS: every icon-only control is labelled for VoiceOver. The progress track is an
    adjustable slider (value, "1:24 of 4:03", increment/decrement seek ±10 s). The activity pill
    and bubble are labelled, and HUD changes are announced (latest only).
  - Windows: a minimal UIA provider on `WM_GETOBJECT` (Group "DynamicIsland", name = what the
    island shows, LiveSetting Polite) with UIA notifications for HUD / activity changes.
  - One wording set for both screen readers, `dyn_style::speech`: "Volume 62%", "Volume
    muted", "Brightness 40%", "Charging, 85%", "AirPods, 80%", "WH-1000 disconnected",
    "Midnight City, M83" (", paused"), "Focus timer 24:59"; island + bubble join as
    "Volume 62%. Midnight City, M83". Display glyphs ("·", "✕") are never spoken.
  - Level ticks of the attached HUD keep being announced (settled value on macOS, latest tick on
    Windows) even when another activity arrives in the bubble meanwhile.
- **Fixed on the way:** charging never drew an icon on macOS (`battery.75.bolt` is not an SF
  Symbol; now `battery.100.bolt`). In R: the expanded artist and source were exposed to
  VoiceOver as unlabelled "unknown" elements and blank labels were still read
  (`accessibility::set_text_readable` toggles the text field's cell).

### Arbiter rules (`dyn_core::activity`)
- **Ranks**, highest first: alert (HUD: volume / brightness / keyboard backlight, "Focus
  complete") > playing media > running focus timer > paused media > transient (charging,
  Bluetooth / AirPods). Newest wins within a rank.
- **Attached / bubble:** the top entry is attached, the second is the bubble, anything below stays
  alive but hidden until it expires. So charging while media plays is the bubble (media stays
  attached; before round 3 it took over the island). A HUD over playing media attaches and the
  artwork goes to the bubble. Media + running timer → the timer is the bubble; with the media
  paused the timer attaches and the artwork moves to the bubble.
- **Lifetimes:** HUD 1.4 s, charging / Bluetooth 2.2 s, "Focus complete" 3.0 s. One one-shot timer
  at `next_deadline()` calls `expire` (idempotent). All HUD kinds share one slot, so key repeat
  updates in place.
- **Arrival:** `Push::arrival` is true when the slot was empty or held another kind; level ticks
  are not arrivals. The bounce and the "Now" announcement fire only on an arrival.
  - An arrival counts from the moment it first shows (either slot) and is spent when it leaves
    that slot.
  - **Hidden arrivals are spent**: an activity pushed while hidden never cues late (both apps).
  - **Returning from under a HUD or from the bubble is silent**: no bounce, no announcement.
  - An arrival straight into the bubble is announced once.

### Token values (`crates/dyn-style`)
| Token | Value |
|---|---|
| `layout::page_height` / `page_heights` | Media 178, Media + lyric row 206, Not playing 120, Shelf empty 150, Shelf 178, Timer 156 (page only) |
| Island heights (floating, + 28 tab row) | Media 206, with lyrics 234, Not playing 148, Shelf empty 178, full 206, Timer 184; notch adds 18 (8 top pad + 10 under the page) |
| `split::GAP` / `NECK_BREAK` | 8 (island → bubble) / 6 (neck gone at this separation) |
| `split::bubble_rect(island, t)` | t 0 docked under the right end … 1 split, extrapolates for overshoot |
| `split::neck_width(sep, full)` | `full` at ≤ 0, smoothstep to 0 at `NECK_BREAK` |
| `split::metaball` / `ELEMENTS` | pill 10 + circle 6 + bridge 7 = 23 fixed elements, fill only; a broken neck is a point at the bubble's centre |
| `look::Label::high_contrast()` | Primary 1.0, Secondary .78, Tertiary .58, Quaternary .34 (`alpha_for(hc)`) |
| `look::HC` | rim × 1.6 (cap 1), stroke 1 pt at .4, glass alpha 1.0, glass dim ≥ .75 |
| `timing::REVEAL` | idle Tertiary, shown Primary, fade 0.15 s, slack 8 pt past the band |
| `layout::BUBBLE_GLYPH_PT` | 14 (timer / activity symbol in the 30 pt bubble, both apps) |
| `timing::ATTENTION` | scale 1.12, spring BOUNCY (none under Reduce Motion) |
| `timing::ROLL` | 0.18 s push, at most one roll per 0.05 s |

### Platform differences
- **Split neck.** macOS: one `CAShapeLayer` metaball path (pill + circle + bridge) is the body's
  mask and the notch-black fill, springing on the render server (`CASpringAnimation`, BOUNCY).
  CA interpolates the path linearly, so the gooey neck shows **only while the shapes overlap**;
  then the thread retracts into the bubble (ruling: chosen over a spring cap; a true
  `neck_width(separation)` curve would need keyframes, follow-up). The rim is cut across the
  right cap while the bubble travels. Windows: the bubble stays a separate visual; a black
  "bridge neck" ShapeVisual is driven by one `ExpressionAnimation` from the springing island and
  bubble (`neck_width` in expression form), plus a squash-stretch (`STRETCH` 0.12) while the neck
  pinches. Merge fades the bubble after `MERGE_FADE_DELAY` 0.12 s. The expressions are bound
  only while a bubble is out, splitting or merging; a one-shot timer (`split::settle_secs`)
  releases them once a merge has settled, so nothing is bound at rest without a bubble.
- **Bubble fill.** macOS: the island's own glass material (notch: pure black, no rim, no shadow).
  Windows: opaque black (was 0.92; no darker band over the neck). Neither draws a bubble border
  at normal contrast.
- **High contrast rim.** macOS: rim × 1.6 plus a 1 pt white stroke at .4, and a bubble hairline
  at rest. Windows: the rim is replaced by a 1 DIP outline in the theme's system colour, solid
  fill, no shadow / tint / glint (Windows convention); the neck stays (opaque black).
- **Reduce Motion / Animation effects off:** no neck, no squash, no bounce; the bubble and the
  rolling number cross-fade.
- **Screen readers.** macOS: per-control VoiceOver labels and a slider. Windows: one UIA element
  (no fragment tree), UIA notifications (latest only) instead of a live region.
- **Notch HUD (macOS):** the level value is not drawn (the wing has no room); unchanged.
- **Timer ring.** Both centre the 128 pt ring in the page area that shows: 12 / 12 in the 152
  left after the 4 pt top pad on both (Windows fixed 2026-12-10; it was 14.4 / 10.4) (macOS measured on screen:
  12 px under the tab row, 12 px above the island's bottom edge). Moving macOS to 14 would
  de-centre it, so it stays.
- **Rim colour.** Both go white while the focus timer holds the compact pill over paused media.

### Dev aids (new)
- `--demo-split` (both apps): demo media in compact; a charging bubble splits out and merges back
  every 2.5 s (macOS: `DYN_DEMO_TICK` overrides).
- `--demo-activity=roll` (macOS): after the HUD arrives, volume ticks 62 → 81 → 62 every
  `DYN_DEMO_TICK` s (default 2) — rolling number, no re-bounce. `--demo-activity` alone: HUD
  attached with the media bubble.
- `--demo-no-media[=secs]` (macOS): the demo starts on "Not playing"; with `=secs` the track
  arrives then.
- `--a11y-flip=secs` (macOS): flips Increase Contrast on → off → on through the live path.
- `DYN_A11Y=contrast` (macOS, joins `motion,transparency`): Increase Contrast at launch.
- Tip: run with `HOME=<scratch dir>` to use a scratch shelf (`Library/Application
  Support/22nd Dynamic/shelf.json`) without touching yours.

### Hand-check — macOS (owner)
Seen in R (release build, 1× display, `--demo`, `--demo-split`, `--demo-activity[=roll]`,
`--demo-no-media`, `--fake-notch`, `DYN_SLOW=5`, `DYN_A11Y=contrast`, `--a11y-flip`, CGEvent
pointer, System Events label dump; no real media was playing at the time):
- split / merge / reversal mid-flight and rapid 0.15 s toggling: joined while overlapping, clean
  8 pt gap at rest, no leftover; rim cut while travelling;
- `--fake-notch`: island, bubble and HUD pure black;
- Timer → Shelf (full) and Not playing → Media at `DYN_SLOW=5`: tab row still, nothing clipped;
- roll up 62 → 69 (new digits from below), down 81 → 75 (from above); 25 ticks at 40 ms end on
  the right value;
- Increase Contrast at launch and flipped live: brighter text, stroke, gear/tabs not dimmed,
  bubble hairline; off restores;
- VoiceOver labels (System Events): `Previous track | Pause | Next track | Media | Shelf | Timer |
  Settings`, slider "Playback position" 84 ("1:24 of 4:03", min 0 max 243, AXIncrement /
  AXDecrement), `Clear shelf | AirDrop`, timer `Start timer | Reset timer | 5/15/25/50 minutes |
  Custom duration`, activity "Volume 62%; beside it: Now playing: Midnight City, M83", bubble
  "Charging, 85%" (after the shared wording, the activity reads "Volume 69%. Midnight City, M83"
  and the bubble "Midnight City, M83", dumped from the release build with `--demo-activity=roll`); Not playing has no slider, transport or blank texts;
- hover reveal (tab row / shelf header bright, page body / outside dim), five ~100 ms flicks
  settle collapsed (120 ms recheck), idle CPU 0.0 %.

Still to check:
1. Real activities: plug in the charger and connect AirPods with music playing → the bubble
   beside the media for 2.2 s, then merge; a volume key during it → HUD attached, the artwork in
   the bubble, charging back afterwards if still alive.
2. Real volume keys from idle: one bounce per press burst, none on held-key ticks; mute → "Volume muted"
   and no bounce; brightness while the volume HUD shows → one bounce, the
   number jumps (no roll).
3. Focus timer running with music: timer bubble; pause the music → the timer attaches and the
   artwork moves to the bubble.
4. VoiceOver actually running: labels spoken by purpose, slider increment/decrement seeks ±10 s
   (not run: it would seek the live player), HUD announcements not chatty on key repeat, bubble
   arrival spoken once.
5. The real Increase Contrast switch (System Settings ▸ Accessibility ▸ Display) toggled while
   idle, compact, expanded (all pages) and with a bubble; the paused progress fill / EQ (white
   ramp) both ways.
6. Shelf going empty → full by a Finder drop at `DYN_SLOW=5` (possible one-frame overhang).
7. Bubble out at rest for a whole focus session: check Quartz Debug for offscreen passes; the
   neck thread near the end of a split at `DYN_SLOW` 1×.
8. Retina: the metaball edge and bubble hairline are crisp.

### Hand-check — Windows (owner)
1. **Heights** (`--demo --demo-mode=expanded`, media with lyrics): Media → Shelf → Timer → Media
   is 234 → 178 (empty) / 206 (full) → 184 → 234. The tab row stays at the top, nothing clipped;
   the lyric row fades out before the bottom edge passes it and in after the island grew.
2. **Not playing:** stop all media while Expanded on Media → 148, placeholder art, no times, bar or
   transport (clicks there do nothing). Start playback → back to 206 with controls.
3. **Shelf:** empty shelf → drop a file: short drag-hover zone, then 178 → 206 with the tile row
   fully visible; remove the last tile (× or Clear) → 178 with the glyph and hint centred.
   Full shelf drag-over: the zone covers the tiles, which dim, height unchanged.
4. **Timer page:** ring with equal space above and below, chips inside, all chips hit-test, the
   custom menu opens below its chip. Timer-only compact → Not playing morph.
5. **Split** (`22nd-dynamic-win --demo-split`): every 2.5 s the bubble splits from the right end,
   the neck thins and breaks before it settles (clean 8 DIP gap), a brief stretch toward the
   island; the merge widens the neck, then fades. Never a gap or a darker band. Animation effects
   off: no neck, a cross-fade in place, no stretch.
6. **Real activities:** music + charger → media stays compact, a green bolt bubble for 2.2 s, then
   merge; a volume key during it → HUD attached, artwork to the bubble, charging back after 1.4 s.
   Focus timer + music → timer bubble; pause → timer wing attached, artwork to the bubble.
7. **Bubble edge cases:** hover to expand while the bubble is out → it merges away at once, nothing
   left over the expanded island, splits out again on collapse; tucked pill shows no bubble;
   privacy dots sit after the bubble; DPI change / monitor move keeps bubble, neck and island
   aligned; idle CPU 0 % with the bubble out (DWM with bound expressions); after a merge settles
   the neck is unbound (no expression running at rest without a bubble).
8. **Bounce and roll:** `--demo-activity` / one volume press from idle → icon pops 1.12 and
   settles; held key → no more bounces; brightness during the volume HUD → one bounce. Volume up
   rolls up (from below), down rolls down; held key → no stacking, ends on the right value, bar
   never overshoots. Animation effects off → no bounce, cross-fade.
9. **Reveal:** expanded Media → gear and the unselected tabs dim; pointer into the tab row → fade
   up ~0.15 s; into the page → fade back; leave → dim. Shelf with files: Clear dim, bright in the
   header row; empty: Clear stays Tertiary. Clicks work while dim.
10. **High Contrast** (Night sky / Aquatic / Desert / Dusk) applied idle, compact, expanded and
    with an activity: opaque black fill, 1 DIP theme-colour outline, no rim / glint / shadow,
    brighter text, gear/tabs not dimmed, bubble opaque with a visible border. Back to None →
    configured glass, rim, shadow, dimming return.
11. **Narrator** (Win+Ctrl+Enter). **Without hovering or touching the island first**, focus another
    app and press volume keys: Narrator says "Volume 62%" (the element is created on the first
    announcement). Then: hover reads "Midnight City, M83" ("…, paused"; clock/status when idle);
    scan mode finds the Group; a held key speaks only the latest value; mute → "Volume muted",
    0 unmuted → "Volume 0%" with the wave icon, not the slashed speaker; charger → "Charging, 85%"; AirPods → "AirPods, 80%". Inspect /
    Accessibility Insights: Name, ControlType Group, LiveSetting Polite, AutomationId
    DynamicIsland, Notification events (`22ndDynamic.Activity`), a Name property-changed event
    on a title change. Quit with Narrator running → no crash or hang.
12. Reduce motion (Animation effects off) for heights: the size jumps, the lyric row appears and
    disappears at once. Size 1.25 on a 150 % monitor: the hit zone follows the shorter shapes.

### Deferred minors (round 3)
- **Shared / both:**
  - Spoken strings are English only; they are one table now (`dyn_style::speech`), to move to
    `dyn_settings::i18n` as shared `a11y.*` keys.
  - The attention bounce delay differs: Windows `CONTENT.in_delay`, macOS `in_delay +
    in_duration / 2` (same tokens, different formula).
  - macOS dev hooks `--a11y-flip=secs` and `DYN_DEMO_TICK` are in release builds (harmless,
    documented; could be gated behind `--demo`).
  - Bubble content swaps (media ↔ timer ↔ activity) are a hard cut, no cross-fade.
  - Idle Tertiary for revealed controls is < 3:1 over glass (accepted: secondary, hover reveals,
    off in HC).
- **macOS split (M2):**
  - The neck shows only while the shapes overlap (linear path interpolation); a keyframed
    `neck_width` curve is the follow-up.
  - The body stays masked while the bubble rests out (an offscreen render-server pass, no CPU).
  - AppKit clipping is re-asserted only in `apply`; a body frame change elsewhere would need it.
  - The right-cap rim stays cut (top and bottom tips) until the settle closes it.
- **macOS liveliness / a11y (M3):**
  - Image views in shelf tiles built later are exposed to VoiceOver.
  - The selected timer chip fill is found by a view walk; `TimerView::restyle` finds the ring
    track by sublayer order.
  - Something built in opaque white while contrast was already on at launch stays 1.0 (not .92)
    after it goes off.
- **macOS heights (M1 / M1a):**
  - A collapse during an in-flight page-switch spring (the children aren't in the group);
    `align()` pixel-snap delta.
  - Finder-drop empty → full may overhang one frame; the hidden track's tracking area stays on
    Not playing; rows pop out instead of fading; a tautological test; a loose
    `--demo-no-media` match.
  - Not playing margins are uneven (22 pt above the art, ~30 below; the morph rects are kept).
- **Windows heights (W1):** a stale height if shelf files vanish outside the app (reload in
  show); the lyric fade is re-issued on each layout; the transport pops in when media returns;
  the scrub isn't cleared when media stops; `ShelfEmptied` is misnamed.
- **Windows split (W2):** a re-show mid-merge pops; promoted bubble arrival ticks aren't spoken;
  the merged bubble sits over the compact EQ bars for ~0.3 s while it fades; `STRETCH` /
  `MERGE_FADE_DELAY` live in app-win (move to `dyn_style::split` if macOS wants them).
- **Windows a11y (W3):** `GetPatternProvider` returns S_OK without writing the out param (relies
  on the caller nulling it).

## DynamicRust gap fill — 12 features, merged to `main` 2026-12-10 (`3d36074`)

Plan: `docs/superpowers/plans/2026-12-10-dynamicrust-gap.md`. 1029 tests pass on Windows, clippy `-D warnings` clean,
`bash scripts/check-macos.sh` clean. **macOS parts are type-checked only** — run `cargo test --workspace` on the Mac first.
Code copied from DynamicRust has no attribution comments (owner adds credits/licences at the end).

What's new (both apps unless marked):
- Lyrics: NetEase YRC word timing, YouTube lyrics by video id (Unison/TTML), SponsorBlock MV alignment, slowed/sped-up retiming;
  video id read from the playing browser tab (Windows UIA; macOS AppleScript → first read triggers the **Automation** prompt).
- Per-song lyric offset nudge (− +0.3s +) right of the transport; NetEase translation row (`lyrics.show_translation`, off).
- Karaoke transition (word-by-word fill, line progress without word timing); 3-line lyric area (prev / current / next) in expanded.
- Audio output picker (button left of the gear); Shuffle / Repeat (hidden when the player doesn't support them).
- Drag the island (non-notch screens), magnetic snap, Top centre / left / right / Custom presets + offsets, Lock position.
- Keep expanded (pin, left of the output button); System Monitor page (4th tab: CPU / RAM / battery bars).
- Tray/status-menu Show/Hide island; Studio "Reset to defaults" (keeps language); 12/24 h clock.
- HUDs: Caps Lock (Mac + Win), Num Lock / brightness (laptops) / USB connect-remove (Windows); `system.system_huds` (on).
- Windows only: notification banners (toasts + unread tabs of IG/FB/Messenger/Zalo/Discord/WhatsApp/Telegram, click opens the
  source, × dismisses, hover holds); visualizer from real loopback audio (Bars / Pulse / Classic / Off; capture runs only while
  bars are visible).

### Hand-check — macOS (owner)
1. Expanded media page: tabs, pin, output, gear don't overlap; nudge −/+ changes lyric timing and the label; Reset (click value).
2. Output picker lists devices with a checkmark; picking one switches output (check System Settings › Sound).
3. Spotify / Music: shuffle and repeat buttons appear and toggle the player's state.
4. Drag the floating pill (non-notch display): snaps to top-left / centre / right; Lock stops dragging; relaunch keeps position.
5. Pin keeps the island open after the pointer leaves; System page shows CPU/RAM/battery and stops sampling when hidden.
6. Karaoke transition (Studio › Lyrics) fills word by word on a NetEase/YRC song; 3-line area scrolls on line change.
7. YouTube in Chrome/Safari: Automation prompt appears once; lyrics then match the video (log shows the video id with `DYN_DEBUG=1`).
8. Caps Lock HUD shows on/off when toggled (with Replace system HUD on).
9. 12/24 h clock toggle; status-menu Hide/Show island; Studio Reset to defaults asks first and keeps the language.

### Hand-check — Windows (owner)
1. Real toast (e.g. a chat app) → island banner; click opens the app; Instagram/Messenger web tab with unread → badge banner.
2. Music playing → bars follow the audio; collapse/expand/idle stop the capture (Task Manager CPU ≈ 0 when idle).
3. Caps/Num Lock keys, laptop brightness keys, plug/unplug a USB stick → HUD each time.
4. Output picker switches the real default device; shuffle/repeat on Spotify desktop.
5. Drag/snap/lock, pin, System page, Show/Hide from the tray, Reset — as on macOS.

## Apple + Rex polish (macOS) — Wave B, 2026-12-10

Built on Windows (`bash scripts/check-macos.sh` clean, `polish.rs` unit tests
pass on the host); **not yet run on a Mac**. Everything is Core Animation:
CPU work per event only, no per-frame code.

### What changed (app/)

- `motion::springs()` is the one source of springs: Studio's motion style
  (Snappy / Natural / Off), Reduce Motion and Low Power Mode (`power.rs`:
  `NSProcessInfo.isLowPowerModeEnabled` + the power-state notification,
  `DYN_LOW_POWER=1` forces it). Off / Reduce Motion = fades everywhere.
- Expand: width leads, height drips (`Group::spring_axes`, `polish::axes`);
  collapse retracts the height first. Not while the bubble is split.
- Shadow radius / offset / opacity (`look::shadow_for`) and the rim's
  brightness (`look::rim_for`) spring with the shape; shadow keeps its path.
- Expanded radius 42 (`EXPANDED_RADIUS`).
- Press: glyph buttons shrink to 0.90 with a white platter and a radial glow
  at the pointer (`fx.rs`); the floating island swells 3 % under a press and
  opens after a 0.35 s hold (hover-to-open off only).
- Rex tab track: recessed pill, raised capsule (top highlight + shadow)
  springing between tabs, 1 px dividers between unselected tabs.
- SF Symbol effects (`NSSymbolEffect`, macOS 14+; wiggle 15+) with CA
  fallbacks: play/pause replace, activity bounce, timer-done wiggle.
- Digit roll (`digits.rs`): activity value, compact timer, idle clock line —
  one `CATextLayer` per character, only changed digits move.
- Rim specular: a radial spot under the pointer along the top edge
  (tracking-area `mouseMoved`, ≤ 30 Hz); off with the setting, Reduce
  Motion / Off, Low Power, Increase Contrast, the black notch island.
- Alert card (380 × 84, dwell 3.5 s, hover holds it): statused activities —
  system notices (`Event::Notice`, Rex vocabulary) and timer done. A HUD
  arriving takes the island back.
- Materialize: activity / alert content and the split bubble grow out of the
  island (scale 0.6 → 1, blur removed at rest).
- `--glass-merge` (macOS 26 only, dev flag): island + bubble glass inside an
  `NSGlassEffectContainerView` instead of the metaball mask.

### Hand-check — Apple + Rex polish (macOS, owner)

1. **Motion style**: Studio → Motion → Snappy / Natural / Off. Natural
   overshoots a little; Off and System Settings → Reduce Motion only fade.
   Turn on Low Power Mode: glint, EQ bars and the specular spot stop; springs
   stay. Toggle it back: they return without a relaunch.
2. **Shadow / rim**: expand and collapse — the shadow deepens with the
   expanded card and shrinks back on the same spring (no lag, no pop at the
   end); the rim is a touch brighter when expanded.
3. **Press**: press and hold prev / play / next — glyph shrinks, a faint
   platter + glow under the pointer, springs back on release (watch for the
   platter showing *above* a glyph, or a leftover disc). Press the floating
   pill (hover-to-open off): it swells slightly; hold 0.35 s → it opens;
   press-and-drag still moves it with no swell left behind.
4. **Tab track**: four tabs sit in a recessed pill; the selected capsule
   slides with a small spring; dividers only between unselected tabs.
5. **Radii**: expanded card corners (42) look concentric with the track and
   artwork; notch mode unchanged.
6. **Expand**: width opens first, height follows a beat later (Natural);
   collapse feels reversed. Check nothing clips mid-morph (content, glass gap).
7. **Symbols**: play/pause swaps with the replace effect; a volume / charging
   arrival bounces its glyph once; timer done wiggles. On macOS 13 the CA
   fallbacks should look similar. Watch that a bounce is not cut short by a
   level tick.
8. **Digit roll**: change volume with keys — only changed digits roll (up when
   rising); the focus timer's seconds roll down; the idle clock's minute
   rolls. Check the digits sit exactly where the label's text sat (vertical
   offset, Retina sharpness) and nothing smears at 60/120 Hz.
9. **Specular**: move the pointer slowly along the expanded island — a soft
   spot follows on the top rim only; leaves fade it. Off with Studio's
   specular switch, Increase Contrast, Low Power, and the black notch island.
10. **Alert card**: plug/unplug headphones, mute the mic, hit 100 % battery,
    drop Wi-Fi — a 380 × 84 card with a tinted tile, title, subtitle; it goes
    after ~3.5 s, stays while hovered, resumes on leave; a volume key during a
    card replaces it with the HUD. Notch Mac: the card hangs below the notch.
11. **Materialize**: a HUD / card / split bubble grows from the island with a
    brief blur that is gone at rest (text crisp after).
12. **Glass merge**: on macOS 26 run with `--glass-merge`, split the bubble
    (charge with media playing) — the two glasses should merge with real
    lensing; without the flag the gooey join is unchanged.
13. **Digit vertical alignment**: with the label text made visible again
    (temporarily drop the clear text colour in `DigitRoll::attach`), the
    rolled glyphs must sit exactly on the label's baseline in the activity
    value, the compact timer wing and the idle clock — at Size 100 % and a
    larger island scale, on Retina and non-Retina displays.
14. **Roll direction per label**: activity value rolls up while the volume
    rises and down while it falls; the focus timer's seconds roll down as
    they count down; the idle clock's minute rolls up. Check each label
    separately (flipped vs. unflipped layers differ).
15. **`--glass-merge` bubble placement**: on macOS 26 with the flag, the
    split bubble sits where it does without the flag (same gap, same
    vertical centre), merges and separates without a jump.

After the review fixes also check: the notch island swells under a press
and opens on a 0.35 s hold (a click now opens on release); after a
hold-open, dragging does not move the island; a second notice of the same
kind replaces the card's text and re-materializes it; the selected tab's
shadow stays after window / appearance changes; missing SF Symbols are
logged once on stderr.

### Risks to look at first

- Digit roll layer alignment vs. the hidden label (font features through
  `CATextLayer`, top inset): if it is off by a point, tune `CELL_INSET` /
  the glyph frame in `app/src/digits.rs`.
- Native symbol effects vs. `render_activity` re-setting the image on ticks
  (now only on a different image).
- `mouseMoved:` delivery via the tracking area on a non-key panel.
- Glass merge: experimental, unverified API use (`msg_send`).

## Developer: Rex and "long command finished" — 2026-12-10, needs a hand check

Branch `feat-dev`. On by default (no permission); the Rex part is idle while the Rex app is not running.

- **Pure logic.** `dyn_core::rex` parses the Rex server's stream (`rex events --json --all`, API revision 31) and the read-only results of `rex ls --json`, `session.list_blocks`, `session.view`, `client.list`, `com.superlogical.terminal.process` and `…program_status`. `RexBoard` tracks each terminal block: a non-shell foreground process = a command runs (a wrapper's child keeps the first name and start time; a `null` foreground is no news); OSC 7501 records give waiting / done / error; a waiting block that disappears (closed, gone from a snapshot, session destroyed) takes its card away; `on_screen()` = the focused block of the active window of each session a Rex client shows. `dyn_core::dev`: `CommandEvent { name, exit, duration_ms, source }`, a quote-aware `short_command` (first statement that runs a plain program; assignments incl. PowerShell `$env:X=…`, quoted values, wrappers, args, flags and paths dropped; never shows `=`, `$`, quotes or `;`; idempotent, ≤ 28 chars; empty → "Command"), `format_duration`, `DevRules` (`admit`: ignore list checked on the **full line**, then only the short name kept; `should_show`: threshold + frontmost), `terminal_is_frontmost` (Rex: only the block on screen counts), `DoneMerger` (the shell snippet's report, with its exit code, wins over Rex's for the same `$REX_BLOCK` within 1.5 s). Cards and wording: `dyn_style::dev`.
- **Arbiter.** Keyed slots: `Arbiter::push_keyed_for(kind, key, …)`, `Entry::key`; `Kind::DevRunning` (one pill) and `Kind::DevStatus` (keyed per Rex block / command), both ranked as a running download (bubble beside playing media / the timer). The agents lane adds the same mechanism (`push_keyed_for`, `SlotKey::Agent(key)`, `is_agent`): on merge keep one `push_keyed_for` and make the keyed test `is_agent() || is_keyed()`.
- **Watcher** `crates/dyn-rex`: runs the `rex` CLI (never a shell) with `--autostart=false`; the complete request list is `dyn_rex::Call` (tested). Nothing polls: it sleeps on a condition variable until `Watcher::set_rex_running(true)` (macOS: `NSWorkspace` did-launch / did-terminate notifications for `com.superlogical.rex`), then blocks on the stream; a session's blocks and view are re-read once a burst of view changes settles; clients on `client_changed`, a client attaching to / leaving a session (`client_connected` / `client_disconnected` session events) and session list changes. Clicks focus with the CLI path the watcher cached (`Watcher::focus`: no search or `rex version` on the main thread). No foreground re-reads: with `event_scope` `all` every `block_event` is sent and `process_changed` fires on every foreground change (Rex API docs; seen live). Reconnects back off 3 s → 60 s; event lines over 1 MiB are skipped; a bounded queue sits between reader and tracker. `rex` outside the Rex Server bundle must answer `rex version`. The one call that changes Rex is `rex focus -s <session> <block>` on the user's click. `dev::shutdown()` (from `applicationWillTerminate`) kills the `rex events` child. Read-only hand check: `cargo run -p dyn-rex --example rex_probe 30` (prints counts / states only). A fake-`rex` lifecycle test covers wait → connect → events → stop.
- **macOS** `app/src/dev.rs`: the pill (terminal glyph + command or "N running", ignored commands left out), Rex status cards (hidden only for the block on screen while Rex is in front, unless "always show"), long-command cards; clicks `rex-focus:` / `app-activate:<bundle>`. Studio › System › Developer (6 rows; the snippet buttons copy `assets/shell/22nd-notify.{zsh,bash,fish}`, then read "Copied" for 1.5 s).
- **Windows**: no Rex watcher (owner: hide for now; `dyn-rex` is portable). `SystemState::on_command` admits, then shows the card unless the foreground exe is the terminal; developer cards are marked (`polish::DEV_MARK`) so only they split "title · subtitle" under any status glyph. Studio › System › Developer (5 rows, threshold 2–3600 s, PowerShell snippet).
- **Needs the agents lane (contract).** The snippets call `22nd-notify command-done --exit <code> --duration-ms <ms> [--term <TERM_PROGRAM>] [--bundle <__CFBundleIdentifier>] [--rex-block <REX_BLOCK>] -- <full command line>`. The CLI sends the **full command line** over the local IPC (never logs it) as `dyn_core::dev::CommandEvent` (serde: `{"name":"<full line>","exit":0,"duration_ms":83000,"source":{"shell":{"term":"…","bundle":"…","rex_block":"…"}}}`); the app's listener turns it into `Event::Dev(DevEvent::CommandDone(ev))`; the app calls `DevRules::admit` first (macOS `crate::dev::on_done`, Windows `SystemState::on_command`), which checks the ignore list and keeps only `short_command`.
- **Snippets.** zsh: `preexec` / `precmd`. bash: bash-preexec hooks when loaded, else a DEBUG trap (`__dyn_notify_debug "$_"`, so `$_` survives) chained before any existing one (read through a `mktemp` file: bash 3.2 shows no traps in `$(…)`) and `PROMPT_COMMAND` that restores `$?` for the user's own prompt commands. fish: `fish_postexec`. PowerShell: wraps `prompt`, starts `22nd-notify` detached, omits empty arguments, restores `$?` / `$LASTEXITCODE` for the original prompt. `assets/shell/test-snippets.sh` (run by `cargo test`, `crates/dyn-core/tests/shell_snippets.rs`) checks zsh and bash 3.2 against a fake `22nd-notify`, including `$?`, `$_` and a chained DEBUG trap; fish and PowerShell untested.
- **Hand check:** a command in a background Rex tab (no Rex window showing that session) → the pill clears and its Done card arrives when it ends (validates relying on pushed `process_changed`, no fallback poll); the pill count while commands run in Rex; a block that blocks / finishes (OSC 7501) shows its card unless it is the block on screen with Rex in front; click focuses the block; quitting Rex clears the pill; quitting the app leaves no `rex events` process; a 10 s+ command in Terminal.app shows the card when Terminal is in the background and not when it is in front; Studio rows; Windows card once the CLI lands.

## Rex: dev server ports and remote hosts — 2026-12-10, needs a hand check

Branch `worktree-agent-a0ec7cc51175fc160`. macOS only (Windows: see TODO below).

### What Rex reports (captured live, Rex 1.0.1, API revision 31)

- `com.superlogical.terminal.ports` (block method, read-only): `{"status":"ok"|"partial"|"unsupported", "ports":[{"port":5173,"address":"127.0.0.1","protocol":"tcp","first_seen_at":"…","pid":20076}], "processes":[{"pid":20076,"user_id":501,"user":"…","name":"Python","path":"…","invoked_path":"…","argv0":"…","script"?:"…","cwd":"…"}], "truncated"?:true, "id"?:n}`. Rex never returns other arguments.
- `ports_changed` (block event in `rex events --json --all`): the same object as the event's `payload`, the whole list, at most one a second per terminal. Rex's own advice: "call it once and then follow the ports_changed event". Rex scans every second while any terminal has output or input, at most every 5 minutes otherwise.
- Seen live: **every block running Claude Code lists `127.0.0.1:49xxx` (`claude`, its IDE bridge)**, so ports in the dynamic range (49152+) are never shown.
- `rex hosts --json`: `{"home":{"label":"","endpoint":"unix:///…/server.sock","this_machine":true,"reached":true},"hosts":[],"warnings":[]}`; with hosts, each entry is `hosts.list`'s `{id?, label, endpoints[], host_id?, icon?, added_from?, source?, updated_at?}` (this Mac has no hosts, so that shape is from `rex api describe hosts.list`). Note `rex -S <name>` with a name that is not a host's label is taken as an **address** (it probes `https://<name>`), so only labels the owner checked are used.
- Redacted samples: `crates/dyn-core/testdata/rex/` (`ports_reply.json`, `ports_idle.json`, `ports_changed.jsonl`, `hosts_none.json`, `hosts_doc.json`).

### What changed

- **`dyn_core::rex_ports`** (pure, tested): `parse_ports`, `parse_ports_event` (cheap prefilter on `"ports_changed"`), `program_label` (first of script / argv0 / name, base name, `.js`/`.py`… dropped), `is_dev_port` (TCP, 1–49151, bound to loopback or wildcard), `PortBoard` (seed silently; a port shows once per appearance; closed → `Closed`, no card; a `partial` reply only adds; `unsupported` changes nothing), `PortNudges` (after a program starts in a block: checks at +3 s, +10 s, +30 s, then none), `open_url(port)` / `parse_port` (the only link: `http://localhost:<u16>/`, never text from Rex).
- **`dyn_core::rex_hosts`** (pure, tested): `parse_hosts`, `valid_label` (`[A-Za-z0-9._-]`, ≤ 64, never starting with `-` or `.`), `watch_list` (valid, case-insensitive unique, at most 8), `with_host` (`api · studio-win`).
- **`dyn_core::dev::DevEvent`**: `PortOpened(PortCard)`, `PortClosed { block_id, port }` (additive).
- **`dyn-rex`**: `Call::Ports`, `Call::Hosts`; each new terminal block's ports are read once with its process / status; `ports_changed` is followed; the nudges above are the only extra calls. `start_remote(sink, label)`: the same watcher with `-S <label>` before every argument, connected at once (no local app needed), same 3 s → 60 s back-off, child killed on stop. `tag_remote` adds the host to names and to `PortCard::host`. **`Hub`**: local watcher + one per checked host; merges running lists, forwards only this machine's on-screen blocks, routes a click's `rex focus` to the session's server; a remote host going away takes only its pill entries, waiting cards and port cards; this machine's Rex quitting still sends `RexGone` (every Rex card goes, as before), then re-sends the remote hosts' running blocks. `list_hosts()`.
- **macOS** (`app/src/dev.rs`): port card = alert card (attention blue, `globe`, title `localhost:5173` in monospace via the new additive `Activity::mono`, subtitle `vite · web`, Open + ×, 8 s); Open / a click on the card opens the default browser (`DYN_OPEN_DRY_RUN=1` logs instead). A remote host's port reads `studio-win:3000` with only × (decision: shown, never opened — localhost would be this Mac). Remote cards carry ` · <host>` in the block name (Done card subtitle, waiting card title, pill). Studio › System › Developer: **Dev server ports** (on) and **Remote hosts** (a checkbox per host from `rex hosts --json`, plus any checked host Rex no longer lists; all off by default; no hosts → the description says "No Rex hosts yet. Add one with rex hosts add."; Rex not answering → "Rex did not answer…"). Both rows are disabled while "Rex terminal" is off. Hosts are read off the main thread when Rex launches and each time Studio opens (the first Studio open before any read waits for one `rex hosts` call, ≤ 5 s).
- Config: `developer.ports` (default `true`), `developer.hosts` (default `[]`, sanitised by `watch_list`). i18n: `dev.ports*`, `dev.hosts*` in en / vi / zh.
- Demo flags: `--demo-port` (local card with Open), `--demo-port=remote` (remote card, × only), `--demo-remote` (a build finished on `studio-win`).
- Probe: `cargo run -p dyn-rex --example rex_probe 30 [host…]` also prints port numbers; `rex_probe --hosts` prints the host list.

### Hand-check (macOS, owner)

1. In a Rex tab run a dev server (`npm run dev`, `python3 -m http.server 8000`): within a few seconds a card `localhost:<port>` over "<program> · <tab>" with Open. Open → the default browser at `http://localhost:<port>/`; the card goes.
2. Stop the server (Ctrl-C): no card, nothing else happens. Start it again: one new card.
3. A tab already serving a port when the island starts (or when Rex is opened): no card for it.
4. A block running Claude Code: never a card for its `127.0.0.1:49xxx` port.
5. A server bound to a LAN address only (`--host 192.168.x.x`): no card (localhost would not reach it).
6. Studio › Developer › Dev server ports off: no port cards; on again: new servers show again. Rex terminal off: both new rows are greyed.
7. Remote hosts with no hosts: the row reads "No Rex hosts yet…". Add one (`rex hosts add studio <endpoint>`), reopen Studio: a `studio` checkbox, unchecked.
8. Check it: `ps` shows one `rex -S studio --autostart=false events --json --all`; a command finishing / a block waiting on that host shows its card with "· studio"; a dev server there shows `studio:<port>` without Open. Uncheck it: the child is gone (`ps`), its cards go.
9. Unreachable host checked: no cards, no CPU (one failed `rex -S` connect per back-off step, up to 60 s apart).
10. Quit the app: no `rex events` child (local or remote) is left.
11. Idle CPU with Rex open and nothing running: ~0 % (no polling; checks only after a program starts).
12. Light and dark: card readable in both (`--demo-port`, `--demo-port=remote`, `--demo-remote`).

### Windows — done

Done on Windows (type-checked only): see "Windows: Rex, command cards, ports, peek and the Dev tab" below.

### Risks

- `Activity::mono` resets the alert title's font on every render (same font as before when false); watch for a size jump if the title role's size changes with the island scale.
- The first Studio open before any host read blocks the main thread for one `rex hosts --json` (normally tens of ms).
- Remote waiting / port cards are dropped when this Mac's Rex quits (the app's `RexGone` clears every Rex card); remote running blocks come back at once.

## Rex: live output peek, progress and first error — 2026-12-10, needs a hand check

Studio › System › Developer › **Show live output and errors from Rex** (on by default, needs Rex on) and
**Open error files in VS Code** (off). macOS only; Windows has no Rex watcher yet (TODO below).

- **Rex output API (read-only, Rex 1.0.1, API revision 31).** `com.superlogical.terminal.format`
  `{"format":"text","max_bytes":N,"trim":true,"unwrap":true}` answers `{"content","id","total"}`: the
  *first* N bytes and, when more remains, a result `id`; `com.superlogical.terminal.blob_read`
  `{"id","offset":total-N,"max_bytes":N}` then gives the tail (`{"data","total","eof"}`). A short output
  comes whole in the first reply (no `id`). `com.superlogical.terminal.pwd` gives `{"pwd":"file://host/path"}`
  (OSC 7). There is no tail-only call: each read makes the server format the whole scrollback and keep the
  result for a few minutes; measured, it keeps only the newest ~8 results (older ones answer `not_found`),
  so memory stays bounded. ~65 ms for two calls on a 370 KB scrollback. `rex capture` was not used (no
  byte limit). Requests: `dyn_rex::output::ReadCall` (tested list), always `--autostart=false`, ids
  validated; `Hub::read_output` routes to the block's server, and never asks a remote host for its pwd.
- **Parser** `dyn_core::peek` (pure, 25 tests on real / redacted output): `strip_escapes` (CSI, OSC, DCS…,
  C0/C1, bidi overrides, zero-width), `\r` rewrites, `last_line`; `progress`: cargo `Building [=> ] n/m`,
  ninja / docker / bazel `[n/m]`, Jest `Tests: … N total`, Vitest `Tests … (N)`, and on the last line only
  `NN%` and `(n/m)`; nothing else (no fake progress). `first_error`: rustc `error[E…]` + `-->`, cargo test
  panics (with the new `thread 'x' (id)` form), tsc (both forms), ESLint stylish / unix, GCC / Clang, go
  build / go test, Vitest, Jest, pytest, Python tracebacks, then plain `error:` / `npm ERR!`; cargo's
  summary lines are skipped.
- **Running card.** One Rex block running one (non-ignored) command for 10 s: its tail is read, then a
  running card arrives (outline terminal glyph, the program, the progress counter as the trailing value, a
  thin neutral bar, the last line in mono) for 6 s (hover holds), then rests as the pill with a progress
  ring and percentage. It stands in for the "running" pill and goes when the command ends (the Done /
  Failed card then arrives as before). Reads: every 2 s while the card shows; while only the pill shows,
  every 3 s (slower for long scrollbacks, up to 15 s) and only if progress was found; otherwise none. Not
  while two or more blocks run, and no card over the block you are looking at (Rex in front, block on
  screen) unless "always show". Updates go in place: `Arbiter::update_payload` (same recency, so it never
  steals the island from a newer card), `Island::update_live_card` (no re-arrival, no bounce, fixed 380 pt
  width; it grows 6 pt once a bar appears).
- **First error.** A failed command (shell snippet exit code ≠ 0) in a Rex block the watcher knows: the tail
  and pwd are read once (≤ 1.5 s, then the card shows without it) and the first error becomes the failure
  card's second line (mono). Rex alone (no snippet) never knows exit codes, so no error line then.
- **Opening a file (security).** Only when the error names `file:line` and: the pwd is a `file://` URL of
  this Mac (empty host, `localhost` or `/bin/hostname`) or an absolute path; the path from the output
  has no control / format characters, no `~`, URL or leading `-`; `canonicalize` of pwd and of the joined
  path, the file inside the canonical pwd (symlinks out refused), a regular file, and an extension on a
  source / text allow-list (`dyn_core::peek::OPENABLE`: no `.command`, `.sh`, `.app`, `.jar`, `.pkg`,
  `.html`, `.webloc`…, which a default handler could run). The click carries a token (`dev-open:N`),
  never the path; the check runs again on click; the file opens with `NSWorkspace openURL` (default app),
  or `vscode://file/<percent-encoded abs>:<line>:<col>` with the setting (falls back to the default app).
  Nothing from the output is executed or passed to a shell. Otherwise a click focuses the Rex block.
- **Demos.** `--demo-command=progress` (running card, updates in place after 2 s, then the pill with the
  ring), `--demo-command=fail-error` (failed build with `error[E0308]`). No Rex, no shell.
- **Privacy.** The peek shows a terminal's last line on the island (screen sharing!): Studio's toggle turns
  it off; nothing is logged or stored.

### Hand-check — macOS (owner)

1. In a Rex block run `cargo build --release` on a cold target: after ~10 s the running card shows
   `cargo`, `n/m` and the bar, the last line updating every ~2 s, then the pill with a ring and `NN%`;
   the "running" pill is gone meanwhile; when it finishes the Finished card arrives.
2. `sleep 30` (no output of its own): after 10 s a card whose second line is the last line on screen (the
   typed command), no bar; once the card goes nothing more is read (no `rex api call` processes).
3. Two blocks running: the "2 running" pill, no running card.
4. With the shell snippet installed, a failing `cargo build` in Rex: the Failed card's second line is the
   `error[E…]` line; click opens `src/…rs` in its default app (VS Code at the line with the setting on);
   an error naming a file outside the block's directory, or a `.sh`, only focuses the block.
5. `npx tsc`, `npx eslint .`, `npx vitest run`, `pytest`, `go test` failures: their first error shows.
6. Studio: turning "Show live output…" off ends a running card and brings the pill back; the VS Code row
   follows it.
7. Rex block on screen with Rex in front: no running card (pill only).
8. A remote Rex host's block: running card and error line work, the file never opens.
9. `cargo run -p dyn-rex --example rex_peek <session> <block>` prints the read's shape (`--show` for text).

### Windows done

Done on Windows (type-checked only): see "Windows: Rex, command cards, ports, peek and the Dev tab" below.

## Verified on a real Mac (2026-12-09)

Real app, real Chrome/YouTube media, pointer driven with CGEvents (no clicks by hand yet):
hover-open morph, long times ("-3975:06") in full, progress track 4 → 7 px on hover (pixel
measured), pause/play (grey fill, 0.92 art, glyph swap), Shelf/Timer tabs with the neutral
capsule, collapse without the text vanishing, idle CPU 0.0 %.

Fixed after that pass (pre-existing since before round 1): a quick flick in and out (~70–100 ms)
left the island stuck Expanded. Swapping tracking areas mid-expand swallowed the exit; the island
now re-checks the real pointer 120 ms after each swap (`recheck_hover_after_swap`,
`missed_leave`). Windows has its own input path and was not affected by this code.

## Calendar: next meeting, countdown, Join — 2026-12-10 (branch `feat-calendar`)

System calendar stores only (owner ruling: no OAuth, no cloud sign-in). Off by default; turning it on asks for access.
Gates: workspace clippy `-D warnings`, `cargo test --workspace`, `bash scripts/check-windows.sh` all clean.
Run on this Mac only with a fake store (`--demo-calendar`); **the real EventKit path and the access prompt never ran**.

What it does (both apps):
- **Pill** from the lead time (Studio, default 10 min) until the meeting ends: calendar glyph in calendar red + "in 5 min" /
  "now" / "ends in 12 min"; VoiceOver (macOS) says "Standup, in 5 min". `Kind::Meeting` ranks with paused media and downloads:
  playing media keeps the island and the meeting is the bubble.
- **Card** one minute before the start (until a minute in): Rex *blocked* status (attention blue, bounce), title,
  "10:00 · in 1 min", **Join** (only when a link was found) and ×. macOS: the alert card with two buttons
  (`island::CardButtons`, `dyn_style::calendar::card_rects`). Windows: a notification banner (badge = Segoe calendar glyph,
  "Join" in the Copy-code button slot via `Banner::join`), shown even with banners off. The card comes once per meeting; ×
  dismisses that meeting (pill too); swiping the pill away does the same; Join opens the link with the default handler.
- Rules in `dyn_core::calendar`: skip all-day, declined, cancelled; 12 h horizon; an ongoing meeting holds until its end unless
  the next starts within 5 min; one one-shot at `View::next_change` (lead start, minute ticks, card, start, end) — nothing
  polls. Backends re-read on store change and every 30 min.
- **Join link**: `dyn_core::meeting_link`, MeetingBar's provider catalogue (69 patterns: Zoom, Meet, Teams, Webex, Slack
  huddle, FaceTime …) and ranking (conference field > URL > location > notes > stripped HTML notes; conferencing over
  YouTube/Vimeo; longer URL wins), Outlook SafeLinks / Google redirect / Clari unwrapping.
- **macOS**: `dyn_mac_system::CalendarWatch` (EventKit, `requestFullAccessToEventsWithCompletion`,
  `EKEventStoreChangedNotification`). Without `NSCalendarsFullAccessUsageDescription` in the bundle (bare `cargo run`) it
  reports "unavailable" instead of asking (the prompt would crash the process). `packaging/bundle.sh` adds the usage
  string and signs with the single `packaging/entitlements.plist` (audio-input for the mixer, calendars, Apple Events
  for the osascript browser / music-app path); the media helper is signed first on its own, the app without `--deep`.
- **Safety / limits**: Join opens only `meeting_link::safe_join_url` links (http(s), zoommtg, zoomus, msteams, facetime,
  discord; no whitespace / control characters) — checked on the unwrapped conference link, in `Meeting::from_fields` and
  again right before opening. Each field is scanned up to 32 KiB, at most 64 candidates, linear ranking. Zero-length
  events are not meetings. Wake from sleep and clock / time-zone changes re-read and re-schedule (macOS workspace / system
  notifications; Windows `PBT_APMRESUMEAUTOMATIC`, `WM_TIMECHANGE` → `PanelEvent::Clock`). Turning it off never waits on
  the backend thread (signal + detach).
- **Windows**: `dyn_win_system::CalendarWatch` (`AppointmentManager::RequestStoreAsync(AllCalendarsReadOnly)`,
  `StoreChanged`). Windows gives the store only to apps with package identity; this build is a plain exe, so it reports
  `Unavailable` without asking and the Studio greys the switch out with "Not available in this build…". A packaged (MSIX)
  build would take the same code path (needs the `appointments` capability in its manifest).
- **Studio › System › Calendar**: Next meeting (switch), Show countdown (5/10/15/30 min before), Calendars (macOS pull-down
  of check marks, empty = all; Windows: none until packaged), Status (off / waiting / denied / next meeting).
- Dev: `--demo-calendar[=secs]` (macOS, default 75: pill, then the card 15 s later; fake store, no EventKit),
  `--action=calendar-demo[:secs]` (Windows debug builds), `DYN_OPEN_DRY_RUN=1` logs Join instead of opening,
  `DYN_STUDIO_SCROLL=<pt>` scrolls the Studio pane (macOS debug builds, screenshots).

### Hand-check — macOS (owner)
1. `ARCH=native packaging/bundle.sh`, run the app, Studio › System › Calendar › Next meeting on → the system asks for
   calendar access once (text: "Show a countdown to your next meeting…"); allow → Status shows the next meeting.
2. A test event 3 min ahead with a Zoom/Meet link in Location or Notes → pill "in 3 min"; at T−1 the card bounces with Join;
   Join opens Zoom/Meet; × removes card and pill. All-day / declined events never show.
3. Music playing → the meeting is the bubble beside the artwork; the card still takes the island at T−1.
4. Deny access (or later in System Settings) → Status says how to allow it. Calendars pull-down limits to the checked ones.
5. Edit the event time in Calendar.app → the pill follows within a second (store-change notification). Sleep across a
   meeting's lead time / change the time zone → the pill is right on wake.
7. `codesign -d --entitlements - "22nd Dynamic.app"` lists audio-input, calendars, apple-events; the helper has none;
   YouTube lyrics (Automation prompt) still work.
6. VoiceOver: the pill reads "<title>, in N min"; the card's Join and Dismiss are buttons.

### Hand-check — Windows (owner)
1. Studio › System › Calendar: switch greyed out, Status "Not available in this build…" (unpackaged exe).
2. Debug build: `22nd-dynamic-win.exe --action=calendar-demo:75` → pill "in 2 min", then at T−1 the banner "CALENDAR · now",
   title, "HH:MM · in 1 min", green Join (with `DYN_OPEN_DRY_RUN=1` the log shows the link) and ×.

### Risks / open
- EventKit and the appointment store were never exercised for real (owner's Mac in use; no Windows box).
- The Windows card is a banner: a chat toast arriving meanwhile cuts it short (banner queue rules); any settings change
  while banners are off clears it (`apply_settings` → `clear_banners`).
- Windows Narrator reads the pill's countdown only (the Windows `Activity` has no speech override).
## AI-agent status + notify CLI — 2026-12-10 (branch `feat-agents`), needs a hand check

Claude Code / Codex sessions on the island, permission requests answered from it, and
`22nd-notify` for scripts. Off by default (Studio › Agents).

### What was built
- **`crates/dyn-ipc`** (new): the local listener. macOS: Unix socket
  `~/Library/Application Support/22nd Dynamic/ipc/agent.sock` (folder 0700, socket 0600, peer uid
  checked with `getpeereid`). Windows: named pipe `\\.\pipe\22nd-dynamic-<user>`, protected DACL for the
  current user's SID only, `PIPE_REJECT_REMOTE_CLIENTS`, `FILE_FLAG_FIRST_PIPE_INSTANCE`. One JSON line
  each way, 64 KiB cap, 32 clients, 60 msgs/s, 5 s to send the first line. No network listener.
  `hook.rs` parses Claude / Codex hook JSON and prints the `PermissionRequest` decision; `install.rs`
  adds / removes our hooks (diff, timestamped backup `<file>.22nd-backup-YYYYMMDD-HHMMSS`, exact uninstall).
  `DYN_IPC_ENDPOINT` overrides the endpoint (tests, manual runs only).
- **`crates/dyn-notify`** (new, bin `22nd-notify`): `hook [<Event>] [--agent claude|codex|gemini|cursor|copilot]
  [--timeout s]` and `send --title … [--body …] [--icon …] [--status …] [--id …]`. A request waits for the
  island; island absent / off / Esc / timeout → prints nothing, exit 0 (the terminal prompt shows).
  `AskUserQuestion` / `ExitPlanMode` are never answered (they need `updatedInput`). "Always Allow"
  echoes Claude's suggested `addRules` with `destination: "session"` (never written to the user's files).
- **`dyn_core::activity`**: keyed slots (`push_keyed_for`, `agent_entry`): one entry per session.
  Ranks: `AgentAsk` just under the alerts (new `RANK_ASK`), `AgentWaiting` = banner, `Agent` (working)
  = download, `AgentDone` (done / error / script) = transient (the completion bubble).
- **`dyn_core::agent`**: `AgentMsg`, `Decision`, `Responder`, `AgentBoard` (pending requests; a newer
  request, the session ending, or a later event passes the old one; `sweep` passes requests whose card
  timed out or was swiped away; a closed connection withdraws the card, macOS only).
- **`dyn_style::agent`** (ask card 400 × 124, radius 30, buttons trailing: [Always Allow] [Deny] [Allow],
  no default) and **`dyn_style::brand`** (Simple Icons marks for Claude, Gemini, Cursor, Copilot + a small
  SVG path parser; brand colour, white for black marks, monochrome under Increase Contrast; Codex and
  scripts keep a glyph).
- **macOS** (`app/src/agents.rs`, island ask card with NSButtons, brand marks as vector NSImages, Studio
  › Agents with an NSAlert diff preview). The hotkey over an ask card only lends the keyboard; then Esc
  passes. Seen running with a scratch HOME (ask card, working / done / script bubbles, timeout fallback).
- **Windows** (`system.rs` agent board, `ask_view.rs`, brand marks drawn as D2D path geometry in
  `render.rs`, Studio › Agents with a MessageBox diff preview). Type-checked only.
- Config `agents { enabled: false, approvals: true, timeout_s: 60 (15–300) }`; i18n en / vi / zh.
- Packaging: `bundle.sh` copies `22nd-notify` into `Contents/MacOS`; `build-windows.ps1` ships
  `22nd-notify.exe` beside the exe. Install Hooks writes the absolute path of that copy.

### Security review fixes (2026-12-10)
- **Trusted listener only.** Windows: the pipe is named by the user's SID; the bridge opens it at
  identification level (SQOS) and requires `GetNamedPipeServerProcessId`'s token user == our SID, else
  "no island". macOS: the bridge requires the socket to be a socket owned by us in a folder owned by us
  with no group/other bits (`client::trusted_socket`).
- **Answers are bound to the request shown.** `ask_id` runs end to end (`agent-allow:<key>:<ask_id>`);
  `AgentBoard::answer` needs key + ask_id; same-session requests queue (the card never swaps under the
  cursor); buttons arm `ARM_SECS` = 0.7 s after a request reaches the card, and a press that began
  earlier (or on another request) is ignored — both apps.
- **The whole command is shown**: every line, `⏎` at breaks, wrapped at 52 columns in a monospaced
  face, up to 10 rows (the card grows). Longer: head, `…`, the last row, and **no Allow / Always
  Allow** (Deny / Esc only → terminal). Bidi / zero-width / BOM characters are stripped.
- **Always Allow** (owner decision): saved like the terminal (`updatedPermissions`, destination
  `localSettings` = the project's `.claude/settings.local.json`); offered only for exactly one scoped
  rule of ≤ 44 characters, shown on the card ("Always Allow saves Bash(npm test)"), in the tooltip and
  to VoiceOver / Narrator.
- **Installer:** symlinks followed to the real file, permissions kept (file and backup), CRLF kept,
  backups `create_new` with `-2…` on collision, `$CODEX_HOME`, dotted / inline `features` in Codex's
  TOML refused, App Translocation refused. Codex `PermissionRequest` kept: verified (Context7,
  `codex-rs/core/src/tools/approvals.rs`) that no decision falls back to Codex's own review.
- **Gemini CLI, Cursor, Copilot CLI** (owner decision): status hooks only (no blocking events):
  `~/.gemini/settings.json` (ms timeouts), `~/.cursor/hooks.json` (`version: 1`, flat entries), our own
  `~/.copilot/hooks/22nd-dynamic.json` (removed on uninstall).
- **Bridge wait = island wait:** the listener's first line to an asking client is `{"wait": N}`
  (`agents.timeout_s`); the bridge waits N + 5 s within its cap.
- **Windows preview:** the full diff opens in a text file; the box only asks to apply (nothing applied
  without the file opening). Listener backs off 100 ms on accept errors.
- **Brand marks:** Codex mark from lobe-icons (MIT); "Show brand logos" toggle (on) in Studio › Agents.
- `22nd-notify send` exits 1 when the island is not running (documented).

### Re-review fixes (2026-12-10)
- Rows wrap by **display width** (`unicode-width` =0.2.3: wide CJK / full-width / emoji = 2 cells);
  the apps measure the drawn rows (macOS: char-wrapped label height vs. `rows` lines; Windows: each
  row's width) and hide Allow / Always when anything would not show.
- `AgentBoard::sweep` visits each session once (sorted + dedup); the board itself refuses Allow /
  Always for a request not shown in full (`with_fit`) and Always without a rule.
- MCP / unknown tools show every argument (compact JSON). Always Allow is never offered (nor echoed by
  the bridge) for commands with `; && || | & $( \` > <` or a newline.
- Whole Unicode Cf category stripped (tags, interlinear annotations, …), plus CGJ and Hangul fillers;
  U+2028 / U+2029 / NEL become visible line breaks.
- macOS VoiceOver / Full Keyboard Access: a button press without a mouse event counts when the card has
  been up `ARM_SECS`. Windows: the card's buttons are mouse-only (Narrator reads the card; Esc after the
  hotkey passes); a card back from under a HUD re-arms (as macOS).
- Cursor / Copilot uninstall removes the file when only our `version` would be left; otherwise only our
  entries go.
- Hook formats re-checked with Context7: Gemini CLI (`/google-gemini/gemini-cli` docs/hooks: settings.json
  `hooks`, ms timeouts), Cursor (`/websites/cursor` hooks: `~/.cursor/hooks.json`, `version: 1`), Copilot
  CLI (`/github/copilot-cli` changelog: personal hooks in `~/.copilot/hooks`, events incl. `agentStop`,
  `sessionEnd`, `postToolUse`, `userPromptSubmitted`; the per-entry `bash` / `powershell` / `timeoutSec`
  fields follow GitHub's hooks docs and were not in Context7: hand check).

### Developer integration (after the rebase onto main)
- `22nd-notify command-done --exit N --duration-ms N [--term] [--bundle] [--rex-block] -- <cmd>` (what
  `assets/shell/22nd-notify.*` call) now reaches the island: `Hello.command` → `server::Incoming::Command`
  → `Event::Dev(DevEvent::CommandDone)`. The listener runs while Agents **or** Developer › long commands
  is on; agent messages are still ignored (passed) while Agents is off.
- **No PATH install** (owner decision): the snippets call `$DYN_NOTIFY_BIN` (default `22nd-notify` on
  PATH; a shell variable cannot start with a digit, hence not `22ND_NOTIFY`). Studio › Developer's copy
  (both apps) prepends a line setting it to the bridge inside the app by absolute path, shell-quoted
  (`dyn_core::dev::snippet_with_bridge`; macOS `Contents/MacOS/22nd-notify`, Windows beside the exe). Run
  from App Translocation, nothing is copied and the button reads "Move to Applications first".
  `assets/shell/test-snippets.sh` checks bash / zsh calling the bridge by an absolute path with a space
  and a quote.
- **Keyboard answers nothing**: macOS ask buttons refuse first responder, and a press delivered with a
  key event is ignored (VoiceOver's AXPress still works once armed). Windows' buttons are composition
  visuals and never take focus.
- Command reports: `term`, `bundle`, `rex_block` cleaned (control / Cf) and capped at 128 like `name`.

### Ask card polish (2026-12-10)
- Hierarchy (`dyn_style::agent`, both apps): title "Claude · Bash — <project>" semibold (project = cwd
  basename, ≤ 24 cells, middle `…`); the command in mono on an inset code block (white 0.07, radius 8),
  every row still shown; the Always rule is a footnote (11 pt, tertiary, `info.circle`), wrapping to a
  second line rather than cutting the rule (`footnote_lines`).
- Buttons (`ButtonStyle`): Allow = system accent fill (macOS `controlAccentColor`, Windows
  `UISettings` Accent), darkened until white text reads ≥ 4.5:1 (`on_accent`), white semibold; Deny =
  quiet capsule; Always Allow = plain secondary text at the leading edge, apart from [Deny] [Allow]
  (primary trailing). All 32 pt tall (≥ 28 hit target), 8 pt grid (4 pt inside the code block).
- Safety unchanged: arm delay, keyboard never answers, ask_id binding, full-command rule, no
  Allow / Always when anything does not show.

### Hand-check — macOS (owner)
0. Click a button within 0.7 s of a card appearing: nothing happens; after that it answers.
0b. Ask card: Allow follows System Settings › Appearance › Accent (yellow / graphite still readable).
1. Studio › Agents: turn on; Install Hooks… shows a diff of `~/.claude/settings.json` (and `~/.codex` files
   if Codex is installed); Cancel changes nothing; Apply writes a backup next to each file.
2. In Claude Code, run a command that needs permission: the ask card shows (Claude mark in orange);
   Allow / Deny / Always Allow answer it; doing nothing for the timeout → the terminal prompt shows.
3. Hotkey over the card, then Esc → the terminal asks. Return does nothing. Swiping the card away → terminal.
4. Working sessions sit in the bubble beside media; Stop → green check bubble; two sessions coexist.
5. `22nd-notify send --title Build --body passed --status done` from a shell → bubble / card.
6. Uninstall Hooks… removes only our entries (diff shows just them); Codex: `/hooks` trust prompt once.
7. Increase Contrast: marks turn monochrome.

### Hand-check — Windows (owner)
Same list; Esc works after the hotkey lends the keyboard; the diff preview is a MessageBox (cut at 60
lines); check the pipe refuses another user (`\\.\pipe\22nd-dynamic-<user>`).

### Risks / open points
- Codex `PermissionRequest` output assumed Claude-compatible (`hookSpecificOutput.decision.behavior`);
  not verified against a running Codex. Gemini / Cursor / Copilot: accepted via `--agent`, not installed
  by the Studio (their hook events differ; only Claude-style event names are understood).
- Windows: no withdrawal on hang-up (a synchronous pipe read would block the answer's write); a later
  event of the session or the timeout clears the card. Pipe-name squatting by another local user would
  make our listener fail to start (reported in Studio), not leak.
- Whether Claude Code shows its terminal prompt while the hook waits (or only after) was not tested
  live (no real Claude Code was run against the bridge, by instruction).

## Polish wave 2026-12-11 — cards

Windows cards, Dev tab and Rex / agent behaviour (UI/UX audit #8, #11, #12, #14; Rex/Apple-next R1–R6, R12).
Shared logic is in `dyn-core` / `dyn-rex` / `dyn-style` / `dyn-ipc`; the Windows side is wired and was
checked live on a tagged instance; the Mac side is type-checked only.

Shared (both apps):
- `dyn_core::rex`: only the main program's record raises a card (a sub-agent's — a record whose parent
  exists — only when blocked); OSC 9;4 `progress_report` stands in for the root record until a real
  OSC 7501 record arrives; `desktop_notification` and `bell` become `RexOut::Notice` (one per block per
  3 s; a bell or notification is dropped by the app while its pane is in front); `RunningBlock` carries state, latest message, progress
  and `stale`; `StatusChange` carries `seen_key` and the block's `window_id` (`parse_view_windows`).
  `SeenSet` + `dyn_rex::seen` (`rex-seen.txt` in the data folder): a Done / Error the user saw (clicked,
  viewed the pane with Rex in front, Later) is never raised again, across relaunches and reconnects.
- `dyn_core::dev`: exit 130 / `STATUS_CONTROL_C_EXIT` is a cancel, never a card.
- `dyn_core::agent`: `AgentMsg::rex_block` (`$REX_BLOCK`, checked), `AgentBlocks`: one card per pane —
  the agent's; Rex's status card for that pane is suppressed. The bridge (`22nd-notify hook`) reads
  `$REX_BLOCK` (or `--rex-block`); no reinstall needed.
- `dyn_rex`: `DoAction::{Later, Mute}` (`rex do client.tab.unread` / `client.tab.mute`, `--autostart=false`),
  `Hub::probe_remote_control` (once, when the first Rex card shows: marks that card's own pane unread,
  which Rex already did), `remote_control()`; a remote host that stops answering keeps its rows as stale
  ("Waiting") until it answers or is turned off.
- `dyn_style::dev_page`: sections by priority (Needs you, Failed, Done, Working; ports under Working),
  one tile + status badge, UI-font titles, message capsule, stale rows, `nav` (keyboard selection),
  `layout::{viewport, fades, reveal}` (rows stop above the bottom corner, fade at the scroll edge).
- `dyn_ipc::install`: test that Rex's `rex skill setup` hooks survive install / reinstall / uninstall.

Windows: action cards (port Open, Join, Update, Copy code) put the action as a trailing capsule on an
84 pt card, × on hover only (over the icon's corner); alert cards have a trailing slot (level, time) and
Later / Mute on Rex cards once Rex accepts client actions (else Studio › System › Developer shows a
"Rex Remote Control" hint row); `alert.rs` now holds the alert card; one earbuds mark (no Segoe "pq");
command cards use the UI font and one tile with a status badge; Dev tab keyboard: ↑ / ↓, Ctrl+P / N /
K / J, Return (keyboard mode). Debug demos: `demo-command:rex|rex-off|bell|notify`.

Mac hand check / follow-ups (not done, type-check only):
- [ ] Dev tab: draw the new `Row` fields (`badge`, `capsule`, `stale`) and the squircle tile; sentence-case
      captions (`SECTION_KEYS` are now status keys); `layout::viewport` clip + bottom fade; keyboard
      selection via `dev_page::nav` (↑↓, ⌃N/⌃P, ⌃J/⌃K, Return).
- [ ] `DevEvent::RexNotice` → a card (only remembered now); Later / Mute buttons on Rex cards
      (`dyn_rex::remote_control()`, `DoAction`) and the Studio hint; retract Rex cards when the pane is
      viewed and mark `seen` (`dyn_rex::seen::init` in the data folder, then `seen::mark`); skip Rex cards
      for panes an agent covers (`AgentBlocks`); agent card click → `rex focus <block>`.
- [ ] Action banners / meeting / update cards: trailing capsule at 84 pt, × on hover.
- [ ] Check on a real Rex: `rex do client.tab.unread` with Remote Control on and off (the probe), and
      that `session.view` windows hold the block ids (`parse_view_windows` scans the layout for them).

Windows hand check:
- [ ] Rex with Remote Control on: a Done card shows Later / Mute; Later clears the card, Rex keeps the
      unread dot; Mute silences that tab in Rex and on the island; with it off, Studio shows the hint.
- [ ] Claude Code in a Rex pane with our hooks: one card (the agent's), its click opens the pane.
- [ ] A program sending OSC 9;4 (winget) shows a progress bar on its Dev row; an OSC 9 notification and a
      bell in a background pane show a card.

## Polish wave 2026-12-11 — focus

Lane G. Design: `docs/research/2026-12-11-two-activities-focus.md` Q2. Windows built, tested and read live
(Focus state only); macOS type-checked with the Rust stub, **the Swift filter has never been compiled**.

### What landed
- `dyn_core::focus` (pure, tested): `QuietLayer` (island cards All / Important only / None, track peeks,
  lyrics, sounds), `filter(Card, layer) -> Show | Suppress`, `gate(Event, layer)` (held events dropped; a
  finished download leaves like a cancelled one so no "Downloaded" card; an agent ask held under *None* is
  answered Pass so the agent asks in its terminal), `allows_kind(Kind, layer)` for arbiter pushes. Important =
  agent permission asks, timer done, meeting starting now, battery at ≤ 10 %. Never held: HUDs, the user's own
  feedback (charger, Bluetooth, USB), ongoing activities (download ring, meeting countdown, running commands).
  Held cards are dropped, not queued. The layer is process-wide and never written to `settings.toml`.
- `[focus]` settings: `follow_system` (on), `cards` (important), `peeks` (off), `lyrics` (on), `sounds` (off).
  Studio › System › Focus on both apps, with a live status line.
- Windows: `dyn_win_system::FocusWatch` (`FocusSessionManager.IsFocusActive` + `IsFocusActiveChanged`, one
  subscription, feature `UI_Shell`). Focus on + "Quiet the island during Focus" → the preset is in force.
- Windows Do Not Disturb break-through: `dyn-win-notify` now reads `SHQueryUserNotificationState` per new
  banner: `QUNS_QUIET_TIME` = the island holds the toast too (stays in Action Center); busy / D3D full screen /
  presentation / app keep today's "island shows it". With `DYN_DEBUG=1` the raw value is logged on change
  (`[notify] SHQueryUserNotificationState = n`).
- macOS: `crates/dyn-focus` — `swift/FocusFilter.swift` (`IslandFocusFilter: SetFocusFilterIntent`, four
  optional parameters; a Focus that ends calls `perform()` with all unset = inactive), compiled by `build.rs`
  with `xcrun swiftc` into `libdynfocus.a` on a Mac host only (falls back to the stub with a cargo warning if
  swiftc fails; `DYN_FOCUS_SKIP_SWIFT_BUILD` forces the stub, `check-macos.sh` sets it). Unset filter values
  come from the Studio preset. `packaging/bundle.sh` runs `appintentsmetadataprocessor` (skips with a warning
  without full Xcode or with a stub build; fails loudly if the tool ran but `Metadata.appintents` is missing;
  `DYN_FOCUS_SKIP_METADATA=1` skips it).

### Mac spike checklist (about a day, before trusting the filter)
1. In a throwaway Xcode macOS app target (module name `DynFocus`), add `crates/dyn-focus/swift/FocusFilter.swift`.
   Build with `xcodebuild -verbose`. Save the full `ExtractAppIntentsMetadata` command and the
   `*_const_extract_protocols.json`. Replace `swift/protocols.json` with that file and the processor call in
   `packaging/bundle.sh` with the captured flags; set `XCODE_PINNED` to `xcodebuild -version`'s build number.
2. `cargo build` on the Mac: no `dyn-focus: swiftc failed` warning; `nm target/debug/22nd-dynamic | grep
   dyn_focus_register` finds the symbol; the `DynFocus.swiftconstvalues` file exists under `target/*/build/dyn-focus-*/out`.
3. `packaging/bundle.sh`, install to /Applications, launch. `Contents/Resources/Metadata.appintents` exists.
   Release build: check the `__swift5_*` sections survive `strip = true` and `-dead_strip`
   (`otool -l … | grep __swift5_types`); the processor reads the types from the binary.
4. System Settings › Focus › Work › Focus filters › Add filter: "22nd Dynamic" is listed (ad-hoc signed may
   not register: retry with Developer ID). Set Island cards = Important only.
5. Turn Work on and off from Control Center with the app running (objc2 `NSApp.run()`, not
   `NSApplicationMain`): the log shows `quiet layer QuietLayer { cards: Important, … }` and back to `All`.
   Quit the app, turn Work on, launch: the launch read of `.current` applies it.
6. If 4 or 5 fail at runtime (not the metadata): fall back to an App Intents extension
   (`PlugIns/FocusFilter.appex`, sandboxed) + an App Group `UserDefaults` for the values + a Darwin
   notification (`notify_post`) that the app observes with `notify_register_dispatch`; keep `dyn_focus::start`'s API.

### Hand check (macOS, after the spike)
1. Work Focus with cards = Important only: a Bluetooth connect, an output change, a download done, an agent
   "done" — no cards (Bluetooth connect still shows: feedback). An agent permission ask, the timer done, a
   battery at 10 % — shown. The timer done plays no sound (Sounds off).
2. Track change during Focus: no "Up Next" peek. Lyrics row stays (Lyrics on); set Lyrics off in the filter:
   it goes, and comes back when Focus ends. Studio › System › Focus "Now" line follows.
3. "Quiet the island during Focus" off: nothing held while Work is on.

### Hand check (Windows)
1. Studio › System › Focus "Now" line: "Focus is off". Start a Focus session (Clock app or Notification
   Center › Focus) yourself: the line says on, the log prints `quiet layer …`; a Teams / Slack toast does not
   show on the island; the timer page's "done" does. Stop Focus: everything shows again.
2. **Do Not Disturb (no Focus session):** turn DND on in Notification Center, run with `DYN_DEBUG=1`, send a
   toast (e.g. a test toast from an app) and read `[notify] SHQueryUserNotificationState = n`. If `n` is 6
   (quiet time) the island holds it now; if it is 2 / 7 the island still breaks through DND (note the value;
   a best-effort DND read via WNF would be the next step). Never toggle DND from code.
3. A full-screen game / presentation: toasts still show on the island as before.

### Risks / open points
- Windows has no documented DND read; only Focus sessions and `QUNS_QUIET_TIME` quiet the island.
- The meeting "starting now" card (a banner) is not held under Island cards = None; Rex status / port cards
  are held under Important only, the Rex running pill is not.
- A held card is dropped, not queued; a working agent pill that was up when Focus began is replaced by
  nothing (its next card is held), so it goes with the session's next update.

## Polish wave 2026-12-11 — onboard

What's New after an update and a first-run setup that explains each permission before asking.
Rules in `crates/dyn-onboard` (tested): the setup on the first run (no `config.json`) and on later
launches until finished or skipped; What's New once on the first launch of a newer version
(`welcome.last_seen_version`), never on the first run, never with the setup, never after a downgrade;
a pre-feature config counts as an existing user (no setup, What's New shown). Notes: the updater keeps
`whats-new.json` next to `config.json` when a check finds a newer release and at download time
(`dyn_update::release::notes` turns the release body into short items); no network at launch.
On the first run the settings whose switch makes the system ask start off (macOS: Replace system HUD;
Windows: notification banners) until the setup's button. Windows was checked live (fresh APPDATA and a
faked older version); macOS is type-checked only.

macOS hand checks:
- Fresh user (`mv ~/Library/Application\ Support/22nd\ Dynamic ~/x`, relaunch): the setup window opens
  after ~1 s; no Accessibility prompt before step 2. Step 2 › Accessibility › Allow…: macOS asks (or, if
  refused before, System Settings › Accessibility opens); the row reads "On" and the button greys out once
  trusted; the HUD replacement then works. Calendar › Turn On: EventKit asks. Automation › Open Settings
  opens Privacy › Automation.
- Step 3: Layout / Style / Animation pop-ups change the island live. Back, Continue, Skip on every step;
  Done or Skip closes the window and it does not come back on the next launch; closing with the red
  button brings it back next launch.
- Window look: labels fit (vi / zh too), footer buttons don't overlap, Return presses Continue.
- What's New: set `"welcome": {"last_seen_version": "0.3.1"}` in `config.json`, put a
  `whats-new.json` for the running version next to it, relaunch: the card "Updated to x · What's new"
  shows (See What's New / Later); See What's New opens the window with the items; Release Notes opens
  GitHub; the checkbox writes `welcome.whats_new`. Without the cache: the "notes are on GitHub" line.
- Studio › About › Getting started: What's New and Open (the tour from step 1).

Windows (done live, `DYN_INSTANCE=onboard`, temp APPDATA; screenshots in the lead's scratchpad
`polish2/onboard/`): setup steps 1–4, notification Allow → "Allowed.", Done closes Studio and sets
`welcome.onboarded`; faked 0.3.1 → card, `whats-new-open` → Studio › What's New with the cached items;
About › Getting started; tour reopened and skipped. Not checked by hand: clicking the card with the
pointer (routed like the update card), the Floating layout's look.

## Polish wave 2026-12-11 — mac

Type-checked only (`scripts/check-macos.sh`, host tests of `app/src/polish.rs`); nothing here ran on a Mac.
Run the app from a terminal with `DYN_DEBUG=1` for the first check so the HUD log lines show.

### Hand checks (macOS 27.2+ first)

1. **27.2 HUD: one HUD only.** Studio › System › Replace system HUD on, Accessibility granted. Start from a
   terminal. The log shows `HUD tap up: macOS 27.2+ menu-bar OSD true, swallow requested true, can swallow true,
   self-check on`. Press volume up once, wait a second, then brightness up once, keyboard light up once.
   - Only the island HUD shows; **no** segmented bar under the menu-bar Sound / Display icon.
   - The log says `HUD check (Volume): the system HUD stays hidden (key swallowed)` (same for Brightness,
     KeyboardBacklight). Each press moved the level by exactly one segment.
   - If instead it says `macOS acted on the swallowed key too … leaving this key to the system HUD`: from then on
     only the system HUD shows for that key and the level steps once. Report the line (set / read values): the
     tap position (`kCGSessionEventTap`, head insert) no longer reaches the 27.2 key path and needs a rethink.
   - Replace system HUD **off**: the system HUD shows, and ours mirrors it (two HUDs, as before; by design).
   - Switch the output (AirPods / speakers) right after the first volume press: no verdict is logged, neither
     device's volume is changed by the check, and the next lone press is checked instead.
2. **Segmented HUD.** Studio › System › HUD style: Automatic (default) on 27.2+ draws 16 segments with 2 pt gaps,
   empty ones white 18 %; each press fills one segment at once (no glide). ⌥⇧ + volume fills a quarter segment.
   Bar: the old gliding bar. Segments on an older macOS also works. Battery levels keep the bar. Notch and floating.
3. **Display hot-plug re-probe.** Plug / unplug an external display (or close / open the lid): brightness keys
   keep working on the built-in display; with `DYN_DEBUG` the log says `displays changed: brightness …`. With
   nothing happening, the HUD worker no longer wakes every 5 s (Activity Monitor › the app's idle wake-ups).
4. **System glass (macOS 27).** Studio › Glass: "Follow system transparency" (on by default, shown on 27+ only)
   greys out Glass Opacity. Move System Settings › Appearance › Liquid Glass between clear and opaque: the island
   follows; no extra dark layer on top. Toggle it off: our opacity slider applies again. Reduce Transparency still
   gives the solid fill; Increase Contrast keeps its darker floor.
5. **SF Symbols 7 (macOS 26+).** An arriving SF Symbol glyph (an activity whose icon is not a Phosphor mark, e.g.
   a notice card) draws on stroke by stroke instead of bouncing; status effects (Done wiggle, Working pulse) are
   unchanged. After ~1 s the glyph is plainly visible (never left drawn off). Phosphor glyphs (volume, battery)
   bounce as before.
6. **Compact text swap.** Fade or Karaoke transition: on a track change, and between title and lyric, the old text
   fades out before the new one fades in — never two legible lines on top of each other.
7. **Collapse.** Expand on media with lyrics, then let it collapse: the compact lyric appears as the shape nears
   the pill height, not at its final spot while the shape is still tall over the flying artwork.
8. **Karaoke.** Lyrics › Transition Karaoke, a line with no word timing (or a long line): expanded current line
   is full white, not stuck at 45 %. A timed line still waits dim, then fills.
9. **Text-only HUD (floating pill).** Caps Lock HUD and other text-only activities: the label starts right after
   the glyph (left-aligned), no wide gap. Under the notch the label still ends the right wing.
10. **Timer.** At rest (Ready) the ring is the grey track only; it fills orange when started and drains.
11. **Shelf overflow.** Put 6+ files on the shelf: the row fades at the right edge (and the left once scrolled);
    no hard cut. All fit: no fade.
12. **Expanded header and media (lane A follow-ups).** Pin, output and gear sit in one recessed track like the tabs
    (2 slots without the output button, 3 with it); nothing overlaps after the shared 8 pt gear shift. The
    equalizer trails the expanded title (the title stops before it; long titles still scroll). Active shuffle /
    repeat show a small white dot under the glyph. Secondary / Tertiary labels (now 0.72 / 0.50) still recede
    behind the title.
13. **Glass density (macOS 26, Follow system off or before 27).** Crystal / Frosted over a white window: the
    compact pill and the expanded card are dark enough to read (capsule ≥ 0.66, card ≥ 0.75 total darkening);
    Liquid looks as before; the Glass Opacity slider still moves it.
14. **Perf.** Idle (collapsed, paused): Activity Monitor shows ~0 % CPU and no 1 s wake-ups; expanded + playing,
    the times still tick each second. Hidden island (fullscreen app, "Hide island") with CPU & RAM on: sampling
    stops. Drag a window around for a while: no pasteboard work after the first moves (Instruments optional);
    a Finder file drag still opens the shelf near the island, also one started after a long press-and-move. Display sleep pauses the hot-process sampler.
    Automatic update checks off: no 30 min tick.

### Audit items checked on macOS and left as they are

- Stale HUD label on a kind change: the Mac hides the text label for level HUDs and re-sets it per render — not present.
- Shuffle / repeat: Primary while on, Tertiary while off (`look::toggle_tint`) — the state reads.
- Output picker: the accent well follows `dyn_core`'s default-output id — not the Windows mapping bug.
- Dev tab: the Mac already fades the scroll edges; the bottom inset is shared `dyn_style::dev_page` (Windows lane).
- Running timer while media plays: the shared arbiter gives it the bubble / attached slot.
- Artwork: decoded once per track into one `NSImage` shared by compact, bubble and expanded views.
- Not done: skipping `refresh_island` while hidden (the arbiter's deadlines run in it); Draw Off on dismiss (a glyph
  could stay drawn off; the content root fades anyway); Variable Draw on the progress rings (they are CAShapeLayer
  `strokeEnd`, already render-server; the HUD glyphs are Phosphor marks, so Variable Draw applies to SF Symbol
  variable glyphs only); a "+N" shelf pill (the fade is the overflow cue).

## Polish wave 2026-12-11 — pages

Windows, checked live on a tagged instance (screenshots in the session scratchpad, `polish2/pages/`):

- **Shelf:** no "Shelf" title (the tab says it): tray glyph + "8 items", Clear on hover. The empty shelf
  has no header at all; the dashed zone fills the page (radius 24, concentric with the island). Tiles the
  row's edge cuts fade to 30 %, and a "+N" pill counts the tiles past the trailing edge (click: scroll on).
- **Timer:** semibold tabular digits; the ring at rest is grey (orange only once a run started); while a run
  counts down the chips fade out and the status / digits / reset column springs down to centre on the ring
  (back on pause). With media playing, a collapsed running timer shows in the split bubble (it always did
  in a real session; the audit's `59b` came from the `--demo` path, which skips the arbiter).
- **Output picker:** device names drop the endpoint wrapper ("Speakers (Wuzhi Audio)" → "Wuzhi Audio",
  "MSI MP251L E2 (NVIDIA High Definition Audio)" → "MSI MP251L E2", `(R)` / `(TM)` dropped; display only,
  `dyn_win_system::classify::output_display_name`). The current output's well takes the app accent when the
  system accent is a grey (the owner's machine: `#4C4A48`). Mixer rows: the app icon in the same round well,
  names from FileDescription, else ProductName when the description is just the exe name.
- **Studio:** push buttons, drop-down boxes and sliders are painted as Windows 11 controls (rounded r 4,
  chevron, accent slider with the thumb dot), staying native for keyboard / accessibility
  (`win/controls.rs`); a grey system accent gives way to the app accent on switches and sliders. About gains
  "This app uses: CPU x% · RAM y MB", sampled once a second only while About shows in a visible, restored
  window.
- System page: measured even (22 pt sides, 22 pt under the last bar), so no change.

macOS hand check (shared `dyn-style`, type-checked only):

- Output picker: "Sound Settings…" now starts on the device names' column (not the well column), and the
  Outputs view is 6 pt taller under the footer. Check it clears the bottom-left corner and the rows still fit.

For the Mac lane (not edited here): `app/src/widgets/shelf.rs` still has the "Shelf" title over the count
(check Clear on an empty shelf and the cut trailing tile too); `app/src/widgets/timer.rs` still draws the
digits `NSFontWeightLight` (check the idle ring colour and the chips during a run).

## Polish wave 2026-12-11 — pairwin

Windows only (`app-win`), checked live on Windows. "Two activities in one island"
(`docs/research/2026-12-11-two-activities-focus.md` Q1) on the floating pill, and the island refresh cost
(`docs/research/2026-12-11-perf-audit.md` #10).

- **Side by side** (`island.multi_activity = pair`, the default): `SystemState` feeds `dyn_core::pair::PairState`
  after every arbiter change. The leading side is what one activity shows today; the trailing side is
  `Display::pair` (`island::PairSlot`). The compact pill stays 250 wide (`dyn_style::pair::pill_size`) and its title
  or lyric ends at 134 / 172 pt. A 1 px divider (15 % white, 25 % under High Contrast) sits before a 34 / 72 pt
  segment holding art, a symbol or a ring, then a value or the equalizer. The timer's ring empties on the
  compositor (one linear `TrimEnd` keyframe). Its digits are the only text that changes once a second. Agent
  minutes follow the existing minute clock. Folded agent sessions read `×n`.
- A leading activity pill (download, agents, meeting) keeps its width and lays its parts out beside the segment.
  A Rex command card grows by the segment's width instead.
- Whole-island kinds (HUD, cards, banners, asks) take the island alone. The pair comes back on the same sides.
- Motion: in about the trailing edge with the divider (`timing::CONTENT`) while the leading equalizer leaves. Out is
  the reverse. A member replaced in place cross-fades (two faces). Values roll. The arrival bounces. Reduce Motion
  gives 0.2 s cross-fades.
- Click and hover act on the side under the pointer (`dyn_style::pair::hit_floating`). Media opens the Media page,
  the timer the Timer page, agents and Rex the Dev page; a Rex pill or agent focuses its block. Press feedback
  scales the segment, not the island. `input.rs` now hands the pointer over before a hover can open the island.
- **Bubble** keeps today's split bubble path untouched (checked live, both ways).
- Debug actions: `timer-demo:<min>:<skip s>` and `demo-agents:<n>`.
- **Perf:** `Island::update_display` edits the display in place. `refresh` no longer clones it twice, and the strings
  re-use their buffers. Only the current mode's size is measured, not all four. The timer second
  (`Island::set_timer`) and the media page's position tick (`Island::set_position`) redraw their labels only.
  While the island is hidden, nothing is drawn: the content is kept and diffed on show.
  Measured on the UI thread over 90 s (debug build, own instance, timer running; before = `50f97c3`):
  - Compact timer pill: 188 / 297 ms after, against 203 / 406 ms before.
  - Expanded media page with fake media: 250 ms after, against 266 ms before.
  Whole-process totals (15.6 ms ticks, background threads) stayed inside the run-to-run noise.

Not done / to check by hand:
- Studio has no "Second activity" row yet (`dyn-win-studio`, not this lane). The setting works from `config.json`.
- UIA: one name ("leading, trailing", like the bubble's), not two elements with their own press actions.
- Real pointer hover / click on each side was not driven live (posted input is cancelled at once by the real
  pointer being elsewhere). It is unit-tested (`PairSlot::page`, `hit_floating`): hover the trailing ring (Timer
  page), the art (Media page), the leading title (Media page).
- The divider's 25 % variant follows High Contrast. Windows has no separate Reduce Transparency switch here.

## Polish wave 2026-12-11 — perf

Idle cost on Windows (numbers: `docs/research/2026-12-11-perf-audit.md`, "After lane P"). Shared changes:
`dyn_core::download::Tracker` stops sampling a partial file that has not grown for 30 s
(`STALL_MS`, `Tracker::poke` wakes it), and `dyn-rex` reads a running block's output with one
`rex do -e` process (format + blob_read + pwd), falling back to the separate `rex api call`s for good
if that fails where they work. Windows only: toast reads on Action Center database writes with a
1 s -> 60 s fallback back-off, tab scans on browser title changes (60 s fallback), nothing while the
island is hidden or the display is off, Rex server found by its named pipe (no `rex version` /
`rex events` spawns while it is down), live visualizer glides built once, fullscreen location hook
dropped once `ABN_FULLSCREENAPP` is seen.

macOS hand check (type-checked only):
- [ ] Safari or Chrome: start a big download, pause it. After ~30 s the app's idle wake-ups
  (Activity Monitor > Energy) drop back to ~0; resume it: the download activity's progress moves
  again within a second or two; let it finish: the Done card shows.
- [ ] Rex running peek (a command running > 10 s in Rex): the running card's output tail and the
  "open folder" directory still show and update. `ps` while it shows: one `rex do` per read, not
  three `rex api call`s (on an older Rex the separate calls are used: still works).

Windows hand check:
- [ ] Notifications on, unpackaged: a toast (e.g. a chat message) shows on the island within ~1 s;
  with nothing arriving, the `dyn-win-notify` thread is quiet (Process Explorer: no 1 Hz wake-ups).
- [ ] A background browser window whose title becomes `(1) Messenger`: the banner shows within ~1 s.
  A background *tab* of a foreground window changing its count: within 60 s (fallback scan).
- [ ] Fullscreen auto-hide: F11 in a browser, then a YouTube fullscreen video, then a game: the
  island hides and comes back, also after the first time (the location hook goes once the shell's
  signal has been seen). Island on a second monitor: same.
- [ ] Rex installed, server not running: no `rex.exe` children appear (Process Explorer); start
  Rex: the island connects within a few seconds (at once if a Rex window comes to the front).

## Polish wave 2026-12-11 — pairmac

macOS only, type-checked (`scripts/check-macos.sh`) and host-tested (`app/src/pair_view.rs`,
`app/src/gestures.rs`); nothing here ran on a Mac. Design: `docs/research/2026-12-11-two-activities-focus.md` Q1.

What landed:
- **Two activities in one island** (Studio › Island › Second activity: Side by side, default / Bubble).
  The controller feeds `dyn_core::pair::PairState` after every arbiter change; `crate::pair_view` turns the
  view into two sides (`PairSide`: glyph, value, equalizer, ×n badge, click, page, VoiceOver label);
  `app/src/pair_slots.rs` draws them inside the compact root. Floating pill: 250 pt wide (a lyric pill
  with width Auto springs to it), media leading keeps its art and title / lyric (the title stops 8 pt
  before the segment, its equalizer steps out), a 1 px hairline, the trailing segment 34 pt (glyph) or
  72 pt (glyph + value). Notch: `notch + 2×70` wings while either side shows a value (else 2×46),
  mirrored `glyph value | notch | value glyph`; media keeps its lyric row under the notch whichever
  side it holds; no peek row while paired. Takeovers (HUD, notices, banners, asks, cards) use the
  usual card path with no bubble; the pair comes back on the same sides. Bubble setting: the old split
  path, unchanged. The download pill is now pushed as `Kind::Download` (as Windows) so it pairs.
- **Dev tab**: one squircle tile per row (radius 0.3 × side) with the status badge on its corner, the
  message capsule after the detail line, stale rows at 60 %, sentence-case captions (12 pt semibold),
  rows clipped to `layout::viewport` with the bottom fade, and keyboard selection (↑ / ↓, ⌃P / ⌃N,
  ⌃K / ⌃J, Return opens) while the hotkey gave the island the keyboard.
- **Rex cards**: Later / Mute stacked in the alert card's trailing slot once Rex answered the one probe
  (`Hub::probe_remote_control`, on the first Rex card); "seen" store (`rex-seen.txt`) marked on focus,
  Later, a status that happened in front of the user, and when Rex comes to the front with that pane
  on screen (its card closes); a tab muted from a card stays quiet this run; a pane an agent's hook
  named (`$REX_BLOCK`) gets no Rex card, and the agent's card / pill click opens that pane; a terminal
  notification or bell is a short card. Studio › System › Developer shows the "Rex Remote Control" hint
  row once Rex refused (re-open Studio to see it).
- **Command card**: the program name in the UI font, one neutral squircle tile (logo or the terminal
  glyph) with the status badge on its corner.
- **Pages**: Shelf header is the tray glyph + "N items" (no "Shelf" title); Timer digits semibold tabular.

Hand checks (macOS):
1. **Floating pair.** No notch display (or an external one). Play music, start a 25 min timer: the pill
   stays 250 pt, a hairline appears and the timer slides in on the right as ring + `24:59` (scale about
   the trailing edge, the hairline with it); the art and title don't move, the title now ends before the
   hairline, the equalizer fades out. The digits tick once a second without the pill resizing. Pause the
   music: the sides never swap. `--demo-pair` cycles timer → download 42 % → charging 85 % (bounce +
   VoiceOver once) → alone, every 3 s (`DYN_DEMO_TICK`).
2. **Notch pair.** Same on the built-in display: the island grows to notch + 140 with art + equalizer
   left and `24:59` + ring right, values hugging the notch; with lyrics on, the lyric row stays under it.
   Check `12:04` fits its 30 pt box at 12 pt semibold (no clipping into the glyph gap).
3. **Lead not media.** Timer first, then music: the timer leads (floating: ring + `24:59` as the line,
   media on the right as art + equalizer). The swap from the compact timer tile to the ring is instant
   (no slide; note if it pops). A download alone, then music: the 290 pt download pill becomes the 250 pt
   pair (a mode change: content cross-fades).
4. **Takeover.** With a pair up, press volume: the HUD alone (no bubble, no neck); after it, the pair
   returns on the same sides. A Rex Done card while only music plays borrows the trailing slot as a glyph.
5. **Click / hover per side.** Click the timer side: Timer page opens; the media side: Media page;
   a dev / agent side: its own click (Rex pane) or the Dev page. Hover-open opens the page of the side the
   pointer entered. Pressing a side dips only that side's content (no island swell).
6. **Reduce Motion.** Pair forming / leaving: 0.2 s cross-fades, no scale, no bounce. Reduce
   Transparency: the hairline is 25 % grey on the solid fill.
7. **Bubble setting.** Studio › Island › Second activity › Bubble: today's split bubble and neck, unchanged.
8. **Perf.** Paired at rest (music paused + paused timer): no CPU in Activity Monitor; a running timer
   costs one text update per second; an unknown-size download ring spins only while the pill is on screen.
9. **Dev tab.** `--demo-dev`: tiles are rounded squares (not circles); Done / Error / Waiting rows show a
   small badge on the tile corner; a running row with a message shows the capsule; a stale remote row is
   dimmed; captions read "Needs you", "Failed", "Done", "Working". `--demo-dev=end`: the last row stops
   above the bottom corner and the bottom edge fades only while more rows lie below. Hotkey-open the island,
   Tab to Dev, ↑ / ↓ / ⌃N / ⌃P move a soft white selection (scrolling it into view), Return opens the row.
10. **Rex Later / Mute.** Rex with Settings › General › Remote Control on: the first Done card probes;
    the card then shows Later over Mute in its trailing slot (title shortened before them). Later: the
    card goes, the tab keeps its unread dot in Rex, relaunching the app doesn't bring it back. Mute: Rex
    mutes the tab; no more cards from it this run. With Remote Control off: no buttons, and Studio ›
    System › Developer shows the hint row.
11. **Seen / retract.** A Done card for a pane, then bring Rex to the front showing that pane: the card
    closes. A bell (`printf '\a'`) / OSC 9 notification in a background pane: a short card; none for the
    pane on screen. Claude Code with our hooks in a Rex pane: only the agent's card; its click opens the pane.
12. **Command card.** A long command finishing: the program name in the UI font, a rounded-square tile with
    the logo (or terminal glyph) and the ✓ / ✕ badge on its corner.
13. **Pages.** Shelf with files: "tray + 8 items" header, no "Shelf" title; Clear / AirDrop as before.
    Timer page digits semibold; "1:05:00" still fits. Output picker footer: "Sound Settings…" starts on
    the device names' column, clear of the bottom-left corner.

Not done on macOS (Windows has them): the alert card's trailing value slot (battery level, card time);
action cards with the trailing capsule at 84 pt and × on hover only (meeting Join, port Open, update);
the empty shelf without a header and its full-page drop zone; a "+N" shelf pill. VoiceOver reads each
side but has no per-side press action. (All but the "+N" pill: done in the w3mac section below.)

## Polish wave 2026-12-11 — w3mac

macOS parity leftovers and idle cost. Type-checked only (`scripts/check-macos.sh`, clippy clean) with host
tests (`cargo test -p twentysecond-dynamic`: `polish.rs` action / trailing-slot geometry; `cargo test -p dyn-media`:
the fallback's poll policy); nothing here ran on a Mac.

What landed:
- **Alert card trailing slot** (`polish::{notice_trailing, alert_trailing, trailing_rect}`): battery low / full
  show "15%" / "100%", the charger "65 W" in the trailing slot (tabular digits, secondary) instead of a
  subtitle, the title then centred alone. Rex status cards, terminal notices and agent cards show the time they
  came ("9:41"; `Activity::timed`) unless the slot holds Later / Mute.
- **Action cards** (`polish::action_rects`): meeting Join, port Open, Update, What's New Open and the hot-process
  Show are one 84 pt card with the action as a capsule at the trailing end (glyph + word: Join green with the
  camera, Open on the attention blue with the arrow, Update on the download blue with its arrow); the card widens
  for a long title (380–540 pt). The × sits on the tile's top-left corner, a dark disc, and fades in only while the
  pointer is over the card (VoiceOver still finds it). The update card's separate Later button is gone: Later is
  the ×.
- **Empty Shelf**: no header (no glyph, count, AirDrop, Clear); the dashed zone fills the page 14 pt from every
  edge, radius 24 (concentric). With files: header and zone as before.
- **VoiceOver per side** (`pair_slots::PairAxView`): two invisible buttons over the pair's sides (floating: the
  segment and the rest; notch: each half), labelled with each side's words; VO-Space on one does that side's
  click (its own action, else its page, opened). The compact title is not read twice while paired.
- **Pair motion**: a leading side changing hands with the compact content (timer tile → ring + line, media →
  slot) cross-fades the compact island instead of popping; under a notch the art and equalizer glide (compact
  spring) to the pair's positions and back instead of jumping ~4 pt.
- **Perf #14 (`dyn-media` AppleScript fallback, only when the MediaRemote adapter fails):** no `pgrep` — the app
  reports Spotify / Music launches and quits (NSWorkspace), nothing is read while neither runs (no timer at
  all), 1 s while playing and the island shows, 5 s playing hidden, paused / stopped backs off 2 → 4 → 8 → 10 s
  (30 s hidden). `com.spotify.client.PlaybackStateChanged` / `com.apple.Music.playerInfo` and our own commands
  re-read at once and reset the back-off.
- **Perf #17**: the hot-process sampler (and the AI quota feeder, the fallback's quick reads, the lyric timer)
  also pause while the user's session is switched away (fast user switching), not only while displays sleep.
- **Perf #19**: the minute clock (`Island::set_clock`) and the lyric line timer (`Island::set_lyric`) redraw only
  their labels (no controller refresh, no full render); a resize happens only when the idle pill / lyric pill
  width changes. While hidden (fullscreen, Hide island) nothing is drawn and the lyric timer does not run; the
  show draws the latest minute / line.
- **Perf #21**: the update tick is not armed at launch with automatic checks off; turning them on arms it for
  the launch check's due time (or 30 min).

Hand checks (macOS):
1. **Cards with a value.** Unplug at low battery / let it reach 100 % / plug a USB-C charger: the card's title
   alone, centred, "15%" / "100%" / "65 W" at the trailing end in tabular digits; VoiceOver reads "Charging, 65 W".
   A Rex Done card (Remote Control off) and an agent's Done card show the time on the right; a Rex card with
   Later / Mute shows the buttons, no time.
2. **Action cards.** `--demo-calendar` (or a real meeting with a link), `--demo-port`, `--demo-update`:
   84 pt tall, the capsule (glyph + word) at the right end, centred; no × until the pointer is over the card, then
   a small dark × on the tile's top-left corner (fades in / out). Join / Open / Update act; the × dismisses
   (Update's × = Later). A long update title widens the card (≤ 540) and the text stops before the capsule. A
   meeting without a link: no capsule, × on hover only. VoiceOver: the × is reachable without hovering.
3. **Empty Shelf.** Clear the shelf: no header row at all, the dashed zone fills the page with even margins and
   rounder corners; dropping a file shows the header and the tile row; dragging over the empty page highlights
   the zone.
4. **VoiceOver on a pair.** Music + a running timer: VO moves over two buttons ("Song, Artist" / "Timer, 24:59");
   VO-Space on the timer opens the Timer page, on the media side the Media page; a Rex / agent side runs its own
   click (opens the pane). Floating and notch.
5. **Pair motion.** Timer running alone (compact timer tile), then start music: the tile cross-fades into the
   ring + line (no pop). Notch display, music playing, start a timer: the art glides to its wing slot with the
   island's spring (no 4 pt jump); stop the timer: it glides back.
6. **AppleScript fallback** (force it: move `Contents/Resources/media-helper` aside, or run without the helper):
   with neither Spotify nor Music running, Activity Monitor shows no `pgrep` / `osascript` children and no
   wake-ups from the app. Launch Spotify and play: the island shows it within a second; pause: the island follows
   at once (its notification), then `osascript` runs at 2, 4, 8, 10 s gaps; quit Spotify: the island clears and
   reads stop. Next / play-pause from the island update at once.
7. **Hidden / asleep.** Music with lyrics, fullscreen a video with Studio’s fullscreen auto-hide on: no lyric timer or
   clock redraws while hidden (Instruments optional); leave fullscreen: the current lyric line and the current
   minute show immediately. Fast user switch to another account and back: the hot-process alert and quota
   resume.
8. **Clock tick.** Idle floating pill at 9:59 → 10:00: the digits roll and the pill widens once; at other
   minutes it does not resize.
9. **Update tick.** Studio › About › automatic checks off, relaunch: no 30 min wake-up from `update.rs`; turn it
   on: a check runs within the launch delay (or the next 30 min).

Not done: the "+N" shelf pill; a lyric line change still runs `render_compact_text` / the lyric area (labels),
not a single text layer; the clock tick still fires once a minute while the displays sleep (it draws nothing
new unless the island is shown).

## Polish wave 2026-12-11 — studio

Studio on both apps. Windows checked live (temp `APPDATA`, `DYN_INSTANCE=studio`, and `studio_demo`);
macOS type-checked only (`scripts/check-macos.sh`), nothing ran on a Mac. Research:
`docs/research/2026-12-11-rex-apple-next.md` U3 (search), U5 (export / import).

What landed:
- **Search** (`dyn_settings::search`, shared): a field at the top of the sidebar. Matches row titles,
  their descriptions, card headings and page names in the UI language, ignoring case and Vietnamese
  tones ("do toi" finds "Độ tối"); every word must appear; title hits rank first. The list under the
  field shows "Title" over "Page › Group"; picking one opens the page, scrolls the row into view and
  marks it for about 1.4 s (Windows: an accent ring that steps out; macOS: an accent tint that fades
  on Core Animation). Empty field → the sections again. The index is built on the first keystroke
  (macOS builds each page off screen once per language and throws the controls away).
  Windows keys: Ctrl+F focuses the field, Enter / ↓ open the first result (↓ moves into the list),
  Esc empties the field (a second Esc closes the window). macOS: ⌘F focuses it, Return opens the
  first (or the picked) result, the field's own ✕ / Esc empties it.
- **About › Settings file › Export… / Import…** (`dyn_settings::portable`, shared): export writes the
  settings without this machine's state (window / monitor position, saved per-app volume levels,
  update and first-run memory) plus an `exported_by` stamp; the config holds no tokens or passwords.
  Import reads leniently over the current settings (a bad value costs only itself, a missing one keeps
  the current value, values are clamped), lists the changes ("glass.dim: 0.4 → 0.25") and asks; on
  Apply the current `config.json` is copied to `config.before-import.json` next to it, then the new
  settings apply (language included; macOS also re-registers the login item if that setting changed).
  The row's grey line shows the last outcome.
- **Windows: Island › Show in the island › Second activity** (Side by side / Bubble), as on macOS.
- **macOS: the Developer card's Rex Remote Control hint follows Rex live.** The probe's answer now
  refreshes the Studio (`app/src/dev.rs`), and the System page rebuilds in place (scroll kept) when
  the hint has to come or go. The Mac probe no longer stops after the first answer: like Windows, a
  refused Rex is asked again on a later card once `dyn_rex::reprobe_due` allows (30 s, doubling to 10 min).
- **Windows fix**: the About page crashed `studio_demo` (and could crash the app) while the update line
  was still empty: `DrawTextW` got an empty `Vec`'s dangling pointer. Measuring and button text now
  never pass an empty buffer.

Hand checks (macOS):
1. **Search look.** Studio: the field sits under the brand line, the section list below it is unchanged.
   Type `dim`: the list shows "Dim" over "Glass › Material" first, then rows whose description says dim.
   Type `xyz`: "No results". Clear (✕ or Esc): the sections come back, the current one selected.
2. **Jump and tint.** Search `second activity`, click it: Island opens, the Second activity row is in view
   and tinted in the accent for about a second, then fades (no jump, no flicker); the popup under the
   tint still takes clicks while it shows. Same page: search `shadow` while on Glass → no page change,
   just the tint. A row low on System (`remote hosts`): the page scrolls so the row is a third down.
3. **Keys.** ⌘F puts the caret in the field; typing does not steal ⌘W / ⌘C; Return after typing opens
   the first result; pick the second result, then Return again → reopens that one.
4. **Vietnamese / Chinese.** Language Tiếng Việt: search `hoat dong` finds "Hoạt động thứ hai"; 中文: `导出`
   finds Export. Switching the language while the field holds text re-runs it in the new language.
5. **Off-screen index.** After the first search, every page still works: Glass preview moves with Dim,
   Weather's Look up reads the typed city, Developer › Remote hosts check boxes toggle the right host
   (the index build must have put those back).
6. **Export.** About › Settings file › Export… → save panel named "22nd Dynamic settings.json"; the file
   has no `welcome`, `position.custom` / `monitor`, `updates.skipped` / `announced`, `media.app_levels`, and
   ends with `"exported_by": "22nd Dynamic <version>"`. The row line reads "Exported to …".
7. **Import.** Edit a copy (dim 0.25, accent green, language vi), Import… → an alert lists the changes;
   Cancel changes nothing; Apply: the island and Studio follow (Studio in Vietnamese), and
   `~/Library/Application Support/22nd Dynamic/config.before-import.json` holds the previous file.
   Import a non-JSON file → "not a 22nd Dynamic settings file"; the same file twice → "same settings".
   Import a file with `launch_at_login` flipped → the login item follows (System Settings › Login Items).
8. **Remote Control hint, live.** Rex with Remote Control off, Studio open on System › Developer: a Rex
   card arrives → the hint row appears without reopening Studio (the page stays where it was scrolled).
   Turn Remote Control on in Rex, wait 30 s, a new Rex card → the hint goes away and Later / Mute show.

Second UI/UX audit (`docs/research/2026-12-11-uiux-audit-2.md` #6, #8, #11):
- **#6 Studio rows grow to fit** (Windows): descriptions are no longer cut at three lines; What's New
  lists every item; "Remote hosts" reads to the end. A live line that gains or loses a line re-lays
  the page once, on the change.
- **#8 Setup feels like a setup.** Windows: the sidebar stays neutral (no selection, no focus outline),
  a bottom bar with Skip setup (text button), four step dots (an owner-drawn static named "Step n of 4"
  for Narrator), Back and an accent **Continue / Done** that holds the keyboard on every step; the
  Welcome features have Segoe Fluent glyphs in the accent. macOS (`app/src/onboarding.rs`): the
  "Step n of 4" label became four step dots in the bottom bar (VoiceOver label "Step n of 4"), and the
  Welcome features have accent SF Symbols (music.note, speaker.wave.2.fill, bell.badge.fill); Continue
  was already the default (accent) button.
- **#11 What's New card**: dwells 8 s (`dyn_onboard::CARD_SECS`, was 3.5; hover holds it on both apps),
  its line is "What's new in this version" (no "Click to see"); Windows gives it a trailing **See**
  capsule (sparkle, the card's blue) like Update / Join / Open (`app-win/src/banner_view.rs`), which
  opens What's New. macOS already had its "See What's New" button.

Hand checks (macOS, audit 2):
9. **Setup.** Studio › About › Welcome tour: four dots centred in the bottom bar, the current one in the
   accent, moving with Continue / Back; VoiceOver on the dots says "Step 2 of 4". The three feature lines
   have accent symbols centred on their two text lines; nothing overlaps at Vietnamese text lengths.
10. **What's New card.** Fake an update (`welcome.last_seen_version` older), relaunch: the card stays about
   8 s, longer while the pointer is on it; its line reads "What's new in this version".

Hand checks (Windows):
1. Real typing: click the field, type `bluetooth` → rows from System; ↓ opens the first and moves into the
   list (↑ / ↓ there open the others); Esc empties the field, Esc again closes Studio. Ctrl+F from any page.
2. Narrator reads a result as "Title, Page › Group".
3. Export / Import through the real file dialogs on a OneDrive-redirected Documents folder.
4. Setup from a real first run (double-click, not a hidden launcher): Studio opens on Welcome with the
   keyboard on Continue; Enter / Space move on; Tab reaches Skip, Back and the dots in order.
5. What's New card: hover holds it past 8 s; a real click on See opens What's New; × on hover dismisses.

## Polish wave 2026-12-11 — w3win

Windows only (`app-win`, `dyn-win-system` spectrum, `dyn-win-media` worker, `dyn-weather`), checked live on
Windows. The perf audit's Windows leftovers (`docs/research/2026-12-11-perf-audit.md` #15, #18–#23; numbers under
"After wave 3") and the paired island's screen-reader sides.

- **Artwork (#15):** the renderer keeps one WIC decode per cover (`render::DecodeCache`, short side ≥ 256 px,
  four covers at most, dropped once nothing else holds the bytes). The compact tile, the expanded art, the
  bubble, the trailing side and the accent sample all scale from it: one decode per track instead of 3–4.
- **Spectrum (#18):** while capturing, a switch of the default output arrives through `IMMNotificationClient`
  (registered only while the capture runs) and reopens the capture; the 2 s `default_render_id` poll runs only
  if that callback can't be registered.
- **Clock and lyrics (#19):** the minute tick calls `Island::set_clock` (the idle clock, a paired agent's
  minutes, the UIA name; the idle pill re-fits when its width changes). The lyric one-shot calls
  `Island::set_lyric` (compact line, expanded lyric area, translation, karaoke; the pill / page re-fit). Both fall
  back to the full refresh when more changes (a line comes or goes, lyrics load, a seek, a track change). Hidden,
  both only keep the text. `--demo-lyrics` uses the same path.
- **Pointer specular (#20):** a pointer event writes `spot.tx` and restarts one prebuilt glide (`x` →
  `spot.tx`, content ease-out, the interactive spring's duration). Fades, names and the radius are cached:
  nothing is created per move.
- **Updates (#21):** the schedule's one-shot is armed only while `updates.auto_check` is on (switching it re-arms
  or cancels), at the due time but at most every 30 min. A check's answer and the install's progress (each
  whole percent) and end are posted to the UI thread; the 0.5 s / 0.2 s polls are gone.
- **Weather (#22):** `WeatherService::set_active` pauses it while the island is hidden or the display is off
  (no fetch, no timer; a fetch that fell due runs on show). One `ureq` agent for every request.
- **GSMTC (#23):** the safety-net resync stretches from 5 s to 15 s once the selected session has reported a
  change by event and three resyncs found nothing new. One resync that finds a change the events missed keeps
  that session on 5 s while it stays selected.
- **UIA:** a paired island's element has two Button children ("DynamicIslandLeading" / "Trailing"), each named
  after its side, with its screen rect and an Invoke that acts as a click on that side
  (`controller::invoke_side`: a Rex pill / agent focuses its block, else the side's page opens). Children come and
  go with the pair (a children-invalidated event while a client listens). Checked with a UIA client script
  against our own window: timer + demo agent → "Focus timer 04:55" (222 × 42 px) and "Claude, demo-1"
  (90 × 42 px); Invoke on the trailing side opened the Dev page.
- **Fix:** a toggle's "on" dot (shuffle / repeat) follows its button's frame. It was placed before the first
  layout and only moved on the next full refresh, which the lyric labels path no longer does.
- Hook outside the lane: `app-win/src/backends.rs` (weather `set_active`, 4 lines).

To check by hand:
- Narrator on a paired island (timer + agent, or media + timer): two buttons, each read and pressable.
- Switch the default output while music plays with a live visualizer style: the bars carry on from the new
  output (not driven here: it changes the owner's audio).
- Move the pointer over the island with Specular highlights on: the spot glides after it as before (posted
  moves only here; the real pointer was elsewhere).
- Weather on, hide the island from the tray for > 30 min, show it: one fetch on show, none while hidden.
- A browser video: seek in the page; the island's time follows within 5 s (browsers that skip timeline events
  stay on the 5 s resync).
- Studio › Updates: "Check now" still answers; turning automatic checks off leaves no timer.

## Polish wave 2026-12-11 — rexnext

Rex / agent features, shared logic in `dyn-core` (tested), both apps hooked; Windows live-checked with demo
actions on a tagged instance (no real Rex here), macOS type-checked only.

- **Elapsed minutes on working sides.** Arbiter entries carry their run's start (`Entry::since`): a re-push of
  the same slot keeps it (an agent session's next hook event, an ask in between, Rex running's next count);
  done / waiting ends the run. `pair::started` (agents: the longest-working session) and
  `pair::next_elapsed_change`: side by side the agents / Rex-running side reads `<1m`, `1m`, `3m` …; one
  one-shot at the next minute change refreshes (Windows `dev::arm_elapsed`, Mac `dev::fill_elapsed`), no 1 Hz.
- **Scheduled cards (A6).** `22nd-notify schedule --at 15:30 [--title T] "text"`, `--in 10m` (`90s`, `2h`,
  `1h30m`, `3:30pm`), `schedule list`, `schedule cancel <id>`. The bridge sends a `ScheduleOp` over the agents
  pipe / socket (`Hello.schedule`); the island keeps `schedule.json` next to `config.json`, arms one one-shot
  at the next card (at most an hour ahead, so sleep / clock changes catch up) and shows it as a notice card
  (bell, "Reminder" or the title). A card that came due while the app was closed shows 3 s after the next
  launch when ≤ 6 h late, else it is dropped. Adding / cancelling needs the listener (Agents or long-command
  reports on), like `send`; `list` reads the file.
- **Rex Quick Terminal (R7).** `dyn_core::rex::quick_terminal_down`: a Rex window that floats (Mac level > 0;
  Windows topmost / tool window) or is titled "Quick Terminal", hangs from a display's top edge (menu-bar
  slack), is < 90 % tall and spans the centre. Windows: checked on each foreground change while Rex is
  watched (the existing hook) and when that window hides / is destroyed (a WinEvent hook scoped to Rex's
  pid while it is down); macOS: once per app activation (Rex, or any app while tucked) via `CGWindowList`
  (`dyn_mac_system::windows_of`). `rex do client.quick_terminal.toggle` from a script also arrives as
  `client_performed` → `DevEvent::RexQuickTerminal` → one look 0.4 s later. The island tucks on the
  fullscreen hide path and comes back after. No polling.
- **`find_rex` (#16).** Cache of path + mtime + `rex version` line; a `rex` that is not Rex's is not asked
  again until its file changes; `forget_rex()` after a failed spawn. Mac Studio's hosts list never blocks
  the main thread any more (shows the last read, reads again off it).
- **R11 resume count: skipped.** Rex exposes Program Resume *records* per terminal
  (`terminal.program_resume_changed`, no commands) but no count of resumes, so "resumed ×n" has no source.
- **Audit 2 fixes:** Rex cards draw Later / Mute when Remote Control is already known on (redraw after the
  card's info is stored — #1); every command card is the alert card's width in every state (#12,
  `dyn_style::dev::command_rects`); the `progress` demo card rests as the pill after 6 s like the real peek
  (#13; the real path already did). Also fixed a crash: the peek's card read `DEV` inside its own borrow
  (`peek_activity` → `lang()`), hit after 10 s of a single running command.

Live (Windows, `DYN_INSTANCE=rexnext`, screenshots in the scratchpad `polish2/rexnext/`): timer + 2 agents →
`<1m` then `1m` 60 s later, a re-push keeps `1m`; Rex running `<1m` → `1m`; schedule add / list / cancel /
bad time (exit 2) / island closed (exit 1); a card at its time and one missed while closed shown at launch;
`demo-command:quick-down` hides both windows, `:quick-up` brings them back; Later / Mute on the first and a
repeated Rex card; done / failed / running cards one width; running card → pill by 8 s.

Hand checks:

1. **Mac + Windows, real Rex:** open the Quick Terminal with its hotkey → the island tucks; close it (hotkey or
   click away) → it comes back. With "Close when focus is lost" off, click another app: the island stays
   tucked until the Quick Terminal hides. `rex do client.quick_terminal.toggle` from a shell: the same.
   A Rex window snapped to the top half must **not** tuck the island. Quick Terminal on another display:
   note whether the island tucks anyway (it checks every display on Mac, the window's own on Windows).
2. **Mac:** side by side, an agent session at work beside media: `3m` on its side, changing on the minute
   (no 1 Hz: Activity Monitor idle wake-ups unchanged); Rex running the same.
3. **Mac:** `22nd-notify schedule --in 1m "test"` → the card a minute later; `schedule list` / `cancel`;
   quit before it is due, relaunch after → shown ~3 s after launch.
4. **Mac:** Studio › Developer › Remote hosts on a fresh launch: the list may be empty the first time and filled
   on the next open (the read is off the main thread now).
5. **Windows, real Rex:** a real agent / command peek — the running card rests as the pill after 6 s; Later /
   Mute on a real Rex done card (Remote Control on).

## Polish wave 2026-12-11 — motion2

Windows island items from the second UI/UX audit (`docs/research/2026-12-11-uiux-audit-2.md`), live-checked with
frame strips on a tagged instance (before / after in the session scratchpad `polish2/motion2/`). All motion stays
on the compositor; the new work is per event (a face swap, a timer second), nothing per frame.

- **#2 card → resting pill, #3 banner in** (`app-win/src/island.rs`): the activity presentation has one host
  visual per face (pill parts, banner, alert, command, ask). A new face on screen fades and shrinks the old one
  out now and brings the new one in on `morph::content_hold` (`Island::swap_face` / `face_in`). A card arriving
  from Idle / Compact materializes once its shape has grown (`materialize(.., hold)`); a pill-high HUD still pops
  at once.
- **#4 compact lyric swap**: a longer line's incoming leg waits until the pill has covered 90 % of its widening
  (`morph::reach`, `transition::in_wait`, `CrossText::set_text_after`).
- **#5 collapse**: `morph::SETTLE_RATIO` 1.3 → 2.0. The empty pill went from ≈ 200 ms to ≈ 120 ms, with no overlap with the art.
- **#7 pair timer ring**: it re-bases whenever the run isn't where the running animation is (`ring_restarts`),
  also from `set_timer`. A replaced or part-way run now drains.
- **#9 text HUD width**: text-only activities size to their label (`layout::activity_text_width`, floor
  120 pt), unless paired.
- **#10 / #14 glyphs** (`dyn_style::phosphor`, shared with macOS): Num Lock draws Phosphor `number-square-one`
  (fill when on, bold outline when off) instead of Segoe "10". The chrome gear is `gear-six-bold` (an outline
  like the pin).
- **#15 glass on light**: `glass::CARD_FLOOR` 0.75 → 0.81 and `lyric_scroll::NEIGHBOUR_OPACITY` 0.42 → 0.60
  (shared). Over pure white, the eyebrow measured 3.9 → 4.5:1 (max pixel, small text) and the neighbour
  lyric line 4.4 → 6.7:1.

**Mac hand checks** (type-checked only):
1. The gear in the expanded header is now an outline, and the Num Lock HUD shows a boxed "1": filled when on,
   outline when off.
2. Lyric neighbour lines are brighter (0.60 row opacity). Judge it against the current line on a dark and a
   light wallpaper.
3. These Windows fixes have Mac counterparts not ported here. Check whether the Mac app shows the same issues:
   - Text-only HUD width: `app/src/island.rs` still sizes the activity at the HUD width.
   - Card → pill hard cut and banner-in clipping: the Mac activity swaps content in place.
   - A replaced focus-timer run leaving the paired ring full.

## Polish wave 2026-12-11 — portfix

Settings export / import (About › Settings file), both apps.

- **Export never overwrites the live `config.json`.** `dyn_settings::portable::is_same_file` resolves both
  paths (canonical, or folder + name when the file does not exist yet; case-insensitive on Windows and
  macOS) and the Studio refuses with `port.export.live` (en/vi/zh, end of the i18n table).
- **Import re-reads the settings after the question.** Once confirmed, the file is read again over the
  settings in use; if the change list differs from what was shown (e.g. a setting the file sets was changed
  while the dialog was open) the question is asked again. Machine-only values (island position, monitor,
  first-run state…) moved meanwhile are kept. The backup `config.before-import.json` is now the settings in
  use at that moment (the file on disk may lag the debounced save), and the edit applies the file over the
  live value inside `update`.
- Verified live on Windows (temp `APPDATA`, `DYN_STUDIO_PORT_FILE`): export to `sub/../CONFIG.JSON` refused,
  config untouched; island moved during the question → one question, move kept, backup has the move; accent
  flipped during the question → asked again with `accent: red → blue`.

Mac hand check (type-checked only):
1. **Mac:** Export… → navigate to `~/Library/Application Support/22nd Dynamic/`, name it `Config.json` → the
   alert "That is the settings file in use…", and `config.json` keeps `position` / `welcome`.
2. **Mac:** Import… a file that changes `glass.dim` → Apply → applied, island position unchanged,
   `config.before-import.json` written. If the island can be dragged while the alert is open (modal alerts
   may block it): drag it, Apply → one alert only, the island stays where it was dragged.

## Next

1. **Owner hand checks:** the DynamicRust gap-fill lists, then the round-3, round-2 and round-1 macOS and Windows lists above, then
   the older gap-fill and Windows checklists. Windows round 3 has never run on Windows.
2. Pick from the deferred minors (round 3, round 2, then round 1).
3. Owner: add the DynamicRust entry to `THIRD_PARTY_NOTICES.md`.

## Notes

- macOS-only: `app`, `dyn-mac-system` and `dyn-mac-hud` link AppKit/CoreAudio/IOKit and will
  not build on Windows/Linux. `dyn-core`, `dyn-media` and `dyn-lyrics` build and test anywhere.
- Code adapted from DynamicRust (GPL-3.0) carries an "Adapted from DynamicRust" comment;
  `THIRD_PARTY_NOTICES.md` entry still to be added by the owner.
- From Windows/Linux, `bash scripts/check-macos.sh` runs clippy (`-D warnings`) for the macOS
  target without a Mac (zig as C compiler; `pip install ziglang`). Type-check only — it does not link or run.
- GitHub Actions is blocked by an account billing lock (not a code failure).
- The `rtk` shell hook filters cargo output; use `rtk proxy cargo …` to see raw output.
- Dev flags: `--demo`, `--demo-activity[=roll]`, `--demo-split`, `--demo-no-media[=secs]`, `--a11y-flip=secs`, `--expanded`, `--fake-notch`, `--page=media|shelf|timer`,
  `--studio [section]`, `--widget-preview=shelf|timer`, env `DYN_DEBUG=1`, `DYN_SLOW`, `DYN_A11Y` (macOS, see above). Windows debug builds
  also read `DYN_SCALE=1.5` (fake DPI scale) and `DYN_INSTANCE=<tag>` (second instance); release ignores them.
- Windows binary: `app-win` builds `22nd-dynamic-win` (`target\release\22nd-dynamic-win.exe`; process name
  `22nd-dynamic-win`), distinct from the macOS `app` bin `22nd-dynamic` so `cargo build --workspace` has no
  output-filename collision. `scripts\build-windows.ps1` packages it as `22nd Dynamic.exe`.
- Windows release builds (no console) log to `%LOCALAPPDATA%\22nd Dynamic\logs\22nd-dynamic.log` (`app-win/src/log.rs`):
  stderr is redirected there with `SetStdHandle`, a startup line (time, version, Windows build, pid) is written, and a panic
  hook logs panics before the abort. Rotated to `.log.1` past 1 MiB. Debug builds keep the console.
- Windows: scroll-to-volume needs "Scroll inactive windows when I hover over them" (Settings ›
  Bluetooth & devices › Mouse, on by default); otherwise the wheel goes to the focused window.
- Windows: auto-hide at the top edge watches the reveal band with Raw Input (registered only
  while the setting is on) instead of covering it with a window, so clicks there reach the app
  below. The Studio hides the macOS-only rows (Replace system HUD, Fake notch).

## Wave C input (macOS) — 2026-12-10, type-checked only, needs a Mac test

What changed: `app/src/input.rs` (AppKit side), `app/src/gestures.rs` (pure, tested on every host),
`crates/dyn-style/src/gesture.rs` (shared maths: rubber band, `Swipe` axis lock / commit, `DragWatch`,
haptic pacing, `HOVER_BULGE` 1.06, `COMMIT_PT` 56, `STRETCH_PT` 22, `DRAG_NEAR_PT` 64). Island hooks in
`island.rs` (panel is now `input::IslandPanel`, `bulged` swell, input hooks block); controller handles
`Event::Hotkey` and a `dismiss:<id>` action (arbiter `remove`).

### Hand-check — macOS (owner)

- [ ] Hotkey (default ⌥⌘I) opens the island with no pointer over it; the panel takes keys: ←/→ seek −/+10 s
      (hold repeats), Space play/pause, Tab / Shift+Tab cycle Media → Shelf → Timer → System, Esc closes and the
      previously frontmost app is active again with its window key (type into it right away).
- [ ] Hotkey again while open closes it the same way. Pinned (Keep expanded): hotkey only takes / gives back the
      keyboard, the island stays open.
- [ ] Hotkey-open, then click another app: the island gives up the keyboard and rests once the pointer is away.
- [ ] Pointer-opened island never steals focus (type in another app while hovering it: keys go there).
- [ ] Two-stage hover: pointer onto the resting island → small bulge (~6 %) + a light trackpad tap (Force Touch
      trackpad), then it opens after the hover delay or on click; leave during the bulge → it springs back. With
      "Open on hover" off it bulges but only a click / press-and-hold opens. Delay 0: opens at once (no bulge).
      Reduce Motion: no bulge.
- [ ] Two-finger horizontal swipe: compact media → the island follows the fingers on a rubber band; past ~56 pt it
      commits with a tap + bounce (fingers left = next track, right = previous); short swipe springs back.
      Expanded → previous / next page. Alert card / activity HUD → swiped away (gone before its dwell).
      Vertical two-finger scroll still steps the volume exactly as before; a mouse wheel too.
- [ ] Check the swipe direction with natural scrolling on and off (fingers left must be "next" in both).
- [ ] The Shelf tile row still scrolls sideways with two fingers (it takes its own scroll events).
- [ ] Drag a file from Finder towards the island: within ~64 pt it opens on the Shelf; drop on it → added; drag
      away again → it rests; drop elsewhere → it rests. Window drags / text-selection drags do nothing.
- [ ] Shelf tile right-click: Open, Share… (system services submenu: AirDrop, Mail, Messages…), Show in Finder,
      Remove from Shelf.
- [ ] Review fixes (`fix(mac-c)`): hotkey-open, then let it close another way (move the pointer onto and off the
      island; or press a volume key so the HUD takes over): type in the previous app right away, every key arrives
      (none swallowed by the island).
- [ ] Swipe on a scaled island (Studio › island size not 100 %, and on a Retina + non-Retina display): it stays its
      size while it stretches and after it springs back (no jump to 1×). Run with `DYN_DEBUG=1`: the
      `swipe base sublayerTransform: scale (…)` line at each swipe start shows AppKit's scale, translation ~0.
- [ ] Studio › Island › Keyboard shortcut: click Record and press the current shortcut (⌥⌘I): it is recorded, the
      island does not toggle; record a new one: only that one opens the island afterwards. Start recording, then
      click another app or close the Studio: recording stops (the button shows the shortcut again), and the
      shortcut works again. A fast double press while recording records once.
- [ ] Studio key, press the hotkey, Esc: the Studio is key again (type into a Studio field at once); the app is not
      deactivated. From another app it still goes back to that app.

### Risks to look at first

- Swipe stretch moves the host view's `sublayerTransform` (AppKit could reset it on a layer-backed content view).
- Key focus: `NSApp.activate()` under macOS 14 cooperative activation from a Carbon hotkey; if it is refused the
  non-activating panel still becomes key, but Esc's hand-back to the previous app may then not restore its key window.

## Per-app volume mixer — 2026-12-10, branch `feat-mixer`, needs a hand check

To-do §4. The output picker gets a second view: with Studio › Media › Per-app volume on, its title row is a
two-segment control, **Output** and **Apps** (drawn like the tab row: recessed track, raised segment); Apps lists
one row per app: icon, name, a level slider (Control Center's: white fill on a translucent track; muted = dim fill
on a dimmer track, slashed speaker in Secondary) and a mute toggle. The media page fits the open list, devices or
apps (`PageState::picker` → `layout::mixer::content_height`, at most 6 rows, then the wheel scrolls; never
shorter than the "Not playing" page). macOS: the sheet has no card of its own; the media page's views fade out
under it.

Shared (tested): `dyn_core::mixer` (MixerApp / MixerState, `Event::Mixer`, level ↔ fraction in whole percent,
macOS tap amplitude = level² (≈ −12 dB at 50 %), `needs_tap`, helper bundle-id roll-up, `Recency` ordering:
playing → last heard → name, `diff`, `Levels` (macOS, in memory only), `MixerAction` strings
`mixer-level:<0.42>:<key>` / `mixer-mute:<0|1>:<key>`, `demo()`); `dyn_style::layout::{PickerView, mixer, picker::view_tab}`,
`Control::{PickerView, MixerLevel, MixerMute}` in the shared hit test; config `media.per_app_volume` (off by default
on macOS, on on Windows); i18n `media.per_app_volume*`, `media.group.mixer`, `island.apps`, `island.mixer.*`.

macOS (`dyn_mac_system::mixer`, 14.4+, the Studio row is hidden below): its own thread only while on. Apps =
`kAudioHardwarePropertyProcessObjectList` grouped by bundle id (helpers rolled up to the running app), listed while
playing, heard this session, or adjusted. Only an app moved off 100 % or muted gets a tap: a private `CATapDescription`
(`mutedWhenTapped`) + private stacked aggregate (tap + default output), IO proc scales samples with a per-buffer ramp
(atomics only, no allocation, no lock). Listeners (process list, each process's running-output, default output; no
polling); output change rebuilds every tap. Teardown: turning it off, quit (`applicationWillTerminate`), panic hook
(release is `panic = abort`); at launch `destroy_orphans` removes aggregates / taps whose name or UID starts with
`io.github.tiendat2204.22nd-dynamic.mixer`. Turning it on asks for the audio-capture permission (TCC SPI, dlopen);
a refused tap shows "Allow 22nd Dynamic in Privacy & Security › Screen & System Audio Recording" in the sheet.
`packaging/bundle.sh`: `NSAudioCaptureUsageDescription` + `packaging/entitlements.plist` (audio-input).

Review fixes (macOS):
- The 14.2+ calls (`AudioHardwareCreateProcessTap` / `DestroyProcessTap`) and `CATapDescription` are resolved at
  run time (dlsym / `AnyClass::get`), so the app still launches on 14.0 / 14.1 (`nm -m` shows no strong 14.2+
  symbol).
- The IO proc reads the aggregate's stream formats when the tap is made (`tap::plan`): it plays only the tap's
  stream (the last input stream; a headset mic of the output device comes first and is never routed to the
  speakers) onto the output's first two channels, interleaved or not; anything but Float32 → no tap.
- No tap is built until the audio-capture permission is granted (a tap without it delivers silence while it mutes
  the app); the sheet shows the Allow hint for adjusted apps meanwhile, and the taps come after the grant.
- A new tap ramps from 100 % to its level over the first buffer (from 0 when the aggregate came up slowly: the app
  was silent meanwhile). Only a final removal (back to 100 % unmuted, feature off, quit) ramps back to 100 %
  (~40 ms, `tap::retire`); a rebuild (a helper process spawned, output switched) makes the new tap at the app's
  level first, then drops the old one without a ramp, so a turned-down app never blips at full volume. There can
  still be a short gap or doubling at those hand-overs.
- The tap stream is found fail-closed: the aggregate must have exactly the output device's own input streams + 1,
  with the tap's channel count (`tfmt`), else no tap. The permission is cached (re-read every 5 s until granted,
  and on the prompt's answer); a revoke while running is only seen after a restart.
- Merge note: feat-calendar also adds `packaging/entitlements.plist` — whichever lands second merges both
  entitlements into one file.
- Helpers outside the app's bundle-id space (Safari's WebContent) roll up through the responsible PID (private
  `responsibility_get_pid_responsible_for_pid`, dlsym; skipped when missing).
- `kAudioTapPropertyDescription` ownership is not documented (the UID is +1): read as +0 and retained, so at worst
  one object leaks per tap found at launch, never an over-release.
- SIGKILL and `abort` skip the panic hook and `applicationWillTerminate`: then only the taps being private (they
  die with the process) and the launch cleanup protect the apps — that is what hand check 4 (`kill -9`) verifies.

Windows (`dyn_win_system::AudioMixer`): its own COM thread only while on; default output's
`IAudioSessionManager2` sessions grouped by executable (name = session display name → FileDescription → exe),
`ISimpleAudioVolume` level / mute on every session of the app, `IAudioSessionNotification` +
`IAudioSessionEvents` + default-device change, coalesced, emits on change. Type-checked only.

Dev: `--demo-mixer` (both apps) opens the picker on fake apps, no audio touched. Screenshot (macOS):
`.superpowers/sdd/2026-12-09-motion-glass-polish/feat-mixer-shots/mixer-demo-mac.png`.

### Hand-check — macOS (owner, 14.4+)

1. Studio › Media › Per-app volume on → the system asks to allow audio recording (once). Allow.
2. Play music (Music / Spotify) and a YouTube tab. Expand, output button → Output / Apps segments; Apps lists both
   apps with icons, playing ones first. Drag Spotify's slider to ~30 % → only Spotify gets quieter, no click / pop,
   system volume unchanged. Mute → silent, glyph turns slashed (Secondary, not the accent); unmute → back at 30 %.
3. Back to 100 % unmuted → Audio MIDI Setup shows no extra device (no tap left). Switch output (AirPods ↔ speakers)
   while Spotify is at 30 % → it stays at 30 % on the new output.
4. Quit from the menu with an app at 30 % → it plays at full volume at once. `kill -9` the app with an app at 30 %
   → relaunch → the app plays normally (orphan cleanup).
5. Deny the permission → moving a slider shows the Privacy hint row; allow it in System Settings → works.
6. Off → APPS caption gone, every app back to its own volume.

### Remembered levels (macOS) — 2026-12-10, branch `feat-mixer-persist`

- What is kept: the level and mute of each app the user turned down or muted, in config `media.app_levels`
  (`[{key, level, muted}]`, oldest adjustment first; serde default empty, no version bump). The key is the canonical
  bundle id the mixer uses after the helper / responsible-PID roll-up. At most 50 apps (`mixer::SAVED_MAX`): an
  adjustment moves the app to the end and the oldest is dropped. An app back at 100 % unmuted is removed. Loading
  cleans the list (`normalize_saved`: empty keys, out-of-range levels, duplicates; a malformed list → empty).
- Writes: `backends::action` keeps a pending copy and writes it after 1 s without a slider / mute change
  (`mixer::SAVE_IDLE_S`), and on quit before `settings::flush`, so a drag does not write the file per step.
- Re-apply: `AppVolumeMixer::start(sink, saved)` seeds its `Levels` (`merge_saved`) when the feature is on at launch
  or turned on. Taps are still built only for apps that have audio processes, and only once the audio-capture
  permission is granted. Without the permission the sheet shows the Allow hint for those apps.
- List: an app with a saved level stays listed while it runs, even silent (`mixer::listed`: playing, heard this
  session, or adjusted), so it can be brought back to 100 %.
- Studio › Media › Per-app volume › Remembered levels shows the count and a **Reset all** button. Reset all clears the
  list, cancels a pending write, and retires every tap, so the apps ramp back to 100 %. Studio › Reset to defaults does
  the same first.
- Windows: no persistence. Windows remembers each app's session volume itself; the field is unused there, and the
  feature stays on by default.
- Review fixes:
  - `normalize_saved` keeps only the newest `SAVED_MAX` entries before it cleans them, so a huge hand-edited list is
    cheap to load.
  - The LRU never evicts an app that runs turned down right now. `backends` keeps `mixer::live_keys` of the last
    `Event::Mixer`. Past the cap, the oldest other entry goes; when every entry is live, the list stays over the cap.
  - A row shows what plays. An adjusted app without a tap (permission missing) reads 100 % unmuted, and its wanted
    level is in `MixerApp::pending`. The row then reads "Spotify · Saved 40%" (or "Saved: muted"), and the sheet keeps
    its Allow note. A row never shows a mute that is not applied.
  - Forgotten-mute cue: when an app whose saved level is muted or at most 10 % (`QUIET_CUE_LEVEL`) starts playing with
    that level applied, the island shows a plain pill, for example "Spotify · Muted by Per-app volume".
  - The pill shows once per launch of that app (`mixer::QuietCues`, keyed by pid), as `SysNotice::MixerQuiet`, and is
    not gated by `system.notify_*`. An app adjusted this session gives no cue. Clicking the pill expands the island
    onto the picker's Apps view (action `mixer-apps`).

Hand check (macOS), cue: mute Music, quit, relaunch, play Music → the pill "Music · Muted by Per-app volume" shows
once; click → Apps view. Pause and play again → no second pill; quit Music and relaunch it → the pill shows again.
Without the permission: the row shows 100 % with "Saved: muted", and Music plays.

Hand check (macOS): turn Spotify to 30 % and mute Music, wait 1 s → `config.json` has both under
`media.app_levels`. Quit and relaunch with Spotify running → Spotify plays at 30 % at once, and is listed under APPS
even while paused. Studio › Reset all → both back to 100 %, the list is empty, and Audio MIDI Setup shows no tap
device.

### Hand-check — Windows

1. Media › Per-app volume is on by default. Play Spotify + a browser video; output button → APPS lists both with
   their exe icons; the slider matches the Windows Volume Mixer and moves it live (and the other way round).
2. Mute / unmute; a new app starting to play appears in the list; closing it removes it; switching the default
   output rebinds (the list follows the new device).

### Deferred

- VoiceOver / UIA: the mixer row is one labelled element ("Spotify volume, 30%"); not an adjustable slider yet.
- Levels: macOS keeps them (see Remembered levels); Windows leaves it to the system's own per-app memory.
- No crossfade on macOS output change (FineTune's `CrossfadeOrchestrator`): taps are torn down and rebuilt.
- Pre-existing (not this lane): `--demo` with `island.keep_expanded = true` panics at launch in `render_content`
  (`layer(&e.toggle)` on a view that has no layer yet).

## AI quota ring + reset countdown (Claude Code / Codex) — 2026-12-10, branch `feat-quota`

Off by default (Studio › System › AI usage). Sources ported from CodexBar, codex-island and ccusage (all MIT;
rows in `docs/research/copied-sources.md`).

### What changed
- `dyn_core::quota` (pure, tested): types (`Provider`, `WindowKind`, `QuotaReading`), RFC 3339 parsing, Claude
  credentials (`claudeAiOauth.accessToken`, JSON or `security -w` hex; `ClaudeToken`'s `Debug` is redacted),
  the usage endpoint's answer (`five_hour`, `seven_day` / `seven_day_oauth_apps`), Claude log usage entries and
  ccusage's 5-hour blocks (local estimate), Codex `token_count.rate_limits` lines, thresholds / levels and
  `QuotaAlerts` (crossing and reset alerts, first reading = baseline). `Event::Quota`, `SysNotice::Quota`.
- `dyn_style::quota` (pure, tested): Apple system colours by level (green / orange ≥ warning / red ≥ critical),
  countdown text ("resets in 1h 12m", en/vi/zh), the idle ring (hidden below 50 %, percent from the warning
  threshold), the System page rows ("Claude · 5h — 82% · resets in 1h 12m"), alert cards, Studio status lines.
  `sysmon::Row.tint` / `Metric::Quota` / `PageState.quota_rows` (the System page grows a row per window, max 4).
- `crates/dyn-quota` (new): the feeder thread (`QuotaService`, `Poller`). Claude account: `GET
  https://api.anthropic.com/api/oauth/usage` (`anthropic-beta: oauth-2025-04-20`, no redirects) every 5 min,
  backoff to 30 min, `Retry-After` honoured, token re-read after 401/403, kept in memory only, never logged.
  Token: macOS `/usr/bin/security find-generic-password -s "Claude Code-credentials" -w`, then
  `<claude>/.credentials.json` (Windows / Linux). Local estimate from `<claude>/projects/**/*.jsonl` when there
  is no token, the account switch is off, or the endpoint fails. Codex: newest `<codex>/sessions/**/*.jsonl`
  every 90 s, re-read only when it changed, reset windows dropped. Pauses while the island is hidden
  (fullscreen / "Hide island") and, on macOS, while the displays sleep. Paths honour `CLAUDE_CONFIG_DIR` /
  `CODEX_HOME`; every source is injectable (tests use temp folders, a fake token store and a fake HTTP client).
- macOS: idle ring (`ring::ProgressRing`, arc springs on the render server) after the clock on the floating
  pill, beside the cup in the notch's left wing; System page rows; alert card via the notice path; Studio card
  (on, Claude, Use Claude sign-in, Codex, alerts, warning / critical, a status row per provider).
- Windows (type-checked only): text glance in the idle status ("◕ 86%"), System page rows, alert card
  (`polish::alert_for` arms for the three quota icons, Segoe glyphs in `icons.rs`), Studio group (same rows).
- Dev aid: `--demo --demo-no-media --demo-quota` (macOS) shows the idle ring at 86 %.
  Safe local run: `HOME=<scratch> CLAUDE_CONFIG_DIR=<scratch>/.claude CODEX_HOME=<scratch>/.codex` with a
  scratch `config.json` that has `"ai_quota":{"enabled":true,"claude_account":false}` (the Keychain is never read).

### Review fixes (2026-12-10)
- Token store answers `Found` / `Missing` / `Refused`. Keychain: exit 44 = no item (backoff 5 → 30 min);
  any other failure, or no answer within 10 s (child killed) = refused → no more Keychain reads until the
  AI usage settings change or Studio › AI usage › Refresh; the Claude row says so (`quota.login_refused`).
- A stored token that is already expired is never sent (estimate + backoff). Only `accessToken` /
  `expiresAt` are deserialised (typed struct); the token, the bearer string and the `security` output
  buffer are zeroed on drop (`zeroize` =1.9.2, MIT/Apache-2.0, already in the tree via rustls).
- Claude logs are read incrementally (per-file offset, whole lines only); project folders are listed
  again only when they change or every 10 min; stale projects are skipped between listings (a resumed
  old session shows within 10 min). A log first seen over 4 MiB is read from its last 4 MiB only
  (under-count for that file's older part of the block).
- Reset alert also when the old reset time has passed and the new one is missing.
- Windows: the feeder pauses while the display is off (`GUID_CONSOLE_DISPLAY_STATE`).

### Hand-check — AI quota (owner)
- [ ] Studio › System › AI usage: turn on with "Use Claude sign-in" on. Expect no Keychain prompt (the read goes
      through `security`); if macOS asks, note which app it names. Within a few seconds the Claude row shows
      "5-hour N% · resets in … · Weekly N%". Compare with Claude Code's `/usage`.
- [ ] If the Claude row says "No usage found." or shows "estimate": run with `DYN_DEBUG=1` and read the
      `[quota]` line (status only, never the token). A 403 may mean the endpoint wants a Claude-like User-Agent
      (ours is `22nd-Dynamic-quota/0.1`, `crates/dyn-quota/src/sources.rs`).
- [ ] With Codex used recently: the Codex row and the System page rows match Codex's `/status`.
- [ ] Idle pill: the ring appears from 50 %, the percent from 80 % (orange) and 95 % (red); the arc springs when
      it moves. On a notch Mac it sits in the left wing.
- [ ] System page: one row per window; long Vietnamese names ("CLAUDE · 5 GIỜ") fit the 100 pt label column.
- [ ] Alert card when crossing 80 % / 95 % and when a window resets (each once).
- [ ] Hide the island (status menu): no `[quota]` lines while hidden; show it: one poll at once.
- [ ] Keychain access denied (if macOS ever asks and you deny): the Claude row says the sign-in was
      refused, no further prompts; Refresh asks once more.
- [ ] Windows: Studio group, "◕ 86%" in the idle status, System page rows, alert card; `%USERPROFILE%\.claude\.credentials.json` is read.

## Hand check results — 2026-12-10 (installed v0.2.0 DMG)

- **Per-app volume (macOS): passed.** Studio › Media › Per-app volume on; output picker ›
  Apps › browser to ~30 %: macOS TCC granted `io.github.tiendat2204.22nd-dynamic`, coreaudiod
  started the process tap, the owner heard the browser get quieter. Back to 100 %: tap
  unregistered, `app_levels` empty (as designed).
- **Agent ask card: passed.** A Claude `PermissionRequest` JSON piped into the bundled
  `22nd-notify hook PermissionRequest --agent claude` showed the card; Allow printed
  `{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}`.
  Not yet tried with real hooks installed in `~/.claude`.
- **Command-done:** `22nd-notify command-done` sent (exit 0); card not confirmed by eye.
- **Media card:** YT Music via browser shows artwork, source, marquee title, progress.

## Output picker redesign (Apple Sound module + Rex) — 2026-12-10, needs a hand check

The owner found the Output view plain: a cramped list, a generic grey selection bar, a checkmark, small bare
glyphs, no volume, no device type, and segments that floated apart from the list. It now follows Control
Center's Sound module (macOS 14–26) and the menu-bar Sound menu.

- **Layout** (`dyn_style::layout::picker`, shared): header band (Output / Apps segments spanning the content
  width in two equal halves, or the "OUTPUT" caption with the mixer off) → **volume row** (speaker glyph in
  the well column, the Apps view's neutral slider, the level in monospaced digits as Rex's touch) → **device
  rows** (34 pt pitch; a 26 pt round **icon well** on the content inset; name 13 pt over a type line 11 pt
  Secondary) → a hairline → **Sound Settings…** (Secondary, `x-apple.systempreferences:com.apple.Sound-Settings.extension`,
  falling back to `…com.apple.preference.sound`; Windows `ms-settings:sound`). The Apps view uses the same
  row grid: the app icon fills the well, the name in the same column, the mute in the same trailing column
  as the volume readout. Row hover rect = content + `ROW_PAD` 8, radius 10; bottom inset 8.
- **State**: the current output's well is the system accent (darkened for a white glyph, `agent::on_accent`,
  as the ask card's button) with a white glyph; the others a grey well (`look::picker_tones`). No checkmark,
  no full-width bar, regular weight for every name.
- **Glyphs** (`AudioDevice::symbol`): an Apple-made Bluetooth device (CoreAudio manufacturer "Apple…") is
  AirPods whatever its name (renamed AirPods, e.g. "Tien Dat 👤"); a display is Phosphor `monitor-fill` (was
  the TV); USB the connector; a Bluetooth name with headphone / speaker words picks those, otherwise the
  Phosphor Bluetooth rune. `airpods` / `airplayaudio` stay SF Symbols.
- **Type line** (`OutputRow::detail`): the port as Apple's Sound settings names it ("HDMI", "DisplayPort",
  from the transport) or the kind ("Built-in", "Headphones", "Bluetooth", "Display", "USB", "AirPlay"),
  then a Bluetooth battery ("Bluetooth · 82%"). The battery is what IOBluetooth reported at connect or at
  launch (`BluetoothEvent::announce = false`: no activity for devices already connected), not live.
- **Volume slider**: drags send `output-volume:<0.42>` (whole percent); the app sets the default output's
  volume (`set_volume`, no HUD) only with the system monitor running (never in a demo;
  `DYN_OUTPUT_DRY_RUN` logs instead). The picker follows external volume changes (`Event::Audio`).
- **Height**: `picker::content_height(view, rows)`: at most 5 outputs (page 272, island 300) or 6 apps (244),
  then the wheel scrolls; `PageState::picker` is now `(PickerView, rows)`.
- **A11y**: each device row's button reads "AirPods Pro, Bluetooth · 82%, Current output" (selected);
  the volume row "Output volume, 62%"; the footer its title. Hover changes are instant (no animation); the
  segment springs (fades under Reduce Motion) as before.
- i18n: `island.output.{volume,current,builtin,headphones,bluetooth,display,usb,airplay}`,
  `island.sound_settings` (+ `.win` "Sound settings").
- Dev: `--demo-output` (fake AirPods 82 %, Mac mini Speakers, two displays, an AirPlay speaker; volume 62 %),
  `=hover` (second row hovered), `=plain` (mixer off). `--demo-mixer` lists the same outputs.

### Windows (type-checked only)

Same shared layout: wells (accent from `UISettings`), type line, volume slider with press / drag / release
(`Control::OutputVolume`), footer (`Control::SoundSettings` → `ms-settings:sound`). Parity added 2026-12-10:
the hovered row / footer gets the soft rounded highlight (`picker::hover_at` / `hover_rect`, shared and tested;
`Island::set_pointer` → `MediaExtras::hover_at`, instant), the footer label goes Primary on hover, the volume and
mixer slider tracks grow while hovered or dragged (`picker::slider_track`), and with the mixer on the header is
the segmented control (recessed `tab_track::FILL_WHITE` track, raised `CAPSULE_WHITE` segment springing between
halves on `Springs::expand`, instant under Reduce Motion; 12 pt medium sentence-case labels, shown one Primary)
instead of the uppercase captions. Monitors use Phosphor `monitor-fill` (`display` resolves through
`dyn_style::mark`; Segoe TVMonitor / Bluetooth fallbacks in `icons.rs`). The slider now follows the system:
`Event::Audio` refreshes the island when the level or mute changed (not only the device list), and a refused
write snaps back to the system level on release.

TODO: the Bluetooth battery is still never known on Windows. Plan: the endpoint's `PKEY_Device_ContainerId` →
`DeviceInformation::FindAllAsync` (kind `Device`, AQS `System.Devices.ContainerId:="{…}"`, extra property
`{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2` = DEVPKEY_Bluetooth_Battery, a byte 0–100) on the monitor's MTA
thread, at connect and on a slow timer; needs the `Devices_Enumeration` feature in `dyn-win-system` and a real
headset to check which devnode carries the value.

Hand check (Windows, owner): open the picker → hover a device row → soft highlight; hover the volume slider →
the track thickens; "Sound settings" turns brighter on hover and opens Settings › Sound. Mixer on: the header
is two segments, Output raised; click Apps → the raised segment slides right. A monitor output shows the monitor
glyph. Muted output at 80 % → drag to 10 % then 40 % and release → the slider shows 40 % and the speaker is unmuted.

### Hand check (macOS, owner)

1. Play something, open the output picker: volume slider at the top with today's level; drag it → the
   system volume follows (menu-bar Sound agrees), no volume HUD pops.
2. The current output has the blue well; click another row → it becomes blue, audio moves; no checkmark.
3. AirPods (even renamed) show the AirPods glyph and "Bluetooth · NN%" after they connect; the monitors read
   "HDMI" / "DisplayPort" with the monitor glyph.
4. Hover a row → soft highlight; "Sound Settings…" opens System Settings › Sound and closes the picker.
5. Apps view: icons, names, sliders and mute line up with the Output view's columns.
6. VoiceOver: rows read name, type, "Current output"; the slider reads "Output volume, NN%".

## Dev tab (agents, Rex, ports, recent commands) — 2026-12-10, needs a hand check

A fifth island tab (Phosphor `code`, `dyn_style::dev_page::TAB_ICON`) gathers what the developer features
already know in one page, Apple-widget style with Rex's monospaced touches. macOS only (Windows: TODO below).

- **Shared** (`crates/dyn-style/src/dev_page.rs`, tested): `Board` (agents ≤ 6, running ≤ 6, ports ≤ 6, recent 5,
  memory only), `sections()` → rows, `layout` (picker grid: 34 pt rows, 26 pt well, 22 pt caps captions, page =
  content clamped 120–272 pt, then the wheel scrolls a row per step). `Page::Dev` is last in `Page::ALL`;
  `Page::tabs(dev)` lists the shown tabs, so the other four keep their places. `PageState::dev_rows`,
  `MediaChrome::dev_tab`, `TAB_GLYPH_PT` has 5 entries. Config `developer.dev_tab` (default on);
  `Config::dev_tab_shown()` = setting && (Rex || long commands || Agents).
- **Sections** (each only when non-empty): **Agents** (waiting first: accent well + soft accent wash, then working with
  the brand mark and a running clock, then done / error with the status glyph and "6m ago"); **Running** (Rex blocks
  from `RexRunning`, ignored commands left out; the program in mono, block · progress label, clock in tabular digits,
  and a short bar under the clock when the output peek found progress — only for the one block the peek follows);
  **Servers** (`PortOpened` / `PortClosed`; `localhost:5173` over "vite · web", tool logo, **Open** for this Mac's ports
  — action `rex-port-visit:<port>`, the same `rex_ports::parse_port` + `open_url` path, it does not dismiss a card;
  remote `studio-win:3000` has no Open); **Recent** (every admitted, merged command-done ≥ 2 s, shown as a card or
  not: ✓ / ✕ / terminal glyph, the short command in mono, duration trailing, "Finished · 4m ago · api", or the first
  error line in mono when it was read for the card).
- **Clicks** reuse the card paths: Running / Servers rows → `rex-focus:` (as their cards), Recent rows → the card's
  click (`rex-focus:`, `app-activate:`, `dev-open:N` for an error's file). Agent rows have no click (the hooks never
  say which terminal a session runs in) and no hover.
- **Live, no polling**: hooks in `dev.rs` (`on_running`, peek read, `on_port`, `PortClosed`, `clear_rex` /
  `clear_ports`, `show_command`, `finish_failure`) and `agents.rs` (`on_event`, Agents off). The only timer: one
  `dispatch_after(1 s)` re-reading the clocks while the Dev page is on screen and something has a clock; it stops when
  the page is left or the island closes.
- **Badge**: a 6 pt accent dot on the Dev tab while an agent waits; the tab's VoiceOver label then reads "Dev, agent
  waiting".
- **A11y**: each row is one button labelled with its words ("website, Codex, Waiting for you, 0:42, agent waiting");
  Open reads "Open localhost:5173"; the tab is a normal tab button (Tab / Shift-Tab and swipes cycle it via
  `gestures::cycle_page(page, forward, dev)`).
- **Studio** › System › Developer › **Dev tab on the island** (on; greyed while Rex, long commands and Agents are all
  off). Hiding it while on the Dev page goes back to Media.
- **Demo**: `--demo-dev` (fake agents incl. a waiting Codex, two running blocks one with 287/432, a local and a
  remote port, three recent commands incl. a failure with `error[E0308]`), `=end` (scrolled to the bottom),
  `=hover` (a running row hovered), `=empty` (the empty state: "Nothing running" / "Run something in Rex, or start
  Claude Code"). Live events leave the demo board alone.
- Known limits: ports already listening when the island starts are not listed (`PortBoard` seeds silently, as the
  cards); recent commands are lost on quit (by design); progress only for the one block the peek follows.

### Hand-check (macOS, owner)

1. Rex + Agents on: the Dev tab shows after the System tab; Studio toggle off hides it (on the Dev page → Media).
2. Start Claude Code in a project: an Agents row "project / Claude · Working" with a ticking clock; a permission
   request → the row turns accent and moves to the top, the tab gets the dot; answer it → back to working, no dot.
3. `cargo build --release` in a Rex tab: a Running row with `cargo`, the clock, and after ~10 s the bar (peek on);
   click → Rex focuses that block. When it ends, a Recent row with ✓ / ✕ and its duration.
4. With the shell snippet, a failing build in Rex: the Recent row shows the `error[E…]` line; click opens the file
   (as the card).
5. `npm run dev` in Rex: a Servers row `localhost:5173` with Open → the browser opens; Ctrl-C → the row goes.
6. Many rows: the page grows to 272 pt, then the wheel scrolls; the edges fade while more is above / below.
7. Idle CPU with the Dev page closed: 0 %; open on the page: one short redraw per second.
8. VoiceOver: rows read their words; the Dev tab reads "Dev, agent waiting" while one waits.

### Windows — done

Done on Windows (type-checked only): see "Windows: Rex, command cards, ports, peek and the Dev tab" below.

## Windows: Rex, command cards, ports, peek and the Dev tab — 2026-12-10, type-checked only

Branch `worktree-agent-a809f71c3af6cb3fe`. Everything is checked with `bash scripts/check-windows.sh`
(clippy, `x86_64-pc-windows-gnu`); **nothing has run on Windows yet**. Pure logic stays in the shared crates
with tests on the Mac; app-win only adapts.

- **Rex watcher** (`app-win/src/dev.rs`, the Windows half of `app/src/dev.rs`): `dyn_rex::Hub` while
  `developer.rex` is on; the `rex` CLI (`%LOCALAPPDATA%\Programs\Rex\rex.exe` or on `PATH`, must answer
  `rex version`) runs with `CREATE_NO_WINDOW`, never through a shell, always `--autostart=false`. Windows has
  no launch notification for Rex here, so the watcher counts Rex as running from the start and waits out the
  3 s → 60 s back-off while no server answers (one hidden `rex events` attempt per step); a Rex window
  coming to the front (`EVENT_SYSTEM_FOREGROUND` hook on the UI thread) ends the back-off at once
  (`Hub::reconnect_now`, new). `dyn_core::dev::is_rex_exe` / `frontmost_id` make a Rex window in front read
  as Rex (cards hidden only for the block on screen). Running pill, waiting / done / failed cards, the shell
  snippet's report merged with Rex's (`DoneMerger`). Clicks go through `dyn_rex::action::DevAction` (new,
  tested: ids / ports / file tokens are checked when parsed); a click on a Rex card runs `rex focus -s
  <session> <block>` after `AllowSetForegroundWindow` so Rex may come forward. Developer handling moved
  out of `SystemState` (`on_command` is gone).
- **Compact command card** (`app-win/src/command_view.rs`): `dyn_style::dev::command_rects` /
  `live_rects` replace the 380 pt alert for long commands: status glyph, or the tool logo
  (`dyn_style::logo::for_command`, shared mark lookup, only with Studio's "Show brand logos") with the
  status as a badge on its corner, the command in Cascadia Mono, the duration in tabular digits, state and
  place below (or program output in mono), the jump / open hint, the running card's bar. `Activity::command`
  (`CommandLook`) is the new field. Rex status cards keep the alert card (as macOS). A live card's in-place
  update neither bounces nor re-announces.
- **Dev server ports**: the card is a banner (meeting card style) with **Open** on the attention blue
  (`crate::dev::is_port_banner`, target hint `rex-port:<banner id>`), "localhost:5173" over "vite · web", 8 s.
  Open = `ShellExecuteW("open", "http://localhost:<port>/")` with the URL built from the checked `u16` only
  (`DYN_OPEN_DRY_RUN=1` logs instead). A remote host's port has no Open.
- **Remote hosts**: Studio › Developer › Remote hosts is a text field ("studio, attic";
  `rex_hosts::parse_list`, same `valid_label` rules); a host is watched only once `rex hosts --json` lists it
  (`rex_hosts::known_only`: an unknown `-S` name would be probed as an address). Hosts are read off the UI
  thread when the watcher starts and when Rex first connects; the row's description shows them.
- **Peek / progress / first error**: as macOS (`follow_peek`, `read_first_error`), reads through
  `Hub::read_output` on a worker (results hop back with the new `ui::post_from_any`). The running card rests
  after 6 s (hover holds) as a pill whose level bar is the progress. File open: `peek::resolve` (canonical,
  inside the block's pwd, regular file, `OPENABLE` extensions), re-checked on click, then `ShellExecuteW
  "open"` on the path (verbatim `\\?\` prefix dropped: `peek::plain_path`) or `vscode://file/C:/…:line:col`
  with the setting. `peek::pwd_dir` now reads `file:///C:/…`; this PC's name is `%COMPUTERNAME%`.
- **Dev tab** (`app-win/src/dev_page.rs` model glue, `app-win/src/dev_page_view.rs` drawing): fifth tab
  (Phosphor `code`) while `Config::dev_tab_shown()`; the track fits five tabs; a 6 DIP accent dot while an
  agent waits. Sections / rows from `dyn_style::dev_page`; wheel scrolls a row per step; clocks re-read once a
  second only while the page shows. Row clicks: Rex rows focus, ports Open, recent rows as their card.
  Fed by `crate::dev` and the controller's agent events (`answer_agent` now says when a session's last
  request was answered). The `.win` wording that said Rex is missing (`dev.page.hint.win`,
  `dev.page.setting.desc.win`) is gone.
- **Studio › System › Developer** (Windows): Rex terminal, Dev server ports, Remote hosts (text),
  Show live output and errors, Open error files in VS Code (`dev.vscode.desc.win`), the existing long-command
  rows, Dev tab on the island.
- **Debug actions** (`22nd-dynamic-win --action=…`, debug builds): `demo-command[:fail|:progress|:fail-error]`,
  `demo-port[:remote]`, `demo-dev[:empty]`.
- **Known limits**: Narrator reads the island as one element, so Dev rows / Open have no per-row labels and
  the tab's "agent waiting" is not announced; the remote hosts row is a text field, not checkboxes; Rex's
  Windows process names are a guess (`rex.exe`, `rex server.exe`, `rex-server.exe`, `rexserver.exe`): if Rex
  ships another name, only the foreground nudge misses (the back-off still finds it within 60 s).

### Windows hand check (owner)

1. Rex installed and running before the island starts: `tasklist` shows one `rex.exe` child of
   `22nd-dynamic-win.exe` running `events --json --all`, no console window flashes. Rex closed: at most one
   short hidden `rex.exe` per back-off step (≤ 1/min after a few minutes); opening a Rex window connects at once.
2. `cargo build --release` in a Rex tab: the "cargo running" pill; after ~10 s the running card (logo, last
   line, n/m and bar), after 6 s it rests as a pill with a level bar; when done the compact Finished card.
   Hover holds the card. Click focuses the block (Rex comes forward).
3. Shell snippet installed, a failing build in Rex: the Failed card's second line is the `error[E…]` line in
   mono with the document hint; click opens `src\…rs` (VS Code at the line with the setting on). An error
   naming a file outside the block's folder, or a `.ps1` / `.bat`, only focuses the block.
4. A 10 s+ command in Windows Terminal (not Rex) in the background: compact card, no hint; Show brand logos
   off: the status glyph instead of the logo.
5. `npm run dev` in Rex: the port banner "localhost:5173" with Open → default browser at
   `http://localhost:5173/`; Ctrl-C → no card. Studio Dev server ports off: no banner.
6. Remote hosts: type a host Rex lists → one more `rex.exe -S <host> … events` child; a typo → no child; clear
   the field → the child is gone and the host's cards go.
7. A block waiting (OSC 7501 blocked) shows its card unless it is the block on screen with Rex in front.
8. Dev tab: appears after System (Studio toggle hides it; on the Dev page → Media); agents, running, servers
   and recent rows; Claude asking for permission → accent row and the tab dot; wheel scrolls; Open on a port
   row; clicks as the cards. Idle CPU with the island closed: no timers (no clock ticks off the page).
9. Quit the app: no `rex.exe` child left; turning Rex terminal off kills them too.
10. Light / dark and High Contrast: card and page readable; DPI 100 % / 150 %: compact card text fits.

## Hot process alert + camera / mic naming — 2026-12-10, needs a hand check

Two system-awareness features. Shared logic in `dyn_core::hot` / `dyn_core::privacy` (unit-tested),
macOS samplers in `dyn-mac-system` (`procs.rs`, `capture.rs`), the app side in new modules
`app/src/hot.rs` and `app/src/privacy_cue.rs`; island edits are additive (an `Activity::app_icon`
field for the card's well, a `Display::privacy_text` for the dots).

### A. Hot process alert (macOS; Windows TODO)

- **Rule** (`dyn_core::hot::HotWatch`): one process over the CPU line (default 150 % of one core) for
  the sustain window (default 2 min; 10 % hysteresis so jitter does not reset it), or its memory
  (`phys_footprint`, what Activity Monitor shows as Memory) past the line (default 4 GB) → one card.
  Debounce per process **name** (cargo spawns a new `rustc` per crate) and kind: once an hour, sooner
  only at 1.5× the value shown. Nothing is ever killed or signalled.
- **Ignored** (`hot::ignored`, tested): our own pid, kernel_task, launchd, WindowServer, mds / mdworker*,
  backupd*, photoanalysisd, `com.apple.*` agents and other macOS daemons, plus Windows' System / svchost /
  dwm / MsMpEng / SearchIndexer… Developer tools (`hot::is_dev_tool`: rustc, cargo, rust-analyzer,
  node, tsserver, java, docker / qemu-system-*, Xcode, clang, …) are followed first.
- **Sampling** (`procs::HotSampler`, on the existing `dyn-mac-system-worker` loop, only while
  `hot_process.enabled`): a full scan every 30 s (`proc_listallpids` + one `proc_pid_rusage` each,
  `proc_name` only for a process not seen before; ~2 ms for ~600 pids), and every 10 s only the top 6
  candidates (~12 µs). Rusage times are Mach units on Apple silicon (converted with
  `mach_timebase_info`). Other users' processes (root daemons, `_windowserver`) refuse
  `proc_pid_rusage`, which keeps them out too. Off → `Msg::SetHot(None)`, the worker sleeps in `recv`.
- **Card** (alert card, Rex's Blocked status): the app's icon in the well
  (`NSRunningApplication` for the pid, or the app responsible for a helper), else a dev tool's logo
  (`dyn_style::logo`: node, docker, xcodebuild…), else Phosphor `cpu` / `gauge`; the name in the
  monospaced face; "312% CPU · 3 min" / "5.2 GB memory"; **Show** opens Activity Monitor by bundle id
  (`NSWorkspace`, no shell, nothing process-derived passed anywhere; `DYN_OPEN_DRY_RUN` logs) and ×.
  Dwell 8 s, hover holds.
- **Studio** System › Hot processes: toggle (on), CPU above (%, 50–1600), For at least (min, 1–30),
  Memory above (GB, 1–64). Config `hot_process.{enabled,cpu_percent,minutes,memory_gb}`.
- **Idle cost** (release build, fake HOME, non-demo run, idle island, measured 2026-12-10):
  `ps` CPU time over 60 s: alert **off 0.20 s**, **on 0.22 s** (≈ +0.03 % of one core; `top` 0.1–0.4 %).
  The worker wakes every 10 s only while the alert is on.
- Dev: `--demo-hot` (rustc 312 % · 3 min), `=memory` (node, 5.2 GB, Node logo), `=app` (Terminal's icon).
  `cargo test -p dyn-mac-system live_scan -- --ignored --nocapture` prints one real scan (read-only).

### B. Camera / microphone in use — who

The dots (`island.privacy_dots`, orange mic / green camera, beside the compact island) already existed.
New:
- **macOS mic** (`capture::mic_state`): Core Audio process objects (`kAudioHardwarePropertyProcessObjectList`,
  `kAudioProcessPropertyIsRunningInput`, `…PID`, `…BundleID`, macOS 14+) name the apps capturing, with
  listeners on the process list and on each process's running-input (no polling). **Our own mixer taps
  no longer light the mic dot**: they run a private aggregate whose input is the tap (and, for a headset
  output, the headset's mic streams), which made `DeviceIsRunningSomewhere` true. Our pid is skipped,
  our aggregates (UID prefix `mixer::tap::TAG`) are left out of the device fallback, and a device
  running with only our process capturing counts as not in use. Below macOS 14: devices only, unnamed.
- **macOS camera**: CoreMediaIO `kCMIODevicePropertyDeviceIsRunningSomewhere` (listener, as before);
  no public API names the app → "Camera in use".
- **Windows**: the ConsentStore scan now returns the app keys in use (`LastUsedTimeStop == 0`,
  NonPackaged exe still running) → names (`privacy::app_from_consent_key`: `Zoom.exe` → Zoom,
  `Microsoft.WindowsCamera_…` → WindowsCamera), watched with `RegNotifyChangeKeyValue` as before.
- **App**: when a capture starts (or another app joins) a 3 s pill names it (orange mic + "Zoom", green
  camera + "Camera"; `privacy::CueGate`: the state at launch is the baseline, a (device, app) cue
  repeats at most once a minute). The dots carry "Zoom is using the microphone" as tooltip and
  VoiceOver label, and pulse once as they appear — not under Reduce Motion / motion Off / Low Power.
  Studio: the existing "Camera & mic indicators" toggle (on) now has a description and gates the pill too.
- Dev: `--demo-mic` (Zoom), `--demo-cam` (unnamed), both together → two dots. Nothing is opened.
- i18n: `hot.*`, `system.group.hot`, `unit.{min,gb}`, `privacy.*`, `island.privacy_dots.desc`
  (+ `hot.enabled.desc.win`).

### Hand check (macOS, owner)

1. `cargo build` something big (or `yes > /dev/null & yes > /dev/null &`, then kill them): after ~2–2.5 min
   over 150 % one card "rustc · NNN% CPU · N min" (or `yes`); Show opens Activity Monitor and closes the
   card; × closes it; no second card for the same name within the hour unless 1.5× worse.
2. Studio › System › Hot processes: lower "For at least" to 1 min → faster; toggle off → `top -pid` of the
   app shows no 10 s wakeups.
3. Join a call in Zoom / FaceTime: orange dot, a pill "Zoom" for 3 s; hover the dot → "Zoom is using the
   microphone". Camera on → green dot, pill "Camera".
4. Turn the per-app mixer on, turn an app down (a tap is built) with no call running: **no** orange dot.
5. Reduce Motion on: the dots fade in without the pulse.
6. VoiceOver on the dots reads the sentence.

### Windows TODO

- Hot process sampler (Toolhelp32 / `GetProcessTimes` + `PROCESS_MEMORY_COUNTERS_EX.PrivateUsage`,
  Show → `taskmgr`): not built; `Event::HotProcess` is ignored by app-win. The shared rules
  (`dyn_core::hot`, Windows daemons in the ignore list) and the `.win` string are ready.
- Camera / mic names arrive in `PrivacyState` but app-win shows no naming pill or tooltip yet (dots only).
- Nothing here has run on Windows (`check-windows.sh` only).

### Risks

- `kAudioProcessPropertyIsRunningInput` may miss capture that bypasses the HAL; then the device
  fallback shows the dot unnamed (only when someone other than us is a process object running input —
  a device running with no process object at all also counts, unnamed).
- `proc_name` gives the executable name (≤ 32 chars): "Google Chrome Helper (Renderer)" shows as its
  app, Google Chrome, with Chrome's icon.

## Island pages polish (Apple HIG + Rex) — 2026-12-10, needs a hand check

The remaining pages now follow the output picker's language: sentence case, muted secondary text, monospaced
numbers, neutral white-on-translucent controls, an 8 pt grid.

- **One colour rule** (`look::progress_fill`, `toggle_tint`, `eq_tint`, `LYRIC_ACCENT_MIX = 0`): the artwork
  colour is ambient — it stays in the artwork and the compact equalizer. The progress fill, the current lyric
  line, the karaoke fill, shuffle / repeat (Primary on / Tertiary off) and the System bars are neutral white,
  as Control Center's Now Playing.
- **Now playing**: source line in sentence case (`TextRole::Source`, 11 pt Medium Tertiary) after the player's
  16 pt app icon (`Display::source_id`, macOS); transport on a 48 pt pitch (shuffle / repeat on the same);
  the lyric nudge is a compact stepper at the end of the source line (`media::NUDGE*`, 10 pt glyphs, mono
  readout), hidden at rest and revealed with the tab glyphs (top-band hover, the media-header band on
  Windows); a set offset keeps its readout showing, muted. Lyric area 10 pt under the transport, 16 pt above
  the bottom edge (`LYRIC_AREA` 70).
- **Shelf**: empty state = glyph, "Drop files here" (Primary), "Keep files here to drag out or AirDrop later"
  (Secondary; `island.shelf.hint`, `.win` says "share"); `SHELF_EMPTY` 158.
- **Timer**: status as a sentence-case caption (`text::CAPTION`, orange while running / done); five equal 38 pt
  chips on an 8 pt gap (`dyn_style::focus`), the selected one an orange-tinted capsule; chip lengths
  localised (`timer.chip`).
- **System**: names in the caption style, the value's number in Primary mono digits and its detail Secondary
  (`sysmon::value_parts`: "57%  9.2 / 16.0 GB", "82%  Charging" instead of the bolt); 4 pt bars.
- **Compact pills**: activity glyph centred on the media artwork tile, trailing text ending on the
  equalizer's edge (`activity_rects`), `TextRole::Activity` mono digits ("in 2 min", level values).
- **Tab bar**: the trailing buttons pack from the gear on the 32 pt tab pitch — the pin takes the output
  button's place when there is none (`pin_rect(output)`), no hole.
- **VoiceOver**: `accessibility::label` holds `a11y.*` keys (en / vi / zh), read at set time and re-set on a
  language switch (`Island::localize_labels`); to-do §3 item closed.
- Dev: `--demo-reveal` (top band as hovered); `--demo` fills the System page (CPU, RAM, charging battery).

### Hand check (macOS, owner)

1. Play Music / Spotify: the app icon and name lead the source line; progress fill and lyric line white.
2. Hover the tab row or the source line: − 0.0s + fades in at the top right; nudge, leave → it hides; with an
   offset set the "+0.3s" stays, dim.
3. Shelf empty: two lines centred in the dashed zone; vi / zh read fully.
4. Timer: chips 5m … ··· equal, the selected one orange; Vietnamese shows "25p", VoiceOver reads "25 phút".
5. System page: values right aligned, detail grey; bars white.
6. Calendar pill / volume HUD / download ring: glyph centred where the artwork sits, trailing text ends where
   the equalizer ends; countdown digits don't shift.
7. No output device: pin sits right next to the gear; with outputs, pin · output · gear evenly spaced.
8. Size 115 %: all of the above crisp.

### Windows TODO

- Source app icon (no `source_id` icon lookup); the System value's split colour (one `TextSurface` colour).
- Nudge reveal uses the media-header band; not seen on a Windows machine.
- The Dev page's section captions ("AGENTS") still use tracked caps (not touched here).

## Polish wave 2026-12-11 — island

Windows island fixes from `docs/research/2026-12-11-uiux-audit.md` (checked live on Windows). Shared tokens changed, so
the macOS app shifts a little too — type-checked only:

- **Label ramp** (`look::Label`): Secondary 0.60 → 0.72, Tertiary 0.38 → 0.50. Mac: artist, times, source eyebrow,
  inactive tabs and the gear read brighter; check nothing that was meant to recede now competes with the title.
- **Gear rect** (`layout::gear_rect`) moved 8 pt left (362, the last slot of the new trailing track
  `layout::tab_track::trailing`, mirroring the first tab). Mac: gear, output and pin all shift 8 pt left; check hit
  targets and that nothing overlaps. The trailing recessed track itself is drawn on Windows only (Mac lane: draw it
  like the tab track).
- **Activity text rect** (`layout::activity_rects`) now starts after the icon (`ACTIVITY_TEXT_GAP`); Windows
  lead-aligns the label. Mac still right-aligns it inside the wider rect (same look); the audit's gap fix there is to
  lead-align it too.
- New on Windows only (the Mac lane can mirror): glass density floors per shape (`glass::COMPACT_FLOOR` 0.66 /
  `CARD_FLOOR` 0.75), out-before-in Fade text transition, content held until the shape nearly settles
  (`app-win/src/morph.rs::content_hold`), the expanded equalizer trailing the title (`media::EQ`,
  `media::title_with_eq`), a dot under active shuffle / repeat, untitled media resting idle.

## Releases 0.3.5–0.3.10 — 2026-12-11 (launch crash, island style, signing)

- **0.3.5: launch crash fixed.** 0.3.3 and 0.3.4 died at launch (`Library not loaded:
  @rpath/libswift_Concurrency.dylib`, no LC_RPATH): dyn-focus's `cargo:rustc-link-arg`
  never reaches the app binary. `app/build.rs` adds `-rpath /usr/lib/swift`;
  `packaging/bundle.sh` refuses any slice that loads `@rpath` libraries without an LC_RPATH.
- **Island style** (Studio › Island › Style, `island.style`): Auto (notch on a notch
  display, the pill elsewhere), Notch (a display without a notch gets the *menu bar
  island*: a 185 pt notch as tall as its menu bar), Dynamic Island (the pill everywhere).
  A 0.3.6–0.3.7 `menu_bar_island` switch migrates (on → Notch, off → Auto).
- **Menu bar island fixes.** macOS gives clicks in the menu bar strip to the menu bar, and
  sends a false `mouseExited` there: the expanded tab row sits below the menu bar
  (`notch_top_pad`), an exit counts only when the pointer really left
  (`pointer_in_hover_area`), no lyric row hangs below it. Only the notch island skips
  AppKit's menu bar constraint (`input::set_hangs_from_top`).
- **UI audit** (48 states × both styles, `--demo-*` captures): panel 360 pt tall (the
  picker was cut), primary card buttons darken to 4.5:1 under a white label
  (`look::white_label_fill`), notch cards rise 10 pt into the band, notch activity wings
  grow with their text, floating text-only pills and action cards fit their content
  (300–540 pt).
- **Update card** shows "What's new": release notes now lead with feat/fix/perf subjects
  (`release.yml`), `release::first_line` skips the Install section.
- **0.3.10: stable code signature.** Ad-hoc builds made macOS ask for every permission
  after each update. CI signs with the self-signed certificate "22nd Dynamic Self-Signed"
  (secrets `MACOS_CERTIFICATE`, `MACOS_CERTIFICATE_PWD`, `MACOS_SIGNING_IDENTITY`; source
  in `~/.config/22nd-dynamic/codesign/` on the owner's Mac; never regenerate it). The
  release stops without the secrets. Users grant permissions once more on 0.3.10, then
  never again. Still not notarized.

Hand checks still open: the move to 0.3.10 keeps permissions from 0.3.10 to the next
release; mixer and volume drags, card buttons on the menu bar island; Dynamic Island on a
notch MacBook; the Windows list above.
