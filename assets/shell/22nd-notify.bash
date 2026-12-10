# 22nd Dynamic: "long command finished" for bash. Add to ~/.bashrc (after
# anything else that sets PROMPT_COMMAND or a DEBUG trap).
# Each command that ran at least $DYN_NOTIFY_MIN_SECS seconds (default 3) is
# reported to the island through 22nd-notify; the island applies the
# threshold, ignore list and "terminal in front" rule from Studio.
# 22nd-notify keeps only the command's name (arguments are dropped).
if command -v 22nd-notify >/dev/null 2>&1 && [[ -z ${__dyn_notify_loaded-} ]]; then
  __dyn_notify_loaded=1
  __dyn_notify_armed=1
  # Microseconds (bash 5: $EPOCHREALTIME; older: whole seconds).
  __dyn_notify_us() {
    if [[ -n ${EPOCHREALTIME-} ]]; then __dyn_notify_now=${EPOCHREALTIME/[.,]/}; else __dyn_notify_now=$((SECONDS * 1000000)); fi
  }
  __dyn_notify_debug() {
    [[ -n ${__dyn_notify_armed-} && -z ${COMP_LINE-} ]] || return 0
    case $BASH_COMMAND in __dyn_notify_*) return 0 ;; esac
    __dyn_notify_armed=
    __dyn_notify_cmd=$BASH_COMMAND
    __dyn_notify_us
    __dyn_notify_t0=$__dyn_notify_now
  }
  __dyn_notify_prompt() {
    if [[ -n ${__dyn_notify_t0-} ]]; then
      __dyn_notify_us
      local ms=$(((__dyn_notify_now - __dyn_notify_t0) / 1000))
      if ((ms >= ${DYN_NOTIFY_MIN_SECS:-3} * 1000)); then
        (22nd-notify command-done --exit "$__dyn_notify_code" --duration-ms "$ms" \
          --term "${TERM_PROGRAM-}" --bundle "${__CFBundleIdentifier-}" --rex-block "${REX_BLOCK-}" \
          -- "$__dyn_notify_cmd" >/dev/null 2>&1 &)
      fi
    fi
    unset __dyn_notify_t0 __dyn_notify_cmd
    __dyn_notify_armed=1
  }
  trap '__dyn_notify_debug' DEBUG
  PROMPT_COMMAND="__dyn_notify_code=\$?${PROMPT_COMMAND:+; $PROMPT_COMMAND}; __dyn_notify_prompt"
fi
