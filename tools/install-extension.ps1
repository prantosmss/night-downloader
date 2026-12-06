# Loads the Night Downloader add-on into the current user's Chrome profile.
#
# This is the one automation script the app runs. It drives Chrome's own
# "Load unpacked" flow, so the add-on keeps the fixed ID from
# extension/manifest.json and survives browser restarts.
#
# The app only runs this after the user chooses automatic setup.
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools/install-extension.ps1 `
#       -ExtensionDir "C:\...\browser" -StatusFile "C:\...\status.json"
#
# Exit codes: 0 = installed or already loaded, 2 = Chrome was not found,
# 3 = automatic setup failed.
[CmdletBinding()]
param(
    [string]$ExtensionDir = "",
    [string]$ProfileDirectory = "",
    [string]$ChromePath = "",
    [int]$TimeoutSeconds = 60,
    [string]$StatusFile = "",
    [switch]$OpenExtensionsOnly,
    [switch]$Force
)

$ErrorActionPreference = "Stop"

$script:ScriptRoot = if ($PSScriptRoot) {
    $PSScriptRoot
} else {
    Split-Path -Parent $MyInvocation.MyCommand.Path
}
$script:ExtensionDir = $ExtensionDir
if (-not $OpenExtensionsOnly) {
    if (-not $ExtensionDir) {
        $ExtensionDir = Join-Path $script:ScriptRoot "..\extension"
    }
    $ExtensionDir = (Resolve-Path -LiteralPath $ExtensionDir).Path
    $script:ExtensionDir = $ExtensionDir
}
$script:ExtensionId = "koemigncogohaicglclenpkldhlcbomk"
$script:Deadline = [DateTime]::UtcNow.AddSeconds([Math]::Max(10, $TimeoutSeconds))
$script:PreviousClipboard = $null
$script:ClipboardSaved = $false
$script:ResolvedProfile = $ProfileDirectory
$script:Status = [ordered]@{
    state          = "failed"
    message        = ""
    detail         = ""
    profile        = $ProfileDirectory
    extension_dir  = $ExtensionDir
    developer_mode = $false
}

Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName System.Windows.Forms

if (-not ("NightExtensionNative" -as [type])) {
    Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;

public static class NightExtensionNative {
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc callback, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr parent, EnumWindowsProc callback, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hWnd, StringBuilder text, int count);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr hWnd, StringBuilder text, int count);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern int GetDlgCtrlID(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    public const uint MouseLeftDown = 0x0002;
    public const uint MouseLeftUp = 0x0004;
}
"@
}

# Without this, Windows reports virtualised coordinates on scaled displays and
# the picker field click can land on the wrong control.
try {
    if (-not [NightExtensionNative]::SetProcessDpiAwarenessContext([IntPtr](-4))) {
        [void][NightExtensionNative]::SetProcessDPIAware()
    }
} catch {
    try { [void][NightExtensionNative]::SetProcessDPIAware() } catch {}
}

function Write-NightStatus([string]$state, [string]$message, [string]$detail, [int]$code, [bool]$developerMode) {
    $script:Status.state = $state
    $script:Status.message = $message
    $script:Status.detail = $detail
    $script:Status.profile = $script:ResolvedProfile
    $script:Status.extension_dir = $ExtensionDir
    $script:Status.developer_mode = $developerMode

    if ($StatusFile) {
        try {
            $json = $script:Status | ConvertTo-Json -Compress
            $utf8 = New-Object System.Text.UTF8Encoding($false)
            [System.IO.File]::WriteAllText($StatusFile, $json, $utf8)
        } catch {
            # The status file is a convenience for the app. A missing file must
            # not hide the real result.
        }
    }

    Write-Host $message
    if ($detail) { Write-Host $detail }
    exit $code
}

function Get-WindowText([IntPtr]$hWnd) {
    if ($hWnd -eq [IntPtr]::Zero) { return "" }
    $text = New-Object System.Text.StringBuilder 2048
    [void][NightExtensionNative]::GetWindowText($hWnd, $text, $text.Capacity)
    return $text.ToString()
}

function Get-WindowClass([IntPtr]$hWnd) {
    if ($hWnd -eq [IntPtr]::Zero) { return "" }
    $text = New-Object System.Text.StringBuilder 256
    [void][NightExtensionNative]::GetClassName($hWnd, $text, $text.Capacity)
    return $text.ToString()
}

function Get-ProcessNameForWindow([IntPtr]$hWnd) {
    $processId = [uint32]0
    [void][NightExtensionNative]::GetWindowThreadProcessId($hWnd, [ref]$processId)
    $process = Get-Process -Id $processId -ErrorAction SilentlyContinue
    if ($process) { return $process.ProcessName }
    return ""
}

function Test-TimeLeft {
    if ([DateTime]::UtcNow -gt $script:Deadline) {
        throw "Chrome took too long to respond."
    }
}

function Wait-For([scriptblock]$Probe, [string]$What, [int]$TimeoutMs = 8000) {
    $stop = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
    while ([DateTime]::UtcNow -lt $stop) {
        Test-TimeLeft
        $value = & $Probe
        if ($value -is [IntPtr] -and $value -eq [IntPtr]::Zero) {
            Start-Sleep -Milliseconds 120
            continue
        }
        if ($null -ne $value -and $value -ne $false) { return $value }
        Start-Sleep -Milliseconds 120
    }
    throw "$What did not appear."
}

function Find-ChromeWindow {
    $script:chromeWindow = [IntPtr]::Zero
    $callback = [NightExtensionNative+EnumWindowsProc]{
        param($hWnd, $lParam)
        if (-not [NightExtensionNative]::IsWindowVisible($hWnd)) { return $true }
        if ((Get-WindowClass $hWnd) -notlike "Chrome_WidgetWin*") { return $true }
        if ((Get-ProcessNameForWindow $hWnd) -ne "chrome") { return $true }
        $script:chromeWindow = $hWnd
        return $false
    }
    [void][NightExtensionNative]::EnumWindows($callback, [IntPtr]::Zero)
    return $script:chromeWindow
}

function Find-EditControl([IntPtr]$parent) {
    $script:foundEdit = New-Object System.Collections.ArrayList
    $callback = [NightExtensionNative+EnumWindowsProc]{
        param($hWnd, $lParam)
        if (-not [NightExtensionNative]::IsWindowVisible($hWnd)) { return $true }
        if (-not [NightExtensionNative]::IsWindowEnabled($hWnd)) { return $true }
        if ((Get-WindowClass $hWnd) -ne "Edit") { return $true }
        $rect = New-Object NightExtensionNative+RECT
        [void][NightExtensionNative]::GetWindowRect($hWnd, [ref]$rect)
        [void]$script:foundEdit.Add([pscustomobject]@{
            Hwnd  = $hWnd
            Id    = [NightExtensionNative]::GetDlgCtrlID($hWnd)
            Width = $rect.Right - $rect.Left
            Rect  = $rect
        })
        return $true
    }
    [void][NightExtensionNative]::EnumChildWindows($parent, $callback, [IntPtr]::Zero)

    $byId = $script:foundEdit | Where-Object { $_.Id -eq 1152 } | Select-Object -First 1
    if ($byId) { return $byId }
    return $script:foundEdit | Sort-Object Width -Descending | Select-Object -First 1
}

function Find-Picker {
    $script:pickerWindow = [IntPtr]::Zero
    $callback = [NightExtensionNative+EnumWindowsProc]{
        param($hWnd, $lParam)
        if (-not [NightExtensionNative]::IsWindowVisible($hWnd)) { return $true }
        if ((Get-WindowClass $hWnd) -ne "#32770") { return $true }
        if ((Get-ProcessNameForWindow $hWnd) -ne "chrome") { return $true }
        $edit = Find-EditControl $hWnd
        if ($edit) {
            $script:pickerWindow = $hWnd
            return $false
        }
        return $true
    }
    [void][NightExtensionNative]::EnumWindows($callback, [IntPtr]::Zero)
    return $script:pickerWindow
}

function Click-At([int]$x, [int]$y) {
    [void][NightExtensionNative]::SetCursorPos($x, $y)
    [NightExtensionNative]::mouse_event([NightExtensionNative]::MouseLeftDown, 0, 0, 0, [UIntPtr]::Zero)
    [NightExtensionNative]::mouse_event([NightExtensionNative]::MouseLeftUp, 0, 0, 0, [UIntPtr]::Zero)
}

function Send-Keys([string]$keys, [int]$delayMs = 180) {
    [System.Windows.Forms.SendKeys]::SendWait($keys)
    Start-Sleep -Milliseconds $delayMs
}

function Focus-Window([IntPtr]$hWnd) {
    # Restore only a minimized window. SW_RESTORE on a maximized or snapped
    # window would return it to its old floating bounds, which can shrink it
    # and move it off to the side.
    if ([NightExtensionNative]::IsIconic($hWnd)) {
        [void][NightExtensionNative]::ShowWindow($hWnd, 9)
    }
    [void][NightExtensionNative]::SetForegroundWindow($hWnd)
    $shell = New-Object -ComObject WScript.Shell
    $processId = [uint32]0
    [void][NightExtensionNative]::GetWindowThreadProcessId($hWnd, [ref]$processId)
    try { [void]$shell.AppActivate($processId) } catch {}
    Start-Sleep -Milliseconds 280
}

function Find-ByName($parent, [string]$name) {
    $condition = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::NameProperty, $name)
    return $parent.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}

function Find-ById($parent, [string]$id) {
    $condition = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $id)
    return $parent.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}

function Get-LoadButton($page) {
    $element = Find-ByName $page "Load unpacked"
    if (-not $element) { $element = Find-ById $page "loadUnpacked" }
    return $element
}

function Get-DevModeToggle($page) {
    $element = Find-ById $page "devMode"
    if (-not $element) { $element = Find-ByName $page "Developer mode" }
    return $element
}

function Get-ExtensionCard($page) {
    $all = $page.FindAll(
        [System.Windows.Automation.TreeScope]::Descendants,
        [System.Windows.Automation.Condition]::TrueCondition)
    foreach ($element in $all) {
        $name = $element.Current.Name
        if ($name -and $name.Contains($script:ExtensionId)) {
            return $element
        }
    }
    return $null
}

function Invoke-Element($element) {
    try {
        $element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
        return
    } catch {}

    try {
        $element.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
        return
    } catch {}

    $rect = $element.Current.BoundingRectangle
    if ($rect.Width -le 0 -or $rect.Height -le 0) {
        throw "The button was not in a clickable place."
    }
    Click-At ([int]($rect.X + $rect.Width / 2)) ([int]($rect.Y + $rect.Height / 2))
}

function Set-DevModeOn($page) {
    $toggle = Get-DevModeToggle $page
    if (-not $toggle) { return $false }

    $state = $null
    try {
        $state = $toggle.GetCurrentPattern(
            [System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState
    } catch {}

    if ($state -eq [System.Windows.Automation.ToggleState]::On) { return $true }

    Invoke-Element $toggle
    Start-Sleep -Milliseconds 800
    return $true
}

function Get-ChromeUserDataDir {
    $regPaths = @(
        "HKLM:\SOFTWARE\Policies\Google\Chrome",
        "HKCU:\SOFTWARE\Policies\Google\Chrome"
    )
    $userDataDir = $null
    foreach ($path in $regPaths) {
        $value = (Get-ItemProperty -Path $path -Name "UserDataDir" -ErrorAction SilentlyContinue).UserDataDir
        if ($value) {
            $userDataDir = $value
            break
        }
    }
    if (-not $userDataDir) {
        return (Join-Path $env:LOCALAPPDATA "Google\Chrome\User Data")
    }

    $userDataDir = $userDataDir -replace '\$\{local_app_data\}', $env:LOCALAPPDATA `
                               -replace '\$\{roaming_app_data\}', $env:APPDATA `
                               -replace '\$\{user_name\}', $env:USERNAME
    return [System.Environment]::ExpandEnvironmentVariables($userDataDir)
}

function Get-ChromeProfile([string]$userDataDir) {
    if ($ProfileDirectory) { return $ProfileDirectory }
    $localState = Join-Path $userDataDir "Local State"
    if (Test-Path -LiteralPath $localState) {
        try {
            $state = Get-Content -LiteralPath $localState -Raw | ConvertFrom-Json
            if ($state.profile -and $state.profile.last_used) {
                return [string]$state.profile.last_used
            }
        } catch {}
    }
    return "Default"
}

function Read-ChromePreferences([string]$userDataDir, [string]$profile) {
    $result = [pscustomobject]@{
        extension      = $null
        developer_mode = $null
        path           = ""
    }
    foreach ($name in @("Secure Preferences", "Preferences")) {
        $file = Join-Path (Join-Path $userDataDir $profile) $name
        if (-not (Test-Path -LiteralPath $file)) { continue }
        try {
            $json = Get-Content -LiteralPath $file -Raw | ConvertFrom-Json
        } catch {
            continue
        }
        if (-not $result.extension -and $json.extensions -and $json.extensions.settings) {
            $property = $json.extensions.settings.PSObject.Properties[$script:ExtensionId]
            if ($property) {
                $result.extension = $property.Value
                if ($property.Value.path) { $result.path = [string]$property.Value.path }
            }
        }
        if ($null -eq $result.developer_mode -and $json.extensions -and $json.extensions.ui) {
            $value = $json.extensions.ui.developer_mode
            if ($null -ne $value) { $result.developer_mode = [bool]$value }
        }
    }
    return $result
}

function Get-ComparablePath([string]$Path) {
    if (-not $Path) { return "" }
    return ($Path -replace '/', '\').TrimEnd('\').ToLowerInvariant()
}

function Test-SameExtensionDir([string]$Path) {
    if (-not $Path) { return $false }
    return (Get-ComparablePath $Path) -eq (Get-ComparablePath $script:ExtensionDir)
}

function Find-ChromeExecutable {
    if ($ChromePath -and (Test-Path -LiteralPath $ChromePath)) {
        return (Resolve-Path -LiteralPath $ChromePath).Path
    }
    $candidates = @(
        (Join-Path $env:ProgramFiles "Google\Chrome\Application\chrome.exe"),
        (Join-Path ${env:ProgramFiles(x86)} "Google\Chrome\Application\chrome.exe"),
        (Join-Path $env:LOCALAPPDATA "Google\Chrome\Application\chrome.exe")
    )
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path -LiteralPath $candidate)) {
            return (Resolve-Path -LiteralPath $candidate).Path
        }
    }
    return ""
}

function Invoke-OpenExtensions {
    $chromeExe = Find-ChromeExecutable
    if (-not $chromeExe) {
        return [pscustomobject]@{
            State = "no_chrome"; Code = 2; DeveloperMode = $false
            Message = "Chrome wasn't found on this PC."
            Detail = "Chrome executable not found."
        }
    }

    $userDataDir = Get-ChromeUserDataDir
    $profile = Get-ChromeProfile $userDataDir
    $script:ResolvedProfile = $profile

    Start-Process -FilePath $chromeExe -ArgumentList @("--profile-directory=$profile")
    $chromeHwnd = Wait-For { Find-ChromeWindow } "The Chrome window" 12000
    Focus-Window $chromeHwnd

    $script:PreviousClipboard = Get-Clipboard -Raw
    $script:ClipboardSaved = $true

    # Leave the extensions page open so the user can follow the manual steps.
    Send-Keys "^t" 350
    Set-Clipboard -Value "chrome://extensions"
    Send-Keys "^l" 160
    Send-Keys "^v" 320
    Send-Keys "{ENTER}" 900

    return [pscustomobject]@{
        State = "opened"; Code = 0; DeveloperMode = $false
        Message = "Chrome is open on the extensions page."
        Detail = "Opened profile $profile."
    }
}

function Invoke-ChromeSetup {
    if (-not (Test-Path -LiteralPath (Join-Path $ExtensionDir "manifest.json"))) {
        return [pscustomobject]@{
            State = "failed"; Code = 3; DeveloperMode = $false
            Message = "The add-on files are missing. Run the installer again."
            Detail = "No manifest.json in $ExtensionDir"
        }
    }

    $chromeExe = Find-ChromeExecutable
    if (-not $chromeExe) {
        return [pscustomobject]@{
            State = "no_chrome"; Code = 2; DeveloperMode = $false
            Message = "Chrome wasn't found on this PC."
            Detail = "Chrome executable not found."
        }
    }

    $userDataDir = Get-ChromeUserDataDir
    $profile = Get-ChromeProfile $userDataDir
    $script:ResolvedProfile = $profile
    $preferences = Read-ChromePreferences $userDataDir $profile
    # The ID alone is not enough: an older app folder can own the same add-on.
    # Compare the folder so setup moves it instead of reporting "already".
    $sameDir = Test-SameExtensionDir $preferences.path
    $alreadyInstalled = [bool]$preferences.extension -and $sameDir
    $developerMode = [bool]$preferences.developer_mode

    if ($alreadyInstalled -and $developerMode -and -not $Force) {
        return [pscustomobject]@{
            State = "already"; Code = 0; DeveloperMode = $true
            Message = "The Chrome add-on is already set up."
            Detail = "Extension $($script:ExtensionId) is loaded in profile $profile."
        }
    }

    # Launch Chrome with the profile the user is actually using. Opening the
    # extensions URL directly can turn into a blank New Tab when Chrome is
    # already running, so navigate after it is focused.
    $arguments = @("--profile-directory=$profile")
    Start-Process -FilePath $chromeExe -ArgumentList $arguments

    $chromeHwnd = [IntPtr]::Zero
    $chromeHwnd = Wait-For { Find-ChromeWindow } "The Chrome window" 12000
    Focus-Window $chromeHwnd

    $script:PreviousClipboard = Get-Clipboard -Raw
    $script:ClipboardSaved = $true

    # Use a fresh tab so the page the user was reading is not replaced. Close
    # it again once the add-on is confirmed.
    Send-Keys "^t" 350
    Set-Clipboard -Value "chrome://extensions"
    Send-Keys "^l" 160
    Send-Keys "^v" 320
    Send-Keys "{ENTER}" 1800

    $page = [System.Windows.Automation.AutomationElement]::FromHandle($chromeHwnd)
    $load = $null
    $card = $null
    $devToggle = $null

    $stop = [DateTime]::UtcNow.AddMilliseconds(12000)
    while ([DateTime]::UtcNow -lt $stop) {
        Test-TimeLeft
        $card = Get-ExtensionCard $page
        if ($card) { break }
        $load = Get-LoadButton $page
        $devToggle = Get-DevModeToggle $page
        if ($load -or $devToggle) {
            # The toolbar can render before the existing extension cards. Give
            # the page a moment so an installed add-on is never added twice.
            $settle = [DateTime]::UtcNow.AddMilliseconds(1600)
            while ([DateTime]::UtcNow -lt $settle) {
                $card = Get-ExtensionCard $page
                if ($card) { break }
                Start-Sleep -Milliseconds 200
            }
            break
        }
        Start-Sleep -Milliseconds 250
    }

    if (-not $card -and -not $load -and -not $devToggle) {
        # A second Enter recovers the case where the omnibox still has focus.
        Send-Keys "{ENTER}" 1600
        $card = Get-ExtensionCard $page
        $load = Get-LoadButton $page
        $devToggle = Get-DevModeToggle $page
    }

    if ($card -and $sameDir) {
        # This folder's add-on is already listed. Make sure developer mode is
        # on, then finish without adding a duplicate entry.
        [void](Set-DevModeOn $page)
        Send-Keys "^w" 300
        return [pscustomobject]@{
            State = "already"; Code = 0; DeveloperMode = $true
            Message = "The Chrome add-on is already set up."
            Detail = "Chrome already lists extension $($script:ExtensionId) from $ExtensionDir."
        }
    }

    if ($card) {
        # Chrome lists the same ID from an older folder. Keep going: loading
        # this folder is how the add-on moves to the current files.
    }

    if (-not $load) {
        [void](Set-DevModeOn $page)
        $load = Wait-For { Get-LoadButton $page } "The Load unpacked button" 8000
    }
    if (-not $load) {
        throw "Load unpacked did not appear."
    }

    Invoke-Element $load

    $picker = Wait-For { Find-Picker } "The folder picker" 9000
    [void][NightExtensionNative]::SetForegroundWindow($picker)
    Start-Sleep -Milliseconds 300

    $edit = Find-EditControl $picker
    if (-not $edit) { throw "The folder picker had no path field." }

    $rect = $edit.Rect
    Click-At ([int](($rect.Left + $rect.Right) / 2)) ([int](($rect.Top + $rect.Bottom) / 2))
    Start-Sleep -Milliseconds 220

    Set-Clipboard -Value $ExtensionDir
    Send-Keys "^a" 120
    Send-Keys "^v" 380
    Send-Keys "{TAB}" 220
    Send-Keys "{ENTER}" 1000

    if ([NightExtensionNative]::IsWindowVisible($picker)) {
        Send-Keys "{ENTER}" 1000
    }
    if ([NightExtensionNative]::IsWindowVisible($picker)) {
        Send-Keys "{ESC}" 250
        throw "The folder picker did not close."
    }

    # Chrome writes the accepted folder to its profile. The old card can stay
    # on screen for a moment, so wait for the path rather than the card.
    $refreshed = $null
    $stop = [DateTime]::UtcNow.AddMilliseconds(10000)
    while ([DateTime]::UtcNow -lt $stop) {
        Test-TimeLeft
        $refreshed = Read-ChromePreferences $userDataDir $profile
        if (Test-SameExtensionDir $refreshed.path) { break }
        Start-Sleep -Milliseconds 250
    }
    if (-not $refreshed -or -not (Test-SameExtensionDir $refreshed.path)) {
        throw "Chrome kept the older add-on folder."
    }

    Send-Keys "^w" 250
    return [pscustomobject]@{
        State = "installed"; Code = 0; DeveloperMode = $true
        Message = "The Chrome add-on is ready."
        Detail = "Added extension $($script:ExtensionId) from $ExtensionDir."
    }
}

$result = $null
try {
    if ($OpenExtensionsOnly) {
        $result = Invoke-OpenExtensions
    } else {
        $result = Invoke-ChromeSetup
    }
} catch {
    try {
        $picker = Find-Picker
        if ($picker -ne [IntPtr]::Zero) {
            [void][NightExtensionNative]::SetForegroundWindow($picker)
            Send-Keys "{ESC}" 200
        }
    } catch {}

    $detail = $_.Exception.Message
    $message = if ($OpenExtensionsOnly) {
        "Chrome couldn't be opened."
    } else {
        "Chrome didn't finish adding the add-on."
    }
    if ($detail -like "*took too long*") {
        $message = "Chrome took too long to respond."
    } elseif (-not $OpenExtensionsOnly -and ($detail -like "*not found*" -or $detail -like "*did not appear*")) {
        $message = "Chrome changed while we were setting it up."
    }
    $result = [pscustomobject]@{
        State = "failed"; Code = 3; DeveloperMode = $false
        Message = $message
        Detail = $detail
    }
} finally {
    if ($script:ClipboardSaved) {
        try { Set-Clipboard -Value $script:PreviousClipboard } catch {}
    }
}

if (-not $result) {
    $result = [pscustomobject]@{
        State = "failed"; Code = 3; DeveloperMode = $false
        Message = "Chrome didn't finish adding the add-on."
        Detail = "The setup produced no result."
    }
}

Write-NightStatus $result.State $result.Message $result.Detail $result.Code $result.DeveloperMode
