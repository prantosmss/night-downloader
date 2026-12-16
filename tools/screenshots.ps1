# Regenerates the public screenshots from the real app.
#
# The app renders at SLINT_SCALE_FACTOR (2x, or 3x for the hero), writes one
# raw RGBA frame, and this script crops it and encodes lossless PNG and WebP.
# Every run uses a throwaway profile, so no real settings, paths or account
# names can appear in an image.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File tools/screenshots.ps1
#   powershell -ExecutionPolicy Bypass -File tools/screenshots.ps1 -Only 01,03
#   powershell -ExecutionPolicy Bypass -File tools/screenshots.ps1 -SkipBuild
#
# Output: docs/screenshots/NN-name-dark.png|.webp and -light variants.
# 07 is a single dark/light pair with a transparent gap.

[CmdletBinding()]
param(
    [string]$OutDir = '',
    [switch]$SkipBuild,
    [string[]]$Only = @(),
    [switch]$KeepWork
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
# powershell -File may hand "03,04" over as one string, and an unquoted
# 03 is parsed as the number 3. Normalize both to two-digit shot numbers.
$Only = @(
    $Only |
        ForEach-Object { $_ -split ',' } |
        Where-Object { $_ } |
        ForEach-Object { if ($_ -match '^\d+$') { '{0:D2}' -f [int]$_ } else { $_ } }
)
if (-not $OutDir) { $OutDir = Join-Path $root 'docs\screenshots' }
$exe = Join-Path $root 'target\debug\night-downloader.exe'
$ffmpeg = (Get-Command ffmpeg -ErrorAction SilentlyContinue).Source
if (-not $ffmpeg) {
    throw 'ffmpeg is required. Install it with: winget install Gyan.FFmpeg'
}

if (-not $SkipBuild) {
    Write-Host 'Building the app with the screenshot hook...'
    & cargo build -p night-app --features screenshots
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
}
if (-not (Test-Path $exe)) { throw "Missing $exe" }

$work = Join-Path $env:TEMP 'night-screenshots'
if (Test-Path $work) { Remove-Item $work -Recurse -Force }
New-Item -ItemType Directory -Force $work | Out-Null
New-Item -ItemType Directory -Force $OutDir | Out-Null

# A shot: one app launch. Crop is in logical pixels. Dialog shots crop exactly
# to the card and get transparent rounded corners, so no header or row shows
# through the scrim.
$shots = @(
    @{ Name = '01-downloads'; Preview = 'hero'; Width = 1120; Height = 700; Scale = 3; Themes = @('dark', 'light'); Extra = @{} },
    @{ Name = '02-add-link'; Preview = 'add'; Width = 560; Height = 700; Scale = 2; Themes = @('dark', 'light'); Extra = @{} },
    @{ Name = '03-disk-space'; Preview = 'hero'; Width = 1120; Height = 700; Scale = 2; Themes = @('dark', 'light'); Extra = @{ NIGHT_PREVIEW_SPACE = '1' }; Crop = @{ X = 280; Y = 185; W = 560; H = 330 }; Round = 12 },
    @{ Name = '04-browser'; Preview = 'hero'; Width = 1120; Height = 700; Scale = 2; Themes = @('dark', 'light'); Extra = @{ NIGHT_SPIKE_BROWSER = 'connected' }; Crop = @{ X = 280; Y = 120; W = 560; H = 460 }; Round = 12 },
    @{ Name = '05-tray'; Preview = 'quick:tray'; Width = 460; Height = 600; Scale = 2; Themes = @('dark', 'light'); Extra = @{} },
    @{ Name = '06-settings'; Preview = 'hero'; Width = 1120; Height = 700; Scale = 2; Themes = @('dark', 'light'); Extra = @{ NIGHT_SPIKE_SCREEN = 'settings'; NIGHT_SPIKE_GROUP = 'Downloads' } }
)

$clear = @(
    'NIGHT_PREVIEW', 'NIGHT_PREVIEW_SIZE', 'NIGHT_PREVIEW_SNAPSHOT', 'NIGHT_PREVIEW_SPACE',
    'NIGHT_PREVIEW_BANNER', 'NIGHT_PREVIEW_CONFIRM', 'NIGHT_SPIKE_BROWSER', 'NIGHT_SPIKE_BROWSER_ACTION', 'NIGHT_SPIKE_SCREEN',
    'NIGHT_SPIKE_GROUP', 'NIGHT_SPIKE_SEARCH', 'NIGHT_SPIKE_ADVANCED', 'NIGHT_SPIKE_SET',
    'NIGHT_SPIKE_CHANGED', 'NIGHT_SPIKE_ADD_OPEN', 'NIGHT_SPIKE_ADD_URL', 'NIGHT_SPIKE_BROWSER_ADD',
    'NIGHT_QUICK_START', 'NIGHT_SPIKE_THEME', 'SLINT_SCALE_FACTOR', 'NIGHT_INSTANCE',
    'NIGHT_NO_UPDATE_CHECK'
)

function Set-ShotEnvironment {
    param([hashtable]$Shot, [string]$Theme, [string]$RawPath)
    foreach ($name in $clear) { Remove-Item "Env:$name" -ErrorAction SilentlyContinue }
    $env:LOCALAPPDATA = Join-Path $work ("profile-" + $Shot.Name + '-' + $Theme)
    New-Item -ItemType Directory -Force $env:LOCALAPPDATA | Out-Null
    $env:NIGHT_INSTANCE = 'Night Screenshot ' + $Shot.Name + ' ' + $Theme
    $env:SLINT_SCALE_FACTOR = [string]$Shot.Scale
    $env:NIGHT_SPIKE_THEME = $Theme
    $env:NIGHT_PREVIEW = $Shot.Preview
    $env:NIGHT_PREVIEW_SIZE = "$($Shot.Width)x$($Shot.Height)"
    $env:NIGHT_PREVIEW_SNAPSHOT = $RawPath
    foreach ($key in $Shot.Extra.Keys) { Set-Item "Env:$key" $Shot.Extra[$key] }
}

function Convert-Raw {
    param([string]$RawPath, [string]$PngPath, [string]$WebpPath, [int]$Scale, [hashtable]$Crop, [int]$Round)
    $bytes = [System.IO.File]::ReadAllBytes($RawPath)
    if ($bytes.Length -lt 16) { throw "Short raw frame: $RawPath" }
    $magic = [System.Text.Encoding]::ASCII.GetString($bytes, 0, 8)
    if ($magic -ne "NightRW1") { throw "Bad raw header in $RawPath" }
    $w = [BitConverter]::ToUInt32($bytes, 8)
    $h = [BitConverter]::ToUInt32($bytes, 12)
    $expected = 16 + [int64]$w * $h * 4
    if ($bytes.Length -ne $expected) { throw "Raw size $($bytes.Length) != $expected for ${w}x${h}" }

    $filters = @()
    if ($Crop) {
        $cw = $Crop.W * $Scale
        $ch = $Crop.H * $Scale
        $cx = $Crop.X * $Scale
        $cy = $Crop.Y * $Scale
        $filters += "crop=${cw}:${ch}:${cx}:${cy}"
    }
    if ($Round -gt 0) {
        if (-not $Crop) { throw 'Round needs a Crop rectangle' }
        # Transparent corners matching the dialog's 12 px radius. This crops
        # exactly to the card, so no header or list shows through the scrim.
        $r = $Round * $Scale
        $cw = $Crop.W * $Scale
        $ch = $Crop.H * $Scale
        $halfW = $cw / 2
        $halfH = $ch / 2
        $filters += 'format=rgba'
        $filters += "geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='255*clip(($r+0.5)-hypot(max(0,abs(X-$halfW)-($halfW-$r)),max(0,abs(Y-$halfH)-($halfH-$r))),0,1)'"
    }
    $filterArgs = @()
    if ($filters.Count -gt 0) { $filterArgs = @('-vf', ($filters -join ',')) }
    $pix = if ($Round -gt 0) { 'rgba' } else { 'rgb24' }
    $input = @('-hide_banner', '-loglevel', 'error', '-f', 'rawvideo', '-pixel_format', 'rgba', '-video_size', "${w}x${h}", '-skip_initial_bytes', '16', '-i', $RawPath, '-frames:v', '1')
    & $ffmpeg @input @filterArgs -pred mixed -pix_fmt $pix -y $PngPath
    if ($LASTEXITCODE -ne 0) { throw "PNG encode failed for $PngPath" }
    & $ffmpeg @input @filterArgs -c:v libwebp -lossless 1 -quality 100 -preset picture -pix_fmt bgra -y $WebpPath
    if ($LASTEXITCODE -ne 0) { throw "WebP encode failed for $WebpPath" }
}

$selected = $shots | Where-Object {
    if ($Only.Count -eq 0) { return $true }
    $shot = $_
    ($Only | Where-Object { $shot.Name.StartsWith($_) }).Count -gt 0
}

# Remove only the numbered shots this run owns. Other files stay.
$selected | ForEach-Object {
    $prefix = $_.Name
    Get-ChildItem $OutDir -File |
        Where-Object { $_.Name.StartsWith($prefix) } |
        Remove-Item -Force
}
if ($Only.Count -eq 0 -or ($Only | Where-Object { '07'.StartsWith($_) }).Count -gt 0) {
    Get-ChildItem $OutDir -File |
        Where-Object { $_.Name.StartsWith('07-theme-pair') } |
        Remove-Item -Force
}

$made = @()
foreach ($shot in $selected) {
    foreach ($theme in $shot.Themes) {
        $base = Join-Path $work ($shot.Name + '-' + $theme)
        $raw = $base + '.raw'
        $png = Join-Path $OutDir ($shot.Name + '-' + $theme + '.png')
        $webp = Join-Path $OutDir ($shot.Name + '-' + $theme + '.webp')
        Write-Host ("Capturing {0} ({1})..." -f $shot.Name, $theme)
        Set-ShotEnvironment -Shot $shot -Theme $theme -RawPath $raw
        $proc = Start-Process -FilePath $exe -PassThru
        if (-not $proc.WaitForExit(30000)) {
            $proc.Kill()
            throw "The app did not finish $($shot.Name) ($theme)"
        }
        if ($proc.ExitCode -ne 0) { throw "The app exited $($proc.ExitCode) for $($shot.Name) ($theme)" }
        if (-not (Test-Path $raw)) {
            $errorFile = [System.IO.Path]::ChangeExtension($raw, '.error.txt')
            $detail = if (Test-Path $errorFile) { Get-Content $errorFile -Raw } else { 'no raw frame was written' }
            throw "Snapshot failed for $($shot.Name) ($theme): $detail"
        }
        Convert-Raw -RawPath $raw -PngPath $png -WebpPath $webp -Scale $shot.Scale -Crop $shot.Crop -Round ([int]($shot.Round))
        $made += Get-Item $png, $webp
    }
}

# 07 is the hero in both themes, side by side at 1x density so it stays sharp
# at 2x on the page. The 16 px gap is transparent, so the page background
# shows through in either theme.
$pairPng = Join-Path $OutDir '07-theme-pair.png'
$pairWebp = Join-Path $OutDir '07-theme-pair.webp'
$dark = Join-Path $OutDir '01-downloads-dark.png'
$light = Join-Path $OutDir '01-downloads-light.png'
if ((Test-Path $dark) -and (Test-Path $light) -and ($Only.Count -eq 0 -or ($Only | Where-Object { '07'.StartsWith($_) }).Count -gt 0)) {
    Write-Host 'Composing the dark and light pair...'
    $filter = '[0:v]scale=1120:700:flags=lanczos,format=rgba[a];' +
        '[1:v]scale=1120:700:flags=lanczos,format=rgba[b];' +
        'color=c=black@0.0:s=2256x700:r=1,format=rgba[bg];' +
        '[bg][a]overlay=0:0:format=auto[t];' +
        '[t][b]overlay=1136:0:format=auto[out]'
    & $ffmpeg -hide_banner -loglevel error -i $dark -i $light -filter_complex $filter -map '[out]' -frames:v 1 -pred mixed -pix_fmt rgba -y $pairPng
    if ($LASTEXITCODE -ne 0) { throw 'Pair PNG failed' }
    & $ffmpeg -hide_banner -loglevel error -i $dark -i $light -filter_complex $filter -map '[out]' -frames:v 1 -c:v libwebp -lossless 1 -quality 100 -preset picture -pix_fmt bgra -y $pairWebp
    if ($LASTEXITCODE -ne 0) { throw 'Pair WebP failed' }
    $made += Get-Item $pairPng, $pairWebp
}

if (-not $KeepWork) { Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue }

Write-Host ''
Write-Host 'Screenshots written:'
$ffprobe = (Get-Command ffprobe -ErrorAction SilentlyContinue).Source
$made | Sort-Object Name | ForEach-Object {
    $size = '?'
    if ($ffprobe) {
        $size = & $ffprobe -v error -select_streams v:0 -show_entries stream=width,height -of csv=s=x:p=0 $_.FullName
    }
    '{0,-28} {1,-11} {2,9:N0} bytes' -f $_.Name, $size, $_.Length
}
