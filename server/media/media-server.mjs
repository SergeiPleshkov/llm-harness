// media-server: starts ComfyUI and offers one route, POST /generate, for the fixed set of workflows in workflows.mjs.
// llama-swap runs it as the model "media", so pictures, videos, 3D and sounds share the GPU with the language model.
// Why not ComfyUI itself behind llama-swap: ComfyUI answers a prompt at once and works in the background, so llama-swap
// would think it idle and could unload it halfway (llama-swap issue 1252). Here the request stays open until the files
// are ready. It also keeps ComfyUI's own API, which can run arbitrary graphs, off the network.
//   node media-server.mjs --port N --comfy <ComfyUI_windows_portable> [--work <folder for temporary files>]
// Answer: NDJSON lines {"status": "...", "seconds": n} and at the end {"files": [{name, data}], ...} or {"error": "..."}.
// A video also has "poster", a PNG of one of its frames; music has "length", its real length in seconds.
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { level } from './level.mjs';
import { RAMP, build, ramp } from './workflows.mjs';

const arg = (name, fallback) => { const i = process.argv.indexOf(`--${name}`); return i > 0 ? process.argv[i + 1] : fallback; };
const port = Number(arg('port'));
const comfyDir = arg('comfy');
const work = path.resolve(arg('work', path.join(os.tmpdir(), 'llm-media')));
const MAX_BODY = 60 * 1024 * 1024;
const MAGIC = [[/^89504e47/, '.png'], [/^ffd8ff/, '.jpg'], [/^52494646.{8}57454250/, '.webp']];

const freePort = () => new Promise((resolve, reject) => {
  const s = net.createServer();
  s.on('error', reject);
  s.listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => resolve(p)); });
});

const input = path.join(work, 'input'), output = path.join(work, 'output');
fs.rmSync(work, { recursive: true, force: true }); // leftovers of a run that a game interrupted
for (const d of [input, output]) fs.mkdirSync(d, { recursive: true });
fs.writeFileSync(path.join(input, RAMP), ramp());

const comfyPort = await freePort();
const comfy = `http://127.0.0.1:${comfyPort}`;
const [cmd, ...pre] = process.env.MEDIA_COMFY_CMD ? JSON.parse(process.env.MEDIA_COMFY_CMD) // tests
  : [path.join(comfyDir, 'python_embeded', 'python.exe'), '-s', path.join(comfyDir, 'ComfyUI', 'main.py')];
const child = spawn(cmd, [...pre, '--listen', '127.0.0.1', '--port', String(comfyPort), '--disable-auto-launch',
  '--disable-all-custom-nodes', '--offline', '--input-directory', input, '--output-directory', output, '--temp-directory', work],
{ cwd: comfyDir, stdio: ['ignore', 'inherit', 'inherit'], windowsHide: true });
child.on('error', (e) => { console.error(`cannot start ComfyUI: ${e.message}`); process.exit(1); });
child.on('exit', (code) => { console.error(`ComfyUI ended with ${code}`); process.exit(1); });
for (const s of ['SIGINT', 'SIGTERM']) process.on(s, () => { child.kill(); process.exit(0); });

async function api(route, body) {
  const r = await fetch(comfy + route, body === undefined ? {} : { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
  const text = await r.text();
  if (!r.ok) throw new Error(`ComfyUI ${route}: HTTP ${r.status} ${text.slice(0, 1500)}`);
  return text ? JSON.parse(text) : {};
}

function saveImages(list) {
  return (list ?? []).map((b64) => {
    const data = Buffer.from(String(b64), 'base64');
    const ext = MAGIC.find(([re]) => re.test(data.subarray(0, 12).toString('hex')))?.[1];
    if (!ext) throw new Error('images must be PNG, JPEG or WebP');
    const name = crypto.randomUUID() + ext;
    fs.writeFileSync(path.join(input, name), data);
    return name;
  });
}

async function generate(req, gone, say) {
  const images = saveImages(req.images);
  let id;
  try {
    const seed = Number.isSafeInteger(req.seed) && req.seed >= 0 ? req.seed : crypto.randomInt(2 ** 47);
    const { graph, node, poster, length, info } = build(req.kind, { ...req, seed }, images);
    ({ prompt_id: id } = await api('/prompt', { prompt: graph }));
    const started = Date.now();
    for (let last = 0; ;) {
      if (gone()) return null;
      const h = (await api(`/history/${id}`))[id];
      if (h) {
        if (h.status?.status_str === 'error') {
          const e = (h.status.messages ?? []).find(([type]) => type === 'execution_error')?.[1];
          throw new Error(e ? `${e.node_type}: ${String(e.exception_message).trim()}` : 'ComfyUI reported an error');
        }
        // most nodes report { filename, subfolder, type }, the 3D ones a path
        const written = (from) => Object.values(h.outputs?.[from] ?? {}).flat()
          .map((f) => (typeof f === 'string' ? f.replace(/ \[output\]$/, '') : f?.type === 'output' ? path.join(f.subfolder ?? '', f.filename) : ''))
          .filter(Boolean).map((f) => path.join(output, f))
          .filter((f, i, all) => all.indexOf(f) === i && f.startsWith(output + path.sep) && fs.statSync(f, { throwIfNoEntry: false })?.isFile());
        const files = written(node);
        if (!files.length) throw new Error('ComfyUI finished without a file');
        id = null;
        if (poster) {
          for (const f of written(poster)) { info.poster = fs.readFileSync(f).toString('base64'); fs.rmSync(f, { force: true }); }
        }
        if (length) info.length = Number(h.outputs?.[length]?.text?.[0]) || undefined;
        return { files: files.map((f) => {
          let data = fs.readFileSync(f);
          fs.rmSync(f, { force: true });
          if (req.kind === '3d' && images.length === 1) {
            try { ({ glb: data, turned: info.turned } = level(data)); } catch (e) { console.error(`the model stays as it is: ${e.message}`); }
          }
          return { name: path.basename(f), data: data.toString('base64') };
        }), seed, seconds: Math.round((Date.now() - started) / 100) / 10, ...info };
      }
      if (Date.now() - last > 5000) { last = Date.now(); say({ status: 'running', seconds: Math.round((Date.now() - started) / 1000) }); }
      await new Promise((r) => setTimeout(r, 300));
    }
  } finally {
    if (id) { // failed or abandoned: do not leave it running
      await api('/queue', { delete: [id] }).catch(() => {});
      await api('/interrupt', {}).catch(() => {});
    }
    for (const f of images) fs.rmSync(path.join(input, f), { force: true });
  }
}

let turn = Promise.resolve();
http.createServer(async (req, res) => {
  if (req.method === 'GET' && req.url === '/health') {
    const ok = await api('/system_stats').then(() => true, () => false);
    res.writeHead(ok ? 200 : 503);
    return res.end();
  }
  if (req.method !== 'POST' || req.url !== '/generate') { res.writeHead(404); return res.end(); }
  let gone = false;
  res.on('close', () => { gone = true; });
  res.writeHead(200, { 'content-type': 'application/x-ndjson' });
  const say = (o) => { if (!gone) res.write(JSON.stringify(o) + '\n'); };
  try {
    const chunks = [];
    let size = 0;
    for await (const c of req) { size += c.length; if (size > MAX_BODY) throw new Error('the request is too large'); chunks.push(c); }
    const body = JSON.parse(Buffer.concat(chunks).toString('utf8'));
    say({ status: 'accepted' });
    const mine = turn.then(() => (gone ? null : generate(body, () => gone, say)));
    turn = mine.catch(() => {});
    const result = await mine;
    if (result) say(result);
  } catch (e) { say({ error: e.message }); }
  res.end();
}).listen(port, '127.0.0.1');
