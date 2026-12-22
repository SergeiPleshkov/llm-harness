# Used by llmctl.ps1: server.json and the llama-server command line. LLM Manager has the same rules in
# manager/src/core.rs. Functions only, nothing runs when this file is loaded.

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

# Start-Process does not quote arguments, so values with spaces are quoted here.
function Join-CommandLine([string[]]$Parts) {
  return (@($Parts | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join ' ')
}
