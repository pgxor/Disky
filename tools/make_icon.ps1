# Draws Disky's icon at every size Windows uses and writes the PNGs to
# crates/disky-app/assets/icon/. Run tools/make_ico.py afterwards to pack them
# into disky.ico.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools/make_icon.ps1
#
# The design matches the sidebar logo: a violet tile with a small treemap of
# three blocks (one tall, two stacked). Each size is drawn on its own, with
# margins rounded to whole pixels, so small sizes stay sharp.

Add-Type -AssemblyName System.Drawing
$root = Split-Path -Parent $PSScriptRoot
$out = Join-Path $root "crates\disky-app\assets\icon"
New-Item -ItemType Directory -Force $out | Out-Null

function New-RoundRect([single]$x, [single]$y, [single]$w, [single]$h, [single]$r) {
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    if ($r -le 0.5) { $p.AddRectangle((New-Object System.Drawing.RectangleF $x, $y, $w, $h)); return $p }
    $d = 2 * $r
    $p.AddArc($x, $y, $d, $d, 180, 90)
    $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90)
    $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $p.CloseFigure()
    return $p
}

foreach ($s in 16, 20, 24, 32, 40, 48, 64, 96, 128, 256) {
    $bmp = New-Object System.Drawing.Bitmap $s, $s, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)

    # Background: a violet rounded square, lighter at the top.
    $m = if ($s -le 24) { 0 } else { [math]::Round($s / 32) }
    $bw = $s - 2 * $m
    $bg = New-RoundRect $m $m $bw $bw ([math]::Max(2, [math]::Round($bw * 0.22)))
    $rect = New-Object System.Drawing.RectangleF $m, $m, $bw, $bw
    $grad = New-Object System.Drawing.Drawing2D.LinearGradientBrush $rect, ([System.Drawing.Color]::FromArgb(255, 0x8B, 0x6C, 0xFF)), ([System.Drawing.Color]::FromArgb(255, 0x5B, 0x3D, 0xE0)), 90.0
    $g.FillPath($grad, $bg)

    # The treemap: one tall block on the left, two stacked on the right.
    $pad = [math]::Max(3, [math]::Round($bw * 0.19))
    $gap = [math]::Max(1, [math]::Round($bw * 0.06))
    $inner = $bw - 2 * $pad
    $lw = [math]::Round(($inner - $gap) * 0.5)
    $rw = $inner - $gap - $lw
    $th = [math]::Round(($inner - $gap) * 0.5)
    $bh = $inner - $gap - $th
    $x0 = $m + $pad; $y0 = $m + $pad
    $r = [math]::Round($bw * 0.06)
    $white = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(255, 255, 255, 255))
    $teal = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(255, 0x5E, 0xEA, 0xD4))
    $blue = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(255, 0x93, 0xC5, 0xFD))
    $g.FillPath($white, (New-RoundRect $x0 $y0 $lw $inner $r))
    $g.FillPath($teal, (New-RoundRect ($x0 + $lw + $gap) $y0 $rw $th $r))
    $g.FillPath($blue, (New-RoundRect ($x0 + $lw + $gap) ($y0 + $th + $gap) $rw $bh $r))

    $g.Dispose()
    $bmp.Save((Join-Path $out "disky-$s.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}
"icons written to $out"
