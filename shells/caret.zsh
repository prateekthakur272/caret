# Caret shell integration for Zsh (emulator-managed, zero external plugins required)
# Emits OSC 7 (CWD) and OSC 133 (prompt/command lifecycle) and provides a clean minimal prompt.

[[ -n "${CARET_SHELL_INTEGRATION:-}" ]] && return
export CARET_SHELL_INTEGRATION=1

__caret_osc7() {
  local pwd_url="${PWD}"
  # Percent-encode spaces for valid OSC 7 file:// URI
  pwd_url="${pwd_url// /%20}"
  printf '\033]7;file://%s%s\007' "${HOST:-localhost}" "${pwd_url}"
}

__caret_first_prompt=1

__caret_precmd() {
  local exit_code=$?
  printf '\033]133;D;%d\007' "${exit_code}"
  __caret_osc7
  printf '\033]133;A\007'

  local leading=""
  if (( __caret_first_prompt == 0 )); then
    leading=$'\n'
  fi
  __caret_first_prompt=0

  # Path and git details live in the pane header, so the prompt is just the caret.
  local arrow_color="green"
  if (( exit_code != 0 )); then
    arrow_color="red"
  fi
  PROMPT="${leading}"$'%F{'"${arrow_color}"$'}❯%f %{\033]133;B\007%}'
}

__caret_preexec() {
  printf '\033]133;C\007'
}

setopt PROMPT_SUBST
unsetopt PROMPT_SP
PROMPT_EOL_MARK=""
autoload -Uz add-zsh-hook
add-zsh-hook precmd __caret_precmd
add-zsh-hook preexec __caret_preexec
