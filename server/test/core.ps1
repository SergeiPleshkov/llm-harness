# Checks manager-core.ps1. Runs on any system with PowerShell; started by harness/test/manager.test.mjs.
$ErrorActionPreference = 'Stop'
$server = Split-Path $PSScriptRoot
. (Join-Path $server 'manager-core.ps1')
$script:failed = 0
function Check([string]$Name, $Actual, $Expected) {
  if ("$Actual" -ceq "$Expected") { Write-Host "ok   $Name" }
  else { $script:failed++; Write-Host "FAIL $Name`n     expected: $Expected`n     actual:   $Actual" }
}

$cfg = Read-ServerConfig $server
Check 'the selected profile is merged' $cfg.alias 'qwen4-35b-a3b'
$message = ''
try { Read-ServerConfig $server 'nope' | Out-Null } catch { $message = $_.Exception.Message }
Check 'an unknown profile is an error' ($message -match "no profile 'nope'") 'True'

$line = Join-CommandLine (Get-ServerArgs $cfg '127.0.0.1,100.64.0.1' '8080' $true 'C:\llm\run\mcp.json')
Check 'the llama-server command line is unchanged' $line ('-m C:\llm\models\qwen4\Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf --mmproj C:\llm\models\qwen4\mmproj-Qwen4-35B-A3B-Q8_0.gguf ' +
  '--alias qwen4-35b-a3b --host 127.0.0.1,100.64.0.1 --port 8080 -ngl all -fa on -ctk q8_0 -ctv q8_0 --jinja --api-key-file C:\llm\secrets\api-key.txt --metrics ' +
  '-np 1 --kv-unified-per-slot 262144 -ot per_layer_token_embd=CPU --reasoning-budget 24576 ' +
  '--reasoning-budget-message "I have thought long enough and must answer now with what I have." --cache-ram 4096 ' +
  '--spec-type draft-mtp --spec-draft-model C:\llm\models\qwen4\mtp-Qwen4-35B-A3B-Q4_0.gguf --spec-draft-n-max 2 --mcp-servers-config C:\llm\run\mcp.json')

$cfg | Add-Member corsOrigin 'http://tauri.localhost'
$swap = New-SwapConfig $cfg $server '' | ConvertTo-Json -Depth 8 | ConvertFrom-Json
Check 'swap: the model starts on the port llama-swap picks' ($swap.models.heavy.cmd -like 'C:\llm\bin\b13001\llama-server.exe -m * --host 127.0.0.1 --port ${PORT} *') 'True'
Check 'swap: the old model name still works' $swap.models.heavy.aliases[0] 'qwen4-35b-a3b'
Check 'swap: idle models unload' $swap.models.heavy.ttl 300
Check 'swap: the model is stopped by force' $swap.models.heavy.cmdStop 'taskkill /f /t /pid ${PID}'
Check 'swap: the laptop is not refused for its Host header' ($swap.models.heavy.cmd -like '* --cors-origins `**') 'True'
Check 'swap: only the configured origin is allowed' ($swap.security.cors.allowedOrigins -join ',') 'http://tauri.localhost'
Check 'swap: server.json settings are left alone' $cfg.corsOrigin 'http://tauri.localhost'
Check 'swap: no GPU polling' $swap.performance.disabled 'True'
Check 'swap: no picture model without ComfyUI' ([bool]$swap.models.media) 'False'
$withComfy = Join-Path ([IO.Path]::GetTempPath()) "llm-media-test-$PID"
New-Item -ItemType Directory -Force (Join-Path $withComfy 'comfy\ComfyUI_windows_portable') | Out-Null
Check 'swap: ComfyUI adds the picture model' ((New-SwapConfig $cfg $withComfy '').models.media.cmd -match 'media-server\.mjs"? --port \$\{PORT\} --comfy') 'True'
Remove-Item $withComfy -Recurse -Force
Check 'swap: the key is not written to the file' $swap.apiKeys[0] '${env.LLM_API_KEY}'

$tmp = Join-Path ([IO.Path]::GetTempPath()) "llm-manager-test-$PID"
try {
  $steam = Join-Path $tmp 'Steam'; $second = Join-Path $tmp 'Games'
  New-Item -ItemType Directory -Force (Join-Path $steam 'steamapps'), (Join-Path $second 'steamapps') | Out-Null
  '"libraryfolders" { "0" { "path" "' + $second.Replace('\', '\\') + '" } }' | Set-Content (Join-Path $steam 'steamapps\libraryfolders.vdf')
  function Add-Manifest($lib, $id, $name, $dir) { "`"AppState`"`n{`n`t`"appid`"`t`t`"$id`"`n`t`"name`"`t`t`"$name`"`n`t`"installdir`"`t`t`"$dir`"`n}" | Set-Content (Join-Path $lib "steamapps\appmanifest_$id.acf") }
  Add-Manifest $steam 730 'appid_730' 'Counter-Strike Global Offensive'
  Add-Manifest $steam 250820 'SteamVR' 'SteamVR'
  Add-Manifest $second 632470 'Disco Elysium' 'Disco Elysium'
  $games = @(Get-SteamGames $steam)
  Check 'steam: both libraries, no tools' (($games.Name | Sort-Object) -join ', ') 'Counter-Strike 2, Disco Elysium'
} finally { Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue }

$folders = @((New-GameFolder 'C:\Steam\steamapps\common\Counter-Strike Global Offensive' 'Counter-Strike 2'))
function P($path) { [pscustomobject]@{ Id = 7; Path = $path } }
$cs2 = 'c:\steam\steamapps\common\counter-strike global offensive\game\bin\win64\cs2.exe'
Check 'cs2 is a game, whatever the case' (Find-Game @((P $null), (P 'C:\Windows\explorer.exe'), (P $cs2)) $folders @() @()).Name 'Counter-Strike 2'
Check 'a folder with a longer name is not that game' (Find-Game @((P 'C:\Steam\steamapps\common\Counter-Strike Global Offensive Tools\x.exe')) $folders @() @()) ''
Check 'the mark "not a game" wins' (Find-Game @((P $cs2)) $folders @() @($cs2)) ''
Check 'the mark "a game" works anywhere' (Find-Game @((P 'D:\Own\thing.exe')) @() @('D:\Own\thing.exe') @()).Name 'thing'
Check 'a full-screen browser is no suspect' (Test-FullscreenSuspect 'C:\Program Files\Google\Chrome\Application\chrome.exe' @()) 'False'
Check 'an unknown full-screen program is a suspect' (Test-FullscreenSuspect 'D:\Games\new.exe' @()) 'True'

$t = [datetime]'2026-01-01'; $game = P $cs2; $m = New-Mode
Check 'free: models allowed' (Test-ModelsAllowed $m) 'True'
Update-Mode $m $game $t 120; Check 'game: models refused' "$($m.Name) $(Test-ModelsAllowed $m)" 'game False'
Update-Mode $m $null $t 120; Update-Mode $m $null $t.AddSeconds(119) 120; Check 'cooldown holds' "$($m.Name) $(Test-ModelsAllowed $m)" 'cooldown False'
Update-Mode $m $game $t.AddSeconds(119) 120; Check 'the game came back' $m.Name 'game'
Update-Mode $m $null $t.AddSeconds(200) 120; Update-Mode $m $null $t.AddSeconds(320) 120; Check 'cooldown ends' "$($m.Name) $(Test-ModelsAllowed $m)" 'free True'
$m.Manual = $true; Update-Mode $m $game $t 120; Update-Mode $m $null $t 120; Update-Mode $m $null $t.AddSeconds(120) 120
Check 'a manual pause outlives a game' (Test-ModelsAllowed $m) 'False'

$tasks = [ordered]@{}
function Rows($allowed, $now) { (@(Get-TaskRows $tasks $allowed $now) | ForEach-Object { "$($_.Name): $($_.Status)" }) -join ', ' }
Update-Task $tasks '{"id":"b","title":"B","state":"queued"}' $t
Update-Task $tasks '{"id":"a","title":"A","state":"running"}' $t
Update-Task $tasks '{"id":"c","title":"C","state":"queued"}' $t
Check 'tasks: the running one first' (Rows $true $t.AddSeconds(5)) 'A: идёт 5 с, B: следующая, C: в очереди'
Update-Task $tasks '{"id":"a","title":"A","state":"running"}' $t.AddSeconds(50)
Check 'tasks: news do not reset the time' (Rows $true $t.AddSeconds(185)) 'A: идёт 3 мин, B: следующая, C: в очереди'
Update-Task $tasks '{"id":"a","title":"A","state":"restart"}' $t.AddSeconds(50)
Check 'tasks: during a game' (Rows $false $t.AddSeconds(50)) 'B: в очереди, A: начнётся заново, C: в очереди'
Remove-SilentTasks $tasks $t.AddSeconds(70)
Check 'tasks: silent ones disappear' (Rows $false $t.AddSeconds(70)) 'A: начнётся заново'
Update-Task $tasks '{"id":"a","state":"done"}' $t.AddSeconds(70)
foreach ($bad in 'not json', '{}', '[]', '{"id":"x","state":"other"}') { Update-Task $tasks $bad $t }
Check 'tasks: done and broken posts' $tasks.Count 0

Add-Type -Path (Join-Path $server 'task-inbox.cs')
$inbox = New-Object LlmManager.TaskInbox(18091, 'k')
function Post([string]$Auth, [string]$Path, [string]$Body) {
  $r = [Net.WebRequest]::Create("http://127.0.0.1:18091$Path")
  $r.Method = 'POST'; $r.Proxy = $null; $r.Timeout = 5000; $r.Headers['Authorization'] = $Auth
  $bytes = [Text.Encoding]::UTF8.GetBytes($Body); $r.ContentLength = $bytes.Length
  try { $s = $r.GetRequestStream(); $s.Write($bytes, 0, $bytes.Length); $s.Close(); $a = $r.GetResponse(); [int]$a.StatusCode; $a.Close() }
  catch { $e = $_.Exception; while ($e -and -not $e.Response) { $e = $e.InnerException }; [int]$e.Response.StatusCode }
}
Check 'inbox: accepts a post' (Post 'Bearer k' '/tasks' '{"title":"Правка"}') 204
Check 'inbox: wrong key' (Post 'Bearer x' '/tasks' '{}') 401
Check 'inbox: other path' (Post 'Bearer k' '/other' '{}') 400
Check 'inbox: too large' (Post 'Bearer k' '/tasks' ('x' * 5000)) 400
$post = $null; [void]$inbox.Posts.TryDequeue([ref]$post)
Check 'inbox: text arrives intact, nothing else does' "$post $($inbox.Posts.Count)" '{"title":"Правка"} 0'
$inbox.Stop()

foreach ($f in Get-ChildItem $server -Filter *.ps1) {
  $errors = $null
  [void][Management.Automation.Language.Parser]::ParseFile($f.FullName, [ref]$null, [ref]$errors)
  Check "$($f.Name) parses" (@($errors) -join '; ') ''
}
exit [int]($script:failed -gt 0)
