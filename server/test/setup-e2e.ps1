# Runs the first start of LLM Manager on Windows: a new server with small files instead of the models, then a client.
# Needs a disposable machine (CI): it installs into C:\llm, %LOCALAPPDATA%, ~/.claude and ~/.llm-harness and puts a
# stand-in for Tailscale into Program Files. Refuses to run where C:\llm or Steam exists.
param([Parameter(Mandatory)][string]$Exe, [string]$Shots)
$ErrorActionPreference = 'Stop'
$root = 'C:\llm'
$steamKey = 'HKCU:\Software\Valve\Steam'
if ((Test-Path $root) -or (Test-Path $steamKey) -or -not $env:CI) { Write-Host 'only for a clean CI machine, skipped'; exit 0 }
$work = Join-Path $env:TEMP "llm-setup-$PID"
$files = Join-Path $work 'files'
$game = Join-Path $work 'Steam\steamapps\common\Test Game\game.exe'
$tailscale = Join-Path $env:ProgramFiles 'Tailscale'
New-Item -ItemType Directory -Force $files, "$work\swap", "$work\llama", "$work\cuda", (Split-Path $game), $tailscale | Out-Null
Copy-Item "$env:SystemRoot\System32\PING.EXE" $game
"`"appid`" `"1`" `"name`" `"Test Game`" `"installdir`" `"Test Game`"" | Set-Content (Join-Path $work 'Steam\steamapps\appmanifest_1.acf')
New-Item -Force $steamKey | Out-Null
Set-ItemProperty $steamKey SteamPath (Join-Path $work 'Steam')

# The archives; setup-web.mjs makes the rest.
$catalog = Get-Content (Join-Path $PSScriptRoot '..\catalog.json') -Raw -Encoding UTF8 | ConvertFrom-Json
Add-Type -Path (Join-Path $PSScriptRoot 'stub-swap.cs') -OutputAssembly "$work\swap\llama-swap.exe" -OutputType ConsoleApplication
'x' | Set-Content "$work\llama\llama-server.exe"
'x' | Set-Content "$work\cuda\cublas64.dll"
foreach ($file in $catalog.engine) {
  $name = ($file.url -split '/')[-1]
  $from = if ($name -like 'llama-swap*') { 'swap' } elseif ($name -like 'cudart*') { 'cuda' } else { 'llama' }
  Compress-Archive "$work\$from\*" (Join-Path $files $name)
}
Add-Type -OutputAssembly (Join-Path $tailscale 'tailscale.exe') -OutputType ConsoleApplication -TypeDefinition @'
static class T { static void Main(string[] a) {
  if (a[0] == "status") System.Console.WriteLine("{\"Peer\":{\"a\":{\"HostName\":\"desk\",\"OS\":\"windows\",\"Online\":true,\"TailscaleIPs\":[\"127.0.0.1\"]}}}");
  else System.IO.File.AppendAllText(System.IO.Path.Combine(System.IO.Path.GetTempPath(), "tailscale.log"), string.Join(" ", a) + "\n");
} }
'@

function Wait-For([string]$What, [scriptblock]$Test, [int]$Seconds = 20) {
  $sw = [Diagnostics.Stopwatch]::StartNew()
  while ($sw.Elapsed.TotalSeconds -lt 4 * $Seconds) {   # a CI machine can be much slower than usual
    $passed = $false
    try { $passed = & $Test } catch { $script:problem = "$_" }   # the window is changing, or a file is being written
    if ($passed) { Write-Host ('ok   {0} ({1:N1} s)' -f $What, $sw.Elapsed.TotalSeconds); return }
    Start-Sleep -Milliseconds 200
  }
  Save-Shot 'timeout'
  Write-Host "     the window: $(try { Get-WindowText } catch { $_ })"
  Write-Host "     last problem: $problem"
  Get-Content "$root\logs\manager.log" -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "     $_" }
  throw "timed out: $What"
}
Add-Type -AssemblyName System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type -Namespace E2e -Name Win -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr w, IntPtr dc, int flags);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr w, out System.Drawing.Rectangle r);
'@ -ReferencedAssemblies System.Drawing
function Get-Window { (Get-Process llm-manager).MainWindowHandle }
function Get-WindowText {
  $w = [Windows.Automation.AutomationElement]::FromHandle((Get-Window))
  ($w.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name }) -join '|'
}
function Save-Shot([string]$Name) {
  if (-not $Shots) { return }
  Start-Sleep -Milliseconds 800
  try {
    $r = New-Object System.Drawing.Rectangle
    [void][E2e.Win]::GetWindowRect((Get-Window), [ref]$r)
    $bmp = New-Object System.Drawing.Bitmap ($r.Width - $r.X), ($r.Height - $r.Y)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $dc = $g.GetHdc(); [void][E2e.Win]::PrintWindow((Get-Window), $dc, 2); $g.ReleaseHdc($dc)
    New-Item -ItemType Directory -Force $Shots | Out-Null
    $file = Join-Path (Resolve-Path $Shots) "setup-$Name.png"
    $bmp.Save($file); $g.Dispose(); $bmp.Dispose()
    if ($env:SHOTS_IN_LOG) { Write-Host "SHOT setup-$Name $([Convert]::ToBase64String([IO.File]::ReadAllBytes($file)))" }
  } catch { Write-Host "     no picture: $_" }
}
function Push-Button([string]$Name) {
  # the window may be changing to the next page
  for ($i = 0; $i -lt 25; $i++) {
    $b = $null
    try {
      $w = [Windows.Automation.AutomationElement]::FromHandle((Get-Window))
      $b = $w.FindFirst('Descendants', (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty), $Name))
    } catch { }
    if ($b) { break }
    Start-Sleep -Milliseconds 200
  }
  if (-not $b) { throw "no button: $Name" }
  $pattern = $null
  if ($b.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) { $pattern.Select() }
  elseif ($b.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) { $pattern.Toggle() }
  else { $b.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke() }
}
function Stop-Manager { Stop-Process -Name llm-manager -Force -ErrorAction SilentlyContinue; Start-Sleep 1 }
function Assert([string]$What, [bool]$Passed) { if (-not $Passed) { throw "wrong: $What" }; Write-Host "ok   $What" }

$node = (Get-Command node).Source
$web = Start-Process $node (Join-Path $PSScriptRoot 'setup-web.mjs'), 'files', $files -PassThru -WindowStyle Hidden
try {
  Wait-For 'the files are ready' { Test-Path (Join-Path $files 'catalog.json') }
  $env:LLM_MANAGER_CATALOG = Join-Path $files 'catalog.json'
  $download = Join-Path $work 'llm-manager.exe'
  Copy-Item $Exe $download
  Start-Process $download

  # --- a server
  Wait-For 'it asks what this computer is' { (Get-WindowText) -match 'Что это за компьютер' }
  Save-Shot '1-role'
  Push-Button 'Дальше'
  Wait-For 'it asks for the model' { (Get-WindowText) -match 'Какую модель поставить' }
  Push-Button 'Gemma 4 12B'
  Save-Shot '2-model'
  Push-Button 'Установить'
  Wait-For 'the download runs' { (Get-WindowText) -match 'Скачано [1-9]' } 60
  Save-Shot '3-download'
  Assert 'the program is installed' (Test-Path "$root\llm-manager.exe")
  Assert 'the program starts at logon' (Test-Path (Join-Path ([Environment]::GetFolderPath('Startup')) 'LLM Manager.lnk'))
  $acl = Get-Acl "$root\secrets\api-key.txt"
  Assert 'only the user can read the key' (@($acl.Access).Count -eq 1 -and $acl.AreAccessRulesProtected)

  # As after a restart of the computer, with a short wait after games.
  Stop-Manager
  $cfg = Get-Content "$root\server.json" -Raw -Encoding UTF8 | ConvertFrom-Json
  $cfg | Add-Member gameCooldownSeconds 2
  $cfg | ConvertTo-Json -Depth 9 | Set-Content "$root\server.json" -Encoding UTF8
  $part = Get-ChildItem "$root\models" -Recurse -Filter *.part
  $had = $part.Length
  $player = Start-Process $game '-n 600 127.0.0.1' -PassThru -WindowStyle Hidden
  Start-Process "$root\llm-manager.exe"
  Wait-For 'a game stops the download' { (Get-WindowText) -match 'Установка продолжится' }
  Start-Sleep 3
  $before = (Get-Item $part.FullName).Length
  Start-Sleep 3
  Assert 'nothing is downloaded during a game' ($before -ge $had -and (Get-Item $part.FullName).Length -eq $before)
  Save-Shot '4-game'
  Stop-Process -Id $player.Id -Force
  Wait-For 'it is all installed' { (Get-WindowText) -match 'Сервер работает' } 240
  Save-Shot '5-done'
  $sum = (Get-FileHash "$root\models\gemma4\gemma-4-12B-it-Q4_0.gguf").Hash
  Assert 'the file is right after two interruptions' ($sum -eq (Get-FileHash "$files\gemma-4-12B-it-Q4_0.gguf").Hash)
  Assert 'the hooks are installed' ((Get-Content "$HOME\.claude\settings.json" -Raw) -match 'llm/harness/harness/hooks/session-start.mjs')
  $endpoint = (Get-Content "$HOME\.llm-harness\config.json" -Raw | ConvertFrom-Json).endpoints[0]
  Assert 'the endpoint is right' ($endpoint.model -eq 'gemma-4-12b' -and $endpoint.keyFile -eq "$root\secrets\api-key.txt")
  $ports = Get-Content (Join-Path $env:TEMP 'tailscale.log') -Raw
  Assert 'clients can reach it' ($ports -match '--tcp 8080' -and $ports -match '--tcp 8081')
  Push-Button 'Готово'
  Wait-For 'then it shows the state' { (Get-WindowText) -match 'Освободить видеокарту' }
  Assert 'the plan is done' (-not (Test-Path "$root\run\setup.json"))

  # --- a client
  Stop-Manager
  Move-Item $root "$root-server"
  Remove-Item "$HOME\.llm-harness" -Recurse -Force
  $desktop = Start-Process $node (Join-Path $PSScriptRoot 'setup-web.mjs'), 'desktop' -PassThru -WindowStyle Hidden
  Start-Process $download
  Wait-For 'it asks again' { (Get-WindowText) -match 'Что это за компьютер' }
  Push-Button 'Клиент'
  Start-Sleep 1
  Push-Button 'Дальше'
  Wait-For 'the client finds the desktop' { (Get-WindowText) -match 'Найден ПК' } 40
  Save-Shot '6-found'
  Push-Button 'Подключить'
  Wait-For 'the client is set up' { (Get-WindowText) -match 'Всё настроено' } 120
  Save-Shot '7-client'
  $endpoint = (Get-Content "$HOME\.llm-harness\config.json" -Raw -Encoding UTF8 | ConvertFrom-Json).endpoints[0]
  Assert 'the client asks for the model of the desktop' ($endpoint.model -eq 'gemma-4-12b' -and $endpoint.url -eq 'http://127.0.0.1:8080')
  Assert 'the client has the key' ((Get-Content $endpoint.keyFile -Raw) -eq 'e2e-Key_1')
  Push-Button 'Готово'
  Wait-For 'the client shows the state of the desktop' { (Get-WindowText) -match 'Правка парсера' }

  # What a new terminal gets.
  $env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
  $env:ASK_PROBE_MS = '30000'
  Assert 'ask is in the PATH once' (@($env:Path -split ';' -like '*LLM Manager\bin').Count -eq 1)
  Assert 'ask works in PowerShell' ("$(ask 'what is this?')" -eq 'gemma-4-12b: what is this?')
  Assert 'ask works in cmd' ("$(cmd /c 'echo a log| ask "what failed?"')" -match 'a log.*what failed')

  # A finished task, as qexec writes it.
  New-Item -ItemType Directory -Force "$HOME\.llm-harness\logs" | Out-Null
  [IO.File]::AppendAllText("$HOME\.llm-harness\logs\delegations.jsonl", '{"title":"Правка <a> & b","verifyPassed":true,"files":4,"added":120,"deleted":35}' + "`n")
  [void][Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime]
  Wait-For 'a notification says that a task is done' {
    $toasts = [Windows.UI.Notifications.ToastNotificationManager]::History.GetHistory('SergeiPleshkov.LLMManager')
    ($toasts | ForEach-Object { $_.Content.GetXml() }) -match 'Правка &lt;a&gt; &amp; b.*проверка прошла'
  }
  Get-Content "$HOME\.llm-harness\logs\manager.log" -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "     $_" }

  # An update from a version without these.
  Stop-Manager
  Remove-Item "$env:LOCALAPPDATA\LLM Manager\bin" -Recurse
  '1.2.0' | Set-Content "$env:LOCALAPPDATA\LLM Manager\harness\.version" -NoNewline
  Start-Process "$env:LOCALAPPDATA\LLM Manager\llm-manager.exe" '--client'
  Wait-For 'an update brings ask' { Test-Path "$env:LOCALAPPDATA\LLM Manager\bin\ask.cmd" }
  Wait-For 'the installed client connects by itself' { (Get-WindowText) -match 'Правка парсера' }
  $old = (Get-Process llm-manager).Id
  $env:LLM_MANAGER_EXE = $Exe
  Get-Content (Join-Path $PSScriptRoot '..\..\install.ps1') -Raw | Invoke-Expression
  Wait-For 'install.ps1 updates it' { (Get-Process llm-manager).Id -ne $old -and (Get-WindowText) -match 'Правка парсера' }
} finally {
  Stop-Manager
  $web, $desktop, $player | Where-Object { $_ } | ForEach-Object { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue }
  Remove-Item $steamKey -Recurse -Force -ErrorAction SilentlyContinue
}
