#!/usr/bin/env bash
# Type-check (and lint) the whole workspace for macOS.
#
# On a Mac this is plain `cargo clippy`. On Windows/Linux it cross-checks the
# `aarch64-apple-darwin` target without linking: zig stands in as the C
# compiler for crates with C code (ring), and the media helper and Focus
# filter (Swift) builds are skipped. The app still has to be run on a Mac.
#
# Usage: scripts/check-macos.sh [clippy|check]   (default: clippy)
# Needs: rustup target add aarch64-apple-darwin; zig on PATH or `pip install ziglang`.
set -euo pipefail

mode="${1:-clippy}"
cd "$(dirname "$0")/.."

if [[ "$(uname -s)" == "Darwin" ]]; then
    if [[ "$mode" == "check" ]]; then
        exec cargo check --workspace --all-targets
    fi
    exec cargo clippy --workspace --all-targets -- -D warnings
fi

# ---- locate zig
zig=""
if command -v zig >/dev/null 2>&1; then
    zig="$(command -v zig)"
else
    for py in python python3 py; do
        if command -v "$py" >/dev/null 2>&1; then
            dir="$("$py" -c 'import os, ziglang; print(os.path.dirname(ziglang.__file__))' 2>/dev/null || true)"
            dir="${dir//$'\r'/}"
            if [[ -n "$dir" ]]; then
                for name in zig.exe zig; do
                    if [[ -f "$dir/$name" ]]; then zig="$dir/$name"; break 2; fi
                done
            fi
        fi
    done
fi
if [[ -z "$zig" ]]; then
    echo "check-macos: zig not found (install zig, or: pip install ziglang)" >&2
    exit 1
fi

# ---- C compiler / archiver shims for cc-rs
# Per-user cache dir, not a shared /tmp path (no symlink tricks by other users).
# The path stays the same between runs so cargo doesn't rebuild C crates every time.
shim="${XDG_CACHE_HOME:-$HOME/.cache}/22nd-dynamic/zigcc"
mkdir -p "$shim"
chmod 700 "$shim" 2>/dev/null || true
py="$(command -v python || command -v python3 || command -v py)"
cat > "$shim/zcc.py" <<EOF
import subprocess, sys
ZIG = r"""$zig"""
out, skip = [], False
for a in sys.argv[1:]:
    if skip:
        skip = False
        continue
    if a in ("-arch", "-target"):
        skip = True
        continue
    if a.startswith("--target=") or a.startswith("-mmacosx-version-min"):
        continue
    out.append(a)
sys.exit(subprocess.call([ZIG, "cc", "-target", "aarch64-macos"] + out))
EOF

case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*)
        to_win() { cygpath -w "$1"; }
        printf '@echo off\r\n"%s" "%s" %%*\r\n' "$(to_win "$py")" "$(to_win "$shim/zcc.py")" > "$shim/zcc.cmd"
        printf '@echo off\r\n"%s" ar %%*\r\n' "$(to_win "$zig")" > "$shim/zar.cmd"
        cc="$shim/zcc.cmd"
        ar="$shim/zar.cmd"
        ;;
    *)
        printf '#!/bin/sh\nexec "%s" "%s" "$@"\n' "$py" "$shim/zcc.py" > "$shim/zcc"
        printf '#!/bin/sh\nexec "%s" ar "$@"\n' "$zig" > "$shim/zar"
        chmod +x "$shim/zcc" "$shim/zar"
        cc="$shim/zcc"
        ar="$shim/zar"
        ;;
esac

export DYN_MEDIA_SKIP_HELPER_BUILD=1
# No swiftc here: dyn-focus builds its Rust stub (the Focus filter needs a Mac build).
export DYN_FOCUS_SKIP_SWIFT_BUILD=1
export CC_aarch64_apple_darwin="$cc"
export AR_aarch64_apple_darwin="$ar"

target=(--workspace --all-targets --target aarch64-apple-darwin)
if [[ "$mode" == "check" ]]; then
    cargo check "${target[@]}"
else
    cargo clippy "${target[@]}" -- -D warnings
fi
