# install-windows.ps1: puts LLM Manager for a client into $Root and starts it at logon. The program calls it by itself
# after "client" was chosen and after an update; the scripts for Claude Code are in $Root\harness already.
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

# The name and the icon of its notifications.
$key = 'HKCU:\Software\Classes\AppUserModelId\SergeiPleshkov.LLMManager'
New-Item -Force $key | Out-Null
Set-ItemProperty $key DisplayName 'LLM Manager'
Set-ItemProperty $key IconUri (Join-Path $Root 'harness\manager\ui\llm-manager.png')

# ask for PowerShell and cmd. The variables in the user's PATH stay as they are written there.
$bin = Join-Path $Root 'bin'
New-Item -ItemType Directory -Force $bin | Out-Null
"@node `"%~dp0..\harness\client\ask.mjs`" %*" | Set-Content (Join-Path $bin 'ask.cmd') -Encoding ASCII
$environment = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
$path = [string]$environment.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
if (($path -split ';') -notcontains $bin) {
  $environment.SetValue('Path', ((@($path.TrimEnd(';')) + $bin | Where-Object { $_ }) -join ';'), 'ExpandString')
  [Environment]::SetEnvironmentVariable('LLM_MANAGER_PATH_CHANGED', $null, 'User')   # tells the running programs about it
}
$environment.Close()
