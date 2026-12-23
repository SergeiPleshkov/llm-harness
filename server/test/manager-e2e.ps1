# Runs the real LLM Manager on Windows with a stand-in for llama-swap and a stand-in for a game. Needs a disposable
# machine (CI): it points Steam's registry entry at a temporary folder. Refuses to run where Steam is installed.
# -Exe is the program to test. -Shots saves pictures of the window.
param([Parameter(Mandatory)][string]$Exe, [string]$Shots)
$ErrorActionPreference = 'Stop'
$steamKey = 'HKCU:\Software\Valve\Steam'
if (Test-Path $steamKey) { Write-Host 'Steam is installed here, skipped'; exit 0 }
$root = Join-Path $env:TEMP "llm-e2e-$PID"
$game = Join-Path $root 'Steam\steamapps\common\Test Game\game.exe'
New-Item -ItemType Directory -Force $root, (Split-Path $game), (Join-Path $root 'run') | Out-Null
Add-Type -Path (Join-Path $PSScriptRoot 'stub-swap.cs') -OutputAssembly (Join-Path $root 'stub.exe') -OutputType ConsoleApplication
Copy-Item (Join-Path $env:SystemRoot 'System32\PING.EXE') $game
"`"appid`" `"1`" `"name`" `"Test Game`" `"installdir`" `"Test Game`"" | Set-Content (Join-Path $root 'Steam\steamapps\appmanifest_1.acf')
'e2e-key' | Set-Content (Join-Path $root 'key.txt')
'' | Set-Content (Join-Path $root 'model.gguf')
$model = Join-Path $root 'model.gguf'
@{ port = 18080; kvType = 'q8_0'; apiKeyFile = (Join-Path $root 'key.txt'); bin = $model; model = $model; mmproj = $model; alias = 'test-model'
   slots = 1; slotCtx = 1024; swapBin = (Join-Path $root 'stub.exe'); gameCooldownSeconds = 3 } | ConvertTo-Json | Set-Content (Join-Path $root 'server.json')

$calls = Join-Path $root 'run\calls.log'
$env:LLM_HARNESS_HOME = Join-Path $root 'home'   # the saved chats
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
  $a = @('--root', "`"$root`"")
  if ($Extra) { $a += '--tray' }
  Start-Process $Exe $a -PassThru
}

Add-Type -AssemblyName System.Drawing
Add-Type -Namespace E2e -Name Win -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr w, IntPtr dc, int flags);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr w, out System.Drawing.Rectangle r);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w, int message, IntPtr a, IntPtr b);
[DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr w, int index);
'@ -ReferencedAssemblies System.Drawing
function Get-Height {
  $r = New-Object System.Drawing.Rectangle
  [void][E2e.Win]::GetWindowRect((Get-Process -Id $manager.Id).MainWindowHandle, [ref]$r)
  $r.Height - $r.Y
}
function Save-Shot([string]$Name, [IntPtr]$Window) {
  if (-not $Shots) { return }
  Start-Sleep -Milliseconds 1200
  $w = if ($Window) { $Window } else { (Get-Process -Id $manager.Id).MainWindowHandle }
  $r = New-Object System.Drawing.Rectangle
  [void][E2e.Win]::GetWindowRect($w, [ref]$r)   # right and bottom arrive in Width and Height
  $bmp = New-Object System.Drawing.Bitmap ($r.Width - $r.X), ($r.Height - $r.Y)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $dc = $g.GetHdc(); [void][E2e.Win]::PrintWindow($w, $dc, 2); $g.ReleaseHdc($dc)
  New-Item -ItemType Directory -Force $Shots | Out-Null
  $file = Join-Path (Resolve-Path $Shots) "$Name.png"
  $bmp.Save($file); $g.Dispose(); $bmp.Dispose()
  # For a look at them where artifacts cannot be downloaded.
  if ($env:SHOTS_IN_LOG) { Write-Host "SHOT win-$Name $([Convert]::ToBase64String([IO.File]::ReadAllBytes($file)))" }
}
function Push-Button([string]$Name) {
  $a = [Windows.Automation.AutomationElement]
  $w = $a::FromHandle((Get-Process -Id $manager.Id).MainWindowHandle)
  $b = $w.FindFirst('Descendants', (New-Object Windows.Automation.PropertyCondition ($a::NameProperty), $Name))
  $b.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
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
  $high = Get-Height
  Save-Shot 'ready'

  $player = Start-Process $game '-n 600 127.0.0.1' -PassThru -WindowStyle Hidden
  Wait-For 'a game pauses the models' { (Get-Calls) -eq 'start resume pause' } 5
  Save-Shot 'game'
  Stop-Process -Id $player.Id -Force
  Send-Task '{"id":"1","state":"done"}'
  Send-Task '{"id":"2","state":"done"}'
  Wait-For 'finished tasks leave the list' { (Get-WindowText) -notmatch 'task' }
  Wait-For 'the models return after the game' { (Get-Calls) -eq 'start resume pause resume' }

  Wait-For 'the window has its own title bar style' { -not ([E2e.Win]::GetWindowLong((Get-Process -Id $manager.Id).MainWindowHandle, -16) -band 0x10000) } 5
  Add-Type -AssemblyName System.Windows.Forms
  $corner = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
  Wait-For 'the window stands by the tray' {
    $r = New-Object System.Drawing.Rectangle
    [void][E2e.Win]::GetWindowRect((Get-Process -Id $manager.Id).MainWindowHandle, [ref]$r)
    ($corner.Right - $r.Width) -eq 5 -and ($corner.Bottom - $r.Height) -eq 5
  } 5
  $low = Get-Height
  Write-Host "     height of the window: $high, without tasks $low"
  if ($low -gt $high - 60) { throw 'the window did not become lower' }
  Send-Task '{"id":"3","title":"Third task","state":"running"}'
  Wait-For 'with a task the window grows upwards' {
    $r = New-Object System.Drawing.Rectangle
    [void][E2e.Win]::GetWindowRect((Get-Process -Id $manager.Id).MainWindowHandle, [ref]$r)
    ($r.Height - $r.Y) -gt $low + 30 -and ($corner.Bottom - $r.Height) -eq 5
  } 5
  Send-Task '{"id":"3","state":"done"}'
  Wait-For 'and becomes low again' { (Get-Height) -eq $low } 8
  Push-Button 'Освободить видеокарту'
  Wait-For 'the button pauses the models' { (Get-Calls) -eq 'start resume pause resume pause' } 5
  Wait-For 'the pause is saved' { (Get-Content (Join-Path $root 'run\manager.json') -Raw | ConvertFrom-Json).paused } 5
  Save-Shot 'paused'
  Push-Button 'Вернуть модели'
  Wait-For 'the button returns the models' { (Get-Calls) -eq 'start resume pause resume pause resume' } 5
  $auth = @{ Authorization = 'Bearer e2e-key' }
  $u = 'http://127.0.0.1:18081'
  Invoke-WebRequest "$u/action" -Method Post -Body 'pause' -Headers $auth -UseBasicParsing -TimeoutSec 5 | Out-Null
  Wait-For 'the laptop pauses the models' { (Get-Calls) -eq 'start resume pause resume pause resume pause' } 5
  Wait-For 'the laptop sees the state' { (Invoke-RestMethod "$u/state" -Headers $auth -TimeoutSec 5).state -eq 'paused' } 5
  Invoke-WebRequest "$u/action" -Method Post -Body 'resume' -Headers $auth -UseBasicParsing -TimeoutSec 5 | Out-Null
  Wait-For 'the laptop returns the models' { (Get-Calls) -eq 'start resume pause resume pause resume pause resume' } 5
  $ask = { Invoke-WebRequest "$u/pair" -Method Post -Body '{"id":"0000002a000000000000000000000000","name":"MacBook"}' -Headers @{ 'X-LLM-Harness' = '1' } -UseBasicParsing -TimeoutSec 5 }
  Wait-For 'a new laptop has to be accepted' { $r = & $ask; $r.StatusCode -eq 202 -and (Get-WindowText) -match 'MacBook' } 8
  Start-Sleep -Milliseconds 1200
  Save-Shot 'pairing'
  Push-Button 'Подключить'
  Wait-For 'the accepted laptop gets the key' { $r = & $ask; $r.StatusCode -eq 200 -and $r.Content -match 'e2e-key' } 5
  $p = Get-Process -Id $manager.Id
  Write-Host ('     window open: {0:N1} MB private, {1:N1} MB working set' -f ($p.PrivateMemorySize64 / 1MB), ($p.WorkingSet64 / 1MB))
  [void][E2e.Win]::PostMessage($p.MainWindowHandle, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)   # WM_CLOSE
  Wait-For 'closing the window leaves the manager running' { $q = Get-Process -Id $manager.Id; $q.MainWindowTitle -ne 'LLM Manager' -and -not $q.HasExited } 5
  $cpu = (Get-Process -Id $manager.Id).CPU; Start-Sleep -Seconds 10; $p = Get-Process -Id $manager.Id
  Write-Host ('     in the tray: {0:N1} MB private, {1:N1} MB working set, {2:N0} ms of CPU in 10 s' -f ($p.PrivateMemorySize64 / 1MB), ($p.WorkingSet64 / 1MB), (($p.CPU - $cpu) * 1000))
  $second = Start-Manager ''
  Wait-For 'a second start opens the window of the first' { $second.HasExited -and (Get-Process -Id $manager.Id).MainWindowTitle -eq 'LLM Manager' } 10

  # The chat.
  Push-Button 'Чат'
  $a = [Windows.Automation.AutomationElement]
  $names = { param($Name) New-Object Windows.Automation.PropertyCondition ($a::NameProperty), $Name }
  function Get-Chat { $a::RootElement.FindFirst('Children', (New-Object Windows.Automation.AndCondition (& $names 'Чат'), (New-Object Windows.Automation.PropertyCondition ($a::ProcessIdProperty), $manager.Id))) }
  function Get-ChatText { ((Get-Chat).FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name }) -join '|' }
  function Send-Question([string]$Text) {
    (Get-Chat).FindFirst('Descendants', (& $names 'Сообщение')).GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue($Text)
    Start-Sleep -Milliseconds 300
    (Get-Chat).FindFirst('Descendants', (& $names 'Отправить')).GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
  }
  Wait-For 'the chat opens' { Get-Chat } 5
  Send-Question 'первый вопрос'
  Wait-For 'the model answers' { $t = Get-ChatText; $t -match 'answer' -and $t -match 'Копировать ответ' } 10
  Save-Shot 'chat' ([IntPtr](Get-Chat).Current.NativeWindowHandle)
  $before = Get-Calls
  $player = Start-Process $game '-n 600 127.0.0.1' -PassThru -WindowStyle Hidden
  Wait-For 'a game pauses the models again' { (Get-Calls) -eq "$before pause" } 5
  Send-Question 'второй вопрос'
  Wait-For 'a question waits during a game' { (Get-ChatText) -match 'Идёт игра. Отвечу' } 5
  Save-Shot 'chat-game' ([IntPtr](Get-Chat).Current.NativeWindowHandle)
  if ((Get-Calls) -ne "$before pause") { throw 'the question was sent during a game' }
  Stop-Process -Id $player.Id -Force
  Wait-For 'it is answered after the game' { (Get-ChatText) -match 'second answer' } 15
  Wait-For 'the chat is saved in one file' {
    $f = @(Get-ChildItem (Join-Path $root 'home\chats') -Filter *.json)
    $f.Count -eq 1 -and ((Get-Content $f[0].FullName -Raw -Encoding UTF8 | ConvertFrom-Json).messages.role -join ' ') -eq 'user assistant user assistant'
  } 5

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

  # The program has been restarted: the chat is in the history.
  function Push-ChatButton([string]$Name) { (Get-Chat).FindFirst('Descendants', (& $names $Name)).GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke() }
  $second = Start-Manager ''
  Wait-For 'the window opens after the restart' { $second.HasExited -and (Get-Process -Id $manager.Id).MainWindowTitle -eq 'LLM Manager' } 10
  Wait-For 'its elements can be read' { (Get-WindowText) -match 'Чат' } 5   # they appear a moment after the window
  Push-Button 'Чат'
  Wait-For 'a new chat is empty' { (Get-ChatText) -match 'Спросите' } 5
  Push-ChatButton 'История'
  Wait-For 'the history lists the chat' { (Get-ChatText) -match 'первый вопрос' } 5
  Save-Shot 'chat-history' ([IntPtr](Get-Chat).Current.NativeWindowHandle)
  Push-ChatButton 'первый вопрос'
  Wait-For 'the saved chat opens' { $t = Get-ChatText; $t -match 'второй вопрос' -and $t -match 'second answer' } 5
  if (Select-String -Path (Join-Path $root 'logs\manager.log') -Pattern 'view:', 'panic', 'Сторож', 'could not' -Encoding UTF8 -Quiet) { throw 'the window reported errors' }
  $ok = $true
} finally {
  foreach ($p in $player, $manager) { if ($p) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } }
  if (-not $ok) { foreach ($f in 'logs\manager.log', 'run\calls.log', 'logs\llama-swap.log', 'run\llama-swap.yaml') { Write-Host "--- $f"; Get-Content (Join-Path $root $f) -ErrorAction SilentlyContinue } }
  Remove-Item $steamKey -Recurse -Force -ErrorAction SilentlyContinue
  Start-Sleep -Seconds 1
  Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
}
