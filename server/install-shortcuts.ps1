# install-shortcuts.ps1: deploys the manager, llmctl, config and web MCP server to $Root (default C:\llm)
# Creates the LLM Manager desktop shortcut, starts the manager in the tray at logon and lets the laptop reach it over Tailscale.
# Safe to re-run: application files and the shortcut are refreshed; an existing server.json is preserved.
# The program is taken from the latest release on GitHub; -Exe installs one built with "cargo build --release" instead.
param([string]$Root = 'C:\llm', [string]$Exe)
$ErrorActionPreference = 'Stop'
$src = $PSScriptRoot
New-Item -ItemType Directory -Force $Root | Out-Null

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

# The program is replaced as a whole or not at all.
$program = Join-Path $Root 'llm-manager.exe'
$new = "$program.new"
if ($Exe) { Copy-Item $Exe $new -Force }
else {
  [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
  $ProgressPreference = 'SilentlyContinue'
  Invoke-WebRequest 'https://github.com/SergeiPleshkov/llm-harness/releases/latest/download/llm-manager.exe' -OutFile $new -UseBasicParsing
}
try { Move-Item $new $program -Force } catch { throw 'LLM Manager is running: choose "Exit" (the last entry) in its tray menu and run this again' }

$desktop = [Environment]::GetFolderPath('Desktop')
$shell   = New-Object -ComObject WScript.Shell
function New-ManagerShortcut([string]$Path, [string]$Extra) {
  $lnk = $shell.CreateShortcut($Path)
  $lnk.TargetPath       = $program
  $lnk.Arguments        = $Extra
  $lnk.WorkingDirectory = $Root
  $lnk.IconLocation     = "$program,0"
  $lnk.Description      = 'Loads local models on request and frees the GPU while a game runs'
  $lnk.Save()
  Write-Host "shortcut: $Path"
}
New-ManagerShortcut (Join-Path $desktop 'LLM Manager.lnk') ''
New-ManagerShortcut (Join-Path ([Environment]::GetFolderPath('Startup')) 'LLM Manager.lnk') '--tray'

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
