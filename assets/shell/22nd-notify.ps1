# 22nd Dynamic: "long command finished" for PowerShell. Add to $PROFILE.
# Each command that ran at least $env:DYN_NOTIFY_MIN_SECS seconds (default 3)
# is reported to the island through 22nd-notify; the island applies the
# threshold, ignore list and "terminal in front" rule from Studio.
# 22nd-notify keeps only the command's name (arguments are dropped).
if ((Get-Command 22nd-notify -ErrorAction SilentlyContinue) -and -not $global:__DynNotifyLoaded) {
    $global:__DynNotifyLoaded = $true
    $global:__DynNotifyPrompt = $function:prompt
    function global:prompt {
        $ok = $?
        $code = $global:LASTEXITCODE
        $h = Get-History -Count 1
        if ($h -and $h.Id -ne $global:__DynNotifyLastId) {
            $global:__DynNotifyLastId = $h.Id
            $ms = [int64]($h.EndExecutionTime - $h.StartExecutionTime).TotalMilliseconds
            $min = if ($env:DYN_NOTIFY_MIN_SECS) { [int]$env:DYN_NOTIFY_MIN_SECS } else { 3 }
            if ($ms -ge $min * 1000) {
                $exit = if ($ok) { 0 } elseif ($code) { $code } else { 1 }
                $term = if ($env:WT_SESSION) { 'WindowsTerminal.exe' } elseif ($env:TERM_PROGRAM -eq 'vscode') { 'Code.exe' } else { "$((Get-Process -Id $PID).ProcessName).exe" }
                $null = & 22nd-notify command-done --exit $exit --duration-ms $ms --term $term --rex-block "$env:REX_BLOCK" -- $h.CommandLine 2>$null
            }
        }
        $global:LASTEXITCODE = $code
        & $global:__DynNotifyPrompt
    }
}
