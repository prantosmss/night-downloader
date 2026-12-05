# A small, calm progress window shared by the installer and uninstaller.
# It uses the same monochrome surface as the app and one continuous bar.
# Set NIGHT_NO_UI=1 to run without a window (used by automated checks).

function New-NightRoundedRegion([int]$Width, [int]$Height) {
    if ($Width -le 0 -or $Height -le 0) { return $null }
    $radius = [Math]::Min([int]($Height / 2), [int]($Width / 2))
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $diameter = $radius * 2
    $path.AddArc(0, 0, $diameter, $diameter, 180, 90)
    $path.AddArc($Width - $diameter, 0, $diameter, $diameter, 270, 90)
    $path.AddArc($Width - $diameter, $Height - $diameter, $diameter, $diameter, 0, 90)
    $path.AddArc(0, $Height - $diameter, $diameter, $diameter, 90, 90)
    $path.CloseFigure()
    $region = New-Object System.Drawing.Region($path)
    $path.Dispose()
    return $region
}

function Start-NightProgress([string]$Title, [string]$Message) {
    if ($env:NIGHT_NO_UI -eq "1") { return }
    try {
        Add-Type -AssemblyName System.Windows.Forms
        Add-Type -AssemblyName System.Drawing

        $form = New-Object System.Windows.Forms.Form
        $form.Text = $Title
        $form.FormBorderStyle = [System.Windows.Forms.FormBorderStyle]::None
        $form.StartPosition = [System.Windows.Forms.FormStartPosition]::CenterScreen
        $form.ClientSize = New-Object System.Drawing.Size(420, 148)
        $form.BackColor = [System.Drawing.Color]::FromArgb(20, 20, 20)
        $form.ForeColor = [System.Drawing.Color]::White
        $form.ShowInTaskbar = $false
        $form.TopMost = $true

        $titleLabel = New-Object System.Windows.Forms.Label
        $titleLabel.Text = $Title
        $titleLabel.Font = New-Object System.Drawing.Font("Segoe UI", 15, [System.Drawing.FontStyle]::Bold)
        $titleLabel.ForeColor = [System.Drawing.Color]::White
        $titleLabel.AutoSize = $false
        $titleLabel.Location = New-Object System.Drawing.Point(24, 24)
        $titleLabel.Size = New-Object System.Drawing.Size(372, 28)
        $form.Controls.Add($titleLabel)

        $status = New-Object System.Windows.Forms.Label
        $status.Text = $Message
        $status.Font = New-Object System.Drawing.Font("Segoe UI", 10, [System.Drawing.FontStyle]::Regular)
        $status.ForeColor = [System.Drawing.Color]::FromArgb(163, 163, 163)
        $status.AutoSize = $false
        $status.Location = New-Object System.Drawing.Point(24, 62)
        $status.Size = New-Object System.Drawing.Size(372, 22)
        $form.Controls.Add($status)

        $track = New-Object System.Windows.Forms.Panel
        $track.Location = New-Object System.Drawing.Point(24, 104)
        $track.Size = New-Object System.Drawing.Size(372, 6)
        $track.BackColor = [System.Drawing.Color]::FromArgb(48, 48, 48)
        $track.Region = New-NightRoundedRegion 372 6
        $form.Controls.Add($track)

        $fill = New-Object System.Windows.Forms.Panel
        $fill.Location = New-Object System.Drawing.Point(0, 0)
        $fill.Size = New-Object System.Drawing.Size(0, 6)
        $fill.BackColor = [System.Drawing.Color]::White
        $track.Controls.Add($fill)

        $percent = New-Object System.Windows.Forms.Label
        $percent.Text = "0%"
        $percent.Font = New-Object System.Drawing.Font("Consolas", 9, [System.Drawing.FontStyle]::Regular)
        $percent.ForeColor = [System.Drawing.Color]::FromArgb(138, 138, 138)
        $percent.AutoSize = $false
        $percent.TextAlign = [System.Drawing.ContentAlignment]::MiddleRight
        $percent.Location = New-Object System.Drawing.Point(24, 118)
        $percent.Size = New-Object System.Drawing.Size(372, 20)
        $form.Controls.Add($percent)

        # A soft 12 px rounded card with a hairline border.
        $radius = 12
        $path = New-Object System.Drawing.Drawing2D.GraphicsPath
        $diameter = $radius * 2
        $path.AddArc(0, 0, $diameter, $diameter, 180, 90)
        $path.AddArc($form.Width - $diameter, 0, $diameter, $diameter, 270, 90)
        $path.AddArc($form.Width - $diameter, $form.Height - $diameter, $diameter, $diameter, 0, 90)
        $path.AddArc(0, $form.Height - $diameter, $diameter, $diameter, 90, 90)
        $path.CloseFigure()
        $form.Region = New-Object System.Drawing.Region($path)
        $form.Add_Paint({
                $pen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(48, 48, 48), 1)
                $graphics = $_.Graphics
                $graphics.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
                $graphics.DrawPath($pen, $path)
                $pen.Dispose()
            })

        $script:NightProgress = @{
            Form    = $form
            Status  = $status
            Fill    = $fill
            Percent = $percent
            Track   = $track
        }
        $form.Show()
        [System.Windows.Forms.Application]::DoEvents()
    } catch {
        # A progress window must never stop the install.
        $script:NightProgress = $null
    }
}

function Set-NightProgress([string]$Message, [int]$Percent) {
    if ($null -eq $script:NightProgress) { return }
    try {
        $value = [Math]::Max(0, [Math]::Min(100, $Percent))
        $script:NightProgress.Status.Text = $Message
        $width = if ($value -le 0) {
            0
        } else {
            [Math]::Max(6, [int]($script:NightProgress.Track.Width * $value / 100))
        }
        $script:NightProgress.Fill.Width = $width
        $oldRegion = $script:NightProgress.Fill.Region
        $script:NightProgress.Fill.Region = New-NightRoundedRegion $width 6
        if ($null -ne $oldRegion) { $oldRegion.Dispose() }
        $script:NightProgress.Percent.Text = "$value%"
        [System.Windows.Forms.Application]::DoEvents()
    } catch {
        # A progress window must never stop the install.
    }
}

function Close-NightProgress {
    if ($null -eq $script:NightProgress) { return }
    try {
        $script:NightProgress.Form.Close()
        $script:NightProgress.Form.Dispose()
    } catch {
        # Nothing to clean up.
    }
    $script:NightProgress = $null
}
