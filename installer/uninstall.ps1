# Removes Night Downloader for the current user. Downloads are never touched.
[CmdletBinding()]
param(
    [switch]$Quiet,
    [switch]$RemoveSettings
)

$ErrorActionPreference = "Stop"
$AppName = "Night Downloader"
$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\Night Downloader"
$DataDir = Join-Path $env:LOCALAPPDATA "Night Downloader"
$LogFile = Join-Path $env:TEMP "night-downloader-uninstall.log"

. (Join-Path $PSScriptRoot "progress.ps1")

function Write-Log([string]$Message) {
    try {
        $line = "{0:yyyy-MM-dd HH:mm:ss}  {1}" -f (Get-Date), $Message
        Add-Content -Path $LogFile -Value $line -Encoding UTF8
    } catch {
        # Nothing to do when even the log cannot be written.
    }
}

function Ask-RemoveSettings {
    if ($Quiet) { return $false }
    try {
        Add-Type -AssemblyName System.Windows.Forms
        $answer = [System.Windows.Forms.MessageBox]::Show(
            "Also remove your Night Downloader settings and download list?`n`nYour downloaded files are never deleted.",
            "Uninstall Night Downloader",
            [System.Windows.Forms.MessageBoxButtons]::YesNo,
            [System.Windows.Forms.MessageBoxIcon]::Question
        )
        return $answer -eq [System.Windows.Forms.DialogResult]::Yes
    } catch {
        return $false
    }
}

try {
    $removeSettings = $RemoveSettings -or (Ask-RemoveSettings)
    Write-Log "uninstall started"
    Start-NightProgress "Removing Night Downloader" "Closing the app…"
    Set-NightProgress "Closing the app…" 15

    Get-Process night-downloader, night-host, aria2c -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and $_.Path.StartsWith($InstallDir, [StringComparison]::OrdinalIgnoreCase) } |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 400

    Set-NightProgress "Removing shortcuts…" 35
    $programs = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
    $shortcut = Join-Path $programs "Night Downloader.lnk"
    if (Test-Path $shortcut) { Remove-Item $shortcut -Force }
    $desktop = [Environment]::GetFolderPath("Desktop")
    $shortcut = Join-Path $desktop "Night Downloader.lnk"
    if (Test-Path $shortcut) { Remove-Item $shortcut -Force }

    Set-NightProgress "Disconnecting your browsers…" 55
    $keys = @(
        "HKCU:\Software\Google\Chrome\NativeMessagingHosts\night.downloader.host",
        "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\night.downloader.host",
        "HKCU:\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\night.downloader.host",
        "HKCU:\Software\Google\Chrome\NativeMessagingHosts\com.nhdownloader.host",
        "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\com.nhdownloader.host",
        "HKCU:\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.nhdownloader.host",
        "HKCU:\Software\Mozilla\NativeMessagingHosts\night.downloader.host",
        "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Night Downloader"
    )
    foreach ($key in $keys) {
        if (Test-Path $key) {
            Remove-Item $key -Recurse -Force
        }
    }

    if ($removeSettings) {
        Set-NightProgress "Removing settings…" 70
        if (Test-Path $DataDir) {
            Remove-Item $DataDir -Recurse -Force
        }
        Write-Log "settings removed"
    }

    Set-NightProgress "Removing the app files…" 85
    if (Test-Path $InstallDir) {
        try {
            Remove-Item $InstallDir -Recurse -Force -ErrorAction Stop
        } catch {
            # The uninstall script can be open while it deletes its own
            # folder. Let Windows finish the job a moment later.
            Start-Process -WindowStyle Hidden -FilePath "cmd.exe" -ArgumentList "/c", "timeout /t 1 /nobreak >nul & rmdir /s /q `"$InstallDir`""
        }
    }
    Set-NightProgress "Finishing…" 100
    Start-Sleep -Milliseconds 250
    Close-NightProgress
    Write-Log "uninstall finished"
} catch {
    Close-NightProgress
    Write-Log "uninstall failed: $($_.Exception.Message)"
    if (-not $Quiet) {
        try {
            Add-Type -AssemblyName System.Windows.Forms
            [System.Windows.Forms.MessageBox]::Show(
                "Night Downloader could not be fully removed. Open Settings > Apps and try again.",
                "Night Downloader",
                [System.Windows.Forms.MessageBoxButtons]::OK,
                [System.Windows.Forms.MessageBoxIcon]::Warning
            ) | Out-Null
        } catch {
            Write-Error $_
        }
    }
    exit 1
}
