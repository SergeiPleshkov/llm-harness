# Throwaway: asks the installed chat window four questions and removes these conversations again.
$ErrorActionPreference = 'Stop'
$cfg = Get-Content C:\llm\server.json -Raw -Encoding UTF8 | ConvertFrom-Json
$auth = @{ Authorization = 'Bearer ' + (Get-Content $cfg.apiKeyFile -TotalCount 1).Trim() }
$u = "http://127.0.0.1:$($cfg.port + 1)"
$out = 'C:\llm\run\chat-test2\live.txt'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -Namespace Live -Name In -MemberDefinition '[StructLayout(LayoutKind.Sequential)] public struct I { public uint size; public uint time; }
[DllImport("user32.dll")] public static extern bool GetLastInputInfo(ref I i);'
$i = New-Object Live.In+I; $i.size = 8; [void][Live.In]::GetLastInputInfo([ref]$i)
$idle = ([uint32][BitConverter]::ToUInt32([BitConverter]::GetBytes([Environment]::TickCount), 0) - $i.time) / 1000
"nobody touched the PC for $([int]$idle) s"
if ($idle -lt 300) { 'SOMEBODY IS AT THE PC: nothing done'; exit 3 }
function Get-State { (Invoke-RestMethod "$u/state" -Headers $auth -TimeoutSec 20).state }
"state: $(Get-State)"
if ((Get-State) -notin 'free', 'ready') { 'BUSY: nothing done'; exit 3 }
function Get-Chats { @(Invoke-RestMethod "$u/chats" -Headers $auth -TimeoutSec 30 | ForEach-Object { $_ }) }
$before = @(Get-Chats | ForEach-Object { "$($_.id)" })
$a = [Windows.Automation.AutomationElement]
$all = [Windows.Automation.Condition]::TrueCondition
$invoke = [Windows.Automation.InvokePattern]::Pattern
function Is([string]$Name) { New-Object Windows.Automation.PropertyCondition ($a::NameProperty), $Name }
Start-Process C:\llm\llm-manager.exe   # opens the window of the one that runs
Start-Sleep 3
$app = Get-Process llm-manager | Where-Object Path -eq 'C:\llm\llm-manager.exe' | Sort-Object StartTime | Select-Object -First 1
$mine = New-Object Windows.Automation.PropertyCondition ($a::ProcessIdProperty), $app.Id
function Get-Win([string]$Name) { $a::RootElement.FindFirst('Children', (New-Object Windows.Automation.AndCondition (Is $Name), $mine)) }
(Get-Win 'LLM Manager').FindFirst('Descendants', (Is 'Чат')).GetCurrentPattern($invoke).Invoke()
Start-Sleep 2
function Push([string]$Name) { (Get-Win 'Чат').FindFirst('Descendants', (Is $Name)).GetCurrentPattern($invoke).Invoke(); Start-Sleep -Milliseconds 500 }
function Read-Chat { @((Get-Win 'Чат').FindAll('Descendants', $all) | ForEach-Object { $_.Current.Name } | Where-Object { $_ }) }
function Ask([string]$Text) {
  Push 'Новый разговор'
  (Get-Win 'Чат').FindFirst('Descendants', (Is 'Сообщение')).GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue($Text)
  Start-Sleep -Milliseconds 400
  $sw = [Diagnostics.Stopwatch]::StartNew(); $seen = @()
  Push 'Отправить'
  do {
    Start-Sleep -Milliseconds 300
    $t = Read-Chat
    foreach ($x in $t) { if ($x -match '^(Ищет|Читает|Думает)' -and $seen -notcontains $x) { $seen += $x } }
  } until (($t -contains 'Копировать ответ' -and $t -notcontains 'Остановить') -or $t -contains 'Повторить' -or $sw.Elapsed.TotalSeconds -gt 180)
  "`n### $Text ($([int]$sw.Elapsed.TotalSeconds) s)`n--- steps: $($seen -join ' / ')`n$($t -join "`n")"
}
try {
  $text = & {
    Ask 'нарушение каких правил варшавского метрополитена может привести к уголовной ответственности?'
    Ask 'Сколько стоит месячный проездной в Варшаве?'
    Ask 'Напиши вежливое письмо соседу сверху, который шумит по ночам. Не больше 100 слов.'
    Push 'Размышления: включены'
    Ask 'Что такое инфляция? Ответь двумя предложениями.'
    Push 'Размышления: выключены'
  }
  [IO.File]::WriteAllText($out, ($text -join "`n")); $text
} finally {
  Push 'Новый разговор'
  Start-Sleep 1
  foreach ($c in Get-Chats) {
    if ($before -contains "$($c.id)" -or $c.deleted) { continue }
    $asked = (Invoke-RestMethod "$u/chats/$($c.id).json" -Headers $auth -TimeoutSec 30).messages[0].content
    if ($asked -notmatch '^(нарушение каких правил варш|Сколько стоит месячный проездной|Напиши вежливое письмо соседу|Что такое инфляция\? Ответь)') { "conversation $($c.id) is not from this test: kept"; continue }
    $body = '{"deleted":true,"updated":' + [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() + '}'
    $r = Invoke-WebRequest "$u/chats/$($c.id).json?was=$($c.updated)" -Method Post -Body $body -Headers $auth -UseBasicParsing -TimeoutSec 30
    "removed the test conversation $($c.id): $($r.StatusCode)"
  }
  "conversations left: $(@(Get-Chats | Where-Object { -not $_.deleted }).Count), before: $($before.Count) with the deleted ones"
  foreach ($w in 'Чат', 'LLM Manager') { try { (Get-Win $w).GetCurrentPattern([Windows.Automation.WindowPattern]::Pattern).Close() } catch { "window $w not closed: $($_.Exception.Message)" } }
}
