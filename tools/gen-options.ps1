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
foreach ($property in $friendly.options.PSObject.Properties) { $friendlyMap[$property.Name] = $property.Value }
$composites = @($friendly.composites)

$categoryOrder = @("Downloads", "Saving", "Network", "Browser & pop-ups", "Appearance", "Advanced")
function Category-Rank([string]$name) {
    $index = $categoryOrder.IndexOf($name)
    if ($index -lt 0) { return 99 }
    return $index
}

# Advanced rows may show technical words. General rows never do, so an
# auto-generated label must not leak a raw option name into general mode.
function Humanize-Name([string]$name) {
    $acronyms = @{
        "rpc" = "RPC"; "dht" = "DHT"; "bt" = "BT"; "tls" = "TLS"; "ssl" = "SSL";
        "http" = "HTTP"; "https" = "HTTPS"; "ftp" = "FTP"; "sftp" = "SFTP";
        "url" = "URL"; "uri" = "URI"; "ipv4" = "IPv4"; "ipv6" = "IPv6";
        "dns" = "DNS"; "tcp" = "TCP"; "udp" = "UDP"; "gid" = "GID";
        "ca" = "CA"; "sha" = "SHA"; "md5" = "MD5"; "uuid" = "UUID";
        "json" = "JSON"; "xml" = "XML"; "utp" = "uTP"; "pex" = "PEX";
        "lpd" = "LPD"; "magnet" = "Magnet"; "metalink" = "Metalink";
    }
    $words = @($name -split '-')
    for ($i = 0; $i -lt $words.Count; $i++) {
        if ($acronyms.ContainsKey($words[$i])) {
            $words[$i] = $acronyms[$words[$i]]
        }
    }
    $text = $words -join ' '
    if ($text.Length -gt 0) {
        $text = $text.Substring(0, 1).ToUpperInvariant() + $text.Substring(1)
    }
    return $text
}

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
    $general = $null -ne $copy -and [string]$copy.mode -eq "general"
    $mode = if ($general) { "general" } else { "advanced" }
    $description = ($block.description -replace '\s+', ' ').Trim()
    if ($description -match '^(.+?[.!?])(\s|$)') { $description = $matches[1] }
    if (-not $description) { $description = "Advanced option." }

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

    $label = Humanize-Name $name
    $category = "Advanced"
    $technical = $null
    $scope = "after_restart"

    if ($general) {
        $label = [string]$copy.label
        $description = [string]$copy.description
        $category = [string]$copy.category
        if ($copy.type) { $type = [string]$copy.type }
        if ($copy.scope) { $scope = [string]$copy.scope }
        if ($null -ne $copy.default) { $default = [string]$copy.default }
    } elseif ($null -ne $copy) {
        $label = [string]$copy.label
        $description = [string]$copy.description
        if ($copy.type) { $type = [string]$copy.type }
        if ($copy.scope) { $scope = [string]$copy.scope }
        if ($null -ne $copy.default) { $default = [string]$copy.default }
        $technical = if ($copy.technical) { [string]$copy.technical } else { $name }
    } else {
        $technical = $name
    }

    if ($categoryOrder -notcontains $category) {
        throw "option '$name' uses unknown group '$category'"
    }
    if ($mode -eq "advanced" -and -not $technical) { $technical = $name }

    $entry = [ordered]@{
        name = $name
        label = $label
        description = $description
        type = $type
        default = $default
        category = $category
        scope = $scope
        mode = $mode
    }
    if ($technical) { $entry.technical = $technical }
    if ($copy) {
        foreach ($field in @("unit", "min", "max", "step", "zero_label")) {
            if ($copy.PSObject.Properties.Name -contains $field) { $entry[$field] = $copy.$field }
        }
        if ($copy.choices) {
            $entry.choices = @($copy.choices | ForEach-Object {
                [ordered]@{ value = [string]$_.value; label = [string]$_.label }
            })
        }
        if ($copy.risk) { $entry.risk = [string]$copy.risk }
        if ($copy.warning) { $entry.warning = [string]$copy.warning }
    }

    $entries += [pscustomobject]$entry
}

# Composite rows wrap one or more underlying options. The underlying options
# stay in the schema above, marked advanced, so power users can still reach
# every engine value.
foreach ($composite in $composites) {
    $category = [string]$composite.category
    if ($categoryOrder -notcontains $category) {
        throw "composite '$($composite.name)' uses unknown group '$category'"
    }
    if ($composite.PSObject.Properties.Name -contains "options") {
        foreach ($option in @($composite.options)) {
            if (-not $seen.ContainsKey([string]$option)) {
                throw "composite '$($composite.name)' references missing option '$option'"
            }
        }
    }
    if ($composite.PSObject.Properties.Name -contains "adjust" -and $composite.adjust) {
        if (-not $seen.ContainsKey([string]$composite.adjust)) {
            throw "composite '$($composite.name)' references missing option '$($composite.adjust)'"
        }
    }
    $entry = [ordered]@{
        name = [string]$composite.name
        label = [string]$composite.label
        description = [string]$composite.description
        type = [string]$composite.type
        default = [string]$composite.default
        category = $category
        scope = [string]$composite.scope
        mode = "general"
    }
    foreach ($field in @("unit", "min", "max", "step", "zero_label", "options", "adjust", "adjust_label", "on_value")) {
        if ($composite.PSObject.Properties.Name -contains $field) { $entry[$field] = $composite.$field }
    }
    if ($composite.choices) {
        $entry.choices = @($composite.choices | ForEach-Object {
            $values = [ordered]@{}
            if ($_.values) {
                foreach ($property in $_.values.PSObject.Properties) {
                    $values[$property.Name] = [string]$property.Value
                }
            }
            [ordered]@{
                value = [string]$_.value
                label = [string]$_.label
                values = $values
            }
        })
    }
    $entries += [pscustomobject]$entry
}

$entries = $entries | Sort-Object `
    @{ Expression = { Category-Rank $_.category } }, `
    @{ Expression = { if ($_.mode -eq "advanced") { 1 } else { 0 } } }, `
    @{ Expression = { $_.label } }

$json = $entries | ConvertTo-Json -Depth 8
[System.IO.File]::WriteAllText($outPath, $json + "`n", (New-Object System.Text.UTF8Encoding($false)))
$general = ($entries | Where-Object { $_.mode -eq "general" }).Count
$advanced = ($entries | Where-Object { $_.mode -eq "advanced" }).Count
Write-Output "wrote ${outPath}: $($entries.Count) options, ${general} general, ${advanced} advanced"
