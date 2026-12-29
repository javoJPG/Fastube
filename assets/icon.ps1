# Dibuja el icono: icon.ico para el .exe e icon.rgba (64x64) para la ventana.
#   powershell -ExecutionPolicy Bypass -File assets\icon.ps1
Add-Type -AssemblyName System.Drawing
$green = [Drawing.Color]::FromArgb(255, 53, 201, 139)
$dark = [Drawing.Color]::FromArgb(255, 15, 17, 19)

function New-Icon([int]$size) {
    $bitmap = New-Object Drawing.Bitmap $size, $size
    $g = [Drawing.Graphics]::FromImage($bitmap)
    $g.SmoothingMode = 'AntiAlias'
    $g.PixelOffsetMode = 'HighQuality'
    $g.ScaleTransform($size / 64, $size / 64)
    $brush = New-Object Drawing.SolidBrush $green
    $path = New-Object Drawing.Drawing2D.GraphicsPath
    foreach ($corner in @(2, 2, 180), @(34, 2, 270), @(34, 34, 0), @(2, 34, 90)) {
        $path.AddArc($corner[0], $corner[1], 28, 28, $corner[2], 90)
    }
    $path.CloseFigure()
    $g.FillPath($brush, $path)

    $brush.Color = $dark
    $pen = New-Object Drawing.Pen $dark, 5
    $pen.LineJoin = 'Round'; $pen.StartCap = 'Round'; $pen.EndCap = 'Round'
    # Por debajo de 32 px las líneas de velocidad serían un borrón.
    $x = if ($size -ge 32) { 28 } else { 22 }
    $points = [Drawing.PointF[]]@(
        (New-Object Drawing.PointF $x, 19), (New-Object Drawing.PointF ($x + 23), 32), (New-Object Drawing.PointF $x, 45))
    $g.FillPolygon($brush, $points)
    $g.DrawPolygon($pen, $points)
    if ($size -ge 32) {
        $g.DrawLine($pen, 13, 25, 19, 25)
        $g.DrawLine($pen, 11, 39, 19, 39)
    }
    $g.Dispose()
    $bitmap
}

$images = foreach ($size in 16, 20, 24, 32, 40, 48, 64, 256) {
    $stream = New-Object IO.MemoryStream
    (New-Icon $size).Save($stream, [Drawing.Imaging.ImageFormat]::Png)
    , @($size, $stream.ToArray())
}
$file = New-Object IO.MemoryStream
$writer = New-Object IO.BinaryWriter $file
$writer.Write([uint16]0); $writer.Write([uint16]1); $writer.Write([uint16]$images.Count)
$offset = 6 + 16 * $images.Count
foreach ($image in $images) {
    # 256 se escribe como 0.
    $side = [byte]($image[0] % 256)
    $writer.Write($side); $writer.Write($side); $writer.Write([uint16]0)
    $writer.Write([uint16]1); $writer.Write([uint16]32)
    $writer.Write([uint32]$image[1].Length); $writer.Write([uint32]$offset)
    $offset += $image[1].Length
}
foreach ($image in $images) { $writer.Write([byte[]]$image[1]) }
[IO.File]::WriteAllBytes("$PSScriptRoot\icon.ico", $file.ToArray())

$bitmap = New-Icon 64
$rgba = New-Object byte[] (64 * 64 * 4)
for ($y = 0; $y -lt 64; $y++) {
    for ($x = 0; $x -lt 64; $x++) {
        $pixel = $bitmap.GetPixel($x, $y)
        $at = ($y * 64 + $x) * 4
        $rgba[$at] = $pixel.R; $rgba[$at + 1] = $pixel.G; $rgba[$at + 2] = $pixel.B; $rgba[$at + 3] = $pixel.A
    }
}
[IO.File]::WriteAllBytes("$PSScriptRoot\icon.rgba", $rgba)
