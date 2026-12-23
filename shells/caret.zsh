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

__caret_git_branch() {
  local branch
  branch=$(command git symbolic-ref --short HEAD 2>/dev/null || command git rev-parse --short HEAD 2>/dev/null)
  if [[ -n "$branch" ]]; then
    printf '  %%K{53}%%F{176} ⎇ %s %%f%%k' "$branch"
  fi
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

  local arrow_color="114"
  if (( exit_code != 0 )); then
    arrow_color="203"
  fi
  local git_info="$(__caret_git_branch)"
  PROMPT="${leading}"$'%K{236}%F{75} %~ %f%k'"${git_info}"$'\n%F{'"${arrow_color}"$'}❯%f %{\033]133;B\007%}'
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
