# Caret shell integration for Fish
# Emits OSC 7 (CWD) and OSC 133 (prompt/command lifecycle).
# Source from ~/.config/fish/config.fish: source /path/to/caret/shells/caret.fish

if set -q CARET_SHELL_INTEGRATION
    exit 0
end
set -gx CARET_SHELL_INTEGRATION 1

function __caret_osc7 --on-variable PWD
    printf '\033]7;file://%s%s\007' (hostname) "$PWD"
end

function __caret_prompt_start --on-event fish_prompt
    set -l exit_code $status
    printf '\033]133;D;%d\007' $exit_code
    __caret_osc7
    printf '\033]133;A\007'
end

function __caret_preexec --on-event fish_preexec
    printf '\033]133;C\007'
end

function __caret_postexec --on-event fish_postexec
    set -l exit_code $status
    printf '\033]133;D;%d\007' $exit_code
end
