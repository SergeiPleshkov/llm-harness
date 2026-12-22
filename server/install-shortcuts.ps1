# install-shortcuts.ps1: deploys the manager, llmctl, config and web MCP server to $Root (default C:\llm)
# Creates the LLM Manager desktop shortcut, starts the manager in the tray at logon and lets the laptop reach it over Tailscale.
# Safe to re-run: application files and the shortcut are refreshed; an existing server.json is preserved.
param([string]$Root = 'C:\llm')
$ErrorActionPreference = 'Stop'
$src     = $PSScriptRoot
$iconDir = Join-Path $Root 'icons'
New-Item -ItemType Directory -Force $iconDir | Out-Null

# Windows PowerShell 5.1 reads BOM-less scripts in the ANSI code page, so deploy the scripts as UTF-8 with BOM.
$utf8Bom = New-Object System.Text.UTF8Encoding $true
foreach ($name in 'llmctl.ps1', 'manager-core.ps1', 'llm-manager.ps1', 'native.cs', 'task-inbox.cs') {
  [IO.File]::WriteAllText((Join-Path $Root $name), [IO.File]::ReadAllText((Join-Path $src $name), [Text.Encoding]::UTF8), $utf8Bom)
}
$configPath = Join-Path $Root 'server.json'
if (-not (Test-Path $configPath)) { Copy-Item (Join-Path $src 'server.json') $configPath }
Copy-Item (Join-Path $src 'llm-manager.xaml') (Join-Path $Root 'llm-manager.xaml') -Force
Copy-Item (Join-Path $src 'llm-manager.vbs') (Join-Path $Root 'llm-manager.vbs') -Force
New-Item -ItemType Directory -Force (Join-Path $Root 'mcp') | Out-Null
Copy-Item (Join-Path $src 'mcp\web.mjs') (Join-Path $Root 'mcp\web.mjs') -Force

New-Item -ItemType Directory -Force (Join-Path $Root 'media') | Out-Null
Copy-Item (Join-Path $src 'media\*.mjs') (Join-Path $Root 'media') -Force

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
# A running manager keeps its icon file open, so an existing one stays.
if (-not (Test-Path $managerIcon)) {
  New-Icon $managerIcon ([System.Drawing.Color]::FromArgb(37, 99, 235)) {
    param($g)
    $pen = New-Object System.Drawing.Pen([System.Drawing.Color]::White, 13)
    $g.DrawEllipse($pen, 56, 56, 144, 144)
    $g.FillPolygon($white, [System.Drawing.Point[]]@(
      (New-Object System.Drawing.Point 104, 78), (New-Object System.Drawing.Point 104, 178), (New-Object System.Drawing.Point 178, 128)))
    $pen.Dispose()
  }
}

$desktop = [Environment]::GetFolderPath('Desktop')
$wscript = Join-Path $env:SystemRoot 'System32\wscript.exe'
$shell   = New-Object -ComObject WScript.Shell
function New-ManagerShortcut([string]$Path, [string]$Extra) {
  $lnk = $shell.CreateShortcut($Path)
  $lnk.TargetPath       = $wscript
  $lnk.Arguments        = "//B //Nologo `"$Root\llm-manager.vbs`"$Extra"
  $lnk.WorkingDirectory = $Root
  $lnk.IconLocation     = "$managerIcon,0"
  $lnk.Description      = 'Loads local models on request and frees the GPU while a game runs'
  $lnk.WindowStyle      = 7
  $lnk.Save()
  Write-Host "shortcut: $Path"
}
New-ManagerShortcut (Join-Path $desktop 'LLM Manager.lnk') ''
New-ManagerShortcut (Join-Path ([Environment]::GetFolderPath('Startup')) 'LLM Manager.lnk') ' -Tray'

# llama-swap listens on this PC only; Tailscale passes the laptop's requests on. The laptop keeps its old address.
$port = (Get-Content $configPath -Raw -Encoding UTF8 | ConvertFrom-Json).port
$tailscale = 'C:\Program Files\Tailscale\tailscale.exe'
if (Test-Path $tailscale) {
  foreach ($p in $port, ($port + 1)) {   # the models and the task list
    & $tailscale serve --bg --tcp $p "tcp://127.0.0.1:$p"
    if ($LASTEXITCODE -ne 0) { Write-Warning "tailscale serve failed: the laptop cannot reach port $p" }
  }
}
if (-not (Test-Path (Join-Path $Root 'bin\llama-swap\llama-swap.exe'))) {
  Write-Warning "llama-swap is missing: unpack the Windows build of https://github.com/mostlygeek/llama-swap/releases into $Root\bin\llama-swap"
}
# Remove the two terminal-window shortcuts created by earlier versions of this installer.
foreach ($old in 'LLM - start.lnk', 'LLM - stop (free GPU).lnk') {
  $oldPath = Join-Path $desktop $old
  if (Test-Path $oldPath) { Remove-Item -LiteralPath $oldPath -Force }
}
