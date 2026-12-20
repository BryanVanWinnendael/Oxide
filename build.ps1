# Builds every Oxide app. Each app's installer\build-installer.ps1 runs
# `cargo build --release` and then NSIS, and leaves the executable and the
# Windows setup in <app>\build\windows-amd64; attach the setup to a GitHub
# release from there. Build directories are ignored by Git, but are left in
# place so the installers are easy to find.

param(
  [ValidateSet("windows/amd64")]
  [string]$Platform = "windows/amd64"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$apps = Get-ChildItem $root -Directory -Filter "oxide-*" |
  Where-Object { Test-Path (Join-Path $_.FullName "installer\build-installer.ps1") } |
  Sort-Object { if ($_.Name -eq "oxide-hub") { 0 } else { 1 } }, Name

if (-not $apps) {
  throw "No apps with installer\build-installer.ps1 were found under $root"
}

$target = $Platform.Replace("/", "-")
$installers = @()

foreach ($app in $apps) {
  $build = Join-Path $app.FullName "build"

  # Never let a previous setup become a resource of the next setup.
  Remove-Item $build -Recurse -Force -ErrorAction SilentlyContinue

  "== $($app.Name)"
  # The installer script changes directory; keep ours.
  Push-Location $app.FullName
  try {
    & (Join-Path $app.FullName "installer\build-installer.ps1") | Out-Null
  }
  finally {
    Pop-Location
  }

  $installer = Get-ChildItem (Join-Path $build $target) -Filter "*-setup-*.exe" -ErrorAction SilentlyContinue |
    Select-Object -First 1
  if (-not $installer) {
    throw "No installer was produced for $($app.Name)"
  }
  $installers += $installer
}

""
foreach ($installer in $installers) {
  "Installer: $($installer.FullName)"
}
