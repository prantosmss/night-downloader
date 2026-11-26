# Generates data/aria2-options.json from the bundled component's own option
# list, merged with the hand-written friendly copy in data/option-friendly.json.
# Run from the repository root:
#   powershell -File tools/gen-options.ps1
$ErrorActionPreference = "Stop"

$root = Split-Path $PSScriptRoot -Parent
$engine = Join-Path $root "crates\nh-app\resources\aria2c.exe"
$friendlyPath = Join-Path $root "data\option-friendly.json"
$outPath = Join-Path $root "data\aria2-options.json"

if (-not (Test-Path $engine)) { throw "missing $engine; run tools/fetch-engine.ps1 first" }

$friendly = [System.IO.File]::ReadAllText($friendlyPath, [System.Text.Encoding]::UTF8) | ConvertFrom-Json
$friendlyMap = @{}
foreach ($property in $friendly.PSObject.Properties) { $friendlyMap[$property.Name] = $property.Value }

# Options the app owns and must never let a settings value override.
$managed = @(
    "help", "version", "enable-rpc", "rpc-listen-port", "rpc-listen-all",
    "rpc-secret", "rpc-user", "rpc-passwd", "rpc-allow-origin-all",
    "rpc-certificate", "rpc-private-key", "rpc-secure", "rpc-save-upload-metadata",
    "rpc-max-request-size", "no-conf", "conf-path", "dir", "out", "log",
    "log-level", "save-session", "save-session-interval", "auto-save-interval",
    "input-file", "deferred-input", "daemon", "stop", "gid", "force-save",
    "max-download-result", "keep-unfinished-download-result", "save-not-found",
    # The app always writes files as bytes arrive; a whole-file reservation is
    # never offered because it can fill a drive before the data is downloaded.
    "file-allocation"
)

$lines = & $engine --help=#all
if ($LASTEXITCODE -ne 0) { throw "the component did not print its options" }

$blocks = @()
$current = $null
foreach ($line in $lines) {
    # Real option lines start with exactly one space. Wrapped descriptions are
    # indented far more and may themselves mention an option name.
    if ($line -match '^ (?:-\w, )?--([a-z0-9-]+)(?:[=\[]([^\s\]]*))?\s*(.*)$') {
        if ($current) { $blocks += $current }
        $current = [ordered]@{
            name = $matches[1]
            description = $matches[3].Trim()
            possible = ""
            default = ""
            tags = ""
            in_description = $true
        }
    } elseif ($current) {
        $trim = $line.Trim()
        if ($trim -match '^Possible Values:\s*(.*)$') {
            $current.possible = $matches[1]
            $current.in_description = $false
        } elseif ($trim -match '^Default:\s*(.*)$') {
            $current.default = $matches[1]
            $current.in_description = $false
        } elseif ($trim -match '^Tags:\s*(.*)$') {
            $current.tags = $matches[1]
            $current.in_description = $false
        } elseif ($current.in_description -and $trim) {
            $current.description = ($current.description + " " + $trim).Trim()
        }
    }
}
if ($current) { $blocks += $current }

$seen = @{}
$entries = @()
foreach ($block in $blocks) {
    $name = $block.name
    if ($seen.ContainsKey($name)) { continue }
    $seen[$name] = $true
    if ($managed -contains $name) { continue }

    $copy = $friendlyMap[$name]
    $advanced = $null -eq $copy
    $description = ($block.description -replace '\s+', ' ').Trim()
    if ($description -match '^(.+?[.!?])(\s|$)') { $description = $matches[1] }
    if (-not $description) { $description = "Advanced option." }

    $tags = @($block.tags -split ',' | ForEach-Object { $_.Trim() })
    $category = "Advanced"
    if ($tags -contains "#bittorrent" -or $tags -contains "#metalink") { $category = "Torrents & extras" }
    elseif ($tags -contains "#rpc") { $category = "Connection control" }
    elseif ($tags -contains "#file") { $category = "Disk space" }
    elseif ($tags -contains "#http" -or $tags -contains "#https" -or $tags -contains "#ftp") { $category = "Network" }
    elseif ($tags -contains "#basic" -or $tags -contains "#advanced") { $category = "General" }

    $type = "text"
    $possible = ($block.possible -replace '\s+', ' ').Trim()
    $default = $block.default.Trim()
    if ($possible -eq "true, false") {
        $type = "bool"
        if (-not $default) { $default = "false" }
    } elseif ($default -match '^\d+$') {
        $type = "int"
    } elseif ($default -match '^\d+[KMG]$') {
        $type = "size"
    }

    $entry = [ordered]@{
        name = $name
        label = $name
        description = $description
        type = $type
        default = $default
        category = $category
        scope = "after_restart"
    }

    if (-not $advanced) {
        $entry.label = [string]$copy.label
        $entry.description = [string]$copy.description
        if ($copy.type) { $entry.type = [string]$copy.type }
        if ($copy.category) { $entry.category = [string]$copy.category }
        if ($copy.scope) { $entry.scope = [string]$copy.scope }
        if ($null -ne $copy.default) { $entry.default = [string]$copy.default }
        if ($copy.choices) {
            $entry.choices = @($copy.choices | ForEach-Object {
                [ordered]@{ value = [string]$_.value; label = [string]$_.label }
            })
        }
        if ($copy.risk) { $entry.risk = [string]$copy.risk }
        if ($copy.warning) { $entry.warning = [string]$copy.warning }
    } else {
        $entry.advanced = $true
    }

    $entries += [pscustomobject]$entry
}

$order = @(
    "General", "Speed & connections", "Disk space", "Saving files", "Network",
    "Torrents & extras", "Connection control", "Advanced"
)
$entries = $entries | Sort-Object `
    @{ Expression = { $i = $order.IndexOf($_.category); if ($i -lt 0) { 99 } else { $i } } },
    @{ Expression = { if ($_.advanced) { 1 } else { 0 } } },
    @{ Expression = { $_.label } }

$json = $entries | ConvertTo-Json -Depth 8
[System.IO.File]::WriteAllText($outPath, $json + "`n", (New-Object System.Text.UTF8Encoding($false)))
$curated = ($entries | Where-Object { -not $_.advanced }).Count
Write-Output "wrote ${outPath}: $($entries.Count) options, ${curated} friendly, $($entries.Count - $curated) advanced"
