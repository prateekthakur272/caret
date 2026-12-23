# Caret shell integration for PowerShell
# Emits OSC 7 (CWD) and OSC 133 (prompt/command lifecycle).
# Dot-source from $PROFILE: . /path/to/caret/shells/caret.ps1

if ($env:CARET_SHELL_INTEGRATION) { return }
$env:CARET_SHELL_INTEGRATION = "1"

$global:__caret_orig_prompt = $function:prompt

function global:prompt {
    $exitCode = if ($LASTEXITCODE) { $LASTEXITCODE } else { 0 }
    $esc = [char]27
    $bel = [char]7
    $cwd = $ExecutionContext.SessionState.Path.CurrentFileSystemLocation.ProviderPath
    $out = "${esc}]133;D;${exitCode}${bel}"
    $out += "${esc}]7;file://$($env:COMPUTERNAME)/$($cwd -replace '\\','/')${bel}"
    $out += "${esc}]133;A${bel}"
    $out += (& $global:__caret_orig_prompt)
    $out += "${esc}]133;B${bel}"
    return $out
}
