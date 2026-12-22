# Shared by llmctl.ps1 and llm-manager.ps1: server.json, the llama-server command line, the llama-swap config and the
# rules that tell a game from an ordinary program. Functions only, nothing runs when this file is loaded.

function Read-ServerConfig([string]$Root, [string]$ProfileName) {
  # Settings shared by every model stay at the top level, model-specific ones live in profiles.<name> and override them.
  $cfg = Get-Content (Join-Path $Root 'server.json') -Raw -Encoding UTF8 | ConvertFrom-Json
  if ($cfg.profiles) {
    if (-not $ProfileName) { $ProfileName = $cfg.profile }
    if (-not $ProfileName) { $ProfileName = @($cfg.profiles.PSObject.Properties.Name)[0] }
    $sel = $cfg.profiles.$ProfileName
    if (-not $sel) { throw "no profile '$ProfileName' in server.json (have: $(@($cfg.profiles.PSObject.Properties.Name) -join ', '))" }
    foreach ($prop in $sel.PSObject.Properties) { $cfg | Add-Member -NotePropertyName $prop.Name -NotePropertyValue $prop.Value -Force }
  }
  return $cfg
}

function Write-McpConfig($cfg, [string]$Root) {
  # llama-server spawns these MCP servers itself (stdio); the web UI shows their tools as web_search / web_fetch.
  foreach ($f in $cfg.mcp.node, $cfg.mcp.web) { if (-not (Test-Path $f)) { throw "missing file: $f" } }
  New-Item -ItemType Directory -Force (Join-Path $Root 'run') | Out-Null
  $path = Join-Path $Root 'run\mcp.json'
  $web = @{ command = $cfg.mcp.node; args = @($cfg.mcp.web); timeout_ms = [int]$cfg.mcp.timeoutMs
            env = @{ WEB_MCP_LOG = (Join-Path $Root 'logs\web-mcp.jsonl') } }
  [IO.File]::WriteAllText($path, (@{ mcpServers = @{ web = $web } } | ConvertTo-Json -Depth 5), (New-Object Text.UTF8Encoding $false))
  return $path
}

function Get-ServerFiles($cfg, [bool]$UseMtp) {
  $files = @($cfg.bin, $cfg.model, $cfg.mmproj, $cfg.apiKeyFile)
  if ($UseMtp) { $files += $cfg.mtp.model }
  return $files
}

function Get-ServerArgs($cfg, [string]$HostList, [string]$PortText, [bool]$UseMtp, [string]$McpConfigPath) {
  $a = @(
    '-m', $cfg.model, '--mmproj', $cfg.mmproj, '--alias', $cfg.alias,
    '--host', $HostList, '--port', $PortText,
    '-ngl', 'all', '-fa', 'on', '-ctk', $cfg.kvType, '-ctv', $cfg.kvType,
    '--jinja', '--api-key-file', $cfg.apiKeyFile, '--metrics'
  )
  if ($cfg.slotCtx) {
    # Every slot gets its own guaranteed context: one request can never starve the other of KV space.
    $a += @('-np', [string]$cfg.slots, '--kv-unified-per-slot', [string]$cfg.slotCtx)
  } else {
    $a += @('-c', [string]$cfg.ctx, '-np', [string]$cfg.slots, '-kvu')
  }
  if ($cfg.mmprojOffload -eq $false) { $a += '--no-mmproj-offload' }
  # Tensors kept in system RAM (e.g. the big per-layer embedding lookup table of Qwen4: not worth VRAM).
  foreach ($t in @($cfg.cpuTensors)) { if ($t) { $a += @('-ot', "$t=CPU") } }
  if ($cfg.reasoningBudget) {
    $a += @('--reasoning-budget', [string]$cfg.reasoningBudget)
    if ($cfg.reasoningBudgetMessage) { $a += @('--reasoning-budget-message', [string]$cfg.reasoningBudgetMessage) }
  }
  if ($null -ne $cfg.cacheRamMiB) { $a += @('--cache-ram', [string]$cfg.cacheRamMiB) }
  if ($UseMtp) { $a += @('--spec-type', 'draft-mtp', '--spec-draft-model', $cfg.mtp.model, '--spec-draft-n-max', [string]$cfg.mtp.nMax) }
  # MCP also switches the CORS default to localhost. The web UI is same-origin (also from the laptop), so it is unaffected.
  if ($McpConfigPath) { $a += @('--mcp-servers-config', $McpConfigPath) }
  # Optional "corsOrigin" in server.json: ONE origin allowed to call the API from a browser/webview (e.g. the Pluely
  # desktop app, http://tauri.localhost). A list is not supported: this build sends it verbatim as one header value.
  if ($cfg.corsOrigin) { $a += @('--cors-origins', [string]$cfg.corsOrigin) }
  return $a
}

# Neither Start-Process nor llama-swap quotes arguments, so values with spaces are quoted here.
function Join-CommandLine([string[]]$Parts) {
  return (@($Parts | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join ' ')
}

# llama-swap reads YAML, and JSON is valid YAML, so the config is written with ConvertTo-Json.
function New-SwapConfig($cfg, [string]$Root, [string]$McpConfigPath) {
  $ttl = 300
  if ($null -ne $cfg.idleUnloadSeconds) { $ttl = [int]$cfg.idleUnloadSeconds }
  $useMtp = [bool]$cfg.mtp.enabled
  # With any narrower --cors-origins llama-server also checks the Host header, and the laptop's requests carry the
  # desktop's Tailscale address: they would get 403. llama-swap limits the origins instead (security.cors below), and
  # both servers require the API key.
  $behindSwap = $cfg.PSObject.Copy()
  $behindSwap | Add-Member -NotePropertyName corsOrigin -NotePropertyValue '*' -Force
  $command = Join-CommandLine (@($cfg.bin) + (Get-ServerArgs $behindSwap '127.0.0.1' '${PORT}' $useMtp $McpConfigPath))
  $swap = [ordered]@{
    healthCheckTimeout = 300
    includeAliasesInList = $true
    performance = @{ disabled = $true }   # no GPU polling
    apiKeys = @('${env.LLM_API_KEY}')     # set by LLM Manager, so the key never lands in this file
    store = @{ path = (Join-Path $Root 'run\swap.sqlite') }
    models = [ordered]@{
      heavy = [ordered]@{
        cmd = $command
        # A windowless process ignores the polite taskkill, and llama-swap would wait 10 s before forcing it.
        cmdStop = 'taskkill /f /t /pid ${PID}'
        aliases = @($cfg.alias)
        ttl = $ttl
      }
    }
  }
  # Pictures, videos and 3D: ComfyUI behind media-server.mjs. llama-swap runs one model at a time, so it takes the GPU
  # from the language model and gives it back. Present when ComfyUI is unpacked into <root>\comfy.
  $comfy = Join-Path $Root 'comfy\ComfyUI_windows_portable'
  $node = if ($cfg.mcp.node) { $cfg.mcp.node } else { 'C:\Program Files\nodejs\node.exe' }
  if (Test-Path $comfy) {
    $swap.models.media = [ordered]@{
      cmd = Join-CommandLine @($node, (Join-Path $Root 'media\media-server.mjs'), '--port', '${PORT}', '--comfy', $comfy, '--work', (Join-Path $Root 'run\media'))
      cmdStop = 'taskkill /f /t /pid ${PID}'
      ttl = $ttl
    }
  }
  # Without this llama-swap lets pages from any origin call the API.
  $origin = if ($cfg.corsOrigin) { [string]$cfg.corsOrigin } else { "http://127.0.0.1:$($cfg.port)" }
  $swap.security = @{ cors = @{ allowedOrigins = @($origin) } }
  return $swap
}

# --- tasks of qexec --------------------------------------------------------------------------------------------------

$script:TaskSilence = 60   # seconds without news after which a task is gone: its qexec was killed or the laptop went away

# $Tasks: ordered id -> task. One post: { id, title, state }, state = queued | running | restart (a game interrupted it) | done.
function Update-Task($Tasks, [string]$Json, [datetime]$Now) {
  try { $p = $Json | ConvertFrom-Json } catch { return }
  $id = [string]$p.id
  if (-not $id) { return }
  if ($p.state -eq 'done') { $Tasks.Remove($id); return }
  if ($p.state -notin 'queued', 'running', 'restart') { return }
  $t = $Tasks[$id]
  if (-not $t) {
    if ($Tasks.Count -ge 50) { return }
    $title = [string]$p.title
    $t = [pscustomobject]@{ Title = $title.Substring(0, [Math]::Min(120, $title.Length)); State = ''; Since = $Now; Seen = $Now }
    $Tasks[$id] = $t
  }
  if ($t.State -ne $p.state) { $t.State = [string]$p.state; $t.Since = $Now }
  $t.Seen = $Now
}

function Remove-SilentTasks($Tasks, [datetime]$Now) {
  foreach ($id in @($Tasks.Keys)) { if (($Now - $Tasks[$id].Seen).TotalSeconds -gt $script:TaskSilence) { $Tasks.Remove($id) } }
}

# Rows for the window: running tasks first, then the waiting ones in the order they came.
function Get-TaskRows($Tasks, [bool]$Allowed, [datetime]$Now) {
  $next = $Allowed
  foreach ($t in @($Tasks.Values | Where-Object { $_.State -eq 'running' }) + @($Tasks.Values | Where-Object { $_.State -ne 'running' })) {
    if (-not $t) { continue }
    $status = 'в очереди'
    if ($t.State -eq 'running') {
      $s = ($Now - $t.Since).TotalSeconds
      $status = if ($s -lt 60) { 'идёт {0:N0} с' -f $s } else { 'идёт {0} мин' -f [Math]::Floor($s / 60) }
    } elseif ($next) { $status = 'следующая'; $next = $false }
    elseif ($t.State -eq 'restart') { $status = 'начнётся заново' }
    [pscustomobject]@{ Name = $t.Title; Status = $status }
  }
}

# --- games -----------------------------------------------------------------------------------------------------------

# Things Steam installs next to games: SteamVR, Steamworks Shared, Wallpaper Engine, Lossless Scaling.
$script:SteamNotGames = @('250820', '228980', '431960', '993090')
# CS2 has no proper name in its manifest.
$script:SteamNames = @{ '730' = 'Counter-Strike 2' }
# Programs that go full screen and use the GPU without being games.
$script:FullscreenNotGames = @('chrome', 'msedge', 'firefox', 'opera', 'brave', 'explorer', 'vlc', 'mpc-hc64', 'mpv', 'potplayermini64',
  'code', 'cursor', 'devenv', 'windowsterminal', 'claude', 'discord', 'telegram', 'obs64', 'blender', 'resolve', 'photoshop',
  'afterfx', 'adobe premiere pro', 'steam', 'steamwebhelper', 'lockapp', 'applicationframehost', 'photos', 'powerpnt', 'python',
  'llama-server', 'llama-swap')

function Get-VdfValues([string]$Text, [string]$Key) {
  foreach ($m in [regex]::Matches($Text, '"' + [regex]::Escape($Key) + '"\s+"((?:[^"\\]|\\.)*)"', 'IgnoreCase')) {
    $m.Groups[1].Value -replace '\\\\', '\'
  }
}

function New-GameFolder([string]$Path, [string]$Name) {
  [pscustomobject]@{ Path = $Path.TrimEnd('\', '/') + '\'; Name = $Name }
}

function Get-SteamGames([string]$SteamPath) {
  if (-not $SteamPath) { return }
  $SteamPath = $SteamPath -replace '/', '\'
  $libraries = @($SteamPath)
  $index = Join-Path $SteamPath 'steamapps\libraryfolders.vdf'
  if (Test-Path $index) { $libraries += @(Get-VdfValues (Get-Content $index -Raw -Encoding UTF8) 'path') }
  foreach ($library in ($libraries | Sort-Object -Unique)) {
    foreach ($file in @(Get-ChildItem (Join-Path $library 'steamapps') -Filter 'appmanifest_*.acf' -ErrorAction SilentlyContinue)) {
      $text = Get-Content $file.FullName -Raw -Encoding UTF8
      $id = @(Get-VdfValues $text 'appid')[0]
      $dir = @(Get-VdfValues $text 'installdir')[0]
      if (-not $dir -or $script:SteamNotGames -contains $id) { continue }
      $name = $script:SteamNames[$id]
      if (-not $name) { $name = @(Get-VdfValues $text 'name')[0] }
      New-GameFolder "$library\steamapps\common\$dir" $name
    }
  }
}

function Get-EpicGames([string]$ManifestDir) {
  foreach ($file in @(Get-ChildItem $ManifestDir -Filter '*.item' -ErrorAction SilentlyContinue)) {
    try { $m = Get-Content $file.FullName -Raw -Encoding UTF8 | ConvertFrom-Json } catch { continue }
    if ($m.InstallLocation) { New-GameFolder $m.InstallLocation $m.DisplayName }
  }
}

# Riot has no manifests worth parsing: every folder except the always running client is a game.
function Get-RiotGames([string]$RiotDir) {
  foreach ($dir in @(Get-ChildItem $RiotDir -Directory -ErrorAction SilentlyContinue)) {
    if ($dir.Name -ne 'Riot Client') { New-GameFolder $dir.FullName $dir.Name }
  }
}

# The user's own marks win over everything else: "not a game", then "a game", then the installed game folders.
function Find-Game($Processes, $Folders, [string[]]$GameExes, [string[]]$NotGameExes) {
  foreach ($p in $Processes) {
    if (-not $p.Path -or $NotGameExes -contains $p.Path) { continue }
    if ($GameExes -contains $p.Path) {
      return [pscustomobject]@{ Id = $p.Id; Path = $p.Path; Name = [IO.Path]::GetFileNameWithoutExtension(($p.Path -replace '\\', '/')) }
    }
    foreach ($f in $Folders) {
      if ($p.Path.StartsWith($f.Path, [StringComparison]::OrdinalIgnoreCase)) {
        return [pscustomobject]@{ Id = $p.Id; Path = $p.Path; Name = $f.Name }
      }
    }
  }
}

function Test-FullscreenSuspect([string]$Path, [string[]]$NotGameExes) {
  if (-not $Path -or $NotGameExes -contains $Path) { return $false }
  return $script:FullscreenNotGames -notcontains [IO.Path]::GetFileNameWithoutExtension(($Path -replace '\\', '/'))
}

# --- mode ------------------------------------------------------------------------------------------------------------

# free: models may load. game: a game runs. cooldown: it has just closed and may be restarting. Manual: paused by the user.
function New-Mode { [pscustomobject]@{ Name = 'free'; Manual = $false; Game = $null; Until = [datetime]::MinValue } }

function Update-Mode($Mode, $Game, [datetime]$Now, [int]$CooldownSeconds) {
  if ($Game) { $Mode.Name = 'game'; $Mode.Game = $Game }
  elseif ($Mode.Name -eq 'game') { $Mode.Name = 'cooldown'; $Mode.Until = $Now.AddSeconds($CooldownSeconds) }
  elseif ($Mode.Name -eq 'cooldown' -and $Now -ge $Mode.Until) { $Mode.Name = 'free'; $Mode.Game = $null }
}

function Test-ModelsAllowed($Mode) { return $Mode.Name -eq 'free' -and -not $Mode.Manual }
