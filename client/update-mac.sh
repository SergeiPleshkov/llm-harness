#!/usr/bin/env bash
# Moves an existing laptop install to the Qwen4-35B-A3B server (model name + Qwen Code limits).
# Safe to run more than once; every file it changes is copied to <file>.bak-qwen4 first.
#   cd ~/Projects/llm-harness && git pull && bash client/update-mac.sh
set -euo pipefail

MODEL="qwen4-35b-a3b"
HOME_DIR="$HOME/.llm-harness"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

command -v node >/dev/null || { echo "node not found: install Node.js first" >&2; exit 1; }

# 1. model name the hooks and skills look for in /v1/models
for f in "$HOME_DIR/client.json" "$HOME_DIR/config.json"; do
  [ -f "$f" ] || continue
  if grep -q 'qwen3\.8-27b' "$f"; then
    cp "$f" "$f.bak-qwen4"
    sed -i.tmp "s/qwen3\.8-27b/$MODEL/g" "$f" && rm -f "$f.tmp"
    echo "updated model name in $f"
  else
    echo "model name already current in $f"
  fi
done

# 2. Qwen Code (started by qexec on this laptop): tell it the real window and output limit of the server slot
node - "$HOME/.qwen/settings.json" <<'EOF'
const fs = require('fs'), path = require('path');
const file = process.argv[2];
let cfg = {};
if (fs.existsSync(file)) { cfg = JSON.parse(fs.readFileSync(file, 'utf8')); if (!fs.existsSync(file + '.bak-qwen4')) fs.copyFileSync(file, file + '.bak-qwen4'); }
cfg.model = cfg.model || {};
cfg.model.generationConfig = Object.assign({}, cfg.model.generationConfig, {
  contextWindowSize: 229376,
  samplingParams: Object.assign({}, cfg.model.generationConfig && cfg.model.generationConfig.samplingParams,
    { max_tokens: 32768, temperature: 1.0, top_p: 0.95, top_k: 20 }),
});
cfg.context = Object.assign({}, cfg.context, { autoCompactThreshold: 0.8 });
fs.mkdirSync(path.dirname(file), { recursive: true });
fs.writeFileSync(file, JSON.stringify(cfg, null, 2) + '\n');
console.log('Qwen Code limits set in ' + file);
EOF

# 3. Continue (only if it is installed here)
if [ -f "$HOME/.continue/config.yaml" ]; then
  node "$HERE/install-continue.mjs" || echo "Continue was not updated (see the message above)"
fi

# 4. check
if node "$HERE/../harness/lib/backend.mjs" --fresh; then :; else echo "server check failed: is the PC on and the server started?" >&2; fi
echo "Done. Start a new Claude Code session so the hook checks the server again."
