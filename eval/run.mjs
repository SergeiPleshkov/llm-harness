#!/usr/bin/env node
// Eval runner: runs the task suites against one backend and appends results to eval/results/<label>.jsonl
//
//   node eval/run.mjs --label qwen4 --kind llamacpp --base-url http://127.0.0.1:8080 --model qwen4-35b-a3b --key-file C:\llm\secrets\api-key.txt
//   node eval/run.mjs --label qwen4 --kind ollama --base-url http://127.0.0.1:11434 --model qwen4:35b-a3b --num-ctx 65536
//   node eval/run.mjs --validate            # check that reference solutions pass the hidden tests (no model needed)
// Options: --suites code,reasoning,... (default all)  --only id1,id2  --samples N  --resume  --no-think  --list
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { makeBackend, unloadOllama } from './lib/backend.mjs';
import { runPythonTests } from './lib/util.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
// 'hard' and 'longctx_big' run only when --suites names them.
const SUITES = ['code', 'reasoning', 'instruct', 'russian', 'tools', 'agentic', 'longctx', 'vision'];

function parseArgs(argv) {
  const o = { samples: 1 };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (!a.startsWith('--')) continue;
    const k = a.slice(2);
    if (['resume', 'validate', 'list', 'no-think', 'unload'].includes(k)) o[k] = true; else o[k] = argv[++i];
  }
  o.samples = Number(o.samples) || 1;
  return o;
}

async function loadTasks() {
  const all = [];
  for (const s of ['code', 'reasoning', 'instruct', 'tools', 'agentic', 'longctx', 'vision', 'hard']) {
    const mod = await import(`./tasks/${s}.mjs`);
    all.push(...mod.default);
  }
  return all;
}

async function validate() {
  let bad = 0;
  const code = [...(await import('./tasks/code.mjs')).default, ...(await import('./tasks/hard.mjs')).default];
  for (const t of code) {
    const r = runPythonTests(t.ref, t.tests, 90000);
    const empty = runPythonTests('def nothing():\n    pass\n', t.tests);
    const ok = r.total > 0 && r.passed === r.total && empty.passed < empty.total;
    if (!ok) bad++;
    console.log(`${ok ? 'ok  ' : 'FAIL'} ${t.id.padEnd(22)} ref ${r.passed}/${r.total}${r.error ? ` (${r.error})` : ''}; empty solution ${empty.passed}/${empty.total}`);
  }
  const ag = await import('./tasks/agentic.mjs');
  for (const repo of ag.REPOS) {
    const v = ag.validateRepo(repo);
    const ok = v.solutionPasses && v.untouchedFails;
    if (!ok) bad++;
    console.log(`${ok ? 'ok  ' : 'FAIL'} ${repo.id.padEnd(22)} solution passes: ${v.solutionPasses}; untouched fails: ${v.untouchedFails}`);
  }
  const rs = await import('./tasks/reasoning.mjs');
  const k = rs.knights();
  console.log(`${k.length === 1 ? 'ok  ' : 'FAIL'} knights puzzle has ${k.length} solution(s)`);
  if (k.length !== 1) bad++;
  process.exit(bad ? 1 : 0);
}

async function main() {
  const opt = parseArgs(process.argv.slice(2));
  if (opt.validate) return validate();
  let tasks = await loadTasks();
  const suites = opt.suites ? opt.suites.split(',') : SUITES;
  tasks = tasks.filter((t) => suites.includes(t.suite));
  if (opt.only) { const ids = opt.only.split(','); tasks = tasks.filter((t) => ids.includes(t.id)); }
  if (opt.list) { for (const t of tasks) console.log(`${t.suite.padEnd(10)} ${t.id.padEnd(26)} ${t.title}`); return; }
  if (!opt.label || !opt.model || !opt['base-url']) { console.error('need --label, --model and --base-url (or --validate / --list)'); process.exit(2); }

  const cfg = { kind: opt.kind || 'llamacpp', baseUrl: opt['base-url'].replace(/\/$/, ''), model: opt.model, keyFile: opt['key-file'], numCtx: opt['num-ctx'] ? Number(opt['num-ctx']) : 65536 };
  const backend = makeBackend(cfg);
  if (opt['no-think']) { const c = backend.chat; backend.chat = (req) => c({ ...req, think: false }); }

  fs.mkdirSync(path.join(here, 'results'), { recursive: true });
  const file = path.join(here, 'results', `${opt.label}.jsonl`);
  const done = new Set();
  if (fs.existsSync(file)) {
    if (!opt.resume) { console.error(`${file} exists; pass --resume to continue it or delete it first`); process.exit(2); }
    for (const l of fs.readFileSync(file, 'utf8').split('\n').filter(Boolean)) done.add(JSON.parse(l).key);
  }

  const work = [];
  for (const t of tasks) for (let s = 0; s < (['code', 'reasoning', 'hard'].includes(t.suite) ? opt.samples : 1); s++) work.push([t, s]);
  console.log(`${opt.label}: ${work.length} runs against ${cfg.kind} ${cfg.model}`);
  const started = Date.now();
  let i = 0;
  for (const [t, s] of work) {
    i++;
    const key = `${t.id}#${s}`;
    if (done.has(key)) continue;
    const t0 = Date.now();
    let rec = { key, id: t.id, suite: t.suite, sample: s };
    try {
      if (t.run) {
        const r = await t.run({ backend: { chat: (req) => backend.chat({ ...req, seed: s + 1 }) } });
        const st = r.stats || {};
        const dec = (st.decodeTps || []).sort((a, b) => a - b);
        rec = { ...rec, score: r.score, detail: r.detail, completionTokens: st.completionTokens, steps: st.steps, toolCalls: st.toolCalls, decodeTps: dec.length ? dec[Math.floor(dec.length / 2)] : null, totalMs: Date.now() - t0 };
      } else {
        const messages = t.messages || [{ role: 'user', content: t.prompt }];
        const r = await backend.chat({ messages, tools: t.tools, maxTokens: t.maxTokens, seed: s + 1 });
        const g = t.grade(r);
        rec = { ...rec, score: g.score, pass: g.pass ?? g.score === 1, detail: g.detail, finish: r.finish, promptTokens: r.promptTokens, completionTokens: r.completionTokens, reasoningChars: r.reasoning.length, decodeTps: r.decodeTps, prefillTps: r.prefillTps, ttftMs: r.ttftMs, totalMs: r.totalMs, answer: r.content.slice(0, 400) };
      }
    } catch (e) {
      rec = { ...rec, score: 0, detail: `ERROR: ${e.message}`.slice(0, 300), error: true, totalMs: Date.now() - t0 };
    }
    fs.appendFileSync(file, `${JSON.stringify(rec)}\n`);
    const tok = rec.completionTokens ? ` ${rec.completionTokens}tok` : '';
    console.log(`[${i}/${work.length}] ${t.suite}/${t.id}#${s} score=${Number(rec.score).toFixed(2)}${tok} ${(rec.totalMs / 1000).toFixed(0)}s  ${String(rec.detail).slice(0, 110)}`);
  }
  console.log(`done in ${((Date.now() - started) / 60000).toFixed(1)} min -> ${file}`);
  if (cfg.kind === 'ollama' && opt.unload) await unloadOllama(cfg);
}

main().catch((e) => { console.error(e); process.exit(1); });
