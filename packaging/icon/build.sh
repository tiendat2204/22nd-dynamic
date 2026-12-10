#!/usr/bin/env bash
# Rebuild every app icon from the hand-written source packaging/icon/AppIcon.svg:
#   packaging/icon/AppIcon-1024.png   master PNG (README, previews)
#   packaging/AppIcon.icns            macOS (16–512 @1x/@2x), copied by packaging/bundle.sh
#   app-win/res/app.ico               Windows (16, 20, 24, 32, 40, 48, 64, 256), embedded by app-win/build.rs
# macOS only (AppKit renders the SVG, iconutil packs the .icns):
#   packaging/icon/build.sh
set -euo pipefail
cd "$(dirname "$0")"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

swiftc -O render.swift -o "$WORK/render"
"$WORK/render" png AppIcon.svg AppIcon-1024.png 1024

SET="$WORK/AppIcon.iconset"
mkdir -p "$SET"
for size in 16 32 128 256 512; do
  "$WORK/render" png AppIcon.svg "$SET/icon_${size}x${size}.png" "$size"
  "$WORK/render" png AppIcon.svg "$SET/icon_${size}x${size}@2x.png" $((size * 2))
done
iconutil -c icns "$SET" -o ../AppIcon.icns
echo "wrote packaging/AppIcon.icns"

"$WORK/render" ico AppIcon.svg ../../app-win/res/app.ico
echo "wrote app-win/res/app.ico"
