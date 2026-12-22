# install-windows.ps1: puts LLM Manager for a client into $Root and starts it at logon. The program calls it by itself
# after "client" was chosen; the scripts for Claude Code are in $Root\harness already.
param([Parameter(Mandatory)][string]$Root, [Parameter(Mandatory)][string]$Exe)
$ErrorActionPreference = 'Stop'
$program = Join-Path $Root 'llm-manager.exe'
if ($Exe -ne $program) { Copy-Item $Exe $program -Force }
$shell = New-Object -ComObject WScript.Shell
foreach ($place in @('Programs', '--client'), @('Startup', '--client --tray')) {
  $lnk = $shell.CreateShortcut((Join-Path ([Environment]::GetFolderPath($place[0])) 'LLM Manager.lnk'))
  $lnk.TargetPath       = $program
  $lnk.Arguments        = $place[1]
  $lnk.WorkingDirectory = $Root
  $lnk.IconLocation     = "$program,0"
  $lnk.Description      = 'Shows the local models of the desktop'
  $lnk.Save()
}
