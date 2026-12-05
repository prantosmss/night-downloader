# Downloads the pinned download component into the app's resources folder.
# This is developer tooling; the app never downloads anything during normal use.
#
# The binary is intentionally not committed. Run this once after cloning:
#   powershell -ExecutionPolicy Bypass -File tools/fetch-engine.ps1
param(
    [string]$Destination = (Join-Path $PSScriptRoot "..\crates\night-app\resources")
)

$ErrorActionPreference = "Stop"
$version = "1.37.0"
$asset = "aria2-1.37.0-win-64bit-build1.zip"
$url = "https://github.com/aria2/aria2/releases/download/release-$version/$asset"
$expectedSha256 = "67D015301EEF0B612191212D564C5BB0A14B5B9C4796B76454276A4D28D9B288"

$work = Join-Path $env:TEMP "night-fetch-engine-$version"
$zip = Join-Path $work $asset
New-Item -ItemType Directory -Force -Path $work, $Destination | Out-Null

Write-Host "Downloading $asset ..."
Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing

$actual = (Get-FileHash -Path $zip -Algorithm SHA256).Hash
if ($actual -ne $expectedSha256) {
    throw "Checksum mismatch for $asset. Expected $expectedSha256, got $actual."
}

$extracted = Join-Path $work "extracted"
Expand-Archive -Path $zip -DestinationPath $extracted -Force
$root = Join-Path $extracted "aria2-$version-win-64bit-build1"

Copy-Item (Join-Path $root "aria2c.exe") (Join-Path $Destination "aria2c.exe") -Force
Copy-Item (Join-Path $root "COPYING") (Join-Path $Destination "COPYING") -Force

Write-Host "Installed aria2c.exe $version to $Destination"
