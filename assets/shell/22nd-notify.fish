# 22nd Dynamic: "long command finished" for fish. Save as
# ~/.config/fish/conf.d/22nd-notify.fish.
# Each command that ran at least $DYN_NOTIFY_MIN_SECS seconds (default 3) is
# reported to the island through 22nd-notify; the island applies the
# threshold, ignore list and "terminal in front" rule from Studio.
# 22nd-notify keeps only the command's name (arguments are dropped).
# The bridge: $DYN_NOTIFY_BIN (Studio's copy sets it to the one inside the
# app; default `22nd-notify` on PATH).
set -q DYN_NOTIFY_BIN; or set -g DYN_NOTIFY_BIN 22nd-notify
if type -q $DYN_NOTIFY_BIN; and not set -q __dyn_notify_loaded
    set -g __dyn_notify_loaded 1
    function __dyn_notify_postexec --on-event fish_postexec
        set -l code $status
        set -l min 3
        set -q DYN_NOTIFY_MIN_SECS; and set min $DYN_NOTIFY_MIN_SECS
        if test "$CMD_DURATION" -ge (math "$min * 1000")
            $DYN_NOTIFY_BIN command-done --exit $code --duration-ms $CMD_DURATION \
                --term "$TERM_PROGRAM" --bundle "$__CFBundleIdentifier" --rex-block "$REX_BLOCK" \
                -- $argv[1] >/dev/null 2>&1 &
            disown 2>/dev/null
        end
    end
end
