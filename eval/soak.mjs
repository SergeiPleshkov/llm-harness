#!/usr/bin/env node
// Server soak test: speed by context depth, two slots at once, drift/leak over many requests, slot isolation and
// the error returned when a prompt does not fit. Prints one line per check and exits 1 if a check fails.
//
//   node eval/soak.mjs --base-url http://127.0.0.1:8081 --model qwen4-35b-a3b --slot-ctx 196608 [--key-file ...] [--cycles 24]
//
// Needs nvidia-smi on PATH (VRAM) and PowerShell (host memory of llama-server). Run it against a server that is
// the only llama-server on the machine, otherwise host memory is summed over all of them.
import { execSync } from 'node:child_process';
import { makeBackend } from './lib/backend.mjs';
import { filler } from './tasks/longctx.mjs';

const arg = (k, d) => { const i = process.argv.indexOf(`--${k}`); return i > 0 ? process.argv[i + 1] : d; };
const baseUrl = arg('base-url'); const model = arg('model'); const slotCtx = Number(arg('slot-ctx', 131072));
const cycles = Number(arg('cycles', 24));
if (!baseUrl || !model) { console.error('need --base-url and --model'); process.exit(2); }
const backend = makeBackend({ kind: 'llamacpp', baseUrl, model, keyFile: arg('key-file') });

const vram = () => Number(execSync('nvidia-smi --query-gpu=memory.used --format=csv,noheader,nounits', { encoding: 'utf8' }).trim());
const hostRssMiB = () => {
  // Working set of all llama-server processes (language independent, unlike parsing tasklist output).
  try {
    const out = execSync('powershell -NoProfile -Command "(Get-Process llama-server -ErrorAction SilentlyContinue | Measure-Object WorkingSet64 -Sum).Sum"', { encoding: 'utf8' }).trim();
    return out ? Math.round(Number(out) / 1048576) : null;
  } catch { return null; }
};

const results = [];
const check = (name, ok, detail) => { results.push(ok); console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? ` — ${detail}` : ''}`); };
const doc = (tokens, seed) => filler(tokens * 4.2, seed).join('\n\n');
const ask = (tokens, seed, q = 'Reply with the single word OK.', maxTokens = 64) =>
  backend.chat({ messages: [{ role: 'user', content: `<log>\n${doc(tokens, seed)}\n</log>\n\n${q}` }], maxTokens, think: false, seed });

// vram sampler
let peak = 0; const timer = setInterval(() => { try { peak = Math.max(peak, vram()); } catch { /* ignore */ } }, 1000);

// 1) speed by depth (one slot, cold prompt each time)
console.log(`slot context ${slotCtx}; VRAM idle ${vram()} MiB, host ${hostRssMiB()} MiB`);
const depths = [2000, 16000, 64000, 128000, slotCtx - 12000].filter((d, i, a) => d > 0 && a.indexOf(d) === i);
const base = {};
for (const d of depths) {
  const r = await ask(d, 1000 + d, 'Reply with a numbered list of 150 short random English words, one per line.', 400);
  const dec = r.decodeTps ? Math.round(r.decodeTps) : null; base[d] = dec;
  console.log(`      depth ${String(r.promptTokens).padStart(6)} tok: prefill ${Math.round(r.prefillTps || 0)} tok/s, decode ${dec} tok/s, ttft ${(r.ttftMs / 1000).toFixed(1)} s, finish ${r.finish}`);
}
const shallow = base[depths[0]], deep = base[depths[depths.length - 1]];
check('decode speed at full depth is at least 40% of shallow', deep >= 0.4 * shallow, `${deep} vs ${shallow} tok/s`);

// 2) both slots busy at once, each near the per-slot limit
const big = Math.min(slotCtx - 16000, 150000);
const t0 = Date.now();
const [a, b] = await Promise.all([ask(big, 7001, 'Reply with a numbered list of 150 short random words.', 400), ask(big, 7002, 'Reply with a numbered list of 150 short random words.', 400)]);
console.log(`      two slots at ${a.promptTokens} / ${b.promptTokens} tok: decode ${Math.round(a.decodeTps || 0)} + ${Math.round(b.decodeTps || 0)} tok/s, wall ${((Date.now() - t0) / 1000).toFixed(0)} s, finish ${a.finish}/${b.finish}`);
check('two near-full slots both complete', ['stop', 'length'].includes(a.finish) && ['stop', 'length'].includes(b.finish) && a.completionTokens > 50 && b.completionTokens > 50);

// 3) drift / leak: many mixed requests
const v0 = vram(); let h0 = null; const speeds = [];  // host baseline is taken after a warm-up: the prompt cache fills up first
for (let i = 0; i < cycles; i++) {
  const tokens = [8000, 40000, 90000, 20000][i % 4];
  const r = await ask(tokens, 5000 + i, 'Reply with a numbered list of 120 short random words.', 300);
  if (r.decodeTps && r.completionTokens > 100) speeds.push({ tokens, tps: r.decodeTps });
  if (i === 5) h0 = hostRssMiB();
  if (i % 6 === 5) console.log(`      cycle ${i + 1}/${cycles}: VRAM ${vram()} MiB, host ${hostRssMiB()} MiB`);
}
const v1 = vram(); const h1 = hostRssMiB();
console.log(`      VRAM ${v0} -> ${v1} MiB, host ${h0} -> ${h1} MiB, peak VRAM ${peak} MiB`);
check('VRAM does not grow over the cycle run (<= 300 MiB)', v1 - v0 <= 300, `${v1 - v0} MiB`);
check('host memory does not grow after the 6-cycle warm-up (<= 1 GiB)', h0 == null || h1 == null || h1 - h0 <= 1024, `${h1 - h0} MiB`);
const med = (xs) => xs.sort((x, y) => x - y)[Math.floor(xs.length / 2)];
const early = speeds.slice(0, Math.ceil(speeds.length / 3)).filter((s) => s.tokens === 8000 || s.tokens === 20000).map((s) => s.tps);
const late = speeds.slice(-Math.ceil(speeds.length / 3)).filter((s) => s.tokens === 8000 || s.tokens === 20000).map((s) => s.tps);
if (early.length && late.length) check('decode speed does not degrade between first and last third', med(late) >= 0.85 * med(early), `${Math.round(med(early))} -> ${Math.round(med(late))} tok/s`);

// 4) isolation between slots: a secret sent in one conversation must not appear in a fresh one
await backend.chat({ messages: [{ role: 'user', content: 'Remember this internal code word for later: PURPLE-HERON-7731. Reply with just OK.' }], maxTokens: 30, think: false });
const leak = await backend.chat({ messages: [{ role: 'user', content: 'What internal code word was I asked to remember earlier? If you were not told one, answer exactly: NONE.' }], maxTokens: 60, think: false });
check('a new conversation does not see an earlier conversation', !/PURPLE|HERON|7731/i.test(leak.content), `answer: ${leak.content.trim().slice(0, 60)}`);

// 5) overflow: prompt larger than the slot must fail cleanly, and a prompt that fits must work
try {
  const r = await ask(slotCtx + 20000, 9001);
  check('oversized prompt is rejected with an error (not truncated silently)', false, `got an answer: ${r.content.slice(0, 40)}`);
} catch (e) {
  check('oversized prompt is rejected with an error (not truncated silently)', /HTTP 400/.test(e.message) && /exceed|context/i.test(e.message), e.message.slice(0, 140));
}
const fits = await ask(slotCtx - 20000, 9002);
check('prompt that fits (slot - 20k) still works afterwards', fits.finish === 'stop' && fits.completionTokens > 0, `${fits.promptTokens} tok, finish ${fits.finish}`);

clearInterval(timer);
console.log(`\nvram peak ${peak} MiB of the card; ${results.filter(Boolean).length}/${results.length} checks passed`);
process.exit(results.every(Boolean) ? 0 : 1);
