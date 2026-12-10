#!/usr/bin/env bash
# Sign release files for the in-app updater: writes <file>.minisig next to each.
#   packaging/sign-update.sh target/22nd-Dynamic-0.3.0.dmg [more files…]
#
# The secret key (minisign format, unencrypted) is never in the repository. It is read from,
# in order:
#   UPDATE_SIGNING_KEY_B64   the key file, base64-encoded (CI: the repo secret of that name)
#   UPDATE_SIGNING_KEY       a path to the key file
#   ~/.config/22nd-dynamic/update-signing/minisign.key   (the owner's machine, mode 0600)
# The public half is compiled into the app (crates/dyn-update/update-signing.pub).
#
# Signs with the `minisign` CLI when installed, else with the repo's own tool
# (`cargo run -p dyn-update --example update-sign`). Then checks every signature against the
# app's compiled-in public key, so a wrong key fails here, not on users' machines.
# Exit 3: no key available (callers decide whether that is fatal).
set -euo pipefail
cd "$(dirname "$0")/.."

[[ $# -ge 1 ]] || { echo "usage: $0 <file>..." >&2; exit 2; }
for f in "$@"; do
  [[ -f "$f" ]] || { echo "sign-update: no such file: $f" >&2; exit 2; }
done

umask 077
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

KEY=""
if [[ -n "${UPDATE_SIGNING_KEY_B64:-}" ]]; then
  KEY="$WORK/minisign.key"
  printf '%s' "$UPDATE_SIGNING_KEY_B64" | base64 --decode > "$KEY" 2>/dev/null \
    || printf '%s' "$UPDATE_SIGNING_KEY_B64" | base64 -D > "$KEY"
elif [[ -n "${UPDATE_SIGNING_KEY:-}" ]]; then
  KEY="$UPDATE_SIGNING_KEY"
elif [[ -f "$HOME/.config/22nd-dynamic/update-signing/minisign.key" ]]; then
  KEY="$HOME/.config/22nd-dynamic/update-signing/minisign.key"
fi
if [[ -z "$KEY" || ! -s "$KEY" ]]; then
  echo "sign-update: no signing key (UPDATE_SIGNING_KEY_B64 / UPDATE_SIGNING_KEY / ~/.config/22nd-dynamic/update-signing/minisign.key)" >&2
  exit 3
fi

TOOL=(cargo run -q --release -p dyn-update --example update-sign --)
for f in "$@"; do
  rm -f "$f.minisig"
  if command -v minisign >/dev/null 2>&1; then
    # Default trusted comment: "timestamp:<t>\tfile:<name>\thashed" (the app checks file:).
    minisign -S -s "$KEY" -m "$f" -x "$f.minisig" </dev/null >/dev/null
    echo "signed: $f.minisig"
  else
    "${TOOL[@]}" sign "$KEY" "$f"
  fi
done

"${TOOL[@]}" verify "$@"
