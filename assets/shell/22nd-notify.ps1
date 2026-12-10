# 22nd Dynamic: "long command finished" for PowerShell (5.1 and 7). Add to $PROFILE.
# Each command that ran at least $env:DYN_NOTIFY_MIN_SECS seconds (default 3)
# is reported to the island through 22nd-notify, started detached (the prompt
# never waits); the island checks it against the ignore list, keeps only its
# short name, and applies the threshold and the "terminal in front" rule.
# The bridge: $env:DYN_NOTIFY_BIN (Studio's copy sets it to the one beside
# the app; default 22nd-notify on PATH).
$__dynNotifyBin = if ($env:DYN_NOTIFY_BIN) { $env:DYN_NOTIFY_BIN } else { '22nd-notify' }
if ((Get-Command $__dynNotifyBin -CommandType Application -ErrorAction SilentlyContinue) -and -not $global:__DynNotifyLoaded) {
    $global:__DynNotifyLoaded = $true
    $global:__DynNotifyExe = (Get-Command $__dynNotifyBin -CommandType Application | Select-Object -First 1).Source
    $global:__DynNotifyPrompt = $function:prompt

    # One Windows command-line argument (CommandLineToArgvW rules).
    function global:__DynNotifyQuote([string]$a) {
        if ($a -ne '' -and $a -notmatch '[\s"]') { return $a }
        $a = $a -replace '(\\*)"', '$1$1\"'
        $a = $a -replace '(\\+)$', '$1$1'
        return '"' + $a + '"'
    }

    function global:prompt {
        # The user's status first, before anything here changes it.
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
                $argv = @('command-done', '--exit', "$exit", '--duration-ms', "$ms", '--term', $term)
                # Windows PowerShell 5.1 drops empty arguments: only pass what is set.
                if ($env:REX_BLOCK) { $argv += @('--rex-block', $env:REX_BLOCK) }
                $argv += @('--', $h.CommandLine)
                try {
                    $si = New-Object System.Diagnostics.ProcessStartInfo
                    $si.FileName = $global:__DynNotifyExe
                    $si.Arguments = ($argv | ForEach-Object { __DynNotifyQuote $_ }) -join ' '
                    $si.UseShellExecute = $false
                    $si.CreateNoWindow = $true
                    $null = [System.Diagnostics.Process]::Start($si) # detached: not waited for
                } catch {}
            }
        }
        # The original prompt sees the user's $? and $LASTEXITCODE.
        $global:LASTEXITCODE = $code
        if (-not $ok) { Write-Error '' -ErrorAction Ignore }
        & $global:__DynNotifyPrompt
    }
}
