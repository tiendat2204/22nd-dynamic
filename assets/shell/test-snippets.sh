#!/usr/bin/env bash
# Checks the zsh / bash snippets against a fake 22nd-notify (no app needed):
# reports with exit code and duration, `$?` and `$_` survive, and an existing
# DEBUG trap keeps running with the user's `$_`.
# Usage: bash assets/shell/test-snippets.sh   (exits non-zero on failure)
set -u
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/22nd-snippets.XXXXXX") || exit 1
tmp=$(cd "$tmp" && pwd)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin"
printf '#!/bin/sh\nprintf "%%s|" "$@" >> "%s/out.txt"; echo >> "%s/out.txt"\n' "$tmp" "$tmp" > "$tmp/bin/22nd-notify"
chmod +x "$tmp/bin/22nd-notify"
fail=0
check() { if grep -qF -- "$2" "$1"; then :; else echo "FAIL: $3 (want '$2' in $(basename "$1"))"; cat "$1" 2>/dev/null; fail=1; fi; }
run() { env -i HOME="$tmp" PATH="$tmp/bin:/usr/bin:/bin" TERM_PROGRAM=Apple_Terminal DYN_NOTIFY_MIN_SECS=1 "$@" >/dev/null 2>&1; sleep 1; }

# bash, with a user DEBUG trap (starship-style) and PROMPT_COMMAND set first.
: > "$tmp/out.txt"
{
    printf '__prev() { echo "prev=$1" >> %s/prev.txt; }\n' "$tmp"
    printf "trap '__prev \"\$_\"' DEBUG\n"
    printf 'PROMPT_COMMAND="echo pc=\\$? >> %s/pc.txt"\n' "$tmp"
    cat "$here/22nd-notify.bash"
    printf 'sleep 1.2\nfalse\necho foo bar >/dev/null\necho "u=$_" >> %s/u.txt\n' "$tmp"
    printf 'mkdir -p %s/mk && cd $_ && pwd >> %s/u.txt\n\n' "$tmp" "$tmp"
} | run bash --norc -i
check "$tmp/out.txt" "command-done|--exit|0|" "bash reports"
check "$tmp/out.txt" "|sleep 1.2|" "bash sends the command line"
check "$tmp/pc.txt" "pc=1" "bash keeps \$? for PROMPT_COMMAND"
check "$tmp/u.txt" "u=bar" "bash keeps \$_"
check "$tmp/u.txt" "$tmp/mk" "bash: mkdir x && cd \$_"
check "$tmp/prev.txt" "prev=bar" "the existing DEBUG trap sees \$_"

# zsh, when installed.
if command -v zsh >/dev/null 2>&1; then
    : > "$tmp/out.txt"
    printf 'source %s/22nd-notify.zsh\nsleep 1.2\nsleep 1.1; false\n\n' "$here" | run zsh -fi
    check "$tmp/out.txt" "command-done|--exit|0|" "zsh reports"
    check "$tmp/out.txt" "command-done|--exit|1|" "zsh exit code"
fi
[ "$fail" = 0 ] && echo "snippets ok"
exit "$fail"
