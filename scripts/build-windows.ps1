<#
.SYNOPSIS
    Build 22nd Dynamic for Windows and package it as a zip.

.DESCRIPTION
    1. cargo build -p app-win -p dyn-notify --release
    2. dist\22nd Dynamic\22nd Dynamic.exe  (+ LICENSE, NOTICE, THIRD_PARTY_NOTICES.md, README.md)
    3. dist\22nd-Dynamic-windows-x64-<version>.zip  (the folder above, one top-level directory)

    The version is read from the app-win crate (workspace version).

.PARAMETER SkipBuild
    Package the existing target\release\22nd-dynamic-win.exe without running cargo.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
#>
[CmdletBinding()]
param(
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

$root = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $root

function Invoke-Native {
    param([string]$What, [scriptblock]$Command)
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "$What failed (exit code $LASTEXITCODE)" }
}

# ---- build
if (-not $SkipBuild) {
    Invoke-Native 'cargo build' { cargo build -p app-win -p dyn-notify --release }
}

# ---- version + target dir (respects CARGO_TARGET_DIR)
$metaJson = & cargo metadata --no-deps --format-version 1
if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed (exit code $LASTEXITCODE)" }
$meta = ($metaJson -join "`n") | ConvertFrom-Json
$version = ($meta.packages | Where-Object { $_.name -eq 'app-win' }).version
if (-not $version) { throw 'could not read the app-win version from cargo metadata' }
$targetDir = $meta.target_directory

$exe = Join-Path $targetDir 'release\22nd-dynamic-win.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    throw "missing $exe - run without -SkipBuild"
}

# ---- stage dist\22nd Dynamic\
$dist = Join-Path $root 'dist'
$stage = Join-Path $dist '22nd Dynamic'
$zip = Join-Path $dist "22nd-Dynamic-windows-x64-$version.zip"
if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
New-Item -ItemType Directory -Path $stage -Force | Out-Null
Copy-Item -LiteralPath $exe -Destination (Join-Path $stage '22nd Dynamic.exe')
# The AI-agent hook / script bridge (Studio > Agents > Install Hooks points at it).
$notify = Join-Path $targetDir 'release\22nd-notify.exe'
if (Test-Path -LiteralPath $notify) { Copy-Item -LiteralPath $notify -Destination $stage }
foreach ($doc in 'LICENSE', 'NOTICE', 'THIRD_PARTY_NOTICES.md', 'README.md') {
    Copy-Item -LiteralPath (Join-Path $root $doc) -Destination $stage
}

# ---- zip (entries use '/' separators and a single top-level folder)
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
$archive = [System.IO.Compression.ZipFile]::Open($zip, [System.IO.Compression.ZipArchiveMode]::Create)
try {
    foreach ($file in Get-ChildItem -LiteralPath $stage -File -Recurse) {
        $rel = $file.FullName.Substring($dist.Length).TrimStart('\', '/') -replace '\\', '/'
        [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
            $archive, $file.FullName, $rel, [System.IO.Compression.CompressionLevel]::Optimal)
    }
}
finally {
    $archive.Dispose()
}

$sizeMb = [math]::Round((Get-Item -LiteralPath $exe).Length / 1MB, 2)
$zipMb = [math]::Round((Get-Item -LiteralPath $zip).Length / 1MB, 2)
Write-Host "exe: $sizeMb MiB    zip: $zipMb MiB"
Write-Host "folder: $stage"
Write-Host "zip:    $zip"
