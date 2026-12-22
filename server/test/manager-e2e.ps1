# Runs the real LLM Manager on Windows with a stand-in for llama-swap and a stand-in for a game. Needs a disposable
# machine (CI): it points Steam's registry entry at a temporary folder. Refuses to run where Steam is installed.
$ErrorActionPreference = 'Stop'
$steamKey = 'HKCU:\Software\Valve\Steam'
if (Test-Path $steamKey) { Write-Host 'Steam is installed here, skipped'; exit 0 }
$server = Split-Path $PSScriptRoot
$root = Join-Path $env:TEMP "llm-e2e-$PID"
$game = Join-Path $root 'Steam\steamapps\common\Test Game\game.exe'
New-Item -ItemType Directory -Force $root, (Split-Path $game), (Join-Path $root 'run') | Out-Null
foreach ($f in 'llm-manager.ps1', 'manager-core.ps1', 'native.cs', 'task-inbox.cs', 'llm-manager.xaml') { Copy-Item (Join-Path $server $f) $root }
Add-Type -Path (Join-Path $PSScriptRoot 'stub-swap.cs') -OutputAssembly (Join-Path $root 'stub.exe') -OutputType ConsoleApplication
Copy-Item (Join-Path $env:SystemRoot 'System32\PING.EXE') $game
"`"appid`" `"1`" `"name`" `"Test Game`" `"installdir`" `"Test Game`"" | Set-Content (Join-Path $root 'Steam\steamapps\appmanifest_1.acf')
'e2e-key' | Set-Content (Join-Path $root 'key.txt')
'' | Set-Content (Join-Path $root 'model.gguf')
$model = Join-Path $root 'model.gguf'
@{ port = 18080; kvType = 'q8_0'; apiKeyFile = (Join-Path $root 'key.txt'); bin = $model; model = $model; mmproj = $model; alias = 'test-model'
   slots = 1; slotCtx = 1024; swapBin = (Join-Path $root 'stub.exe'); gameCooldownSeconds = 3 } | ConvertTo-Json | Set-Content (Join-Path $root 'server.json')

$calls = Join-Path $root 'run\calls.log'
function Wait-For([string]$What, [scriptblock]$Test, [int]$Seconds = 20) {
  $sw = [Diagnostics.Stopwatch]::StartNew()
  while ($sw.Elapsed.TotalSeconds -lt $Seconds) {
    $passed = $false
    try { $passed = & $Test } catch [IO.IOException] {}   # the manager is writing the file that the check reads
    if ($passed) { Write-Host ('ok   {0} ({1:N1} s)' -f $What, $sw.Elapsed.TotalSeconds); return }
    Start-Sleep -Milliseconds 100
  }
  throw "timed out: $What"
}
function Get-Calls { if (Test-Path $calls) { (Get-Content $calls) -join ' ' } }
function Send-Task([string]$Json) {
  Invoke-WebRequest 'http://127.0.0.1:18081/tasks' -Method Post -Body $Json -Headers @{ Authorization = 'Bearer e2e-key' } -UseBasicParsing -TimeoutSec 5 | Out-Null
}
function Get-WindowText {
  $a = [Windows.Automation.AutomationElement]
  $w = $a::FromHandle((Get-Process -Id $manager.Id).MainWindowHandle)
  ($w.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name }) -join '|'
}
function Start-Manager([string]$Extra) {
  Start-Process powershell.exe "-NoProfile -ExecutionPolicy Bypass -File `"$root\llm-manager.ps1`" $Extra" -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $root 'manager.err')
}

$manager = $null; $player = $null; $ok = $false
try {
  New-Item $steamKey -Force | Out-Null
  Set-ItemProperty $steamKey SteamPath ((Join-Path $root 'Steam') -replace '\\', '/')

  $manager = Start-Manager ''
  Wait-For 'llama-swap starts and is resumed' { (Get-Calls) -eq 'start resume' } 60
  Wait-For 'the window opens' { $manager.Refresh(); (Get-Process -Id $manager.Id).MainWindowTitle -eq 'LLM Manager' }

  Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
  Send-Task '{"id":"1","title":"First task","state":"running"}'
  Send-Task '{"id":"2","title":"Second task","state":"queued"}'
  Wait-For 'the window lists the tasks' { $t = Get-WindowText; $t -match 'First task' -and $t -match 'Second task' }

  $player = Start-Process $game '-n 600 127.0.0.1' -PassThru -WindowStyle Hidden
  Wait-For 'a game pauses the models' { (Get-Calls) -eq 'start resume pause' } 5
  Stop-Process -Id $player.Id -Force
  Send-Task '{"id":"1","state":"done"}'
  Send-Task '{"id":"2","state":"done"}'
  Wait-For 'finished tasks leave the list' { (Get-WindowText) -notmatch 'task' }
  Wait-For 'the models return after the game' { (Get-Calls) -eq 'start resume pause resume' }

  Stop-Process -Id $manager.Id -Force
  Wait-For 'llama-swap dies with the manager' { -not (Get-Process stub -ErrorAction SilentlyContinue) } 5

  Remove-Item $calls
  $player = Start-Process $game '-n 600 127.0.0.1' -PassThru -WindowStyle Hidden
  $manager = Start-Manager '-Tray'
  Wait-For 'the manager sees a game that was already running' { (Get-Content (Join-Path $root 'logs\manager.log') -Tail 3) -match 'free -> game' } 60
  Start-Sleep -Seconds 3
  if (Get-Calls) { throw 'llama-swap was started during a game' }
  Write-Host 'ok   nothing starts during a game'
  Stop-Process -Id $player.Id -Force
  Wait-For 'llama-swap starts after the game' { (Get-Calls) -eq 'start resume' }
  if (Select-String -Path (Join-Path $root 'logs\manager.log') -Pattern 'view:' -Quiet) { throw 'the window reported errors' }
  $ok = $true
} finally {
  foreach ($p in $player, $manager) { if ($p) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } }
  if (-not $ok) { foreach ($f in 'logs\manager.log', 'manager.err', 'run\calls.log', 'logs\llama-swap.log', 'run\llama-swap.yaml') { Write-Host "--- $f"; Get-Content (Join-Path $root $f) -ErrorAction SilentlyContinue } }
  Remove-Item $steamKey -Recurse -Force -ErrorAction SilentlyContinue
  Start-Sleep -Seconds 1
  Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
}
