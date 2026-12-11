#!/bin/sh
# Builds the now-playing helper used by dyn-media into OUT_DIR.
#
#   helper/build-helper.sh <out-dir>
#
# Produces (the exact set the .app bundle needs in Contents/Resources/media-helper/):
#   <out-dir>/mediaremote-adapter.pl
#   <out-dir>/MediaRemoteAdapter.framework/        (versioned framework, ad-hoc signed)
#   <out-dir>/MediaRemoteAdapterTestClient          (ad-hoc signed)
#   <out-dir>/LICENSE-mediaremote-adapter           (BSD-3-Clause, must ship)
#
# Env: ARCHS (default "arm64 x86_64"), MACOSX_DEPLOYMENT_TARGET (default 11.0),
#      CC (default clang). Always ad-hoc signed here: packaging/bundle.sh signs the
#      shipped copy with the release identity (which may live in a keychain this
#      build script cannot see).
set -eu

OUT=${1:?usage: build-helper.sh <out-dir>}
HERE=$(cd "$(dirname "$0")" && pwd)
SRC="$HERE/../vendor/mediaremote-adapter"
CC=${CC:-clang}
ARCHS=${ARCHS:-"arm64 x86_64"}
MIN=${MACOSX_DEPLOYMENT_TARGET:-11.0}
IDENT=-

ARCH_FLAGS=""
for a in $ARCHS; do ARCH_FLAGS="$ARCH_FLAGS -arch $a"; done

mkdir -p "$OUT"
FW="$OUT/MediaRemoteAdapter.framework"
rm -rf "$FW" "$OUT/MediaRemoteAdapterTestClient"
mkdir -p "$FW/Versions/A/Resources"

# shellcheck disable=SC2086
"$CC" $ARCH_FLAGS -mmacosx-version-min="$MIN" -dynamiclib -O2 \
  -fobjc-arc -fvisibility=default -w \
  -I"$SRC/include" -I"$SRC/src" \
  -install_name @rpath/MediaRemoteAdapter.framework/Versions/A/MediaRemoteAdapter \
  -framework Foundation -framework AppKit -framework UniformTypeIdentifiers \
  "$SRC"/src/adapter/env.m "$SRC"/src/adapter/get.m "$SRC"/src/adapter/globals.m \
  "$SRC"/src/adapter/keys.m "$SRC"/src/adapter/now_playing.m "$SRC"/src/adapter/repeat.m \
  "$SRC"/src/adapter/seek.m "$SRC"/src/adapter/send.m "$SRC"/src/adapter/shuffle.m \
  "$SRC"/src/adapter/speed.m "$SRC"/src/adapter/stream.m "$SRC"/src/adapter/commands.m \
  "$SRC"/src/adapter/test.m "$SRC"/src/private/MediaRemote.m \
  "$SRC"/src/utility/Debounce.m "$SRC"/src/utility/helpers.m \
  -o "$FW/Versions/A/MediaRemoteAdapter"

cat > "$FW/Versions/A/Resources/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>MediaRemoteAdapter</string>
  <key>CFBundleIdentifier</key><string>com.vandenbe.MediaRemoteAdapter</string>
  <key>CFBundleName</key><string>MediaRemoteAdapter</string>
  <key>CFBundlePackageType</key><string>FMWK</string>
  <key>CFBundleShortVersionString</key><string>0.1</string>
  <key>CFBundleVersion</key><string>0.1.0</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
</dict>
</plist>
PLIST

ln -sfn A "$FW/Versions/Current"
ln -sfn Versions/Current/MediaRemoteAdapter "$FW/MediaRemoteAdapter"
ln -sfn Versions/Current/Resources "$FW/Resources"

# shellcheck disable=SC2086
"$CC" $ARCH_FLAGS -mmacosx-version-min="$MIN" -O2 -fobjc-arc -w \
  -I"$SRC/src/test" -framework Foundation -framework MediaPlayer \
  "$SRC"/src/test/main.m "$SRC"/src/test/NowPlayingTest.m \
  -o "$OUT/MediaRemoteAdapterTestClient"

cp "$SRC/bin/mediaremote-adapter.pl" "$OUT/mediaremote-adapter.pl"
cp "$SRC/LICENSE" "$OUT/LICENSE-mediaremote-adapter"

codesign --force --sign "$IDENT" "$FW" >/dev/null 2>&1
codesign --force --sign "$IDENT" "$OUT/MediaRemoteAdapterTestClient" >/dev/null 2>&1
echo "media helper built in $OUT"
