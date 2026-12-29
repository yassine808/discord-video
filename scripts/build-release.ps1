# Builds the standalone desktop executable:
#   release\Discord-Video-<version>.exe
#
# By default ffmpeg/ffprobe from recovery\tools\ff are embedded in the exe and
# extracted on the first use, so the app launches immediately and works on
# machines without ffmpeg installed. Pass -NoBundle to build a smaller exe that
# uses ffmpeg from the checkout / PATH.
param(
    [switch]$NoBundle
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$manifest = Get-Content (Join-Path $root "Cargo.toml") -Raw
if ($manifest -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
    throw "Could not read the package version from Cargo.toml"
}
$version = $Matches[1]

$cargoArgs = @("build", "--release", "--bin", "discord-video-desktop")
if (-not $NoBundle) {
    $cargoArgs += "--features"
    $cargoArgs += "bundle-ffmpeg"
}

& cargo @cargoArgs
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}

$releaseDir = Join-Path $root "release"
New-Item -ItemType Directory -Force -Path $releaseDir | Out-Null
$target = Join-Path $releaseDir "Discord-Video-$version.exe"
Copy-Item (Join-Path $root "target\release\discord-video-desktop.exe") $target -Force
Write-Host "Built $target"
