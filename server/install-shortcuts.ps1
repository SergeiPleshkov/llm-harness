# install-shortcuts.ps1: deploys the manager, llmctl, config and web MCP server to $Root (default C:\llm)
# Creates one desktop shortcut, LLM Manager, which opens the dashboard without a terminal window.
# Safe to re-run: application files and the shortcut are refreshed; an existing server.json is preserved.
param([string]$Root = 'C:\llm')
$ErrorActionPreference = 'Stop'
$src     = $PSScriptRoot
$iconDir = Join-Path $Root 'icons'
New-Item -ItemType Directory -Force $iconDir | Out-Null

# Windows PowerShell 5.1 reads BOM-less scripts in the ANSI code page, so deploy llmctl as UTF-8 with BOM.
$utf8Bom = New-Object System.Text.UTF8Encoding $true
[IO.File]::WriteAllText((Join-Path $Root 'llmctl.ps1'), [IO.File]::ReadAllText((Join-Path $src 'llmctl.ps1'), [Text.Encoding]::UTF8), $utf8Bom)
$configPath = Join-Path $Root 'server.json'
if (-not (Test-Path $configPath)) { Copy-Item (Join-Path $src 'server.json') $configPath }
$managerText = [IO.File]::ReadAllText((Join-Path $src 'llm-manager.ps1'), [Text.Encoding]::UTF8)
[IO.File]::WriteAllText((Join-Path $Root 'llm-manager.ps1'), $managerText, $utf8Bom)
Copy-Item (Join-Path $src 'llm-manager.xaml') (Join-Path $Root 'llm-manager.xaml') -Force
Copy-Item (Join-Path $src 'llm-manager.vbs') (Join-Path $Root 'llm-manager.vbs') -Force
New-Item -ItemType Directory -Force (Join-Path $Root 'mcp') | Out-Null
Copy-Item (Join-Path $src 'mcp\web.mjs') (Join-Path $Root 'mcp\web.mjs') -Force

Add-Type -AssemblyName System.Drawing
function New-Icon([string]$path, [System.Drawing.Color]$bg, [scriptblock]$drawGlyph) {
  $bmp = New-Object System.Drawing.Bitmap 256, 256, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
  $g.Clear([System.Drawing.Color]::Transparent)
  $g.FillEllipse((New-Object System.Drawing.SolidBrush $bg), 8, 8, 240, 240)
  & $drawGlyph $g
  $ms = New-Object System.IO.MemoryStream
  $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
  $png = $ms.ToArray()
  $g.Dispose(); $bmp.Dispose()
  # ICO container holding one 256x256 PNG image (supported since Windows Vista).
  $w = New-Object IO.BinaryWriter ([IO.File]::Create($path))
  $w.Write([UInt16]0); $w.Write([UInt16]1); $w.Write([UInt16]1)              # ICONDIR: reserved, type=icon, count
  $w.Write([Byte]0); $w.Write([Byte]0); $w.Write([Byte]0); $w.Write([Byte]0) # 256x256 (0 = 256), no palette, reserved
  $w.Write([UInt16]1); $w.Write([UInt16]32)                                   # planes, bits per pixel
  $w.Write([UInt32]$png.Length); $w.Write([UInt32]22)                         # image size, offset
  $w.Write($png)
  $w.Close()
}
$white = [System.Drawing.Brushes]::White
$managerIcon = Join-Path $iconDir 'llm-manager.ico'
New-Icon $managerIcon ([System.Drawing.Color]::FromArgb(37, 99, 235)) {
  param($g)
  $pen = New-Object System.Drawing.Pen([System.Drawing.Color]::White, 13)
  $g.DrawEllipse($pen, 56, 56, 144, 144)
  $g.FillPolygon($white, [System.Drawing.Point[]]@(
    (New-Object System.Drawing.Point 104, 78), (New-Object System.Drawing.Point 104, 178), (New-Object System.Drawing.Point 178, 128)))
  $pen.Dispose()
}

$desktop = [Environment]::GetFolderPath('Desktop')
$wscript = Join-Path $env:SystemRoot 'System32\wscript.exe'
$shell   = New-Object -ComObject WScript.Shell
$managerPath = Join-Path $desktop 'LLM Manager.lnk'
$lnk = $shell.CreateShortcut($managerPath)
$lnk.TargetPath       = $wscript
$lnk.Arguments        = "//B //Nologo `"$Root\llm-manager.vbs`""
$lnk.WorkingDirectory = $Root
$lnk.IconLocation     = "$managerIcon,0"
$lnk.Description      = 'View local model status, GPU use, active requests and safely stop the server'
$lnk.WindowStyle      = 7
$lnk.Save()
Write-Host "shortcut: $managerPath"
# Remove the two terminal-window shortcuts created by earlier versions of this installer.
foreach ($old in 'LLM - start.lnk', 'LLM - stop (free GPU).lnk') {
  $oldPath = Join-Path $desktop $old
  if (Test-Path $oldPath) { Remove-Item -LiteralPath $oldPath -Force }
}
