#!/usr/bin/env bash
# Render the icon and pack packaging/AppIcon.icns (16–1024, @1x/@2x).
#   packaging/icon/build-icns.sh
set -euo pipefail
cd "$(dirname "$0")"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

swift make-icon.swift "$WORK/master.png"
cp "$WORK/master.png" AppIcon-1024.png

SET="$WORK/AppIcon.iconset"
mkdir -p "$SET"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$WORK/master.png" --out "$SET/icon_${size}x${size}.png" >/dev/null
  d=$((size * 2))
  sips -z "$d" "$d" "$WORK/master.png" --out "$SET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$SET" -o ../AppIcon.icns
echo "wrote packaging/AppIcon.icns"
