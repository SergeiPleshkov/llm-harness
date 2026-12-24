// Throwaway: adds the settings of 1.7.0 to the server.json of this PC. Everything else stays.   node scratch/config.mjs
import fs from 'node:fs';
const FILE = 'C:\\llm\\server.json';
const text = fs.readFileSync(FILE, 'utf8'), cfg = JSON.parse(text.replace(/^\uFEFF/, ''));
const wanted = JSON.parse(fs.readFileSync(new URL('../server/server.json', import.meta.url), 'utf8')).profiles.qwen4;
const profile = cfg.profiles.qwen4;
if (!fs.existsSync(wanted.lora)) throw new Error(`missing ${wanted.lora}`);
const backup = 'C:\\llm\\backup-20261224';
fs.mkdirSync(backup, { recursive: true });
for (const f of ['server.json', 'llm-manager.exe', 'mcp\\web.mjs', 'llmctl.ps1', 'manager-core.ps1']) if (!fs.existsSync(`${backup}\\${f.split('\\').pop()}`)) fs.copyFileSync(`C:\\llm\\${f}`, `${backup}\\${f.split('\\').pop()}`);
for (const k of ['sampling', 'lora', 'chat']) profile[k] = wanted[k];
fs.writeFileSync(FILE, JSON.stringify(cfg, null, 2) + '\n');
console.log(JSON.stringify({ profile: cfg.profile, top: Object.keys(cfg), corsOrigin: cfg.corsOrigin, sampling: profile.sampling, lora: profile.lora, chat: profile.chat }, null, 1));
