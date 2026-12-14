$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$outDir = Join-Path (Get-Location) 'assets'
New-Item -ItemType Directory -Path $outDir -Force | Out-Null

function New-AppBitmap {
    param([int]$Size)
    $bmp = New-Object System.Drawing.Bitmap($Size, $Size)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit
    $g.Clear([System.Drawing.Color]::Transparent)

    # Rounded teal background.
    $rect = New-Object System.Drawing.Rectangle(0, 0, $Size, $Size)
    $radius = [int]($Size * 0.22)
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $path.AddArc($rect.X, $rect.Y, $radius * 2, $radius * 2, 180, 90)
    $path.AddArc($rect.Right - $radius * 2, $rect.Y, $radius * 2, $radius * 2, 270, 90)
    $path.AddArc($rect.Right - $radius * 2, $rect.Bottom - $radius * 2, $radius * 2, $radius * 2, 0, 90)
    $path.AddArc($rect.X, $rect.Bottom - $radius * 2, $radius * 2, $radius * 2, 90, 90)
    $path.CloseFigure()
    $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        (New-Object System.Drawing.Point(0, 0)),
        (New-Object System.Drawing.Point(0, $Size)),
        [System.Drawing.Color]::FromArgb(13, 92, 99),
        [System.Drawing.Color]::FromArgb(22, 125, 127))
    $g.FillPath($brush, $path)
    $brush.Dispose()
    $path.Dispose()

    # White document sheet.
    $sheetW = [int]($Size * 0.44)
    $sheetH = [int]($Size * 0.56)
    $sheetX = [int](($Size - $sheetW) / 2)
    $sheetY = [int](($Size - $sheetH) / 2) - [int]($Size * 0.02)
    $sheet = New-Object System.Drawing.Rectangle($sheetX, $sheetY, $sheetW, $sheetH)
    $g.FillRectangle([System.Drawing.Brushes]::White, $sheet)
    # Folded corner.
    $fold = [int]($Size * 0.12)
    $corner = @(
        (New-Object System.Drawing.Point(($sheetX + $sheetW - $fold), $sheetY)),
        (New-Object System.Drawing.Point(($sheetX + $sheetW), $sheetY)),
        (New-Object System.Drawing.Point(($sheetX + $sheetW), ($sheetY + $fold))))
    $g.FillPolygon((New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(185, 232, 227))), $corner)
    # Page lines suggesting counted pages.
    $pen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(13, 92, 99), [Math]::Max(1, [int]($Size / 64)))
    for ($i = 0; $i -lt 3; $i++) {
        $y = $sheetY + [int]($Size * (0.22 + $i * 0.11))
        $x1 = $sheetX + [int]($Size * 0.07)
        $x2 = $sheetX + $sheetW - [int]($Size * 0.07)
        if ($i -eq 2) { $x2 = $sheetX + [int]($sheetW * 0.55) }
        $g.DrawLine($pen, $x1, $y, $x2, $y)
    }
    $pen.Dispose()
    $g.Dispose()
    return $bmp
}

# Render PNGs and pack them into a multi-image ICO (PNG-compressed entries,
# supported since Windows Vista).
$sizes = @(16, 24, 32, 48, 64, 128, 256)
$images = @()
foreach ($size in $sizes) {
    $bmp = New-AppBitmap $size
    $stream = New-Object System.IO.MemoryStream
    $bmp.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    $images += @{ Size = $size; Bytes = $stream.ToArray() }
    $stream.Dispose()
}

$icoPath = Join-Path $outDir 'app.ico'
$fs = [System.IO.File]::Create($icoPath)
$bw = New-Object System.IO.BinaryWriter($fs)
$bw.Write([uint16]0)          # reserved
$bw.Write([uint16]1)          # type = icon
$bw.Write([uint16]$images.Count)
$offset = 6 + 16 * $images.Count
foreach ($img in $images) {
    $dim = if ($img.Size -ge 256) { 0 } else { $img.Size }
    $bw.Write([byte]$dim)     # width (0 = 256)
    $bw.Write([byte]$dim)     # height
    $bw.Write([byte]0)        # palette
    $bw.Write([byte]0)        # reserved
    $bw.Write([uint16]1)      # planes
    $bw.Write([uint16]32)     # bit count
    $bw.Write([uint32]$img.Bytes.Length)
    $bw.Write([uint32]$offset)
    $offset += $img.Bytes.Length
}
foreach ($img in $images) { $bw.Write($img.Bytes) }
$bw.Close()
$fs.Close()

$pngPreview = Join-Path $outDir 'app-preview.png'
$big = New-AppBitmap 256
$big.Save($pngPreview, [System.Drawing.Imaging.ImageFormat]::Png)
$big.Dispose()

Write-Output ("ICO: $icoPath (" + (Get-Item $icoPath).Length + " bytes)")
Write-Output ("Preview: $pngPreview")
