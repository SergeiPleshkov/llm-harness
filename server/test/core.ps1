# Checks manager-core.ps1. Runs on any system with PowerShell.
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
  '--spec-type draft-mtp --spec-draft-model C:\llm\models\qwen4\mtp-Qwen4-35B-A3B-Q4_0.gguf --spec-draft-n-max 2 ' +
  '--lora C:\llm\models\qwen4\qwen4-35b-a3b-multilingual-fix.gguf --lora-init-without-apply --temp 0.6 --top-p 0.95 --top-k 20 --min-p 0 --mcp-servers-config C:\llm\run\mcp.json')

foreach ($f in Get-ChildItem $server -Filter *.ps1) {
  $errors = $null
  [void][Management.Automation.Language.Parser]::ParseFile($f.FullName, [ref]$null, [ref]$errors)
  Check "$($f.Name) parses" (@($errors) -join '; ') ''
}
exit [int]($script:failed -gt 0)
