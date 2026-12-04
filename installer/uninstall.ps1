# Removes NH Downloader for the current user. Downloads are never touched.
[CmdletBinding()]
param(
    [switch]$Quiet,
    [switch]$RemoveSettings
)

$ErrorActionPreference = "Stop"
$AppName = "NH Downloader"
$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\NH Downloader"
$DataDir = Join-Path $env:LOCALAPPDATA "NH Downloader"
$LogFile = Join-Path $env:TEMP "nh-downloader-uninstall.log"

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
            "Also remove your NH Downloader settings and download list?`n`nYour downloaded files are never deleted.",
            "Uninstall NH Downloader",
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
    Start-NHProgress "Removing NH Downloader" "Closing the app…"
    Set-NHProgress "Closing the app…" 15

    Get-Process nh-downloader, nh-host, aria2c -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and $_.Path.StartsWith($InstallDir, [StringComparison]::OrdinalIgnoreCase) } |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 400

    Set-NHProgress "Removing shortcuts…" 35
    # Remove both the current shortcut name and the former "NH Downloader Alpha"
    # name, so an upgrade that did not finish still cleans up fully.
    $programs = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
    foreach ($name in @("NH Downloader.lnk", "NH Downloader Alpha.lnk")) {
        $shortcut = Join-Path $programs $name
        if (Test-Path $shortcut) { Remove-Item $shortcut -Force }
    }
    $desktop = [Environment]::GetFolderPath("Desktop")
    foreach ($name in @("NH Downloader.lnk", "NH Downloader Alpha.lnk")) {
        $shortcut = Join-Path $desktop $name
        if (Test-Path $shortcut) { Remove-Item $shortcut -Force }
    }

    Set-NHProgress "Disconnecting your browsers…" 55
    $keys = @(
        "HKCU:\Software\Google\Chrome\NativeMessagingHosts\com.nhdownloader.host",
        "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\com.nhdownloader.host",
        "HKCU:\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.nhdownloader.host",
        "HKCU:\Software\Mozilla\NativeMessagingHosts\com.nhdownloader.host",
        "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\NH Downloader"
    )
    foreach ($key in $keys) {
        if (Test-Path $key) {
            Remove-Item $key -Recurse -Force
        }
    }

    if ($removeSettings) {
        Set-NHProgress "Removing settings…" 70
        if (Test-Path $DataDir) {
            Remove-Item $DataDir -Recurse -Force
        }
        Write-Log "settings removed"
    }

    Set-NHProgress "Removing the app files…" 85
    if (Test-Path $InstallDir) {
        try {
            Remove-Item $InstallDir -Recurse -Force -ErrorAction Stop
        } catch {
            # The uninstall script can be open while it deletes its own
            # folder. Let Windows finish the job a moment later.
            Start-Process -WindowStyle Hidden -FilePath "cmd.exe" -ArgumentList "/c", "timeout /t 1 /nobreak >nul & rmdir /s /q `"$InstallDir`""
        }
    }
    Set-NHProgress "Finishing…" 100
    Start-Sleep -Milliseconds 250
    Close-NHProgress
    Write-Log "uninstall finished"
} catch {
    Close-NHProgress
    Write-Log "uninstall failed: $($_.Exception.Message)"
    if (-not $Quiet) {
        try {
            Add-Type -AssemblyName System.Windows.Forms
            [System.Windows.Forms.MessageBox]::Show(
                "NH Downloader could not be fully removed. Open Settings > Apps and try again.",
                "NH Downloader",
                [System.Windows.Forms.MessageBoxButtons]::OK,
                [System.Windows.Forms.MessageBoxIcon]::Warning
            ) | Out-Null
        } catch {
            Write-Error $_
        }
    }
    exit 1
}
