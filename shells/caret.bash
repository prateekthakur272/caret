# Caret shell integration for Bash
# Emits OSC 7 (CWD) and OSC 133 (prompt/command lifecycle).
# Source from ~/.bashrc: source /path/to/caret/shells/caret.bash

[[ -n "${CARET_SHELL_INTEGRATION:-}" ]] && return
export CARET_SHELL_INTEGRATION=1

__caret_osc7() {
  printf '\033]7;file://%s%s\007' "${HOSTNAME:-localhost}" "${PWD}"
}

__caret_prompt_command() {
  local exit_code=$?
  printf '\033]133;D;%d\007' "${exit_code}"
  __caret_osc7
  printf '\033]133;A\007'
}

if [[ -z "${PROMPT_COMMAND:-}" ]]; then
  PROMPT_COMMAND="__caret_prompt_command"
else
  PROMPT_COMMAND="__caret_prompt_command;${PROMPT_COMMAND}"
fi

PS1="${PS1}\[\033]133;B\007\]"
