# Builds the release, a portable ZIP and a per-user setup program.
[CmdletBinding()]
param(
    [switch]$SkipTests,
    [switch]$SkipSetup,
    [string]$ISCC = ""
)

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
$version = (Select-String -Path (Join-Path $root "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
# Windows file versions are numeric, so 0.7.0-alpha becomes 0.7.0.0. The
# setup keeps the alpha label in AppVersion; this number is for Explorer.
$numbers = @((($version -split '[-+]')[0]).Split('.') | ForEach-Object { [int]$_ })
while ($numbers.Count -lt 4) { $numbers += 0 }
$fileVersion = (($numbers[0..3] | ForEach-Object { [Math]::Min(65535, [Math]::Max(0, $_)) }) -join '.')
$dist = Join-Path $root "dist"
$stage = Join-Path $dist "Night-Downloader-$version"
$stableSetup = Join-Path $dist "Night-Downloader-Setup.exe"
$stableZip = Join-Path $dist "Night-Downloader.zip"
$hashFile = Join-Path $dist "SHA256SUMS.txt"
$sevenZip = Get-Command 7z -ErrorAction SilentlyContinue

function Step([string]$Text) {
    Write-Host ""
    Write-Host "== $Text" -ForegroundColor White
}

function Copy-Into([string]$Path, [string]$Destination) {
    Copy-Item $Path $Destination -Force
}

Step "Checking code"
Push-Location $root
try {
    # Native tools write progress to stderr. Route it through cmd so a normal
    # "Compiling ..." line is not treated as a terminating PowerShell error.
    cmd /c "cargo fmt --all --check 2>&1"
    if ($LASTEXITCODE -ne 0) { throw "Formatting needs attention." }
    if (-not $SkipTests) {
        cmd /c "cargo test --workspace 2>&1"
        if ($LASTEXITCODE -ne 0) { throw "Tests failed." }
    }
    Step "Building release"
    cmd /c "cargo build --release -p night-app -p night-host 2>&1"
    if ($LASTEXITCODE -ne 0) { throw "Build failed." }
} finally {
    Pop-Location
}

Step "Staging files"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $stage | Out-Null
New-Item -ItemType Directory -Force -Path $dist | Out-Null
# Stable names are what the site and README link to. Rebuild them every time so
# a skipped setup cannot leave an old file behind.
foreach ($stale in @($stableSetup, $stableZip, $hashFile)) {
    Remove-Item $stale -Force -ErrorAction SilentlyContinue
}

$release = Join-Path $root "target\release"
foreach ($file in @("night-downloader.exe", "night-host.exe")) {
    Copy-Into (Join-Path $release $file) $stage
}
Copy-Into (Join-Path $root "crates\night-app\resources\aria2c.exe") $stage
Copy-Into (Join-Path $root "crates\night-app\resources\COPYING") (Join-Path $stage "aria2-COPYING.txt")
# The setup uses this shared script for the one-time Chrome offer. The app
# embeds the same file, so the two paths cannot drift apart.
Copy-Into (Join-Path $root "tools\install-extension.ps1") $stage

foreach ($file in @("Install.cmd", "install.vbs", "install.ps1", "uninstall.ps1", "progress.ps1", "README.txt")) {
    Copy-Into (Join-Path $PSScriptRoot $file) $stage
}

$browser = Join-Path $stage "browser"
New-Item -ItemType Directory -Force -Path $browser | Out-Null
Copy-Item (Join-Path $root "extension\*") $browser -Recurse -Force

# The setup and the portable ZIP both carry a ready Firefox copy. The Firefox
# manifest uses a different id and permissions, so it cannot share the
# Chromium manifest at the root of the add-on folder.
$firefox = Join-Path $browser "firefox"
New-Item -ItemType Directory -Force -Path $firefox | Out-Null
Get-ChildItem $browser -Force |
    Where-Object { $_.Name -ne "firefox" } |
    Copy-Item -Destination $firefox -Recurse -Force
Copy-Item (Join-Path $browser "manifest.firefox.json") (Join-Path $firefox "manifest.json") -Force
Remove-Item (Join-Path $firefox "manifest.firefox.json") -ErrorAction SilentlyContinue

Step "Packing ZIP"
$zip = Join-Path $dist "Night-Downloader-$version.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
if ($sevenZip) {
    Push-Location $dist
    try {
        & $sevenZip.Source a -tzip -mx=9 $zip "Night-Downloader-$version\*" | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "ZIP packing failed." }
    } finally {
        Pop-Location
    }
} else {
    Compress-Archive -Path $stage -DestinationPath $zip -CompressionLevel Optimal
}
Copy-Item $zip $stableZip -Force

if (-not $SkipSetup) {
    Step "Packing setup"
    $setup = Join-Path $dist "Night-Downloader-$version-Setup.exe"
    if (Test-Path $setup) { Remove-Item $setup -Force }

    if (-not $ISCC) {
        $candidates = @(
            (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
            "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
            "C:\Program Files\Inno Setup 6\ISCC.exe"
        )
        $ISCC = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
    }
    if (-not $ISCC) {
        $command = Get-Command iscc -ErrorAction SilentlyContinue
        if ($command) { $ISCC = $command.Source }
    }
    if (-not $ISCC -or -not (Test-Path $ISCC)) {
        throw "Inno Setup 6 is required to build the setup. Install it, or pass -ISCC with the path to ISCC.exe."
    }

    & $ISCC "/DAppVersion=$version" "/DVersionInfoVersion=$fileVersion" "/DStageDir=$stage" (Join-Path $PSScriptRoot "night-downloader.iss")
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $setup)) {
        throw "Setup packing failed. The ZIP is still available."
    }
    Copy-Item $setup $stableSetup -Force
}

Step "Results"
$results = @()
$results += Get-Item $zip
$results += Get-Item $stableZip
$versionedSetup = Join-Path $dist "Night-Downloader-$version-Setup.exe"
if (Test-Path $versionedSetup) { $results += Get-Item $versionedSetup }
if (Test-Path $stableSetup) { $results += Get-Item $stableSetup }
$results = @($results | Sort-Object Name -Unique)

$hashes = foreach ($file in $results) {
    "{0}  {1}" -f (Get-FileHash $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant(), $file.Name
}
[System.IO.File]::WriteAllLines($hashFile, $hashes, (New-Object System.Text.UTF8Encoding($false)))
foreach ($file in $results) {
    "{0,-38} {1,9:N2} MB" -f $file.Name, ($file.Length / 1MB)
}
