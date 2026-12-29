param(
    [string]$OutDir = "assets"
)

Add-Type -AssemblyName System.Drawing

function New-RoundedRectPath {
    param([float]$x, [float]$y, [float]$w, [float]$h, [float]$r)
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $r * 2
    $path.AddArc($x, $y, $d, $d, 180, 90)
    $path.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $path.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90)
    $path.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $path.CloseFigure()
    return $path
}

function Draw-Icon {
    param([int]$Size, [string]$Mode)
    $bmp = New-Object System.Drawing.Bitmap($Size, $Size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.Clear([System.Drawing.Color]::Transparent)

    $s = [float]$Size
    $pad = [float]($s * 0.0)
    $w = [float]($s - $pad * 2)
    $r = [float]($w * 0.22)
    $path = New-RoundedRectPath -x $pad -y $pad -w $w -h $w -r $r

    if ($Mode -eq "normal") {
        $bg = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
            (New-Object System.Drawing.PointF(0, 0)),
            (New-Object System.Drawing.PointF($s, $s)),
            [System.Drawing.Color]::FromArgb(255, 20, 34, 52),
            [System.Drawing.Color]::FromArgb(255, 6, 11, 18))
        $border = [System.Drawing.Color]::FromArgb(255, 76, 194, 255)
        $glyph = [System.Drawing.Color]::FromArgb(255, 255, 255, 255)
        $dot = [System.Drawing.Color]::FromArgb(255, 76, 194, 255)
    } else {
        $bg = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
            (New-Object System.Drawing.PointF(0, 0)),
            (New-Object System.Drawing.PointF($s, $s)),
            [System.Drawing.Color]::FromArgb(255, 96, 105, 118),
            [System.Drawing.Color]::FromArgb(255, 52, 59, 70))
        $border = [System.Drawing.Color]::FromArgb(255, 178, 188, 200)
        $glyph = [System.Drawing.Color]::FromArgb(235, 255, 255, 255)
        $dot = [System.Drawing.Color]::FromArgb(220, 203, 213, 225)
    }

    $g.FillPath($bg, $path)

    # Top-left highlight (drawn before the border so the ring stays crisp).
    $penWidth = [Math]::Max(1.0, $s * 0.032)
    $highlightRect = New-Object System.Drawing.RectangleF(($pad + $penWidth * 2), ($pad + $penWidth * 2), ($w - $penWidth * 4), ($w * 0.42))
    $highlightBrush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        $highlightRect,
        [System.Drawing.Color]::FromArgb(46, 255, 255, 255),
        [System.Drawing.Color]::FromArgb(0, 255, 255, 255),
        90)
    $g.FillPath($highlightBrush, $path)

    # Inset the ring by a fraction of a pixel so anti-aliasing never clips it
    # against the bitmap edges at small tray sizes.
    $inset = [Math]::Max(0.75, $s * 0.018)
    $borderPath = New-RoundedRectPath -x $inset -y $inset -w ($w - $inset * 2) -h ($w - $inset * 2) -r ([Math]::Max(0.0, $r - $inset))
    $pen = New-Object System.Drawing.Pen($border, $penWidth)
    $pen.Alignment = [System.Drawing.Drawing2D.PenAlignment]::Inset
    $g.DrawPath($pen, $borderPath)

    # Glyph "A"
    $family = New-Object System.Drawing.FontFamily("Segoe UI Variable Display")
    $style = [System.Drawing.FontStyle]::Bold
    if (-not $family.IsStyleAvailable($style)) { $style = [System.Drawing.FontStyle]::Regular }
    $fontSize = [float]($w * 0.62)
    $font = New-Object System.Drawing.Font($family, $fontSize, $style, [System.Drawing.GraphicsUnit]::Pixel)
    $fmt = New-Object System.Drawing.StringFormat
    $fmt.Alignment = [System.Drawing.StringAlignment]::Center
    $fmt.LineAlignment = [System.Drawing.StringAlignment]::Center
    $textRect = New-Object System.Drawing.RectangleF(0, [float]($s * 0.015), $s, $s)
    $glyphBrush = New-Object System.Drawing.SolidBrush($glyph)
    $g.DrawString("A", $font, $glyphBrush, $textRect, $fmt)

    # Status dot
    $dotR = [float]($w * 0.075)
    $dotX = [float]($pad + $w * 0.80)
    $dotY = [float]($pad + $w * 0.19)
    $dotBrush = New-Object System.Drawing.SolidBrush($dot)
    $g.FillEllipse($dotBrush, [float]($dotX - $dotR), [float]($dotY - $dotR), [float]($dotR * 2), [float]($dotR * 2))

    $g.Dispose()
    return $bmp
}

$sizes = @(16, 20, 24, 32, 40, 48, 64, 256)
$tmp = Join-Path $env:TEMP ("keylume-icon-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmp | Out-Null

foreach ($mode in @("normal", "paused")) {
    $entry = @()
    foreach ($size in $sizes) {
        $bmp = Draw-Icon -Size $size -Mode $mode
        $p = Join-Path $tmp ("{0}-{1}.png" -f $mode, $size)
        $bmp.Save($p, [System.Drawing.Imaging.ImageFormat]::Png)
        $bmp.Dispose()
        $entry += [pscustomobject]@{ Size = $size; Path = $p }
    }
    $entry | ConvertTo-Json | Set-Content (Join-Path $tmp ("{0}.json" -f $mode)) -Encoding UTF8
}

Write-Output $tmp
