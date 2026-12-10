# Third-Party Notices

**22nd Dynamic** — Copyright (C) 2026 Trieu Tien Dat <https://tiendat.work>.
Original work by Trieu Tien Dat, licensed under the GNU General Public License v3.0 (see [LICENSE](LICENSE) and
[NOTICE](NOTICE)).

Some parts of 22nd Dynamic adapt code or data from the third-party projects listed in section 1. Those parts remain
under their authors' copyright and their own licences, reproduced below; their licences are compatible with
GPL-3.0, and the combined program is distributed under GPL-3.0. Section 2 thanks the projects that informed the
design. Section 3 covers trademarks and section 4 the Rust crates the build links.

---

## 1. Code and data adapted from third-party projects

### mediaremote-adapter

- Upstream: https://github.com/ungive/mediaremote-adapter (vendored at commit `9e9dcbe4f05e322a35e818c256b3e960c3a74f28`)
- Copyright: `Copyright (c) 2025, Jonas van den Berg and contributors`
- Licence: BSD-3-Clause (full text in [section 5.3](#53-bsd-3-clause))
- Used: bundled unmodified as the macOS now-playing helper
- Where: `crates/dyn-media/vendor/mediaremote-adapter/`; shipped as `22nd Dynamic.app/Contents/Resources/media-helper/`

### MeetingBar

- Upstream: https://github.com/leits/MeetingBar (at commit `c8deee4`)
- Copyright: the upstream `LICENSE` carries no copyright line (the Apache-2.0 appendix is left as the template);
  copyright belongs to the MeetingBar authors. The upstream repository has no `NOTICE` file.
- Licence: Apache-2.0 (full text in [section 5.2](#52-apache-license-20))
- Used: the meeting-provider URL patterns of `MeetingBar/Meetings/MeetingProvider.swift`, the candidate ranking and
  redirect unwrapping (Outlook SafeLinks, Google redirects, Clari) and HTML-notes stripping of
  `MeetingBar/Meetings/MeetingLinkDetector.swift`, and test cases from `MeetingBarLogicTests/MeetingLink*Tests.swift`
- Where: `crates/dyn-core/src/meeting_link.rs`
- **Modified** (Apache-2.0 §4(b)): translated from Swift to Rust and the `regex` crate; lookaheads checked by hand,
  possessive `*+` written as `*`, one back-reference split in two; custom patterns, `authuser` handling and icons
  left out.

### Atoll

- Upstream: https://github.com/Ebullioscopic/Atoll
- Copyright: the upstream `LICENSE` is the plain GPL-3.0 text without a copyright line; copyright belongs to the
  Atoll authors. Upstream `NOTICE`: "This product includes software derived from the boring.notch project, modified
  and adapted for Atoll (DynamicIsland). The boring.notch project is licensed under the GNU General Public License
  v3.0."
- Licence: GPL-3.0 (the same licence as 22nd Dynamic; text in [LICENSE](LICENSE))
- Used: the per-app volume approach of `DynamicIsland/audio/PerAppVolume/AppVolumeTap.swift` (Core Audio process
  tap muted at the source plus a private stacked aggregate device, gain ramp in the IO callback, teardown order)
  and `DynamicIsland/managers/PerAppVolumeManager.swift` (tap only the adjusted apps, helper-process roll-up,
  playing-first ordering, rebuild on output change)
- Where: `crates/dyn-mac-system/src/mixer/mod.rs`, `crates/dyn-mac-system/src/mixer/tap.rs`, `crates/dyn-core/src/mixer.rs`
- Modified: rewritten in Rust with plain C IO procs.

### FineTune

- Upstream: https://github.com/ronitsingh10/FineTune
- Copyright: `Copyright (C) 2026 Ronit Singh`
- Licence: GPL-3.0 (text in [LICENSE](LICENSE))
- Used: `FineTune/Audio/Engine/OrphanedTapCleanup.swift` (destroy aggregate devices a crashed run left behind) and
  `FineTune/Audio/Permission/AudioRecordingPermission.swift` (audio-capture permission through the TCC
  `TCCAccessPreflight` / `TCCAccessRequest` calls)
- Where: `crates/dyn-mac-system/src/mixer/tap.rs`, `crates/dyn-mac-system/src/mixer/permission.rs`
- Modified: rewritten in Rust.

### codex-island

- Upstream: https://github.com/ericjypark/codex-island
- Copyright: `Copyright (c) 2026 Eric Park`
- Licence: MIT (text in [section 5.1](#51-mit-license))
- Used: decoding Claude Code's stored credentials (hex-dumped Keychain secret, `claudeAiOauth` selection), after
  `decodeClaudeKeychainBlob` / `selectClaudeCreds`
- Where: `crates/dyn-core/src/quota.rs` (`parse_claude_credentials`), `crates/dyn-quota/src/sources.rs`

### ccusage

- Upstream: https://github.com/ccusage/ccusage
- Copyright: `Copyright (c) 2025 ryoppippi`
- Licence: MIT (text in [section 5.1](#51-mit-license))
- Used: the 5-hour session-block rules of `identifySessionBlocks` (start floored to the hour, 5-hour length, gap
  rule, active block) and `message.id:requestId` de-duplication
- Where: `crates/dyn-core/src/quota.rs` (`active_block`, `claude_usage_entry`)

### Simple Icons

- Upstream: https://github.com/simple-icons/simple-icons (release 16.40.0)
- Copyright: dedicated to the public domain by its authors under CC0-1.0
- Licence: CC0-1.0 (summary in [section 5.4](#54-cc0-10))
- Used: SVG path data of the `claude`, `googlegemini`, `cursor` and `githubcopilot` icons (AI agents); SVG path
  data and brand colours of the developer-tool logos `vite`, `nextdotjs`, `nuxt`, `astro`, `remix`, `svelte`, `nodedotjs`, `bun`, `python`, `django`, `flask`, `fastapi`, `rubyonrails`, `laravel`, `go`, `docker`, `hugo`, `npm`, `pnpm`, `swift`, `xcode`, `github`, `terraform`, `kubernetes`, `helm`, `gradle`, `cmake`, `uv`, `pytest`, `dotnet`, `composer` (only icons whose own Simple Icons licence is CC0-1.0)
- Where: `crates/dyn-style/src/brand.rs`, `crates/dyn-style/src/logo.rs`

### Phosphor Icons

- Upstream: https://github.com/phosphor-icons/core (tag `v2.0.8`, commit `d42782b2abe747d904b971ccab48b182a1455f86`)
- Copyright: `Copyright (c) 2023 Phosphor Icons`
- Licence: MIT (text in [section 5.1](#51-mit-license))
- Used: SVG path data of `assets/{bold,fill}/*.svg` for `music-note-fill`, `play-fill`, `pause-fill`, `fast-forward-fill`, `rewind-fill`, `shuffle-bold`, `repeat-bold`, `repeat-once-bold`, `speaker-hifi-fill`, `television-simple-bold`, `check-bold`, `headphones-fill`, `speaker-slash-fill`, `speaker-slash-bold`, `speaker-none-fill`, `speaker-low-fill`, `speaker-high-fill`, `sun-fill`, `sun-dim-fill`, `arrow-fat-line-up-fill`, `arrow-fat-line-up-bold`, `usb-bold`, `plugs-bold`, `battery-charging-bold`, `battery-low-bold`, `battery-full-bold`, `battery-empty-bold`, `lightning-fill`, `check-circle-fill`, `x-circle-fill`, `warning-circle-fill`, `warning-fill`, `dots-three-bold`, `terminal-window-bold`, `terminal-window-fill`, `file-text-bold`, `timer-bold`, `tray-bold`, `cpu-bold`, `gear-six-fill`, `push-pin-bold`, `push-pin-fill`, `bell-fill`, `calendar-blank-bold`, `video-camera-fill`, `sparkle-fill`, `code-bold`, `hammer-fill`, `info-bold`, `x-bold`, `arrow-circle-down-bold`, `microphone-fill`, `microphone-slash-fill`, `globe-bold`, `wifi-slash-bold`, `coffee-fill`, `copy-bold`, `folder-bold`, `gauge-bold`, `arrow-counter-clockwise-bold`, `arrow-clockwise-bold`, `arrow-up-right-bold`, `arrow-down-bold`, `download-simple-bold`, `export-bold`, `moon-stars-fill`, `cloud-fill`, `cloud-sun-fill`, `cloud-moon-fill`, `cloud-rain-fill`, `cloud-lightning-fill`, `cloud-snow-fill`, `cloud-fog-fill`
- Where: `crates/dyn-style/src/phosphor.rs`

### lobe-icons (LobeHub)

- Upstream: https://github.com/lobehub/lobe-icons (npm `@lobehub/icons-static-svg` 1.107.0)
- Copyright: `Copyright (c) 2023 LobeHub`
- Licence: MIT (text in [section 5.1](#51-mit-license))
- Used: SVG path data of the `codex` icon
- Where: `crates/dyn-style/src/brand.rs` (`CODEX_PATH`)

---

## 2. Acknowledgements

These projects and documents informed 22nd Dynamic's design, behaviour or knowledge of file formats and APIs. Thank
you to their authors.

- [DynamicRust](https://github.com/AndrewQng/DynamicRust) by AndrewNg (AndrewQng) — Windows media, lyrics, system
  HUD and notification behaviour
- [Crest](https://github.com/andrealo20/crest) by Andrea Loroni, and [Bloom](https://github.com/SehajveerSingh2005/bloom)
  — Windows banners, native flyout handling, one-time-code detection, downloads, Keep Awake
- [boring.notch](https://github.com/TheBoredTeam/boring.notch) by TheBoredTeam — drag detection that opens the Shelf
- [NotchDrop](https://github.com/Lakr233/NotchDrop) by Lakr Aream — hover and haptic pacing
- [deej](https://github.com/omriharel/deej) by Omri Harel — grouping Windows audio sessions per app
- [CodexBar](https://github.com/steipete/CodexBar) by Peter Steinberger — the Claude usage endpoint and its fields
- [claude-island](https://github.com/farouqaldori/claude-island) by Farouq Aldori and
  [CodeIsland](https://github.com/wxtsky/CodeIsland) by wxtsky — the agent hook-bridge approach
- [OpenAI Codex](https://github.com/openai/codex) — the rate-limit event format
- [LRCLIB](https://lrclib.net) and NetEase Cloud Music — lyrics sources
- **Rex** (Superlogical) — interface, motion and status vocabulary
- Apple's Human Interface Guidelines and WWDC sessions — spring presets and geometry

---

## 3. Trademarks

Brand logos and product names (the AI agents' marks and the developer tools' logos on the dev cards) are
trademarks of their owners. They are shown only to identify the tools they
represent, and the logos can be turned off in **Studio › Agents › Show brand logos**. 22nd Dynamic is not
affiliated with or endorsed by Apple, Anthropic, OpenAI, Google, Anysphere, GitHub, Microsoft or Superlogical.
"Dynamic Island" is a trademark of Apple Inc., used here only to describe the style of interface.

---

## 4. Rust crates

The build links the crates below from crates.io (all platforms; generated with
`cargo metadata --format-version 1 | jq -r '.packages[] | select(.source != null) | [.name, .version, .license] | @tsv'`).
Each crate's licence text ships in its source package; for an exhaustive bundle, run `cargo about generate` or
check with `cargo deny check licenses`.

| Crate | Version | Licence (SPDX) |
|---|---|---|
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 |
| aho-corasick | 1.1.5 | Unlicense OR MIT |
| base64 | 0.22.1 | MIT OR Apache-2.0 |
| bitflags | 2.13.2 | MIT OR Apache-2.0 |
| block2 | 0.6.2 | MIT |
| cc | 1.13.0 | MIT OR Apache-2.0 |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 |
| crc32fast | 1.5.6 | MIT OR Apache-2.0 |
| dispatch2 | 0.3.1 | Zlib OR Apache-2.0 OR MIT |
| displaydoc | 0.2.7 | MIT OR Apache-2.0 |
| embed-resource | 3.0.12 | MIT |
| equivalent | 1.0.3 | Apache-2.0 OR MIT |
| errno | 0.3.15 | MIT OR Apache-2.0 |
| fastrand | 2.5.0 | Apache-2.0 OR MIT |
| find-msvc-tools | 0.1.17 | MIT OR Apache-2.0 |
| flate2 | 1.1.11 | MIT OR Apache-2.0 |
| foldhash | 0.2.0 | Zlib |
| form_urlencoded | 1.2.3 | MIT OR Apache-2.0 |
| getrandom | 0.2.17 | MIT OR Apache-2.0 |
| getrandom | 0.4.4 | MIT OR Apache-2.0 |
| hashbrown | 0.17.2 | MIT OR Apache-2.0 |
| icu_collections | 2.4.0 | Unicode-3.0 |
| icu_locale_core | 2.4.0 | Unicode-3.0 |
| icu_normalizer | 2.4.0 | Unicode-3.0 |
| icu_normalizer_data | 2.4.0 | Unicode-3.0 |
| icu_properties | 2.4.0 | Unicode-3.0 |
| icu_properties_data | 2.4.0 | Unicode-3.0 |
| icu_provider | 2.4.0 | Unicode-3.0 |
| idna | 1.1.0 | MIT OR Apache-2.0 |
| idna_adapter | 1.2.2 | Apache-2.0 OR MIT |
| indexmap | 2.14.2 | Apache-2.0 OR MIT |
| itoa | 1.0.19 | MIT OR Apache-2.0 |
| libc | 0.2.191 | MIT OR Apache-2.0 |
| linux-raw-sys | 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| litemap | 0.8.3 | Unicode-3.0 |
| log | 0.4.35 | MIT OR Apache-2.0 |
| memchr | 2.8.4 | Unlicense OR MIT |
| miniz_oxide | 0.9.1 | MIT OR Zlib OR Apache-2.0 |
| objc2 | 0.6.5 | MIT |
| objc2-app-kit | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-cloud-kit | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-core-data | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-core-foundation | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-core-graphics | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-core-image | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-core-text | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-core-video | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-encode | 4.1.0 | MIT |
| objc2-event-kit | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-foundation | 0.3.2 | MIT |
| objc2-io-surface | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-metal | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-quartz-core | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| once_cell | 1.21.4 | MIT OR Apache-2.0 |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 |
| potential_utf | 0.1.6 | Unicode-3.0 |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 |
| quote | 1.0.47 | MIT OR Apache-2.0 |
| r-efi | 7.2.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later |
| regex | 1.13.2 | MIT OR Apache-2.0 |
| regex-automata | 0.4.19 | MIT OR Apache-2.0 |
| regex-syntax | 0.8.12 | MIT OR Apache-2.0 |
| ring | 0.17.14 | Apache-2.0 AND ISC |
| rustc_version | 0.4.1 | MIT OR Apache-2.0 |
| rustix | 1.1.6 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| rustls | 0.23.48 | Apache-2.0 OR ISC OR MIT |
| rustls-pki-types | 1.16.0 | MIT OR Apache-2.0 |
| rustls-webpki | 0.103.17 | ISC |
| semver | 1.0.28 | MIT OR Apache-2.0 |
| serde | 1.0.229 | MIT OR Apache-2.0 |
| serde_core | 1.0.229 | MIT OR Apache-2.0 |
| serde_derive | 1.0.229 | MIT OR Apache-2.0 |
| serde_json | 1.0.157 | MIT OR Apache-2.0 |
| serde_spanned | 1.1.3 | MIT OR Apache-2.0 |
| shlex | 2.0.1 | MIT OR Apache-2.0 |
| simd-adler32 | 0.3.10 | MIT |
| smallvec | 1.16.6 | MIT OR Apache-2.0 |
| stable_deref_trait | 1.2.1 | MIT OR Apache-2.0 |
| subtle | 2.6.1 | BSD-3-Clause |
| syn | 2.0.119 | MIT OR Apache-2.0 |
| syn | 3.0.10 | MIT OR Apache-2.0 |
| synstructure | 0.14.0 | MIT |
| tempfile | 3.27.0 | MIT OR Apache-2.0 |
| tinystr | 0.8.5 | Unicode-3.0 |
| toml | 1.2.3+spec-1.1.0 | MIT OR Apache-2.0 |
| toml_datetime | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 |
| toml_parser | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 |
| toml_writer | 1.2.0+spec-1.1.0 | MIT OR Apache-2.0 |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| unicode-width | 0.2.3 | MIT OR Apache-2.0 |
| untrusted | 0.9.0 | ISC |
| ureq | 2.12.1 | MIT OR Apache-2.0 |
| url | 2.5.9 | MIT OR Apache-2.0 |
| utf_types | 1.0.0 | Apache-2.0 OR MIT |
| utf8_iter | 1.1.0 | Apache-2.0 OR MIT |
| vswhom | 0.1.0 | MIT |
| vswhom-sys | 0.1.3 | MIT |
| wasi | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| webpki-roots | 0.26.11 | CDLA-Permissive-2.0 |
| webpki-roots | 1.0.12 | CDLA-Permissive-2.0 |
| windows | 0.62.2 | MIT OR Apache-2.0 |
| windows_aarch64_gnullvm | 0.52.6 | MIT OR Apache-2.0 |
| windows_aarch64_msvc | 0.52.6 | MIT OR Apache-2.0 |
| windows_i686_gnu | 0.52.6 | MIT OR Apache-2.0 |
| windows_i686_gnullvm | 0.52.6 | MIT OR Apache-2.0 |
| windows_i686_msvc | 0.52.6 | MIT OR Apache-2.0 |
| windows_x86_64_gnu | 0.52.6 | MIT OR Apache-2.0 |
| windows_x86_64_gnullvm | 0.52.6 | MIT OR Apache-2.0 |
| windows_x86_64_msvc | 0.52.6 | MIT OR Apache-2.0 |
| windows-collections | 0.3.2 | MIT OR Apache-2.0 |
| windows-core | 0.62.2 | MIT OR Apache-2.0 |
| windows-future | 0.3.2 | MIT OR Apache-2.0 |
| windows-implement | 0.60.2 | MIT OR Apache-2.0 |
| windows-interface | 0.59.3 | MIT OR Apache-2.0 |
| windows-link | 0.2.1 | MIT OR Apache-2.0 |
| windows-numerics | 0.3.1 | MIT OR Apache-2.0 |
| windows-result | 0.4.1 | MIT OR Apache-2.0 |
| windows-strings | 0.5.1 | MIT OR Apache-2.0 |
| windows-sys | 0.52.0 | MIT OR Apache-2.0 |
| windows-sys | 0.61.2 | MIT OR Apache-2.0 |
| windows-targets | 0.52.6 | MIT OR Apache-2.0 |
| windows-threading | 0.2.1 | MIT OR Apache-2.0 |
| winnow | 1.0.5 | MIT |
| winreg | 0.56.0 | MIT |
| writeable | 0.6.4 | Unicode-3.0 |
| yoke | 0.8.4 | Unicode-3.0 |
| yoke-derive | 0.8.4 | Unicode-3.0 |
| zerofrom | 0.1.8 | Unicode-3.0 |
| zerofrom-derive | 0.1.8 | Unicode-3.0 |
| zeroize | 1.9.2 | Apache-2.0 OR MIT |
| zerotrie | 0.2.5 | Unicode-3.0 |
| zerovec | 0.11.9 | Unicode-3.0 |
| zerovec-derive | 0.11.7 | Unicode-3.0 |
| zlib-rs | 0.6.9 | Zlib |
| zmij | 1.0.23 | MIT |

---

## 5. Licence texts

### 5.1 MIT License

Applies to the codex-island, ccusage, lobe-icons and Phosphor Icons parts listed above, each under its own
copyright line:

```
Copyright (c) 2026 Eric Park
Copyright (c) 2025 ryoppippi
Copyright (c) 2023 LobeHub
Copyright (c) 2023 Phosphor Icons

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### 5.2 Apache License 2.0

Applies to the MeetingBar parts listed above. The files derived from MeetingBar were modified (see section 1).

```
                                 Apache License
                           Version 2.0, January 2004
                        http://www.apache.org/licenses/

   TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION

   1. Definitions.

      "License" shall mean the terms and conditions for use, reproduction,
      and distribution as defined by Sections 1 through 9 of this document.

      "Licensor" shall mean the copyright owner or entity authorized by
      the copyright owner that is granting the License.

      "Legal Entity" shall mean the union of the acting entity and all
      other entities that control, are controlled by, or are under common
      control with that entity. For the purposes of this definition,
      "control" means (i) the power, direct or indirect, to cause the
      direction or management of such entity, whether by contract or
      otherwise, or (ii) ownership of fifty percent (50%) or more of the
      outstanding shares, or (iii) beneficial ownership of such entity.

      "You" (or "Your") shall mean an individual or Legal Entity
      exercising permissions granted by this License.

      "Source" form shall mean the preferred form for making modifications,
      including but not limited to software source code, documentation
      source, and configuration files.

      "Object" form shall mean any form resulting from mechanical
      transformation or translation of a Source form, including but
      not limited to compiled object code, generated documentation,
      and conversions to other media types.

      "Work" shall mean the work of authorship, whether in Source or
      Object form, made available under the License, as indicated by a
      copyright notice that is included in or attached to the work
      (an example is provided in the Appendix below).

      "Derivative Works" shall mean any work, whether in Source or Object
      form, that is based on (or derived from) the Work and for which the
      editorial revisions, annotations, elaborations, or other modifications
      represent, as a whole, an original work of authorship. For the purposes
      of this License, Derivative Works shall not include works that remain
      separable from, or merely link (or bind by name) to the interfaces of,
      the Work and Derivative Works thereof.

      "Contribution" shall mean any work of authorship, including
      the original version of the Work and any modifications or additions
      to that Work or Derivative Works thereof, that is intentionally
      submitted to Licensor for inclusion in the Work by the copyright owner
      or by an individual or Legal Entity authorized to submit on behalf of
      the copyright owner. For the purposes of this definition, "submitted"
      means any form of electronic, verbal, or written communication sent
      to the Licensor or its representatives, including but not limited to
      communication on electronic mailing lists, source code control systems,
      and issue tracking systems that are managed by, or on behalf of, the
      Licensor for the purpose of discussing and improving the Work, but
      excluding communication that is conspicuously marked or otherwise
      designated in writing by the copyright owner as "Not a Contribution."

      "Contributor" shall mean Licensor and any individual or Legal Entity
      on behalf of whom a Contribution has been received by Licensor and
      subsequently incorporated within the Work.

   2. Grant of Copyright License. Subject to the terms and conditions of
      this License, each Contributor hereby grants to You a perpetual,
      worldwide, non-exclusive, no-charge, royalty-free, irrevocable
      copyright license to reproduce, prepare Derivative Works of,
      publicly display, publicly perform, sublicense, and distribute the
      Work and such Derivative Works in Source or Object form.

   3. Grant of Patent License. Subject to the terms and conditions of
      this License, each Contributor hereby grants to You a perpetual,
      worldwide, non-exclusive, no-charge, royalty-free, irrevocable
      (except as stated in this section) patent license to make, have made,
      use, offer to sell, sell, import, and otherwise transfer the Work,
      where such license applies only to those patent claims licensable
      by such Contributor that are necessarily infringed by their
      Contribution(s) alone or by combination of their Contribution(s)
      with the Work to which such Contribution(s) was submitted. If You
      institute patent litigation against any entity (including a
      cross-claim or counterclaim in a lawsuit) alleging that the Work
      or a Contribution incorporated within the Work constitutes direct
      or contributory patent infringement, then any patent licenses
      granted to You under this License for that Work shall terminate
      as of the date such litigation is filed.

   4. Redistribution. You may reproduce and distribute copies of the
      Work or Derivative Works thereof in any medium, with or without
      modifications, and in Source or Object form, provided that You
      meet the following conditions:

      (a) You must give any other recipients of the Work or
          Derivative Works a copy of this License; and

      (b) You must cause any modified files to carry prominent notices
          stating that You changed the files; and

      (c) You must retain, in the Source form of any Derivative Works
          that You distribute, all copyright, patent, trademark, and
          attribution notices from the Source form of the Work,
          excluding those notices that do not pertain to any part of
          the Derivative Works; and

      (d) If the Work includes a "NOTICE" text file as part of its
          distribution, then any Derivative Works that You distribute must
          include a readable copy of the attribution notices contained
          within such NOTICE file, excluding those notices that do not
          pertain to any part of the Derivative Works, in at least one
          of the following places: within a NOTICE text file distributed
          as part of the Derivative Works; within the Source form or
          documentation, if provided along with the Derivative Works; or,
          within a display generated by the Derivative Works, if and
          wherever such third-party notices normally appear. The contents
          of the NOTICE file are for informational purposes only and
          do not modify the License. You may add Your own attribution
          notices within Derivative Works that You distribute, alongside
          or as an addendum to the NOTICE text from the Work, provided
          that such additional attribution notices cannot be construed
          as modifying the License.

      You may add Your own copyright statement to Your modifications and
      may provide additional or different license terms and conditions
      for use, reproduction, or distribution of Your modifications, or
      for any such Derivative Works as a whole, provided Your use,
      reproduction, and distribution of the Work otherwise complies with
      the conditions stated in this License.

   5. Submission of Contributions. Unless You explicitly state otherwise,
      any Contribution intentionally submitted for inclusion in the Work
      by You to the Licensor shall be under the terms and conditions of
      this License, without any additional terms or conditions.
      Notwithstanding the above, nothing herein shall supersede or modify
      the terms of any separate license agreement you may have executed
      with Licensor regarding such Contributions.

   6. Trademarks. This License does not grant permission to use the trade
      names, trademarks, service marks, or product names of the Licensor,
      except as required for reasonable and customary use in describing the
      origin of the Work and reproducing the content of the NOTICE file.

   7. Disclaimer of Warranty. Unless required by applicable law or
      agreed to in writing, Licensor provides the Work (and each
      Contributor provides its Contributions) on an "AS IS" BASIS,
      WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or
      implied, including, without limitation, any warranties or conditions
      of TITLE, NON-INFRINGEMENT, MERCHANTABILITY, or FITNESS FOR A
      PARTICULAR PURPOSE. You are solely responsible for determining the
      appropriateness of using or redistributing the Work and assume any
      risks associated with Your exercise of permissions under this License.

   8. Limitation of Liability. In no event and under no legal theory,
      whether in tort (including negligence), contract, or otherwise,
      unless required by applicable law (such as deliberate and grossly
      negligent acts) or agreed to in writing, shall any Contributor be
      liable to You for damages, including any direct, indirect, special,
      incidental, or consequential damages of any character arising as a
      result of this License or out of the use or inability to use the
      Work (including but not limited to damages for loss of goodwill,
      work stoppage, computer failure or malfunction, or any and all
      other commercial damages or losses), even if such Contributor
      has been advised of the possibility of such damages.

   9. Accepting Warranty or Additional Liability. While redistributing
      the Work or Derivative Works thereof, You may choose to offer,
      and charge a fee for, acceptance of support, warranty, indemnity,
      or other liability obligations and/or rights consistent with this
      License. However, in accepting such obligations, You may act only
      on Your own behalf and on Your sole responsibility, not on behalf
      of any other Contributor, and only if You agree to indemnify,
      defend, and hold each Contributor harmless for any liability
      incurred by, or claims asserted against, such Contributor by reason
      of your accepting any such warranty or additional liability.

   END OF TERMS AND CONDITIONS
```

### 5.3 BSD-3-Clause

Applies to mediaremote-adapter.

```
BSD 3-Clause License

Copyright (c) 2025, Jonas van den Berg and contributors

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
   contributors may be used to endorse or promote products derived from
   this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### 5.4 CC0 1.0

Simple Icons is dedicated to the public domain under the Creative Commons CC0 1.0 Universal Public Domain
Dedication: to the extent possible under law, its authors waived all copyright and related rights in the work. Full
text: https://creativecommons.org/publicdomain/zero/1.0/legalcode

### 5.5 GNU General Public License v3.0

Atoll and FineTune are licensed under GPL-3.0, the same licence as 22nd Dynamic. Its full text is in
[LICENSE](LICENSE).
