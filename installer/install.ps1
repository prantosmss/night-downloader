# Installs NH Downloader for the current user. No administrator rights needed.
[CmdletBinding()]
param(
    [string]$Source = "",
    [switch]$NoDesktopShortcut,
    [switch]$NoLaunch
)

$ErrorActionPreference = "Stop"
$AppName = "NH Downloader"
$Version = "0.4.0-alpha"
$ExtensionId = "koemigncogohaicglclenpkldhlcbomk"
$FirefoxId = "nh-downloader@nh.app"
$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\NH Downloader"
$DataDir = Join-Path $env:LOCALAPPDATA "NH Downloader"
$LogFile = Join-Path $DataDir "install.log"

. (Join-Path $PSScriptRoot "progress.ps1")

function Show-Failure([string]$Message) {
    try {
        Add-Type -AssemblyName System.Windows.Forms
        [System.Windows.Forms.MessageBox]::Show(
            $Message,
            "NH Downloader",
            [System.Windows.Forms.MessageBoxButtons]::OK,
            [System.Windows.Forms.MessageBoxIcon]::Warning
        ) | Out-Null
    } catch {
        Write-Error $Message
    }
}

function Write-Log([string]$Message) {
    try {
        New-Item -ItemType Directory -Force -Path $DataDir | Out-Null
        $line = "{0:yyyy-MM-dd HH:mm:ss}  {1}" -f (Get-Date), $Message
        Add-Content -Path $LogFile -Value $line -Encoding UTF8
    } catch {
        # A missing log must never stop the install.
    }
}

function Write-JsonFile([string]$Path, $Value) {
    $json = $Value | ConvertTo-Json -Depth 4
    [System.IO.File]::WriteAllText($Path, $json, (New-Object System.Text.UTF8Encoding($false)))
}

function New-Shortcut([string]$Path, [string]$Target) {
    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut($Path)
    $shortcut.TargetPath = $Target
    $shortcut.WorkingDirectory = Split-Path $Target
    $shortcut.IconLocation = "$Target,0"
    $shortcut.Description = "Fast, calm downloads"
    $shortcut.Save()
}

function Remove-Shortcut([string]$Path) {
    if (Test-Path $Path) {
        Remove-Item $Path -Force
    }
}

try {
    if (-not $Source) { $Source = $PSScriptRoot }
    New-Item -ItemType Directory -Force -Path $DataDir | Out-Null
    Write-Log "install started, source $Source"
    Start-NHProgress "NH Downloader" "Getting ready…"
    Set-NHProgress "Checking the files…" 10

    $files = @("nh-downloader.exe", "aria2c.exe", "nh-host.exe")
    foreach ($file in $files) {
        if (-not (Test-Path (Join-Path $Source $file))) {
            throw "The installer is missing $file."
        }
    }
    $browserSource = Join-Path $Source "browser"
    $browserZip = Join-Path $Source "browser.zip"
    if (-not (Test-Path (Join-Path $browserSource "manifest.json")) -and
        -not (Test-Path $browserZip)) {
        throw "The installer is missing the browser add-on."
    }

    # A running copy would keep its files locked during the update.
    Set-NHProgress "Closing the running app…" 20
    Get-Process nh-downloader, nh-host, aria2c -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and $_.Path.StartsWith($InstallDir, [StringComparison]::OrdinalIgnoreCase) } |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 400

    Set-NHProgress "Copying the app…" 35
    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    foreach ($file in $files) {
        Copy-Item (Join-Path $Source $file) (Join-Path $InstallDir $file) -Force
    }
    Copy-Item (Join-Path $Source "uninstall.ps1") (Join-Path $InstallDir "uninstall.ps1") -Force
    if (Test-Path (Join-Path $Source "progress.ps1")) {
        Copy-Item (Join-Path $Source "progress.ps1") (Join-Path $InstallDir "progress.ps1") -Force
    }
    if (Test-Path (Join-Path $Source "README.txt")) {
        Copy-Item (Join-Path $Source "README.txt") (Join-Path $InstallDir "README.txt") -Force
    }
    if (Test-Path (Join-Path $Source "aria2-COPYING.txt")) {
        Copy-Item (Join-Path $Source "aria2-COPYING.txt") (Join-Path $InstallDir "aria2-COPYING.txt") -Force
    }

    # The browser add-on lives inside the app folder so it travels with it.
    # The setup program extracts files flat, so it carries the add-on as one
    # small archive; the portable ZIP keeps the folders as they are.
    Set-NHProgress "Adding browser support…" 55
    $browserDir = Join-Path $InstallDir "browser"
    if (Test-Path $browserDir) {
        Remove-Item $browserDir -Recurse -Force
    }
    if (Test-Path (Join-Path $browserSource "manifest.json")) {
        Copy-Item $browserSource $browserDir -Recurse -Force
    } else {
        Expand-Archive -Path $browserZip -DestinationPath $browserDir -Force
    }
    if (-not (Test-Path (Join-Path $browserDir "manifest.json"))) {
        throw "The browser add-on could not be unpacked."
    }
    $firefoxDir = Join-Path $browserDir "firefox"
    New-Item -ItemType Directory -Force -Path $firefoxDir | Out-Null
    Get-ChildItem $browserDir -Force |
        Where-Object { $_.Name -ne "firefox" } |
        Copy-Item -Destination $firefoxDir -Recurse -Force
    Copy-Item (Join-Path $browserDir "manifest.firefox.json") (Join-Path $firefoxDir "manifest.json") -Force
    Remove-Item (Join-Path $firefoxDir "manifest.firefox.json") -ErrorAction SilentlyContinue

    # Tell each browser where the small helper lives. Only this user sees it.
    Set-NHProgress "Connecting your browsers…" 70
    $helper = Join-Path $InstallDir "nh-host.exe"
    $chromeManifest = Join-Path $browserDir "com.nhdownloader.host.json"
    Write-JsonFile $chromeManifest ([ordered]@{
            name            = "com.nhdownloader.host"
            description     = "NH Downloader browser handover"
            path            = $helper
            type            = "stdio"
            allowed_origins = @("chrome-extension://$ExtensionId/")
        })

    $firefoxManifest = Join-Path $browserDir "com.nhdownloader.host.firefox.json"
    Write-JsonFile $firefoxManifest ([ordered]@{
            name               = "com.nhdownloader.host"
            description        = "NH Downloader browser handover"
            path               = $helper
            type               = "stdio"
            allowed_extensions = @($FirefoxId)
        })

    $chromiumKeys = @(
        "HKCU:\Software\Google\Chrome\NativeMessagingHosts\com.nhdownloader.host",
        "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\com.nhdownloader.host",
        "HKCU:\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.nhdownloader.host"
    )
    foreach ($key in $chromiumKeys) {
        New-Item -Path $key -Force | Out-Null
        Set-Item -Path $key -Value $chromeManifest
    }
    New-Item -Path "HKCU:\Software\Mozilla\NativeMessagingHosts\com.nhdownloader.host" -Force | Out-Null
    Set-Item -Path "HKCU:\Software\Mozilla\NativeMessagingHosts\com.nhdownloader.host" -Value $firefoxManifest

    # The app used to be called "NH Downloader Alpha". Create the new name and
    # remove the old shortcut so an update leaves only one of each.
    $startMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\NH Downloader.lnk"
    $oldStartMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\NH Downloader Alpha.lnk"
    Set-NHProgress "Creating shortcuts…" 85
    New-Shortcut $startMenu (Join-Path $InstallDir "nh-downloader.exe")
    Remove-Shortcut $oldStartMenu
    $desktop = [Environment]::GetFolderPath("Desktop")
    if (-not $NoDesktopShortcut) {
        New-Shortcut (Join-Path $desktop "NH Downloader.lnk") (Join-Path $InstallDir "nh-downloader.exe")
    }
    Remove-Shortcut (Join-Path $desktop "NH Downloader Alpha.lnk")

    $sizeKb = [int]((Get-ChildItem $InstallDir -Recurse -File | Measure-Object -Property Length -Sum).Sum / 1KB)
    $uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\NH Downloader"
    New-Item -Path $uninstallKey -Force | Out-Null
    Set-ItemProperty -Path $uninstallKey -Name "DisplayName" -Value $AppName
    Set-ItemProperty -Path $uninstallKey -Name "DisplayVersion" -Value $Version
    Set-ItemProperty -Path $uninstallKey -Name "Publisher" -Value $AppName
    Set-ItemProperty -Path $uninstallKey -Name "DisplayIcon" -Value (Join-Path $InstallDir "nh-downloader.exe")
    Set-ItemProperty -Path $uninstallKey -Name "InstallLocation" -Value $InstallDir
    Set-ItemProperty -Path $uninstallKey -Name "EstimatedSize" -Value $sizeKb -Type DWord
    Set-ItemProperty -Path $uninstallKey -Name "NoModify" -Value 1 -Type DWord
    Set-ItemProperty -Path $uninstallKey -Name "NoRepair" -Value 1 -Type DWord
    Set-ItemProperty -Path $uninstallKey -Name "UninstallString" -Value "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$InstallDir\uninstall.ps1`""

    Write-Log "installed $Version to $InstallDir ($sizeKb KB)"

    Set-NHProgress "Finishing…" 100
    Start-Sleep -Milliseconds 250
    Close-NHProgress

    if (-not $NoLaunch) {
        Start-Process -FilePath (Join-Path $InstallDir "nh-downloader.exe")
    }
} catch {
    Close-NHProgress
    Write-Log "install failed: $($_.Exception.Message)"
    Show-Failure "NH Downloader could not be installed. Nothing else on your PC was changed.`n`nTry running the setup again, or open the folder you extracted and run Install.cmd."
    exit 1
}
