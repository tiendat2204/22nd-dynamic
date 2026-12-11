#!/usr/bin/env bash
# Build "22nd Dynamic.app" and wrap it in a compressed DMG with an /Applications link.
#   packaging/make-dmg.sh               → universal build → target/22nd-Dynamic-<version>.dmg
#   ARCH=native packaging/make-dmg.sh   → host arch only (faster, local testing)
#   SKIP_BUILD=1 packaging/make-dmg.sh  → reuse an existing target/bundle/*.app
# Env passed through to bundle.sh: ARCH, CODESIGN_IDENTITY, CODESIGN_KEYCHAIN.
set -euo pipefail
cd "$(dirname "$0")/.."

NAME="22nd Dynamic"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
APP="target/bundle/$NAME.app"
DMG="target/22nd-Dynamic-$VERSION.dmg"

[[ "${SKIP_BUILD:-0}" == "1" ]] || packaging/bundle.sh
[[ -d "$APP" ]] || { echo "missing $APP" >&2; exit 1; }

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
ditto "$APP" "$STAGE/$NAME.app"
ln -s /Applications "$STAGE/Applications"

rm -f "$DMG"
hdiutil create -volname "$NAME" -srcfolder "$STAGE" -fs HFS+ -format UDZO \
  -imagekey zlib-level=9 -ov "$DMG" >/dev/null

# Sign the DMG too when a real identity is given (ad-hoc signing a DMG is pointless).
if [[ -n "${CODESIGN_IDENTITY:-}" && "${CODESIGN_IDENTITY}" != "-" ]]; then
  codesign --force ${CODESIGN_KEYCHAIN:+--keychain "$CODESIGN_KEYCHAIN"} --sign "$CODESIGN_IDENTITY" "$DMG"
fi

echo "built: $DMG ($(du -h "$DMG" | cut -f1 | tr -d ' '))"

# In-app updater signature (<dmg>.minisig) when a signing key is available
# (packaging/sign-update.sh); skipped otherwise — CI signs in its publish job.
set +e
packaging/sign-update.sh "$DMG"
status=$?
set -e
if [[ $status -eq 3 ]]; then
  echo "note: no update signing key; $DMG.minisig not written (the updater will refuse this DMG)"
elif [[ $status -ne 0 ]]; then
  exit "$status"
fi
