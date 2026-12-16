# Draws installer\openxclient.ico, the icon of the program, of its entries in the Start menu and on the desktop
# and of the list of installed programs, from the mark of web\favicon.svg (the same numbers as there).
# Run it again only when the mark changes; the .ico is part of the tree.
#
# Sizes 16, 24, 32, 48 and 64 are drawn on whole pixels (a square of the mark is 2, 3, 4, 6 and 8 pixels wide),
# so the small ones are sharp; 256 follows the drawing exactly. 256 is stored as PNG, the others as 32-bit bitmaps.
param([string]$Out = (Join-Path $PSScriptRoot 'openxclient.ico'), [string]$Preview)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$yellow = [Drawing.Color]::FromArgb(255, 0xff, 0xcc, 0x33)
$white = [Drawing.Color]::White
# column, row, colour: the X of nine squares on a grid of five by five
$squares = @(@(0,0,$yellow), @(4,0,$white), @(1,1,$yellow), @(3,1,$white), @(2,2,$yellow), @(1,3,$white), @(3,3,$yellow), @(0,4,$white), @(4,4,$yellow))
# size = first pixel of the mark, step from square to square, width of a square
$snapped = @{ 16 = 3,2,2; 24 = 4,3,3; 32 = 6,4,4; 48 = 7,7,6; 64 = 10,9,8 }

function Rounded([single]$x, [single]$y, [single]$w, [single]$r) {
    $p = New-Object Drawing.Drawing2D.GraphicsPath
    $d = 2 * $r
    $p.AddArc($x, $y, $d, $d, 180, 90); $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $p.AddArc($x + $w - $d, $y + $w - $d, $d, $d, 0, 90); $p.AddArc($x, $y + $w - $d, $d, $d, 90, 90)
    $p.CloseFigure(); $p
}

function Draw([int]$size) {
    $bmp = New-Object Drawing.Bitmap $size, $size, ([Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [Drawing.Graphics]::FromImage($bmp)
    $g.Clear([Drawing.Color]::Transparent)
    $g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'Half'
    $k = $size / 64.0
    $back = Rounded 0 0 $size (15 * $k)
    $g.FillPath([Drawing.Brushes]::Black, $back)
    foreach ($s in $squares) {
        $brush = New-Object Drawing.SolidBrush $s[2]
        if ($snapped.ContainsKey($size)) {
            $first, $step, $w = $snapped[$size]
            $g.SmoothingMode = 'None'
            $g.FillRectangle($brush, $first + $s[0] * $step, $first + $s[1] * $step, $w, $w)
        } else {
            $x = (10.24 + 0.9067 * (0.77 + 9.6 * $s[0])) * $k; $y = (10.24 + 0.9067 * (0.77 + 9.6 * $s[1])) * $k
            $path = Rounded $x $y (0.9067 * 8.06 * $k) (0.9067 * 1.13 * $k)
            $g.FillPath($brush, $path)
        }
    }
    $g.Dispose(); $bmp
}

# One picture of the icon file: PNG for 256, else a bitmap of 32 bits with its (empty) mask.
function Entry([Drawing.Bitmap]$bmp) {
    $n = $bmp.Width
    $ms = New-Object IO.MemoryStream
    if ($n -ge 256) { $bmp.Save($ms, [Drawing.Imaging.ImageFormat]::Png); return ,$ms.ToArray() }
    $w = New-Object IO.BinaryWriter $ms
    $w.Write([int]40); $w.Write([int]$n); $w.Write([int](2 * $n)); $w.Write([int16]1); $w.Write([int16]32)
    $w.Write([int]0); $w.Write([int]0); $w.Write([int]0); $w.Write([int]0); $w.Write([int]0); $w.Write([int]0)
    for ($y = $n - 1; $y -ge 0; $y--) { for ($x = 0; $x -lt $n; $x++) {
        $c = $bmp.GetPixel($x, $y); $w.Write([byte]$c.B); $w.Write([byte]$c.G); $w.Write([byte]$c.R); $w.Write([byte]$c.A) } }
    $row = [int]([Math]::Ceiling($n / 32.0) * 4)
    for ($y = $n - 1; $y -ge 0; $y--) {
        $mask = New-Object byte[] $row
        for ($x = 0; $x -lt $n; $x++) { if ($bmp.GetPixel($x, $y).A -eq 0) { $mask[$x -shr 3] = $mask[$x -shr 3] -bor (0x80 -shr ($x -band 7)) } }
        $w.Write($mask)
    }
    $w.Flush(); return ,$ms.ToArray()
}

$sizes = 16, 24, 32, 48, 64, 256
$pictures = foreach ($s in $sizes) { $b = Draw $s; if ($Preview) { $b.Save((Join-Path $Preview "icon-$s.png"), [Drawing.Imaging.ImageFormat]::Png) }; ,(Entry $b); $b.Dispose() }
$file = New-Object IO.MemoryStream
$w = New-Object IO.BinaryWriter $file
$w.Write([int16]0); $w.Write([int16]1); $w.Write([int16]$sizes.Count)
$at = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $side = if ($sizes[$i] -ge 256) { 0 } else { $sizes[$i] }
    $w.Write([byte]$side); $w.Write([byte]$side); $w.Write([byte]0); $w.Write([byte]0); $w.Write([int16]1); $w.Write([int16]32)
    $w.Write([int]$pictures[$i].Length); $w.Write([int]$at); $at += $pictures[$i].Length
}
foreach ($p in $pictures) { $w.Write($p) }
$w.Flush()
[IO.File]::WriteAllBytes($Out, $file.ToArray())
Write-Host "Wrote $Out ($($file.Length) bytes; $($sizes -join ', '))"
