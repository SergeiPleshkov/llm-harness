# Generates the fixed PNGs used by tasks/vision.mjs into eval/assets (deterministic layouts). Needs Windows System.Drawing.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$out = Join-Path $PSScriptRoot 'assets'
New-Item -ItemType Directory -Force $out | Out-Null

function New-Canvas($w, $h, $bg) {
  $bmp = New-Object System.Drawing.Bitmap $w, $h
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.SmoothingMode = 'AntiAlias'; $g.TextRenderingHint = 'AntiAlias'
  $g.Clear($bg)
  return @{ bmp = $bmp; g = $g }
}
function Save($c, $name) { $c.g.Dispose(); $c.bmp.Save((Join-Path $out $name), [System.Drawing.Imaging.ImageFormat]::Png); $c.bmp.Dispose() }
$black = [System.Drawing.Brushes]::Black
$white = [System.Drawing.Color]::White

# 1) receipt text
$c = New-Canvas 560 220 $white
$c.g.DrawString('INVOICE INV-20931', (New-Object System.Drawing.Font('Arial', 26, [System.Drawing.FontStyle]::Bold)), $black, 20, 25)
$c.g.DrawString('Customer: Northwind Traders', (New-Object System.Drawing.Font('Arial', 18)), $black, 20, 85)
$c.g.DrawString('TOTAL DUE: 148.50 EUR', (New-Object System.Drawing.Font('Arial', 24, [System.Drawing.FontStyle]::Bold)), $black, 20, 140)
Save $c 'invoice.png'

# 2) counting shapes: 7 red circles, 4 blue squares, 3 red squares
$c = New-Canvas 640 360 $white
$red = [System.Drawing.Brushes]::Crimson; $blue = [System.Drawing.Brushes]::RoyalBlue
$circles = @(@(40,40),@(150,60),@(260,30),@(380,70),@(500,40),@(70,170),@(300,200))
foreach ($p in $circles) { $c.g.FillEllipse($red, $p[0], $p[1], 55, 55) }
$blues = @(@(180,150),@(420,160),@(560,120),@(120,280))
foreach ($p in $blues) { $c.g.FillRectangle($blue, $p[0], $p[1], 50, 50) }
$redsq = @(@(250,290),@(400,270),@(540,260))
foreach ($p in $redsq) { $c.g.FillRectangle($red, $p[0], $p[1], 50, 50) }
Save $c 'shapes.png'

# 3) bar chart with value labels
$c = New-Canvas 640 380 $white
$font = New-Object System.Drawing.Font('Arial', 13, [System.Drawing.FontStyle]::Bold)
$data = @(@('Mon',42),@('Tue',67),@('Wed',31),@('Thu',88),@('Fri',54))
$x = 50
foreach ($d in $data) {
  $h = [int]($d[1] * 3.2)
  $c.g.FillRectangle([System.Drawing.Brushes]::SteelBlue, $x, 330 - $h, 80, $h)
  $c.g.DrawString([string]$d[1], $font, $black, $x + 22, 330 - $h - 24)
  $c.g.DrawString($d[0], $font, $black, $x + 20, 340)
  $x += 115
}
$c.g.DrawString('Tickets closed per weekday', (New-Object System.Drawing.Font('Arial', 15)), $black, 190, 5)
Save $c 'chart.png'

# 4) terminal screenshot with an error
$c = New-Canvas 760 260 ([System.Drawing.Color]::FromArgb(24,24,24))
$mono = New-Object System.Drawing.Font('Consolas', 15)
$lines = @('$ python fetch_prices.py', 'Traceback (most recent call last):', '  File "fetch_prices.py", line 3, in <module>', '    import requets', "ModuleNotFoundError: No module named 'requets'", '$ _')
$y = 15
foreach ($l in $lines) { $c.g.DrawString($l, $mono, [System.Drawing.Brushes]::Gainsboro, 15, $y); $y += 36 }
Save $c 'terminal.png'
'done: ' + (Get-ChildItem $out -Filter *.png | ForEach-Object Name) -join ', '
