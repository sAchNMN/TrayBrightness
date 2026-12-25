$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing.Common

$sizes = 16, 20, 24, 28, 32, 40, 48, 64, 128
$images = foreach ($size in $sizes) {
    $bitmap = [Drawing.Bitmap]::new($size, $size)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $stream = [IO.MemoryStream]::new()
    $color = [Drawing.Color]::FromArgb(128, 128, 128)
    $pen = [Drawing.Pen]::new($color, 1.65)
    $brush = [Drawing.SolidBrush]::new($color)
    try {
        $graphics.SmoothingMode = [Drawing.Drawing2D.SmoothingMode]::AntiAlias
        $graphics.ScaleTransform($size / 16.0, $size / 16.0)
        $pen.StartCap = $pen.EndCap = [Drawing.Drawing2D.LineCap]::Round
        $graphics.FillEllipse($brush, 4.8, 4.8, 6.4, 6.4)
        foreach ($ray in 0..7) {
            $angle = $ray * [Math]::PI / 4
            $x = [Math]::Cos($angle)
            $y = [Math]::Sin($angle)
            $graphics.DrawLine($pen, 8 + 4.9 * $x, 8 + 4.9 * $y, 8 + 6.55 * $x, 8 + 6.55 * $y)
        }
        $bitmap.Save($stream, [Drawing.Imaging.ImageFormat]::Png)
        ,$stream.ToArray()
    } finally {
        $brush.Dispose()
        $pen.Dispose()
        $stream.Dispose()
        $graphics.Dispose()
        $bitmap.Dispose()
    }
}

$file = [IO.BinaryWriter]::new([IO.File]::Create((Join-Path $PSScriptRoot '../assets/sun.ico')))
try {
    $file.Write([uint16]0)
    $file.Write([uint16]1)
    $file.Write([uint16]$sizes.Count)
    $offset = 6 + 16 * $sizes.Count
    for ($i = 0; $i -lt $sizes.Count; ++$i) {
        $file.Write([byte]$sizes[$i])
        $file.Write([byte]$sizes[$i])
        $file.Write([uint16]0)
        $file.Write([uint16]1)
        $file.Write([uint16]32)
        $file.Write([uint32]$images[$i].Length)
        $file.Write([uint32]$offset)
        $offset += $images[$i].Length
    }
    foreach ($bytes in $images) { $file.Write([byte[]]$bytes) }
} finally { $file.Dispose() }
