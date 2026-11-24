# Builds the release, a portable ZIP and a per-user setup program.
[CmdletBinding()]
param(
    [switch]$SkipTests,
    [switch]$SkipSetup
)

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
$version = (Select-String -Path (Join-Path $root "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$dist = Join-Path $root "dist"
$stage = Join-Path $dist "NH-Downloader-$version"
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
    cargo fmt --all --check
    if ($LASTEXITCODE -ne 0) { throw "Formatting needs attention." }
    if (-not $SkipTests) {
        cargo test --workspace
        if ($LASTEXITCODE -ne 0) { throw "Tests failed." }
    }
    Step "Building release"
    cargo build --release -p nh-app -p nh-host
    if ($LASTEXITCODE -ne 0) { throw "Build failed." }
} finally {
    Pop-Location
}

Step "Staging files"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $stage | Out-Null
New-Item -ItemType Directory -Force -Path $dist | Out-Null

$release = Join-Path $root "target\release"
foreach ($file in @("nh-downloader.exe", "nh-host.exe")) {
    Copy-Into (Join-Path $release $file) $stage
}
Copy-Into (Join-Path $root "crates\nh-app\resources\aria2c.exe") $stage
Copy-Into (Join-Path $root "crates\nh-app\resources\COPYING") (Join-Path $stage "aria2-COPYING.txt")

foreach ($file in @("Install.cmd", "install.vbs", "install.ps1", "uninstall.ps1", "progress.ps1", "README.txt")) {
    Copy-Into (Join-Path $PSScriptRoot $file) $stage
}

$browser = Join-Path $stage "browser"
New-Item -ItemType Directory -Force -Path $browser | Out-Null
Copy-Item (Join-Path $root "extension\*") $browser -Recurse -Force

Step "Packing ZIP"
$zip = Join-Path $dist "NH-Downloader-$version.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
if ($sevenZip) {
    Push-Location $dist
    try {
        & $sevenZip.Source a -tzip -mx=9 $zip "NH-Downloader-$version\*" | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "ZIP packing failed." }
    } finally {
        Pop-Location
    }
} else {
    Compress-Archive -Path $stage -DestinationPath $zip -CompressionLevel Optimal
}

if (-not $SkipSetup) {
    Step "Packing setup"
    $setup = Join-Path $dist "NH-Downloader-$version-Setup.exe"
    if (Test-Path $setup) { Remove-Item $setup -Force }

    # IExpress flattens folders. Keep the add-on in one archive so its fonts
    # and icons keep their folders after extraction.
    $browser = Join-Path $stage "browser"
    $browserZip = Join-Path $stage "browser.zip"
    Compress-Archive -Path (Join-Path $browser "*") -DestinationPath $browserZip -CompressionLevel Optimal
    Remove-Item $browser -Recurse -Force

    $files = Get-ChildItem $stage -Recurse -File | ForEach-Object {
        $_.FullName.Substring($stage.Length + 1)
    }
    $sed = New-Object System.Collections.Generic.List[string]
    $sed.Add("[Version]")
    $sed.Add("Class=IEXPRESS")
    $sed.Add("SEDVersion=3")
    $sed.Add("[Options]")
    $sed.Add("PackagePurpose=InstallApp")
    $sed.Add("ShowInstallProgramWindow=0")
    $sed.Add("HideExtractAnimation=1")
    $sed.Add("UseLongFileName=1")
    $sed.Add("InsideCompressed=0")
    $sed.Add("CAB_FixedSize=0")
    $sed.Add("CAB_ResvCodeSigning=0")
    $sed.Add("RebootMode=N")
    $sed.Add("InstallPrompt=%InstallPrompt%")
    $sed.Add("DisplayLicense=%DisplayLicense%")
    $sed.Add("FinishMessage=%FinishMessage%")
    $sed.Add("TargetName=%TargetName%")
    $sed.Add("FriendlyName=%FriendlyName%")
    $sed.Add("AppLaunched=%AppLaunched%")
    $sed.Add("PostInstallCmd=%PostInstallCmd%")
    $sed.Add("AdminQuietInstCmd=%AdminQuietInstCmd%")
    $sed.Add("UserQuietInstCmd=%UserQuietInstCmd%")
    $sed.Add("SourceFiles=SourceFiles")
    $sed.Add("")
    $sed.Add("[Strings]")
    $sed.Add("InstallPrompt=")
    $sed.Add("DisplayLicense=")
    $sed.Add("FinishMessage=")
    $sed.Add("TargetName=$setup")
    $sed.Add("FriendlyName=NH Downloader")
    $sed.Add("AppLaunched=wscript.exe //B //NoLogo install.vbs")
    $sed.Add("PostInstallCmd=<None>")
    $sed.Add("AdminQuietInstCmd=")
    $sed.Add("UserQuietInstCmd=")
    for ($i = 0; $i -lt $files.Count; $i++) {
        $sed.Add("FILE$i=`"$($files[$i])`"")
    }
    $sed.Add("[SourceFiles]")
    $sed.Add("SourceFiles0=$stage\")
    $sed.Add("[SourceFiles0]")
    for ($i = 0; $i -lt $files.Count; $i++) {
        $sed.Add("%FILE$i%=")
    }
    $sedPath = Join-Path $dist "setup.sed"
    [System.IO.File]::WriteAllLines($sedPath, $sed, (New-Object System.Text.UTF8Encoding($false)))

    $iexpress = Join-Path $env:WINDIR "System32\iexpress.exe"
    # IExpress does not accept a quoted path, so run from the output folder and
    # pass the directive file as a plain relative name.
    $process = Start-Process -FilePath $iexpress -ArgumentList @("/N", "/Q", "setup.sed") -WorkingDirectory $dist -Wait -PassThru
    if ($process.ExitCode -ne 0 -or -not (Test-Path $setup)) {
        throw "Setup packing failed. The ZIP is still available."
    }
}

Step "Results"
$results = Get-ChildItem $dist -File | Where-Object { $_.Extension -in ".zip", ".exe" }
$hashes = foreach ($file in $results) {
    "{0}  {1}" -f (Get-FileHash $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant(), $file.Name
}
$hashFile = Join-Path $dist "SHA256SUMS.txt"
[System.IO.File]::WriteAllLines($hashFile, $hashes, (New-Object System.Text.UTF8Encoding($false)))
foreach ($file in $results) {
    "{0,-38} {1,9:N2} MB" -f $file.Name, ($file.Length / 1MB)
}
