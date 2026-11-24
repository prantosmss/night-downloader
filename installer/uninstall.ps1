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
    Write-Log "uninstall started"

    Get-Process nh-downloader, nh-host, aria2c -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and $_.Path.StartsWith($InstallDir, [StringComparison]::OrdinalIgnoreCase) } |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 400

    $startMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\NH Downloader.lnk"
    if (Test-Path $startMenu) { Remove-Item $startMenu -Force }
    $desktop = Join-Path ([Environment]::GetFolderPath("Desktop")) "NH Downloader.lnk"
    if (Test-Path $desktop) { Remove-Item $desktop -Force }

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

    if ($RemoveSettings -or (Ask-RemoveSettings)) {
        if (Test-Path $DataDir) {
            Remove-Item $DataDir -Recurse -Force
        }
        Write-Log "settings removed"
    }

    if (Test-Path $InstallDir) {
        try {
            Remove-Item $InstallDir -Recurse -Force -ErrorAction Stop
        } catch {
            # The uninstall script can be open while it deletes its own
            # folder. Let Windows finish the job a moment later.
            Start-Process -WindowStyle Hidden -FilePath "cmd.exe" -ArgumentList "/c", "timeout /t 1 /nobreak >nul & rmdir /s /q `"$InstallDir`""
        }
    }
    Write-Log "uninstall finished"
} catch {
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
