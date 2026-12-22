# LLM Manager: a tray program that owns llama-swap and keeps the GPU free while a game runs.
#   - Models load on request and unload when idle (llama-swap); nothing is started by hand.
#   - A game pauses llama-swap: the model is unloaded at once and requests are refused until the game closes.
#   - Fail safe: llama-swap runs inside this process's job object, so without this watcher no model can load.
#   - While a game runs only the game's own process is checked: no GPU queries, no notifications.
# Deployed by install-shortcuts.ps1. -Tray starts without opening the window (used at logon).
param([string]$Root = $PSScriptRoot, [switch]$Tray)
$ErrorActionPreference = 'Stop'

$created = $false
$mutex = New-Object System.Threading.Mutex($true, 'Local\LlmManager', [ref]$created)
$showSignal = New-Object System.Threading.EventWaitHandle($false, 'AutoReset', 'Local\LlmManagerShow')
if (-not $created) { [void]$showSignal.Set(); exit }   # already running: ask that one to open its window

Add-Type -AssemblyName PresentationFramework, PresentationCore, WindowsBase, System.Windows.Forms, System.Drawing
Add-Type -Path (Join-Path $Root 'native.cs')
Add-Type -Path (Join-Path $Root 'task-inbox.cs')
. (Join-Path $Root 'manager-core.ps1')

$SUSPECT_LOAD = 30         # percent of the 3D engine that makes a full-screen program a game
$SUSPECT_SECONDS = 5
$PAUSE_TIMEOUT_MS = 5000   # after that llama-swap is killed together with the model

New-Item -ItemType Directory -Force (Join-Path $Root 'run'), (Join-Path $Root 'logs') | Out-Null
$userFile = Join-Path $Root 'run\manager.json'
$eventLog = Join-Path $Root 'logs\manager.log'
$swapLog = Join-Path $Root 'logs\llama-swap.log'

$settings = Read-ServerConfig $Root
$cooldown = 120                  # seconds after a game closes: one that restarts must not meet a loading model
if ($null -ne $settings.gameCooldownSeconds) { $cooldown = [int]$settings.gameCooldownSeconds }

$script:mode = New-Mode
$script:watch = New-Object LlmManager.ProcessWatch
$script:suspect = $null          # { Id; Path; Task } while a full-screen program is being measured
$script:suspectRetry = @{}       # process id -> when it may be measured again
$script:swap = $null             # LlmManager.OwnedProcess
$script:client = $null           # LlmManager.SwapClient
$script:swapStarted = $null
$script:applied = ''             # last confirmed 'pause' or 'resume'
$script:request = $null          # { Action; Task } in progress
$script:fault = ''
$script:models = @()
$script:inflight = [ordered]@{}
$script:inbox = $null           # LlmManager.TaskInbox
$script:tasks = [ordered]@{}     # tasks of qexec, see Update-Task
$script:speed = 0.0
$script:speedTask = $null
$script:memory = $null           # LlmManager.VideoMemory, only while the window shows it
$script:memoryText = ''
$script:window = $null
$script:ui = @{}
$script:tick = 0
$script:trayState = ''

function Write-Event([string]$Text) {
  try {
    if ((Test-Path $eventLog) -and (Get-Item $eventLog).Length -gt 500KB) { (Get-Content $eventLog -Tail 500 -Encoding UTF8) | Set-Content $eventLog -Encoding UTF8 }
    Add-Content $eventLog ('{0:yyyy-MM-dd HH:mm:ss} {1}' -f (Get-Date), $Text) -Encoding UTF8
  } catch {}
}

# --- the user's own marks and the manual pause -----------------------------------------------------------------------

$script:gameExes = @(); $script:notGameExes = @()
if (Test-Path $userFile) {
  try {
    $saved = Get-Content $userFile -Raw -Encoding UTF8 | ConvertFrom-Json
    $script:gameExes = @($saved.games | Where-Object { $_ })
    $script:notGameExes = @($saved.notGames | Where-Object { $_ })
    $script:mode.Manual = [bool]$saved.paused
  } catch { Write-Event "manager.json is unreadable, ignored: $($_.Exception.Message)" }
}
function Save-User {
  @{ games = @($script:gameExes); notGames = @($script:notGameExes); paused = $script:mode.Manual } | ConvertTo-Json | Set-Content $userFile -Encoding UTF8
}

function Read-GameFolders {
  $steam = (Get-ItemProperty 'HKCU:\Software\Valve\Steam' -ErrorAction SilentlyContinue).SteamPath
  $script:folders = @(Get-SteamGames $steam) + @(Get-EpicGames (Join-Path $env:ProgramData 'Epic\EpicGamesLauncher\Data\Manifests')) +
                    @(Get-RiotGames (Join-Path $env:SystemDrive '\Riot Games'))
}

# --- games -----------------------------------------------------------------------------------------------------------

function Find-RunningGame {
  $game = $script:mode.Game
  if ($script:mode.Name -eq 'game' -and [LlmManager.ProcessWatch]::PathOf($game.Id) -eq $game.Path) { return $game }
  $found = Find-Game ($script:watch.Scan()) $script:folders $script:gameExes $script:notGameExes
  if ($found) { $script:suspect = $null; return $found }

  if ($script:suspect) {
    if (-not $script:suspect.Task.IsCompleted) { return $null }
    $s = $script:suspect
    $script:suspect = $null
    $script:suspectRetry[$s.Id] = (Get-Date).AddSeconds(30)
    if (-not $s.Task.IsFaulted -and $s.Task.Result -ge $SUSPECT_LOAD -and [LlmManager.ProcessWatch]::PathOf($s.Id) -eq $s.Path) {
      return [pscustomobject]@{ Id = $s.Id; Path = $s.Path; Name = [IO.Path]::GetFileNameWithoutExtension($s.Path) }
    }
    return $null
  }
  $id = [LlmManager.Fullscreen]::ProcessId()
  if ($id -and $id -ne $PID -and -not ($script:suspectRetry[$id] -gt (Get-Date))) {
    $path = [LlmManager.ProcessWatch]::PathOf($id)
    if (Test-FullscreenSuspect $path $script:notGameExes) {
      $script:suspect = [pscustomobject]@{ Id = $id; Path = $path; Task = [LlmManager.Fullscreen]::Measure3D($id, $SUSPECT_SECONDS) }
    }
  }
  return $null
}

# --- llama-swap ------------------------------------------------------------------------------------------------------

function Set-Fault([string]$Text) { if ($script:fault -ne $Text) { $script:fault = $Text; Write-Event $Text } }

function Stop-Swap {
  if ($script:client) { $script:client.Stop() }
  if ($script:swap) { $script:swap.Kill(); Write-Event 'llama-swap stopped' }
  $script:client = $null; $script:swap = $null; $script:applied = ''; $script:request = $null
  $script:models = @(); $script:inflight.Clear(); $script:speedTask = $null
}

function Get-OldServer {
  # A llama-server started by llmctl.ps1 holds the port and the GPU.
  $file = Join-Path $Root 'run\server.pid'
  if (-not (Test-Path $file)) { return $null }
  $p = Get-Process -Id ([int](Get-Content $file -Raw).Trim()) -ErrorAction SilentlyContinue
  if ($p -and $p.ProcessName -eq 'llama-server') { return $p }
}

function Start-Swap {
  $cfg = Read-ServerConfig $Root
  $exe = if ($cfg.swapBin) { $cfg.swapBin } else { Join-Path $Root 'bin\llama-swap\llama-swap.exe' }
  foreach ($f in @($exe) + (Get-ServerFiles $cfg ([bool]$cfg.mtp.enabled))) { if (-not (Test-Path $f)) { Set-Fault "Не найден файл: $f"; return } }
  if (Get-OldServer) { Set-Fault 'Модель запущена старым способом, через llmctl. «Повторить» остановит её.'; return }
  $busy = [Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties().GetActiveTcpListeners() |
          Where-Object { $_.Port -eq $cfg.port -and ([Net.IPAddress]::IsLoopback($_.Address) -or $_.Address.ToString() -in '0.0.0.0', '::') }
  if ($busy) { Set-Fault "Порт $($cfg.port) занят другой программой."; return }

  $mcp = if ($cfg.mcp.enabled) { Write-McpConfig $cfg $Root } else { '' }
  $config = Join-Path $Root 'run\llama-swap.yaml'
  [IO.File]::WriteAllText($config, (New-SwapConfig $cfg $Root $mcp | ConvertTo-Json -Depth 8), (New-Object Text.UTF8Encoding $false))
  $key = (Get-Content $cfg.apiKeyFile -TotalCount 1).Trim()
  # Loopback only: "tailscale serve" (set up by install-shortcuts.ps1) passes the laptop's requests to it.
  $script:swap = New-Object LlmManager.OwnedProcess($exe, "-config `"$config`" -listen 127.0.0.1:$($cfg.port)", $Root, $swapLog, 'LLM_API_KEY', $key)
  $script:client = New-Object LlmManager.SwapClient("http://127.0.0.1:$($cfg.port)", $key)
  $script:swapStarted = Get-Date
  $script:applied = ''
  Write-Event 'llama-swap started'
}

function Sync-Swap {
  $allowed = Test-ModelsAllowed $script:mode
  if (-not $script:swap) {
    # Never started while a game runs: a fresh llama-swap would accept requests before the pause reaches it.
    if ($allowed -and -not $script:fault) { Start-Swap }
    return
  }
  if (-not $script:swap.Running) { Stop-Swap; Set-Fault 'llama-swap остановился. Причина в журнале.'; return }

  $wanted = if ($allowed) { 'resume' } else { 'pause' }
  $r = $script:request
  if ($r -and $r.Task.IsCompleted) {
    $script:request = $null
    if (-not $r.Task.IsFaulted) { $script:applied = $r.Action; Write-Event "models: $($r.Action)" }
    elseif ($r.Action -eq 'pause') { Write-Event 'pause was not confirmed, stopping llama-swap'; Stop-Swap; return }
  }
  if ($script:applied -eq $wanted -and -not $script:request) { return }
  if ($script:request -and $script:request.Action -eq $wanted) { return }
  if ($script:client.Connected) {
    $script:request = [pscustomobject]@{ Action = $wanted; Task = $script:client.Send('POST', "/api/models/$wanted", $PAUSE_TIMEOUT_MS) }
  } elseif ($wanted -eq 'pause') { Stop-Swap }
  elseif (((Get-Date) - $script:swapStarted).TotalSeconds -gt 20) { Stop-Swap; Set-Fault 'llama-swap не отвечает. Причина в журнале.' }
}

function Read-SwapEvents {
  if (-not $script:client) { return }
  $line = $null
  while ($script:client.Events.TryDequeue([ref]$line)) {
    $m = $line | ConvertFrom-Json
    if ($m.type -notin 'modelStatus', 'inflight', 'activity') { continue }
    $d = $m.data | ConvertFrom-Json
    switch ($m.type) {
      'modelStatus' { $script:models = @($d) }
      'inflight' {
        if ($d.operation -eq 'snapshot') { $script:inflight.Clear(); foreach ($q in @($d.requests)) { if ($q) { $script:inflight[$q.id] = Get-Date } } }
        elseif ($d.operation -eq 'upsert') { if (-not $script:inflight.Contains($d.request.id)) { $script:inflight[$d.request.id] = Get-Date } }
        elseif ($d.operation -eq 'remove') { $script:inflight.Remove($d.id) }
      }
      'activity' { $script:speedTask = $script:client.Send('GET', "/api/metrics/activity?min_id=$($d.id)&max_id=$($d.id)", 2000) }
    }
  }
  if ($script:speedTask -and $script:speedTask.IsCompleted) {
    if (-not $script:speedTask.IsFaulted) {
      $entry = @(($script:speedTask.Result | ConvertFrom-Json).data)[0]
      if ($entry.tokens.tokens_per_second -gt 0) { $script:speed = $entry.tokens.tokens_per_second }
    }
    $script:speedTask = $null
  }
}

# The list is a convenience: without it models and games work as usual, so a failure is only logged.
function Start-Inbox {
  $port = [int]$settings.port + 1
  try { $script:inbox = New-Object LlmManager.TaskInbox($port, (Get-Content $settings.apiKeyFile -TotalCount 1).Trim()) }
  catch { Write-Event "no task list, port ${port}: $($_.Exception.Message)" }
}

function Read-Tasks {
  if (-not $script:inbox) { return }
  $post = $null
  while ($script:inbox.Posts.TryDequeue([ref]$post)) { Update-Task $script:tasks $post (Get-Date) }
  Remove-SilentTasks $script:tasks (Get-Date)
}

# --- actions ---------------------------------------------------------------------------------------------------------

function Invoke-MainButton {
  if ($script:fault) {
    $old = Get-OldServer
    if ($old) { Stop-Process -Id $old.Id -Force; [void]$old.WaitForExit(5000) }
    $script:fault = ''
  } else {
    $script:mode.Manual = -not $script:mode.Manual
    Write-Event "manual pause: $($script:mode.Manual)"
    Save-User
  }
  Invoke-Tick
}

function Add-GameMark([string]$Path) {
  $script:notGameExes = @($script:notGameExes | Where-Object { $_ -ne $Path })
  $script:gameExes = @($script:gameExes) + $Path
  Write-Event "marked as a game: $Path"; Save-User; Invoke-Tick
}

function Add-NotGameMark {
  $path = $script:mode.Game.Path
  $script:gameExes = @($script:gameExes | Where-Object { $_ -ne $path })
  $script:notGameExes = @($script:notGameExes) + $path
  $script:mode.Name = 'free'; $script:mode.Game = $null
  Write-Event "marked as not a game: $path"; Save-User; Invoke-Tick
}

# --- view ------------------------------------------------------------------------------------------------------------

function Get-View {
  $m = $script:mode
  if ($m.Name -eq 'game') { return @{ State = 'game'; Color = '#A78BFA'; Title = "Игра: $($m.Game.Name)"; Text = "Модели выгружены.`n$(if ($script:tasks.Count) { 'Очередь продолжится' } else { 'Вернутся сами' }) после выхода из игры."; Button = ''; Note = 'Делать ничего не нужно' } }
  if ($m.Manual) { return @{ State = 'manual'; Color = '#F59E0B'; Title = 'Пауза'; Text = "Видеокарта свободна.`nМодели не запустятся, пока вы их не вернёте."; Button = 'Вернуть модели'; Note = '' } }
  if ($m.Name -eq 'cooldown') { return @{ State = 'cooldown'; Color = '#A78BFA'; Title = 'Игра закрыта'; Text = "Модели вернутся через $([Math]::Max(1, [int]($m.Until - (Get-Date)).TotalSeconds)) с,`nесли игра не запустится снова."; Button = ''; Note = '' } }
  if ($script:fault) { return @{ State = 'fault'; Color = '#EF4444'; Title = 'Ошибка'; Text = $script:fault; Button = 'Повторить'; Note = '' } }
  $free = 'Освободить видеокарту'
  $active = @($script:models | Where-Object { $_.state -notin 'stopped', 'shutdown' })[0]
  if (-not $active) { return @{ State = 'free'; Color = '#64748B'; Title = 'Свободно'; Text = "Модель загрузится по запросу.`n$($script:memoryText)"; Button = $free; Note = '' } }
  if ($active.id -eq 'media') { $script:speed = 0.0 }
  $name = if ($active.id -eq 'media') { 'Картинки, видео и 3D' } elseif ($active.aliases) { @($active.aliases)[0] } else { $active.id }
  if ($active.state -eq 'starting') { return @{ State = 'loading'; Color = '#F59E0B'; Title = 'Загружается'; Text = "$name`n$($script:memoryText)"; Button = $free; Note = '' } }
  $speedText = if ($script:speed -gt 0) { ', {0:N0} токенов/с' -f $script:speed } else { '' }
  $title = if ($script:inflight.Count) { 'Работает' } else { 'Готова' }
  return @{ State = 'ready'; Color = '#22C55E'; Title = $title; Text = "$name$speedText`n$($script:memoryText)"; Button = $free; Note = '' }
}

function Update-Memory {
  if ($script:window -and (Test-ModelsAllowed $script:mode)) {
    if ($script:tick % 3 -and $script:memoryText) { return }
    try {
      if (-not $script:memory) { $script:memory = New-Object LlmManager.VideoMemory }
      $v = $script:memory.Read()
      $script:memoryText = 'Видеопамять: {0:N0} из {1:N0} ГБ' -f $v[0], $v[1]
    } catch { $script:memoryText = '' }
  } elseif ($script:memory) { $script:memory.Dispose(); $script:memory = $null; $script:memoryText = '' }
}

function Update-View {
  $v = Get-View
  if ($script:trayState -ne $v.State) {
    $script:trayState = $v.State
    $trayIcon.Icon = $icons[$v.Color]
    $trayIcon.Text = "LLM Manager: $($v.Title)".Substring(0, [Math]::Min(63, "LLM Manager: $($v.Title)".Length))
  }
  if (-not $script:window) { return }
  $ui = $script:ui
  $ui.StatusDot.Fill = $v.Color
  $ui.StatusTitle.Text = $v.Title
  $ui.StatusText.Text = $v.Text
  $ui.ActionButton.Visibility = if ($v.Button) { 'Visible' } else { 'Collapsed' }
  $ui.ActionButton.Content = $v.Button
  $ui.ActionButton.Background = if ($v.State -eq 'manual') { '#159447' } else { '#2563A8' }
  $ui.NoteText.Text = $v.Note
  $allowed = Test-ModelsAllowed $script:mode
  $rows = @(Get-TaskRows $script:tasks $allowed (Get-Date))
  if ($v.State -eq 'ready' -and -not $rows.Count) {
    foreach ($since in $script:inflight.Values) { $rows += [pscustomobject]@{ Name = 'Запрос'; Status = 'идёт {0:N0} с' -f ((Get-Date) - $since).TotalSeconds } }
  }
  $ui.TaskHeader.Text = if ($allowed) { 'Задачи' } else { 'Ждут' }
  $ui.TaskHeader.Visibility = if ($rows.Count) { 'Visible' } else { 'Collapsed' }
  $ui.TaskList.ItemsSource = $rows
}

# The window exists only while it is open: closing it frees everything but the watcher.
function Show-Window {
  if (-not $script:window) {
    [xml]$xaml = Get-Content (Join-Path $Root 'llm-manager.xaml') -Raw -Encoding UTF8
    $w = [Windows.Markup.XamlReader]::Load((New-Object System.Xml.XmlNodeReader $xaml))
    foreach ($n in 'StatusDot', 'StatusTitle', 'StatusText', 'TaskHeader', 'TaskList', 'NoteText', 'ActionButton') { $script:ui[$n] = $w.FindName($n) }
    $ico = Join-Path $Root 'icons\llm-manager.ico'
    if (Test-Path $ico) { try { $w.Icon = [Windows.Media.Imaging.BitmapFrame]::Create([Uri]$ico) } catch {} }
    $script:ui.ActionButton.Add_Click({ Invoke-MainButton })
    $w.Add_Closed({ $script:window = $null; $script:ui = @{} })
    $script:window = $w
    Update-Memory
    Update-View
    $w.Show()
  }
  if ($script:window.WindowState -eq 'Minimized') { $script:window.WindowState = 'Normal' }
  [void]$script:window.Activate()
}

function New-DotIcon([string]$Color) {
  $bmp = New-Object System.Drawing.Bitmap 32, 32
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.SmoothingMode = 'AntiAlias'
  $g.FillEllipse((New-Object System.Drawing.SolidBrush ([System.Drawing.ColorTranslator]::FromHtml($Color))), 4, 4, 24, 24)
  $g.Dispose()
  return [System.Drawing.Icon]::FromHandle($bmp.GetHicon())
}

function Invoke-Tick {
  $script:tick++
  if ($showSignal.WaitOne(0)) { Show-Window }
  try {
    $before = $script:mode.Name
    if ($script:tick % 300 -eq 0 -and $before -eq 'free') { Read-GameFolders }   # newly installed games
    Update-Mode $script:mode (Find-RunningGame) (Get-Date) $cooldown
    if ($script:mode.Name -ne $before) {
      Write-Event ("mode: $before -> $($script:mode.Name)" + $(if ($script:mode.Game) { " ($($script:mode.Game.Path))" }))
      $timer.Interval = [TimeSpan]::FromSeconds($(if ($script:mode.Name -eq 'game') { 2 } else { 1 }))
    }
    Sync-Swap
  } catch {
    # A watcher that cannot tell whether a game runs must not leave models running.
    Stop-Swap
    Set-Fault "Сторож остановил модели из-за ошибки: $($_.Exception.Message)"
  }
  try { Read-SwapEvents; Read-Tasks; Update-Memory; Update-View } catch { Write-Event "view: $($_.Exception.Message)" }
}

# --- tray ------------------------------------------------------------------------------------------------------------

$icons = @{}
foreach ($c in '#64748B', '#22C55E', '#F59E0B', '#A78BFA', '#EF4444') { $icons[$c] = New-DotIcon $c }
$trayIcon = New-Object System.Windows.Forms.NotifyIcon
$trayIcon.Icon = $icons['#64748B']
$menu = New-Object System.Windows.Forms.ContextMenuStrip
$openItem = $menu.Items.Add('Открыть')
$openItem.Add_Click({ Show-Window })
$isGameItem = New-Object System.Windows.Forms.ToolStripMenuItem 'Это игра'
[void]$menu.Items.Add($isGameItem)
$notGameItem = $menu.Items.Add('Это не игра')
$notGameItem.Add_Click({ Add-NotGameMark })
$logItem = $menu.Items.Add('Журнал')
$logItem.Add_Click({ Start-Process (Join-Path $Root 'logs') })
$exitItem = $menu.Items.Add('Выход (модели остановятся)')
$exitItem.Add_Click({ [Windows.Threading.Dispatcher]::CurrentDispatcher.InvokeShutdown() })
$menu.Add_Opening({
  $inGame = $script:mode.Name -eq 'game'
  $notGameItem.Visible = $inGame
  $isGameItem.Visible = -not $inGame
  $isGameItem.DropDownItems.Clear()
  if ($inGame) { return }
  $seen = @()
  foreach ($p in (Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and $_.Id -ne $PID } | Sort-Object ProcessName)) {
    $path = [LlmManager.ProcessWatch]::PathOf($p.Id)
    if (-not $path -or $seen -contains $path) { continue }
    $seen += $path
    $item = $isGameItem.DropDownItems.Add($p.ProcessName)
    $item.Tag = $path
    $item.Add_Click({ param($clicked) Add-GameMark $clicked.Tag })
  }
})
$trayIcon.ContextMenuStrip = $menu
$trayIcon.Add_MouseClick({ param($s, $e) if ($e.Button -eq 'Left') { Show-Window } })
$trayIcon.Visible = $true

$timer = New-Object System.Windows.Threading.DispatcherTimer
$timer.Interval = [TimeSpan]::FromSeconds(1)
$timer.Add_Tick({ Invoke-Tick })
try {
  Read-GameFolders
  Write-Event "started, $($script:folders.Count) game folders"
  Start-Inbox
  Invoke-Tick
  $timer.Start()
  if (-not $Tray) { Show-Window }
  [Windows.Threading.Dispatcher]::Run()
} finally {
  $timer.Stop()
  Stop-Swap
  if ($script:inbox) { $script:inbox.Stop() }
  if ($script:memory) { $script:memory.Dispose() }
  $trayIcon.Dispose()
  Write-Event 'closed'
}
