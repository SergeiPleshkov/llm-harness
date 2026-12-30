#!/usr/bin/env node
// gen: pictures, videos, 3D models, music and sounds from the desktop's GPU (ComfyUI behind llama-swap, see server/media).
//   node gen.mjs image "<prompt>" [--size 1024x1024]
//   node gen.mjs edit "<what to change>" <picture> [<second picture>]
//   node gen.mjs video "<prompt>" [--image <first frame>] [--seconds 5] [--size 1280x720]
//   node gen.mjs views <picture of one object>          four level views of it: front, left, back, right
//   node gen.mjs 3d <picture of one object> | 3d <front> <left> <back> <right>
//   node gen.mjs music "<style>" [--lyrics <text file>] [--seconds 180]    a song, or without lyrics an instrumental
//   node gen.mjs sound "<what is heard>" [--seconds 5]
//     views takes --object "sports car" --front "front bumper" (what it is and what its front is)
//   options: --out <file>, --seed N (the same seed repeats a result), --model <other model of that kind, see KINDS in workflows.mjs>
// While a game runs on the desktop the job waits and starts by itself afterwards, like qexec.
// Prints the path of the file. Exit codes: 0 done, 1 generation failed, 2 usage or input error, 3 desktop unavailable.
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { appendLog, loadConfig, readKey, resolveBackend } from '../lib/backend.mjs';
import { finish, isMain } from '../lib/io.mjs';
import { QUEUED, isPaused, takeTurn, taskReporter, waitWhilePaused, whileNotPaused } from '../lib/queue.mjs';

const KINDS = { image: 'Картинка', edit: 'Правка картинки', video: 'Видео', views: 'Виды для 3D', '3d': '3D-модель', music: 'Музыка', sound: 'Звук' };
const USAGE = 'usage: gen.mjs image "<prompt>" | edit "<change>" <picture>... | video "<prompt>" [--image <picture>] [--seconds N] | views <picture> | 3d <picture> | 3d <front> <left> <back> <right>\n       music "<style>" [--lyrics <text file>] [--seconds N] | sound "<what is heard>" [--seconds N]\n       [--size WxH] [--seed N] [--model M] [--object WHAT] [--front PART] [--out <file>]\nmusic is made with ACE Music, https://acemusic.ai';
const fail = (message, code) => Object.assign(new Error(message), { code });

export function parse(argv) {
  const pos = [], opt = {};
  for (let i = 0; i < argv.length; i++) {
    const m = argv[i].match(/^--(size|seed|out|image|seconds|model|object|front|lyrics)$/);
    if (m) { opt[m[1]] = argv[++i]; if (opt[m[1]] === undefined) throw fail(USAGE, 2); }
    else if (argv[i].startsWith('--')) throw fail(`unknown option ${argv[i]}\n${USAGE}`, 2);
    else pos.push(argv[i]);
  }
  const [kind, ...rest] = pos;
  if (!KINDS[kind] || !rest.length) throw fail(USAGE, 2);
  const req = { kind };
  let files = [];
  if (kind === '3d' || kind === 'views') files = rest;
  else { req.prompt = rest[0]; files = rest.slice(1); }
  if (kind === 'video' && opt.image) files = [opt.image];
  const count = { image: [0, 0], edit: [1, 2], video: [0, 1], views: [1, 1], '3d': [1, 4], music: [0, 0], sound: [0, 0] }[kind];
  if (files.length < count[0] || files.length > count[1] || (kind === '3d' && ![1, 4].includes(files.length))) throw fail(USAGE, 2);
  if (opt.size) {
    const m = opt.size.match(/^(\d{3,4})x(\d{3,4})$/);
    if (!m) throw fail('--size must look like 1024x768', 2);
    req.width = Number(m[1]); req.height = Number(m[2]);
  }
  if (opt.model) req.model = opt.model;
  if (kind === 'views') { if (opt.object) req.prompt = opt.object; if (opt.front) req.front = opt.front; }
  if (kind === 'music' && opt.lyrics) {
    if (!fs.existsSync(opt.lyrics)) throw fail(`no such file: ${opt.lyrics}`, 2);
    req.lyrics = fs.readFileSync(opt.lyrics, 'utf8');
  }
  for (const k of ['seed', 'seconds']) if (opt[k] !== undefined) { req[k] = Number(opt[k]); if (!Number.isFinite(req[k])) throw fail(`--${k} must be a number`, 2); }
  return { req, files, out: opt.out };
}

// One request; it stays open until the files are ready. Returns the last line of the answer.
async function request(endpoint, req, signal) {
  const key = readKey(endpoint);
  const r = await fetch(`${endpoint.url}/upstream/media/generate`, { method: 'POST', signal,
    headers: { 'content-type': 'application/json', ...(key ? { authorization: `Bearer ${key}` } : {}) }, body: JSON.stringify(req) });
  if (r.status === 404) throw fail('the desktop has no models for pictures, videos, 3D and sounds installed', 3);
  if (!r.ok) throw new Error(`HTTP ${r.status}: ${(await r.text()).slice(0, 300)}`);
  const decoder = new TextDecoder();
  let buf = '', last = {};
  for await (const chunk of r.body) {
    buf += decoder.decode(chunk, { stream: true });
    const lines = buf.split('\n');
    buf = lines.pop();
    for (const line of lines) if (line) last = JSON.parse(line);
  }
  if (last.error) throw Object.assign(fail(last.error, 1), { final: true });
  if (!last.files) throw new Error('the connection ended before the result');
  return last;
}

export async function gen(argv) {
  const { req, files, out } = parse(argv);
  req.images = files.map((f) => {
    if (!fs.existsSync(f)) throw fail(`no such file: ${f}`, 2);
    return fs.readFileSync(f).toString('base64');
  });
  const cfg = loadConfig();
  const pausePollMs = cfg.qexec?.pausePollMs ?? 15000, watchMs = cfg.qexec?.watchMs ?? 3000;
  const endpointOf = (b) => ({ ...cfg.endpoints.find((e) => e.url === b.url), ...b });
  const first = await resolveBackend({ useCache: false });
  if (!first.ok && !isPaused(first)) throw fail(`the desktop is unavailable: ${first.reason}`, 3);

  const title = `${KINDS[req.kind]}: ${req.prompt ?? path.basename(files[0])}`;
  const report = taskReporter(crypto.randomUUID(), title, endpointOf(first.ok ? first : first.tried.find((t) => t.reason === 'paused')));
  report('queued');
  const release = await takeTurn(watchMs);
  let result, restarts = 0;
  try {
    for (let failures = 0; !result;) {
      const { backend } = await waitWhilePaused(pausePollMs, () => { report(restarts ? 'restart' : 'queued'); console.error(`gen: ${QUEUED}`); });
      if (!backend.ok) throw fail(`the desktop is unavailable: ${backend.reason}`, 3);
      report('running');
      const { result: r, paused } = await whileNotPaused(watchMs, (signal) => request(endpointOf(backend), req, signal).catch((error) => ({ error })));
      if (!r.error) { result = r; break; }
      if (r.error.final) throw r.error;
      if (paused || isPaused(await resolveBackend({ useCache: false }))) { restarts++; continue; }
      if (r.error.code === 3) throw r.error;
      if (++failures >= 2) throw fail(r.error.message, 1); // once more after a lost connection
    }
  } finally { release(); await report('done'); }

  const saved = result.files.map((f, i) => {
    const ext = path.extname(f.name);
    const stamp = new Date().toISOString().slice(0, 19).replace(/[-:]/g, '').replace('T', '-');
    let file = path.resolve(out ?? `gen-${stamp}${ext}`);
    if (path.extname(file).toLowerCase() !== ext) file += ext;
    if (req.kind === 'views') file = file.replace(/(\.\w+)$/, `-${['front', 'left', 'back', 'right'][i]}$1`);
    else if (i) file = file.replace(/(\.\w+)$/, `-${i + 1}$1`);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, Buffer.from(f.data, 'base64'));
    return file;
  });
  appendLog('gen.jsonl', { kind: req.kind, title, model: result.model, seconds: result.seconds, restarts });
  return { saved, model: result.model, seed: result.seed, seconds: result.seconds };
}

if (isMain(import.meta.url)) {
  try {
    const r = await gen(process.argv.slice(2));
    console.log(r.saved.join('\n'));
    console.log(`[gen: ${r.model}, seed ${r.seed}, ${r.seconds} s]`);
    finish(0);
  } catch (e) { console.error(`gen: ${e.message}`); finish(e.code >= 1 ? e.code : 1); }
}
