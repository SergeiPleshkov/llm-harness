#!/usr/bin/env node
// Side-by-side comparison of eval/results/*.jsonl:  node eval/report.mjs qwen3.8 qwen4 [--md out.md]
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const mdIdx = args.indexOf('--md');
const mdOut = mdIdx >= 0 ? args.splice(mdIdx, 2)[1] : null;
const labels = args;
if (labels.length < 1) { console.error('usage: report.mjs <label> [<label> ...] [--md file]'); process.exit(2); }

const load = (l) => fs.readFileSync(path.join(here, 'results', `${l}.jsonl`), 'utf8').split('\n').filter(Boolean).map((x) => JSON.parse(x));
const data = Object.fromEntries(labels.map((l) => [l, load(l)]));
const SUITES = ['code', 'reasoning', 'instruct', 'russian', 'tools', 'agentic', 'longctx', 'vision', 'hard'];
const mean = (a) => (a.length ? a.reduce((x, y) => x + y, 0) / a.length : NaN);
const median = (a) => { const s = [...a].sort((x, y) => x - y); return s.length ? s[Math.floor(s.length / 2)] : NaN; };
const pct = (x) => (Number.isNaN(x) ? '-' : `${(x * 100).toFixed(0)}%`);
const out = [];
const row = (cells) => out.push(`| ${cells.join(' | ')} |`);

row(['Suite', ...labels]); row(['---', ...labels.map(() => '---:')]);
const suiteScores = Object.fromEntries(labels.map((l) => [l, []]));
for (const s of SUITES) {
  const cells = labels.map((l) => {
    const rs = data[l].filter((r) => r.suite === s);
    // average samples of the same task first
    const byId = new Map(); for (const r of rs) byId.set(r.id, [...(byId.get(r.id) || []), r.score]);
    const m = mean([...byId.values()].map(mean));
    if (!Number.isNaN(m)) suiteScores[l].push(m);
    return pct(m);
  });
  if (cells.some((c) => c !== '-')) row([s, ...cells]);
}
row(['**overall (mean of suites)**', ...labels.map((l) => `**${pct(mean(suiteScores[l]))}**`)]);
out.push('');

row(['Cost / speed', ...labels]); row(['---', ...labels.map(() => '---:')]);
const stat = (name, f) => row([name, ...labels.map((l) => f(data[l]))]);
stat('output tokens per task (mean)', (d) => { const v = d.filter((r) => r.completionTokens).map((r) => r.completionTokens); return v.length ? Math.round(mean(v)).toString() : '-'; });
stat('wall time, all tasks', (d) => `${(d.reduce((a, r) => a + (r.totalMs || 0), 0) / 60000).toFixed(1)} min`);
stat('decode tok/s (median, runs ≥200 tokens)', (d) => { const v = d.filter((r) => r.decodeTps && r.completionTokens >= 200).map((r) => r.decodeTps); return v.length ? median(v).toFixed(0) : '-'; });
stat('prefill tok/s (median, long-context runs)', (d) => { const v = d.filter((r) => r.suite === 'longctx' && r.prefillTps).map((r) => r.prefillTps); return v.length ? median(v).toFixed(0) : '-'; });
stat('truncated answers (hit token limit)', (d) => String(d.filter((r) => r.finish === 'length').length));
stat('request errors', (d) => String(d.filter((r) => r.error).length));
out.push('');

const ids = [...new Set(labels.flatMap((l) => data[l].map((r) => r.id)))];
row(['Task', ...labels, 'notes']); row(['---', ...labels.map(() => '---:'), '---']);
for (const id of ids) {
  const cells = labels.map((l) => { const rs = data[l].filter((r) => r.id === id); return rs.length ? mean(rs.map((r) => r.score)).toFixed(2) : '-'; });
  const notes = labels.map((l) => { const r = data[l].find((x) => x.id === id && x.score < 1); return r ? `${l}: ${String(r.detail).slice(0, 70)}` : ''; }).filter(Boolean).join('; ');
  row([id, ...cells, notes.replace(/\|/g, '/')]);
}

const text = out.join('\n');
console.log(text);
if (mdOut) fs.writeFileSync(mdOut, `${text}\n`);
