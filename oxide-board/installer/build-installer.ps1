# Builds the release executable and the Windows installer into
# build\windows-amd64. NSIS comes from PATH, a standard install, or the copy
# mygo downloads.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
# cargo reports progress on stderr, which PowerShell 5.1 turns into errors
# under 'Stop' when the output is captured.
$ErrorActionPreference = 'Continue'
cargo build --release
$ErrorActionPreference = 'Stop'
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
$nsis = @(
  (Get-Command makensis -ErrorAction SilentlyContinue).Source,
  "${env:ProgramFiles(x86)}\NSIS\makensis.exe",
  "$env:ProgramFiles\NSIS\makensis.exe",
  (Get-ChildItem "$env:LOCALAPPDATA\mygo\nsis-*\makensis.exe" -ErrorAction SilentlyContinue | Select-Object -Last 1).FullName
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $nsis) { throw 'makensis not found: install NSIS from https://nsis.sourceforge.io' }
New-Item -ItemType Directory -Force build\windows-amd64 | Out-Null
& $nsis -V2 "-DVERSION=$version" (Join-Path $PWD installer\oxide-board.nsi)
if ($LASTEXITCODE -ne 0) { throw 'makensis failed' }
Copy-Item target\release\oxide-board.exe build\windows-amd64\oxide-board.exe -Force
Get-ChildItem build\windows-amd64