# Installs or updates LLM Manager on Windows. It asks what the computer is and does the rest by itself:
#   irm https://raw.githubusercontent.com/SergeiPleshkov/llm-harness/main/install.ps1 | iex
# LLM_MANAGER_EXE=<file> installs a local build instead of the latest release.
& {
  $ErrorActionPreference = 'Stop'
  $new = Join-Path $env:TEMP 'llm-manager.exe'
  if ($env:LLM_MANAGER_EXE) { Copy-Item $env:LLM_MANAGER_EXE $new -Force }
  else {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $ProgressPreference = 'SilentlyContinue'
    Invoke-WebRequest 'https://github.com/SergeiPleshkov/llm-harness/releases/latest/download/llm-manager.exe' -OutFile $new -UseBasicParsing
  }
  $server = Join-Path $env:SystemDrive 'llm\llm-manager.exe'
  $client = Join-Path $env:LOCALAPPDATA 'LLM Manager\llm-manager.exe'
  foreach ($place in @($server, ('--root "{0}"' -f (Split-Path $server))), @($client, '--client')) {
    if (-not (Test-Path $place[0])) { continue }
    Get-Process llm-manager -ErrorAction SilentlyContinue | Where-Object Path -eq $place[0] | ForEach-Object { Stop-Process $_ -Force; $_.WaitForExit() }
    Move-Item $new $place[0] -Force
    Start-Process $place[0] $place[1]
    Write-Host 'LLM Manager is updated.'
    return
  }
  Start-Process $new
}
