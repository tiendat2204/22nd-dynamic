#!/usr/bin/env bash
# Build "22nd Dynamic.app" (universal by default).
#   packaging/bundle.sh            → release, universal arm64 + x86_64
#   ARCH=native packaging/bundle.sh → release, host arch only (faster)
#   CODESIGN_IDENTITY="Developer ID Application: …" packaging/bundle.sh
set -euo pipefail
cd "$(dirname "$0")/.."

NAME="22nd Dynamic"
BIN="22nd-dynamic"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
OUT="target/bundle/$NAME.app"
IDENTITY="${CODESIGN_IDENTITY:--}"
# The keychain holding that identity when it is not on the search list (CI's
# temporary keychain).
# (Never an empty array: Bash 3.2 calls "${a[@]}" of one unbound under set -u.)
CS=(--force)
if [[ -n "${CODESIGN_KEYCHAIN:-}" ]]; then CS+=(--keychain "$CODESIGN_KEYCHAIN"); fi

if [[ "${ARCH:-universal}" == "native" ]]; then
  cargo build --release -p twentysecond-dynamic -p dyn-notify
  EXE="target/release/$BIN"
  NOTIFY="target/release/22nd-notify"
else
  rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
  cargo build --release -p twentysecond-dynamic -p dyn-notify --target aarch64-apple-darwin
  cargo build --release -p twentysecond-dynamic -p dyn-notify --target x86_64-apple-darwin
  mkdir -p target/universal
  lipo -create -output "target/universal/$BIN" \
    "target/aarch64-apple-darwin/release/$BIN" "target/x86_64-apple-darwin/release/$BIN"
  lipo -create -output "target/universal/22nd-notify" \
    "target/aarch64-apple-darwin/release/22nd-notify" "target/x86_64-apple-darwin/release/22nd-notify"
  EXE="target/universal/$BIN"
  NOTIFY="target/universal/22nd-notify"
fi

# Media helper built by dyn-media's build.rs (newest one wins).
HELPER="$(find target -path '*release/build/dyn-media*' -type d -name media-helper -print0 2>/dev/null | xargs -0 ls -dt 2>/dev/null | head -1 || true)"
[[ -d "$HELPER" ]] || { echo "media helper not found — build dyn-media first" >&2; exit 1; }

rm -rf "$OUT"
mkdir -p "$OUT/Contents/MacOS" "$OUT/Contents/Resources"
cp "$EXE" "$OUT/Contents/MacOS/$BIN"
# dyld refuses to start a binary that loads @rpath libraries without an LC_RPATH
# (0.3.3 and 0.3.4 shipped like that). Stop here instead of shipping one.
# Check each slice of a universal binary on its own.
archs="$(lipo -archs "$OUT/Contents/MacOS/$BIN")"
[[ -n "$archs" ]] || { echo "lipo found no architectures in $BIN" >&2; exit 1; }
for arch in $archs; do
  libs="$(otool -arch "$arch" -L "$OUT/Contents/MacOS/$BIN")"
  cmds="$(otool -arch "$arch" -l "$OUT/Contents/MacOS/$BIN")"
  if [[ "$libs" == *"@rpath/"* && "$cmds" != *LC_RPATH* ]]; then
    echo "$BIN ($arch) loads @rpath libraries but has no LC_RPATH; it would not launch" >&2
    exit 1
  fi
done
# The AI-agent hook / script bridge; the Studio's Install Hooks points at this path.
cp "$NOTIFY" "$OUT/Contents/MacOS/22nd-notify"
ditto "$HELPER" "$OUT/Contents/Resources/media-helper"
[[ -f packaging/AppIcon.icns ]] && cp packaging/AppIcon.icns "$OUT/Contents/Resources/"
cp LICENSE "$OUT/Contents/Resources/LICENSE"
[[ -f THIRD_PARTY_NOTICES.md ]] && cp THIRD_PARTY_NOTICES.md "$OUT/Contents/Resources/"
[[ -f NOTICE ]] && cp NOTICE "$OUT/Contents/Resources/NOTICE"

cat > "$OUT/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>io.github.tiendat2204.22nd-dynamic</string>
  <key>CFBundleExecutable</key><string>$BIN</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>NSHumanReadableCopyright</key><string>© 2026 Trieu Tien Dat · GPL-3.0</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSBluetoothAlwaysUsageDescription</key><string>Show your AirPods and Bluetooth headphones when they connect.</string>
  <key>NSAppleEventsUsageDescription</key><string>Control music apps and jump to the browser tab that is playing.</string>
  <key>NSAudioCaptureUsageDescription</key><string>Set each app's volume from the island (Per-app volume). Audio is only scaled and played back, never recorded or saved.</string>
  <key>NSCalendarsFullAccessUsageDescription</key><string>Show a countdown to your next meeting and a button to join it. Your calendar stays on this Mac.</string>
</dict>
</plist>
PLIST

# The Focus filter's App Intents metadata (crates/dyn-focus): without
# Contents/Resources/Metadata.appintents the filter never shows in System Settings › Focus.
# Needs full Xcode (appintentsmetadataprocessor). The processor's flags are undocumented
# and change with Xcode: replace the command below with the one captured from a reference
# Xcode build (docs/HANDOFF.md, "Polish wave 2026-12-11 — focus") and keep XCODE_PINNED.
# DYN_FOCUS_SKIP_METADATA=1 skips the step (the app runs; the filter is just not offered).
XCODE_PINNED="${XCODE_PINNED:-}"
CONSTVALS="$(find target -path '*release/build/dyn-focus-*' -name 'DynFocus.swiftconstvalues' -print0 2>/dev/null | xargs -0 ls -t 2>/dev/null | head -1 || true)"
if [[ -n "${DYN_FOCUS_SKIP_METADATA:-}" ]]; then
  echo "warning: DYN_FOCUS_SKIP_METADATA set: no Focus filter metadata" >&2
elif ! xcrun --find appintentsmetadataprocessor >/dev/null 2>&1; then
  echo "warning: appintentsmetadataprocessor not found (needs full Xcode, not just the Command Line Tools):" >&2
  echo "warning: the Focus filter will not appear in System Settings › Focus" >&2
elif [[ -z "$CONSTVALS" ]]; then
  echo "warning: dyn-focus was built as a stub (no DynFocus.swiftconstvalues): no Focus filter" >&2
else
  XCODE_BUILD="$(xcodebuild -version 2>/dev/null | awk '/Build version/ {print $3}')"
  if [[ -n "$XCODE_PINNED" && "$XCODE_BUILD" != "$XCODE_PINNED" ]]; then
    echo "warning: Xcode $XCODE_BUILD, the metadata command was pinned on $XCODE_PINNED: re-capture it if this fails" >&2
  fi
  META_TMP="target/bundle/focus-metadata"
  rm -rf "$META_TMP" && mkdir -p "$META_TMP"
  printf '%s\n' "$PWD/$CONSTVALS" > "$META_TMP/constvalues.list"
  printf '%s\n' "$PWD/crates/dyn-focus/swift/FocusFilter.swift" > "$META_TMP/sources.list"
  : > "$META_TMP/metadata.list"
  : > "$META_TMP/static-metadata.list"
  TOOLCHAIN="$(dirname "$(dirname "$(dirname "$(xcrun --find swiftc)")")")"
  xcrun appintentsmetadataprocessor \
    --toolchain-dir "$TOOLCHAIN" \
    --module-name DynFocus \
    --sdk-root "$(xcrun --sdk macosx --show-sdk-path)" \
    --xcode-version "$XCODE_BUILD" \
    --platform-family macOS \
    --deployment-target 14.0 \
    --bundle-identifier io.github.tiendat2204.22nd-dynamic \
    --output "$OUT/Contents/Resources" \
    --target-triple arm64-apple-macos14.0 \
    --binary-file "$OUT/Contents/MacOS/$BIN" \
    --dependency-file "$META_TMP/deps.d" \
    --stringsdata-file "$META_TMP/ExtractedAppShortcutsMetadata.stringsdata" \
    --source-file-list "$META_TMP/sources.list" \
    --metadata-file-list "$META_TMP/metadata.list" \
    --static-metadata-file-list "$META_TMP/static-metadata.list" \
    --swift-const-vals-list "$META_TMP/constvalues.list" \
    --compile-time-extraction \
    --deployment-aware-processing \
    --force
  # Loud, not silent: a bundle without the metadata ships a filter nobody can add.
  [[ -e "$OUT/Contents/Resources/Metadata.appintents" ]] || {
    echo "error: Metadata.appintents missing after appintentsmetadataprocessor (DYN_FOCUS_SKIP_METADATA=1 to skip)" >&2
    exit 1
  }
fi

# Nested code first, with no entitlements of its own: the media helper's framework and
# executables (signing the app with --deep would stamp the app's entitlements on them).
H="$OUT/Contents/Resources/media-helper"
find "$H" -name '*.framework' -type d -prune -print0 | while IFS= read -r -d '' fw; do
  codesign "${CS[@]}" --options runtime --sign "$IDENTITY" "$fw"
done
find "$H" -type f -not -path '*.framework/*' -print0 | while IFS= read -r -d '' f; do
  if file -b "$f" | grep -q 'Mach-O'; then
    codesign "${CS[@]}" --options runtime --sign "$IDENTITY" "$f"
  fi
done
# The hook / script bridge beside the main executable: no entitlements either (it only
# talks to the app's own socket).
codesign "${CS[@]}" --options runtime --sign "$IDENTITY" "$OUT/Contents/MacOS/22nd-notify"
# Then the app with the entitlements the hardened runtime needs (packaging/entitlements.plist:
# audio input for the mixer, calendars, Apple Events for the browser / music-app scripts).
codesign "${CS[@]}" --options runtime --entitlements packaging/entitlements.plist --sign "$IDENTITY" "$OUT"
echo "built: $OUT"
