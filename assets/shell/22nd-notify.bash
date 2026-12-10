# 22nd Dynamic: "long command finished" for bash. Add to ~/.bashrc (after
# anything else that sets PROMPT_COMMAND or a DEBUG trap; bash-preexec is
# used when it is loaded).
# Each command that ran at least $DYN_NOTIFY_MIN_SECS seconds (default 3) is
# reported to the island through 22nd-notify; the island checks it against
# the ignore list, keeps only its short name, and applies the threshold and
# the "terminal in front" rule from Studio.
# The bridge: $DYN_NOTIFY_BIN (Studio's copy sets it to the one inside the
# app; default `22nd-notify` on PATH).
: "${DYN_NOTIFY_BIN:=22nd-notify}"
if command -v "$DYN_NOTIFY_BIN" >/dev/null 2>&1 && [[ -z ${__dyn_notify_loaded-} ]]; then
  __dyn_notify_loaded=1
  # Microseconds (bash 5: $EPOCHREALTIME; older: whole seconds).
  __dyn_notify_us() {
    if [[ -n ${EPOCHREALTIME-} ]]; then __dyn_notify_now=${EPOCHREALTIME/[.,]/}; else __dyn_notify_now=$((SECONDS * 1000000)); fi
  }
  __dyn_notify_start() {
    __dyn_notify_cmd=$1
    __dyn_notify_us
    __dyn_notify_t0=$__dyn_notify_now
  }
  __dyn_notify_finish() {
    local code=$1
    if [[ -n ${__dyn_notify_t0-} ]]; then
      __dyn_notify_us
      local ms=$(((__dyn_notify_now - __dyn_notify_t0) / 1000))
      if ((ms >= ${DYN_NOTIFY_MIN_SECS:-3} * 1000)); then
        ("$DYN_NOTIFY_BIN" command-done --exit "$code" --duration-ms "$ms" \
          --term "${TERM_PROGRAM-}" --bundle "${__CFBundleIdentifier-}" --rex-block "${REX_BLOCK-}" \
          -- "$__dyn_notify_cmd" >/dev/null 2>&1 &)
      fi
    fi
    unset __dyn_notify_t0 __dyn_notify_cmd
  }
  if [[ -n ${bash_preexec_imported-}${__bp_imported-} ]]; then
    # bash-preexec owns the DEBUG trap and PROMPT_COMMAND: use its hooks.
    __dyn_notify_bp_preexec() { __dyn_notify_start "$1"; }
    __dyn_notify_bp_precmd() { __dyn_notify_finish "$?"; }
    preexec_functions+=(__dyn_notify_bp_preexec)
    precmd_functions+=(__dyn_notify_bp_precmd)
  else
    __dyn_notify_armed=1
    # Called as `__dyn_notify_debug "$_"`: the call's last argument is the
    # user's `$_`, so `$_` is unchanged after the trap (`mkdir x && cd $_`).
    __dyn_notify_debug() {
      local status=$?
      if [[ -n ${__dyn_notify_armed-} && -z ${COMP_LINE-} ]]; then
        case $BASH_COMMAND in
          __dyn_notify_*) ;;
          *) __dyn_notify_armed= ; __dyn_notify_start "$BASH_COMMAND" ;;
        esac
      fi
      return $status
    }
    # Sets $? back to the user's command's status for the rest of PROMPT_COMMAND.
    __dyn_notify_ret() { return "$__dyn_notify_code"; }
    __dyn_notify_prompt() {
      __dyn_notify_finish "$__dyn_notify_code"
      __dyn_notify_armed=1
      return "$__dyn_notify_code"
    }
    # Keep a DEBUG trap set before us: ours runs first, then it (with $? intact).
    # (Read through a file: bash 3.2 shows no traps inside $(…).)
    __dyn_notify_prev=
    if __dyn_notify_tmp=$(mktemp "${TMPDIR:-/tmp}/22nd-notify.XXXXXX" 2>/dev/null); then
      trap -p DEBUG >"$__dyn_notify_tmp" 2>/dev/null
      eval "__dyn_notify_a=($(<"$__dyn_notify_tmp"))"
      rm -f "$__dyn_notify_tmp"
      __dyn_notify_prev=${__dyn_notify_a[2]-}
    fi
    unset __dyn_notify_tmp __dyn_notify_a
    if [[ -n $__dyn_notify_prev ]]; then
      trap "__dyn_notify_debug \"\$_\"; $__dyn_notify_prev" DEBUG
    else
      trap '__dyn_notify_debug "$_"' DEBUG
    fi
    PROMPT_COMMAND="__dyn_notify_code=\$?; __dyn_notify_ret${PROMPT_COMMAND:+; $PROMPT_COMMAND}; __dyn_notify_prompt"
  fi
fi
