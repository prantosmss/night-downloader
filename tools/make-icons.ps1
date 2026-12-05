# Builds the icon files used by the window, the tray and the installer.
# Run from the repository root: powershell -File tools/make-icons.ps1
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

$root = Split-Path $PSScriptRoot -Parent
$assets = Join-Path $root "assets"
$source = Join-Path $assets "night-downloader-mark-dark-512.png"

function New-RoundedRectanglePath([float]$x, [float]$y, [float]$w, [float]$h, [float]$r) {
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $r * 2
    $path.AddArc($x, $y, $d, $d, 180, 90)
    $path.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $path.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90)
    $path.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $path.CloseFigure()
    return $path
}

# Simplified mark for the 16-32 px notification area: a dark tile and three
# thicker white bars so the shape survives downscaling.
function New-TrayBitmap([int]$size) {
    $bmp = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.Clear([System.Drawing.Color]::Transparent)
    $pad = [math]::Max(1, [math]::Round($size * 0.06))
    $side = $size - 2 * $pad
    $radius = [math]::Max(2, [math]::Round($size * 0.22))
    $path = New-RoundedRectanglePath $pad $pad $side $side $radius
    $g.FillPath((New-Object System.Drawing.SolidBrush ([System.Drawing.ColorTranslator]::FromHtml("#080808"))), $path)
    $barW = [math]::Round($size * 0.50)
    $barH = [math]::Max(1, [math]::Round($size * 0.10))
    $gap = [math]::Max(1, [math]::Round($size * 0.09))
    $x = [math]::Round(($size - $barW) / 2)
    $top = [math]::Round(($size - (3 * $barH + 2 * $gap)) / 2)
    $brush = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::White)
    for ($i = 0; $i -lt 3; $i++) {
        $y = $top + $i * ($barH + $gap)
        $g.FillRectangle($brush, $x, $y, $barW, $barH)
    }
    $brush.Dispose()
    $path.Dispose()
    $g.Dispose()
    return $bmp
}

$tray32 = New-TrayBitmap 32
$tray32.Save((Join-Path $assets "tray-icon.png"), [System.Drawing.Imaging.ImageFormat]::Png)
$tray32.Dispose()

# Multi-size .ico with PNG-compressed entries (supported since Windows Vista).
$sizes = @(16, 24, 32, 48, 256)
$images = @()
$original = [System.Drawing.Image]::FromFile($source)
foreach ($size in $sizes) {
    $bmp = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)
    $g.DrawImage($original, 0, 0, $size, $size)
    $g.Dispose()
    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $images += ,@($size, $ms.ToArray())
    $bmp.Dispose()
}
$original.Dispose()

$out = New-Object System.IO.MemoryStream
$w = New-Object System.IO.BinaryWriter($out)
$w.Write([UInt16]0)          # reserved
$w.Write([UInt16]1)          # icon
$w.Write([UInt16]$images.Count)
$offset = 6 + 16 * $images.Count
foreach ($entry in $images) {
    $size = $entry[0]
    $bytes = $entry[1]
    $w.Write([byte]$(if ($size -ge 256) { 0 } else { $size }))
    $w.Write([byte]$(if ($size -ge 256) { 0 } else { $size }))
    $w.Write([byte]0)
    $w.Write([byte]0)
    $w.Write([UInt16]1)
    $w.Write([UInt16]32)
    $w.Write([UInt32]$bytes.Length)
    $w.Write([UInt32]$offset)
    $offset += $bytes.Length
}
foreach ($entry in $images) { $w.Write([byte[]]$entry[1]) }
$w.Flush()
[System.IO.File]::WriteAllBytes((Join-Path $assets "app.ico"), $out.ToArray())
$w.Dispose()
$out.Dispose()

Write-Output "wrote assets/tray-icon.png and assets/app.ico"
