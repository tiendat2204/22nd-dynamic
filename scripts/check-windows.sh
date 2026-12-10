#!/usr/bin/env bash
# Type-check (and lint) the Windows crates from macOS/Linux.
#
# Cross-checks the `x86_64-pc-windows-gnu` target without linking: zig stands
# in as the C compiler for crates with C code (ring, via ureq). The GNU target
# is used on purpose: app-win/build.rs skips the manifest/icon resource there
# (it needs rc.exe, MSVC only), so no Windows SDK is required.
# Limitation: MSVC-only code paths (resource embedding, link args) are not
# exercised; the real MSVC build is verified by CI / on a Windows machine.
#
# Usage: scripts/check-windows.sh [clippy|check]   (default: clippy)
# Needs: rustup target add x86_64-pc-windows-gnu; `pip install --user ziglang` (or zig on PATH).
set -euo pipefail

mode="${1:-clippy}"
cd "$(dirname "$0")/.."

zig=""
if command -v zig >/dev/null 2>&1; then
    zig="$(command -v zig)"
else
    for py in python3 python; do
        if command -v "$py" >/dev/null 2>&1; then
            dir="$("$py" -c 'import os, ziglang; print(os.path.dirname(ziglang.__file__))' 2>/dev/null || true)"
            if [[ -n "$dir" && -f "$dir/zig" ]]; then zig="$dir/zig"; break; fi
        fi
    done
fi
if [[ -z "$zig" ]]; then
    echo "check-windows: zig not found (install zig, or: pip install --user ziglang)" >&2
    exit 1
fi

shim="${XDG_CACHE_HOME:-$HOME/.cache}/22nd-dynamic/zigcc-win"
mkdir -p "$shim"
chmod 700 "$shim" 2>/dev/null || true
cat > "$shim/zcc" <<SH
#!/usr/bin/env python3
import subprocess, sys
ZIG = r"""$zig"""
out = [a for a in sys.argv[1:] if not a.startswith("--target=")]
sys.exit(subprocess.call([ZIG, "cc", "-target", "x86_64-windows-gnu"] + out))
SH
printf '#!/bin/sh\nexec "%s" ar "$@"\n' "$zig" > "$shim/zar"
chmod +x "$shim/zcc" "$shim/zar"

export DYN_MEDIA_SKIP_HELPER_BUILD=1
export CC_x86_64_pc_windows_gnu="$shim/zcc"
export AR_x86_64_pc_windows_gnu="$shim/zar"

pkgs=(-p app-win -p dyn-win-media -p dyn-win-system -p dyn-win-studio -p dyn-ipc -p dyn-notify)
target=(--target x86_64-pc-windows-gnu --all-targets)
if [[ "$mode" == "check" ]]; then
    cargo check "${pkgs[@]}" "${target[@]}"
else
    cargo clippy "${pkgs[@]}" "${target[@]}" -- -D warnings
fi
