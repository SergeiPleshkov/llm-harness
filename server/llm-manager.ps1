# One-screen WPF manager for the local llama-server. Deployed beside llmctl.ps1.
param([string]$Root = $PSScriptRoot)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationFramework, PresentationCore, WindowsBase

$cfg = Get-Content (Join-Path $Root 'server.json') -Raw -Encoding UTF8 | ConvertFrom-Json
if ($cfg.profiles) {
  $defaultProfile = $cfg.profile
  if (-not $defaultProfile) { $defaultProfile = @($cfg.profiles.PSObject.Properties.Name)[0] }
  $profileCfg = $cfg.profiles.$defaultProfile
  if (-not $profileCfg) { throw "The selected profile '$defaultProfile' is not in server.json." }
  foreach ($prop in $profileCfg.PSObject.Properties) { $cfg | Add-Member -NotePropertyName $prop.Name -NotePropertyValue $prop.Value -Force }
}
$port = [int]$cfg.port
$pidFile = Join-Path $Root 'run\server.pid'
$actionLog = Join-Path $Root 'logs\manager-action.log'
$script:speedTask = $null
$script:speedDecoded = 0
$script:speedAt = $null
$script:lastSpeed = $null
$script:waitingToStop = $false
$script:stopRequested = $false
$script:actionProcess = $null
$script:actionStartedAt = $null
$script:actionTimeout = 60
$debugLog = Join-Path $Root 'logs\manager-debug.log'
$script:lastDebugLine = $null
$script:lastServerState = $null
$script:lastRequestKey = $null
$script:lastReportedActionId = $null
$script:serverWasReady = $false
$script:refreshErrorShown = $false
$script:recentEvents = New-Object 'System.Collections.ObjectModel.ObservableCollection[object]'

[xml]$xaml = Get-Content -Path (Join-Path $Root 'llm-manager.xaml') -Raw -Encoding UTF8
$reader = New-Object System.Xml.XmlNodeReader $xaml
$window = [System.Windows.Markup.XamlReader]::Load($reader)
foreach ($name in 'StatusDot','StatusText','ModelName','LoadProgress','ProfileBox','StartButton','StopButton','VramText','VramProgress','GpuText','SpeedText','SpeedNote','ContextText','RequestsText','UptimeText','PidText','EndpointText','TaskTitle','ActivityLog','TaskDetail','EventList','FooterText') {
  Set-Variable -Scope Script -Name $name -Value $window.FindName($name)
}
$EventList.ItemsSource = $script:recentEvents
$windowIcon = Join-Path $Root 'icons\llm-manager.ico'
if (Test-Path $windowIcon) { try { $window.Icon = [System.Windows.Media.Imaging.BitmapFrame]::Create([Uri]$windowIcon) } catch {} }

if ($cfg.profiles) {
  foreach ($name in $cfg.profiles.PSObject.Properties.Name) { [void]$ProfileBox.Items.Add($name) }
  if ($ProfileBox.Items.Count -gt 0) { $ProfileBox.SelectedItem = $defaultProfile }
} else {
  [void]$ProfileBox.Items.Add('default')
  $ProfileBox.SelectedIndex = 0
}
$ModelName.Text = if ($cfg.alias) { [string]$cfg.alias } else { [IO.Path]::GetFileName([string]$cfg.model) }

function Add-ManagerEvent([string]$message) {
  if ([string]::IsNullOrWhiteSpace($message)) { return }
  $script:recentEvents.Insert(0, [pscustomobject]@{ Time = (Get-Date).ToString('HH:mm:ss'); Message = $message })
  while ($script:recentEvents.Count -gt 30) { $script:recentEvents.RemoveAt($script:recentEvents.Count - 1) }
}

function Write-StateTrace([string]$line) {
  # State trace for diagnosing a stuck button: one line per change, trimmed so it never grows.
  if ($line -eq $script:lastDebugLine) { return }
  $script:lastDebugLine = $line
  try {
    New-Item -ItemType Directory -Force -Path (Split-Path $debugLog) | Out-Null
    if ((Test-Path $debugLog) -and (Get-Item $debugLog).Length -gt 200KB) { Get-Content $debugLog -Tail 200 | Set-Content $debugLog -Encoding UTF8 }
    Add-Content -Path $debugLog -Value ("{0} {1}" -f (Get-Date).ToString('HH:mm:ss'), $line) -Encoding UTF8
  } catch {}
}

# A llmctl action counts as running only until it exits or its time limit passes, so a hung child can never lock the buttons.
function Test-ActionRunning {
  if (-not $script:actionProcess) { return $false }
  if ($script:actionProcess.HasExited) { return $false }
  if ($script:actionStartedAt -and ((Get-Date) - $script:actionStartedAt).TotalSeconds -gt $script:actionTimeout) {
    try { Stop-Process -Id $script:actionProcess.Id -Force -ErrorAction SilentlyContinue } catch {}
    Add-ManagerEvent 'A background action took too long and was cancelled.'
    return $false
  }
  return $true
}

function Start-LlmctlAction([string[]]$llmctlArgs, [int]$timeoutSeconds) {
  $arguments = @('-NoProfile','-ExecutionPolicy','Bypass','-File',(Join-Path $Root 'llmctl.ps1')) + $llmctlArgs
  $script:actionProcess = Start-Process -FilePath 'powershell.exe' -ArgumentList $arguments -WorkingDirectory $Root -WindowStyle Hidden -RedirectStandardOutput $actionLog -RedirectStandardError ($actionLog + '.err') -PassThru
  $null = $script:actionProcess.Handle   # keeps the handle open so ExitCode is readable after the process ends
  $script:actionStartedAt = Get-Date
  $script:actionTimeout = $timeoutSeconds
}

function Get-ServerProcess {
  if (-not (Test-Path $pidFile)) { return $null }
  try {
    $id = [int]((Get-Content $pidFile -Raw).Trim())
    $process = Get-Process -Id $id -ErrorAction Stop
    if ($process.ProcessName -eq 'llama-server') { return $process }
  } catch {}
  return $null
}

function Get-ApiKey {
  if ($cfg.apiKeyFile -and (Test-Path $cfg.apiKeyFile)) { return (Get-Content $cfg.apiKeyFile -TotalCount 1).Trim() }
  return $null
}

function Get-StartupFailureMessage {
  if (Test-Path $actionLog) {
    $lines = @(Get-Content $actionLog -Tail 30 -ErrorAction SilentlyContinue)
    foreach ($line in $lines) {
      if ($line -match '(?i)missing file') { return 'Could not start: a required model file is missing. Check the model paths in the server configuration.' }
      if ($line -match '(?i)address.*already in use|only one usage of each socket') { return "Could not start: port $port is already in use." }
      if ($line -match '(?i)out of memory|cuda.*allocat') { return 'Could not start: GPU memory could not be allocated. Check available VRAM.' }
      if ($line -match '(?i)Error:|failed|exited with code') { return 'Could not start the model. Open logs\manager-action.log for details.' }
    }
  }
  return 'Could not start the model. Open logs\manager-action.log for details.'
}

function Set-ViewForState([string]$state, $process, [bool]$ready, $activeSlots) {
  $isActionRunning = Test-ActionRunning
  $StartButton.IsEnabled = -not $process -and -not $isActionRunning -and -not $script:waitingToStop
  $ProfileBox.IsEnabled = -not $process -and -not $isActionRunning -and -not $script:waitingToStop
  $StopButton.IsEnabled = [bool]$process -and -not $script:stopRequested -and -not $script:waitingToStop
  # One action button at a time: Start while the server is down, Stop while it is up.
  $StartButton.Visibility = if ($process) { 'Collapsed' } else { 'Visible' }
  $StopButton.Visibility = if ($process) { 'Visible' } else { 'Collapsed' }

  switch ($state) {
    'starting' {
      $StatusText.Text = 'Starting'
      $StatusDot.Fill = '#F59E0B'
      $TaskTitle.Text = 'Starting model'
      $ActivityLog.Text = 'Checking the configuration and starting the server.'
      $TaskDetail.Text = 'Startup can take a few minutes.'
      $LoadProgress.Visibility = 'Visible'
    }
    'loading' {
      $StatusText.Text = 'Loading model'
      $StatusDot.Fill = '#F59E0B'
      $TaskTitle.Text = 'Loading model'
      $ActivityLog.Text = 'Reading model files and preparing GPU memory.'
      $TaskDetail.Text = 'This can take a few minutes.'
      $LoadProgress.Visibility = 'Visible'
    }
    'ready' {
      $StatusText.Text = 'Model ready'
      $StatusDot.Fill = '#22C55E'
      $TaskTitle.Text = 'Ready for requests'
      $ActivityLog.Text = 'The API is online and waiting for a request.'
      $TaskDetail.Text = "Endpoint: http://127.0.0.1:$port"
      $LoadProgress.Visibility = 'Collapsed'
    }
    'busy' {
      $slot = $activeSlots[0]
      $promptTokens = 0
      $generatedTokens = 0
      if ($null -ne $slot.n_prompt_tokens) { $promptTokens = [long]$slot.n_prompt_tokens }
      $decoded = @($slot.next_token)[0].n_decoded
      if ($null -ne $decoded) { $generatedTokens = [long]$decoded }
      $StatusText.Text = 'Generating'
      $StatusDot.Fill = '#38BDF8'
      $TaskTitle.Text = 'Generating response'
      $ActivityLog.Text = 'A request is being processed. You can wait for it to finish before stopping.'
      $TaskDetail.Text = "Input: $promptTokens tokens · generated: $generatedTokens tokens"
      $LoadProgress.Visibility = 'Collapsed'
    }
    'stopping' {
      $StatusText.Text = 'Stopping'
      $StatusDot.Fill = '#F59E0B'
      $TaskTitle.Text = if ($script:waitingToStop) { 'Waiting for request to finish' } else { 'Stopping server' }
      $ActivityLog.Text = if ($script:waitingToStop) { 'The server will stop automatically when the current request completes.' } else { 'Closing llama.cpp and releasing GPU memory.' }
      $TaskDetail.Text = ''
      $LoadProgress.Visibility = 'Visible'
    }
    default {
      $StatusText.Text = 'Model offline'
      $StatusDot.Fill = '#64748B'
      $TaskTitle.Text = 'Server is offline'
      $ActivityLog.Text = 'Start the model when you are ready to use it.'
      $TaskDetail.Text = ''
      $LoadProgress.Visibility = 'Collapsed'
    }
  }

  if ($process) {
    $runtime = (Get-Date) - $process.StartTime
    $UptimeText.Text = '{0:00}h {1:00}m' -f [int]$runtime.TotalHours, $runtime.Minutes
    $PidText.Text = "Process $($process.Id)"
  } else {
    $UptimeText.Text = '—'
    $PidText.Text = 'Server is offline'
  }
  $EndpointText.Text = "http://127.0.0.1:$port · " + $(if ($ready) { 'API online' } elseif ($process) { 'starting' } else { 'unavailable' })
  if ($script:waitingToStop) { $FooterText.Text = 'Waiting for the request to finish. The server will stop automatically.' }
  elseif ($state -eq 'stopping') { $FooterText.Text = 'Stopping model…' }
  elseif ($state -in @('starting','loading')) { $FooterText.Text = 'Model startup can take a few minutes.' }
  else { $FooterText.Text = 'Updates every 2 seconds' }
  $ContextText.Text = [string]$activeSlots.Count
  if ($activeSlots.Count -eq 1) { $RequestsText.Text = '1 request in progress' }
  elseif ($activeSlots.Count -gt 1) { $RequestsText.Text = "$($activeSlots.Count) requests in progress" }
  else { $RequestsText.Text = 'No active requests' }
}

function Add-StateEvents([string]$state, $activeSlots) {
  if ($state -ne $script:lastServerState) {
    switch ($state) {
      'starting' { Add-ManagerEvent "Starting $($ModelName.Text)." }
      'loading' { Add-ManagerEvent 'Server started. Loading model files and allocating GPU memory.' }
      'ready' {
        if ($script:lastServerState -eq 'busy') { Add-ManagerEvent 'Request finished. The model is ready for another request.' }
        else { Add-ManagerEvent 'Model is ready. The API is accepting requests.' }
      }
      'stopping' { if (-not $script:stopRequested) { Add-ManagerEvent 'Waiting for the current request before stopping.' } }
      'offline' {
        if ($script:lastServerState -in @('starting','loading') -and -not $script:serverWasReady) {
          if (-not $script:actionProcess -or $script:lastReportedActionId -ne $script:actionProcess.Id) {
            Add-ManagerEvent (Get-StartupFailureMessage)
          }
        } elseif ($script:lastServerState -and $script:lastServerState -ne 'offline') {
          Add-ManagerEvent 'Server stopped and released its GPU memory.'
        } elseif (-not $script:lastServerState) {
          Add-ManagerEvent 'Server is offline. Start the model when you need it.'
        }
      }
    }
    $script:lastServerState = $state
  }
  if ($state -eq 'busy') {
    $keys = @($activeSlots | ForEach-Object { [string]$_.id })
    $requestKey = $keys -join ','
    if ($requestKey -ne $script:lastRequestKey) {
      $slot = $activeSlots[0]
      $promptTokens = 0
      if ($null -ne $slot.n_prompt_tokens) { $promptTokens = [long]$slot.n_prompt_tokens }
      Add-ManagerEvent "Request started · $promptTokens input tokens."
      $script:lastRequestKey = $requestKey
    }
  } elseif ($script:lastRequestKey) {
    $script:lastRequestKey = $null
  }
}

# Generation speed from the decoded-token counter of the active slot (the /metrics totals only move when a request ends).
function Update-Speed($active, [bool]$ready) {
  if (-not $ready) {
    $script:speedTask = $null; $script:lastSpeed = $null
    $SpeedText.Text = [string][char]0x2014; $SpeedNote.Text = 'model not ready'
    return
  }
  if (-not $active.Count) {
    $script:speedTask = $null
    if ($null -ne $script:lastSpeed) { $SpeedText.Text = '{0:N1} tok/s' -f $script:lastSpeed; $SpeedNote.Text = 'last response' }
    else { $SpeedText.Text = 'Idle'; $SpeedNote.Text = 'waiting for a request' }
    return
  }
  $slot = $active[0]
  $decoded = [long]0
  $tokens = @($slot.next_token)[0]
  if ($tokens -and $null -ne $tokens.n_decoded) { $decoded = [long]$tokens.n_decoded }
  $now = Get-Date
  if ($script:speedTask -ne $slot.id_task) {
    $script:speedTask = $slot.id_task; $script:speedDecoded = $decoded; $script:speedAt = $now
    $SpeedText.Text = [string][char]0x2014; $SpeedNote.Text = 'reading the prompt'
    return
  }
  $elapsed = ($now - $script:speedAt).TotalSeconds
  if ($elapsed -gt 0 -and $decoded -gt $script:speedDecoded) {
    $script:lastSpeed = ($decoded - $script:speedDecoded) / $elapsed
    $SpeedText.Text = '{0:N1} tok/s' -f $script:lastSpeed; $SpeedNote.Text = 'tokens per second'
  } elseif ($decoded -eq 0) { $SpeedText.Text = [string][char]0x2014; $SpeedNote.Text = 'reading the prompt' }
  $script:speedDecoded = $decoded; $script:speedAt = $now
}

function Refresh-Dashboard {
  $process = Get-ServerProcess
  $ready = $false
  $slots = @()
  $active = @()
  if ($process) {
    try { $ready = (Invoke-WebRequest -UseBasicParsing -Uri "http://127.0.0.1:$port/health" -TimeoutSec 2).StatusCode -eq 200 } catch {}
    if ($ready) {
      $headers = @{}
      $key = Get-ApiKey
      if ($key) { $headers.Authorization = "Bearer $key" }
      try { $slots = @(Invoke-RestMethod -Uri "http://127.0.0.1:$port/slots" -Headers $headers -TimeoutSec 2) } catch { $slots = @() }
    }
  }
  $active = @($slots | Where-Object { $_.is_processing -eq $true })
  $actionRunning = Test-ActionRunning
  if ($script:stopRequested -and -not $process -and -not $actionRunning) {
    $script:stopRequested = $false
    $script:waitingToStop = $false
  }
  if ($script:waitingToStop -and -not $process) { $script:waitingToStop = $false }
  if ($script:stopRequested) { $state = 'stopping' }
  elseif (-not $process -and $actionRunning) { $state = 'starting' }
  elseif (-not $process) { $state = 'offline' }
  elseif (-not $ready) { $state = 'loading' }
  elseif ($active.Count -gt 0) { $state = 'busy' }
  else { $state = 'ready' }

  if ($ready) { $script:serverWasReady = $true }
  if ($script:actionProcess -and $script:actionProcess.HasExited -and $script:actionProcess.ExitCode -ne 0 -and
      $script:lastReportedActionId -ne $script:actionProcess.Id -and -not $script:serverWasReady -and -not $script:stopRequested) {
    Add-ManagerEvent (Get-StartupFailureMessage)
    $script:lastReportedActionId = $script:actionProcess.Id
  }
  Add-StateEvents $state $active
  Set-ViewForState $state $process $ready $active
  Write-StateTrace ("state=$state server=$(if ($process) { $process.Id } else { 'none' }) ready=$ready active=$($active.Count) stopReq=$($script:stopRequested) waiting=$($script:waitingToStop) action=$actionRunning start=$($StartButton.IsEnabled)")

  $gpu = $null
  try { $gpu = (& nvidia-smi --query-gpu=name,memory.used,memory.total,utilization.gpu --format=csv,noheader,nounits 2>$null | Select-Object -First 1) -split ',' } catch {}
  if ($gpu -and $gpu.Count -ge 4) {
    $used = [double]$gpu[1].Trim()
    $total = [double]$gpu[2].Trim()
    $VramText.Text = '{0:N1} / {1:N1} GB' -f ($used / 1024), ($total / 1024)
    $GpuText.Text = "$($gpu[0].Trim()) · $($gpu[3].Trim())% utilization"
    $GpuText.ToolTip = $GpuText.Text
    if ($total -gt 0) { $VramProgress.Value = [Math]::Min(100, 100 * $used / $total) }
  } else {
    $VramText.Text = 'Unavailable'
    $GpuText.Text = 'nvidia-smi not found'
    $VramProgress.Value = 0
  }

  Update-Speed $active $ready

  if ($script:waitingToStop -and $ready -and -not $active.Count) {
    $script:waitingToStop = $false
    Start-StopAction
  }
}

function Start-StopAction {
  $script:stopRequested = $true
  Start-LlmctlAction @('down') 60
  Add-ManagerEvent 'Stopping the server and releasing GPU memory.'
  $FooterText.Text = 'Stopping model…'
}

$ProfileBox.Add_SelectionChanged({
  if ($ProfileBox.SelectedItem -and $cfg.profiles) {
    $selected = $cfg.profiles.($ProfileBox.SelectedItem.ToString())
    if ($selected.alias) { $ModelName.Text = [string]$selected.alias }
    elseif ($selected.model) { $ModelName.Text = [IO.Path]::GetFileName([string]$selected.model) }
  }
})
$StartButton.Add_Click({
  if (Test-ActionRunning) { return }
  $script:waitingToStop = $false
  $script:stopRequested = $false
  $script:serverWasReady = $false
  $script:lastReportedActionId = $null
  $upArgs = @('up')
  if ($ProfileBox.SelectedItem -and $cfg.profiles) { $upArgs += @('-Profile', $ProfileBox.SelectedItem.ToString()) }
  Start-LlmctlAction $upArgs 420
  $FooterText.Text = 'Starting model…'
  Refresh-Dashboard
})
$StopButton.Add_Click({
  $process = Get-ServerProcess
  if (-not $process) { return }
  $ready = $false
  try { $ready = (Invoke-WebRequest -UseBasicParsing -Uri "http://127.0.0.1:$port/health" -TimeoutSec 2).StatusCode -eq 200 } catch {}
  if (-not $ready) {
    $choice = [System.Windows.MessageBox]::Show('The model is still loading. Stop now and cancel loading?','Stop model','YesNo','Warning')
    if ($choice -eq 'Yes') { Start-StopAction }
    return
  }
  $slots = @()
  try {
    $headers = @{}
    $key = Get-ApiKey
    if ($key) { $headers.Authorization = "Bearer $key" }
    $slots = @(Invoke-RestMethod -Uri "http://127.0.0.1:$port/slots" -Headers $headers -TimeoutSec 3)
  } catch {
    [void][System.Windows.MessageBox]::Show("Could not check active requests. The server was left running. $($_.Exception.Message)",'Could not check server status','OK','Warning')
    return
  }
  $active = @($slots | Where-Object { $_.is_processing -eq $true })
  if ($active.Count) {
    $choice = [System.Windows.MessageBox]::Show("A request is in progress ($($active.Count) active). Yes — wait for it to finish, then stop. No — interrupt it and stop now. Cancel — leave the model running.",'Safe shutdown','YesNoCancel','Warning')
    if ($choice -eq 'Cancel') { return }
    if ($choice -eq 'Yes') {
      $script:waitingToStop = $true
      $StopButton.IsEnabled = $false
      $FooterText.Text = 'Waiting for the request to finish. The server will stop automatically.'
      Add-ManagerEvent 'Shutdown queued. Waiting for the active request to finish.'
      return
    }
  } else {
    $choice = [System.Windows.MessageBox]::Show('There are no active requests. Stop the server and free GPU memory?','Stop model','YesNo','Question')
    if ($choice -ne 'Yes') { return }
  }
  Start-StopAction
})
$timer = New-Object System.Windows.Threading.DispatcherTimer
$timer.Interval = [TimeSpan]::FromSeconds(2)
$timer.Add_Tick({
  try { Refresh-Dashboard; $script:refreshErrorShown = $false }
  catch {
    $FooterText.Text = 'Status unavailable. See Recent events.'
    if (-not $script:refreshErrorShown) { Add-ManagerEvent 'Could not refresh model status. Close and reopen LLM Manager.'; $script:refreshErrorShown = $true }
  }
})
$window.Add_Loaded({
  Refresh-Dashboard
  $timer.Start()
})
$window.Add_Closed({ $timer.Stop() })
[void]$window.ShowDialog()
