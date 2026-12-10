# 22nd Dynamic: "long command finished" for zsh. Add to ~/.zshrc.
# Each command that ran at least $DYN_NOTIFY_MIN_SECS seconds (default 3) is
# reported to the island through 22nd-notify; the island applies the
# threshold, ignore list and "terminal in front" rule from Studio.
# 22nd-notify keeps only the command's name (arguments are dropped).
# The bridge: $DYN_NOTIFY_BIN (Studio's copy sets it to the one inside the
# app; default `22nd-notify` on PATH).
: "${DYN_NOTIFY_BIN:=22nd-notify}"
if { [[ -x $DYN_NOTIFY_BIN ]] || (( $+commands[$DYN_NOTIFY_BIN] )) } && [[ -z ${__dyn_notify_loaded-} ]]; then
  typeset -g __dyn_notify_loaded=1
  zmodload zsh/datetime 2>/dev/null
  autoload -Uz add-zsh-hook
  __dyn_notify_preexec() {
    typeset -g __dyn_notify_cmd=$1 __dyn_notify_t0=$EPOCHREALTIME
  }
  __dyn_notify_precmd() {
    local code=$?
    if [[ -n ${__dyn_notify_t0-} ]]; then
      local -i ms=$(( (EPOCHREALTIME - __dyn_notify_t0) * 1000 ))
      if (( ms >= ${DYN_NOTIFY_MIN_SECS:-3} * 1000 )); then
        "$DYN_NOTIFY_BIN" command-done --exit $code --duration-ms $ms \
          --term "${TERM_PROGRAM-}" --bundle "${__CFBundleIdentifier-}" --rex-block "${REX_BLOCK-}" \
          -- "$__dyn_notify_cmd" &>/dev/null &!
      fi
    fi
    unset __dyn_notify_t0 __dyn_notify_cmd
  }
  add-zsh-hook preexec __dyn_notify_preexec
  add-zsh-hook precmd __dyn_notify_precmd
fi
