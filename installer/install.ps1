# Installs Night Downloader for the current user. No administrator rights needed.
[CmdletBinding()]
param(
    [string]$Source = "",
    [switch]$NoDesktopShortcut,
    [switch]$NoLaunch
)

$ErrorActionPreference = "Stop"
$AppName = "Night Downloader"
$Version = "0.7.0-alpha"
$ExtensionId = "koemigncogohaicglclenpkldhlcbomk"
$FirefoxId = "app@night.downloader"
$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\Night Downloader"
$DataDir = Join-Path $env:LOCALAPPDATA "Night Downloader"
$LogFile = Join-Path $DataDir "install.log"

. (Join-Path $PSScriptRoot "progress.ps1")

function Show-Failure([string]$Message) {
    try {
        Add-Type -AssemblyName System.Windows.Forms
        [System.Windows.Forms.MessageBox]::Show(
            $Message,
            "Night Downloader",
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

try {
    if (-not $Source) { $Source = $PSScriptRoot }
    New-Item -ItemType Directory -Force -Path $DataDir | Out-Null
    Write-Log "install started, source $Source"
    Start-NightProgress "Night Downloader" "Getting ready…"
    Set-NightProgress "Checking the files…" 10

    $files = @("night-downloader.exe", "aria2c.exe", "night-host.exe")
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
    Set-NightProgress "Closing the running app…" 20
    Get-Process night-downloader, night-host, aria2c -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and $_.Path.StartsWith($InstallDir, [StringComparison]::OrdinalIgnoreCase) } |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 400

    Set-NightProgress "Copying the app…" 35
    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    foreach ($file in $files) {
        Copy-Item (Join-Path $Source $file) (Join-Path $InstallDir $file) -Force
    }
    Copy-Item (Join-Path $Source "uninstall.ps1") (Join-Path $InstallDir "uninstall.ps1") -Force
    if (Test-Path (Join-Path $Source "progress.ps1")) {
        Copy-Item (Join-Path $Source "progress.ps1") (Join-Path $InstallDir "progress.ps1") -Force
    }
    # The app embeds this script for Settings > Browser. Keep the installed
    # copy too, so a repair install and the setup share one source.
    if (Test-Path (Join-Path $Source "install-extension.ps1")) {
        Copy-Item (Join-Path $Source "install-extension.ps1") (Join-Path $InstallDir "install-extension.ps1") -Force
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
    Set-NightProgress "Adding browser support…" 55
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
    Set-NightProgress "Connecting your browsers…" 70
    $helper = Join-Path $InstallDir "night-host.exe"
    $chromeManifest = Join-Path $browserDir "night.downloader.host.json"
    Write-JsonFile $chromeManifest ([ordered]@{
            name            = "night.downloader.host"
            description     = "Night Downloader browser handover"
            path            = $helper
            type            = "stdio"
            allowed_origins = @("chrome-extension://$ExtensionId/")
        })

    # Add-ons loaded before 0.7.0 still ask for the old helper name. Keep this
    # registration so an app update never breaks a working add-on. It can go
    # away once those older copies are no longer in use.
    $legacyChromeManifest = Join-Path $browserDir "com.nhdownloader.host.json"
    Write-JsonFile $legacyChromeManifest ([ordered]@{
            name            = "com.nhdownloader.host"
            description     = "Night Downloader browser handover"
            path            = $helper
            type            = "stdio"
            allowed_origins = @("chrome-extension://$ExtensionId/")
        })

    $firefoxManifest = Join-Path $browserDir "night.downloader.host.firefox.json"
    Write-JsonFile $firefoxManifest ([ordered]@{
            name               = "night.downloader.host"
            description        = "Night Downloader browser handover"
            path               = $helper
            type               = "stdio"
            allowed_extensions = @($FirefoxId)
        })

    $chromiumHosts = @(
        @{ Key = "HKCU:\Software\Google\Chrome\NativeMessagingHosts\night.downloader.host"; Manifest = $chromeManifest },
        @{ Key = "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\night.downloader.host"; Manifest = $chromeManifest },
        @{ Key = "HKCU:\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\night.downloader.host"; Manifest = $chromeManifest },
        @{ Key = "HKCU:\Software\Google\Chrome\NativeMessagingHosts\com.nhdownloader.host"; Manifest = $legacyChromeManifest },
        @{ Key = "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\com.nhdownloader.host"; Manifest = $legacyChromeManifest },
        @{ Key = "HKCU:\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.nhdownloader.host"; Manifest = $legacyChromeManifest }
    )
    foreach ($entry in $chromiumHosts) {
        New-Item -Path $entry.Key -Force | Out-Null
        Set-Item -Path $entry.Key -Value $entry.Manifest
    }
    New-Item -Path "HKCU:\Software\Mozilla\NativeMessagingHosts\night.downloader.host" -Force | Out-Null
    Set-Item -Path "HKCU:\Software\Mozilla\NativeMessagingHosts\night.downloader.host" -Value $firefoxManifest

    # Create the shortcuts for this install.
    $startMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Night Downloader.lnk"
    Set-NightProgress "Creating shortcuts…" 85
    New-Shortcut $startMenu (Join-Path $InstallDir "night-downloader.exe")
    $desktop = [Environment]::GetFolderPath("Desktop")
    if (-not $NoDesktopShortcut) {
        New-Shortcut (Join-Path $desktop "Night Downloader.lnk") (Join-Path $InstallDir "night-downloader.exe")
    }

    $sizeKb = [int]((Get-ChildItem $InstallDir -Recurse -File | Measure-Object -Property Length -Sum).Sum / 1KB)
    $uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Night Downloader"
    New-Item -Path $uninstallKey -Force | Out-Null
    Set-ItemProperty -Path $uninstallKey -Name "DisplayName" -Value $AppName
    Set-ItemProperty -Path $uninstallKey -Name "DisplayVersion" -Value $Version
    Set-ItemProperty -Path $uninstallKey -Name "Publisher" -Value $AppName
    Set-ItemProperty -Path $uninstallKey -Name "DisplayIcon" -Value (Join-Path $InstallDir "night-downloader.exe")
    Set-ItemProperty -Path $uninstallKey -Name "InstallLocation" -Value $InstallDir
    Set-ItemProperty -Path $uninstallKey -Name "EstimatedSize" -Value $sizeKb -Type DWord
    Set-ItemProperty -Path $uninstallKey -Name "NoModify" -Value 1 -Type DWord
    Set-ItemProperty -Path $uninstallKey -Name "NoRepair" -Value 1 -Type DWord
    Set-ItemProperty -Path $uninstallKey -Name "UninstallString" -Value "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$InstallDir\uninstall.ps1`""

    Write-Log "installed $Version to $InstallDir ($sizeKb KB)"

    Set-NightProgress "Finishing…" 100
    Start-Sleep -Milliseconds 250
    Close-NightProgress

    if (-not $NoLaunch) {
        Start-Process -FilePath (Join-Path $InstallDir "night-downloader.exe")
    }
} catch {
    Close-NightProgress
    Write-Log "install failed: $($_.Exception.Message)"
    Show-Failure "Night Downloader could not be installed. Nothing else on your PC was changed.`n`nTry running the setup again, or open the folder you extracted and run Install.cmd."
    exit 1
}
