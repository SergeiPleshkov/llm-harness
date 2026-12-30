import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { pipeline } from 'node:stream';
import { execFileSync, spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'gen-test-'));
process.env.LLM_HARNESS_HOME = path.join(tmp, 'home');
process.env.GEN_TEST_KEY = 'k-test';
const { gen, parse } = await import('../gen/gen.mjs');
const { fitSize } = await import('../../server/media/workflows.mjs');

const port = await new Promise((r) => { const s = net.createServer().listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => r(p)); }); });
const work = path.join(tmp, 'work');
const media = spawn(process.execPath, [path.join(here, '..', '..', 'server', 'media', 'media-server.mjs'), '--port', String(port), '--comfy', tmp, '--work', work],
  { env: { ...process.env, MEDIA_COMFY_CMD: JSON.stringify([process.execPath, path.join(here, 'fixtures', 'fake-comfy.mjs')]) }, stdio: 'ignore' });
function stopMedia() {
  if (process.platform !== 'win32') return media.kill();
  try { execFileSync('taskkill', ['/pid', String(media.pid), '/t', '/f'], { stdio: 'ignore' }); } catch { /* already gone */ }
}

// what llama-swap does: key check, pause, /upstream/<model>/
let paused = false;
const swap = http.createServer((req, res) => {
  if (req.url === '/health') return res.end('{}');
  if (req.headers.authorization !== 'Bearer k-test') { res.writeHead(401); return res.end(); }
  if (req.url === '/api/events') {
    res.writeHead(200, { 'content-type': 'text/event-stream' });
    return res.write(`data:${JSON.stringify({ type: 'pauseChanged', data: JSON.stringify({ paused }) })}\n\n`);
  }
  if (req.url === '/v1/models') { res.writeHead(200, { 'content-type': 'application/json' }); return res.end(JSON.stringify({ data: [{ id: 'm' }, { id: 'media' }] })); }
  if (paused) { res.writeHead(503); return res.end(); }
  const up = http.request({ host: '127.0.0.1', port, path: req.url.replace('/upstream/media', ''), method: req.method, headers: req.headers }, (r) => { res.writeHead(r.statusCode, r.headers); pipeline(r, res, () => {}); });
  up.on('error', () => res.destroy());
  res.on('close', () => up.destroy());
  req.pipe(up);
});
await new Promise((r) => swap.listen(0, '127.0.0.1', r));
fs.mkdirSync(process.env.LLM_HARNESS_HOME, { recursive: true });
fs.writeFileSync(path.join(process.env.LLM_HARNESS_HOME, 'config.json'), JSON.stringify({
  endpoints: [{ name: 't', url: `http://127.0.0.1:${swap.address().port}`, model: 'm', keyEnv: 'GEN_TEST_KEY', tasksUrl: 'http://127.0.0.1:9/tasks' }],
  probeTimeoutMs: 20000, cacheTtlMs: 0, qexec: { pausePollMs: 50, watchMs: 50 } }));
after(() => { stopMedia(); swap.closeAllConnections(); swap.close(); fs.rmSync(tmp, { recursive: true, force: true }); });
for (let i = 0; i < 100; i++) { if (await fetch(`http://127.0.0.1:${port}/health`).then((r) => r.ok, () => false)) break; await new Promise((r) => setTimeout(r, 100)); }

const picture = path.join(tmp, 'in.png');
fs.writeFileSync(picture, Buffer.from('89504e470d0a1a0a00000000', 'hex'));
const words = path.join(tmp, 'words.txt');
fs.writeFileSync(words, '[Verse]\nСнег идёт');
const out = (n) => path.join(tmp, n);

test('every kind builds a graph and brings its file back', async () => {
  for (const [args, ext, by, model] of [
    [['image', 'a red cube'], '.png', 'SaveImage', 'FLUX 3 Klein'],
    [['edit', 'make it blue', picture, picture], '.png', 'SaveImage', 'FLUX.2 Klein 4B'],
    [['video', 'a cat runs', '--seconds', '2', '--model', 'wan'], '.mp4', 'SaveVideo', 'Wan 2.2 14B'],
    [['video', 'it moves', '--image', picture, '--model', 'wan'], '.mp4', 'SaveVideo', 'Wan 2.2 14B'],
    [['image', 'a red cube', '--model', 'zimage'], '.png', 'SaveImage', 'Z-Image-Turbo'],
    [['edit', 'make it blue', picture, picture, '--model', 'flux3'], '.png', 'SaveImage', 'FLUX 3 Klein'],
    [['video', 'a cat runs', '--seconds', '10'], '.mp4', 'SaveVideo', 'LTX-2.5'],
    [['video', 'it moves', '--image', picture], '.mp4', 'SaveVideo', 'LTX-2.5'],
    [['views', picture, '--object', 'car', '--front', 'bumper'], '.png', 'SaveImage', 'FLUX 3 Klein'],
    [['3d', picture], '.glb', 'Save3DAdvanced', 'Pixal3D'],
    [['3d', picture, picture, picture, picture], '.glb', 'Save3DAdvanced', 'Pixal3D'],
    [['music', 'calm piano'], '.mp3', 'SaveAudioAdvanced', 'ACE Music V1 Flash'],
    [['music', 'a rock song', '--lyrics', words, '--seconds', '240'], '.mp3', 'SaveAudioAdvanced', 'ACE Music V1 Flash'],
    [['sound', 'a door creaks', '--seconds', '3'], '.mp3', 'SaveAudioAdvanced', 'Stable Audio 3 Medium'],
    [['sound', 'a door creaks', '--model', 'small'], '.mp3', 'SaveAudioAdvanced', 'Stable Audio 3 Small SFX'],
  ]) {
    const r = await gen([...args, '--out', out(`${args[0]}-result`), '--seed', '7']);
    assert.equal(r.saved.length, 1);
    assert.equal(path.extname(r.saved[0]), ext);
    assert.equal(fs.readFileSync(r.saved[0], 'utf8'), `made by ${by}`);
    assert.equal(r.model, model);
    assert.equal(r.seed, 7);
  }
  assert.deepEqual(fs.readdirSync(path.join(work, 'input')), ['fade-out.wav'], 'pictures sent by the client are removed');
  assert.deepEqual(fs.readdirSync(path.join(work, 'output')).filter((f) => f !== 'calls.json'), [], 'results are removed');
});

test('a video comes with one of its frames', async () => {
  const r = await fetch(`http://127.0.0.1:${port}/generate`, { method: 'POST', body: JSON.stringify({ kind: 'video', prompt: 'a cat runs' }) });
  const last = JSON.parse((await r.text()).trim().split('\n').at(-1));
  assert.equal(Buffer.from(last.poster, 'base64').toString(), 'made by SaveImage');
  assert.match(last.files[0].name, /\.mp4$/);
});

test('music comes with its real length, and too many words are refused', async () => {
  const ask = async (body) => JSON.parse((await (await fetch(`http://127.0.0.1:${port}/generate`, { method: 'POST', body: JSON.stringify(body) })).text()).trim().split('\n').at(-1));
  assert.equal((await ask({ kind: 'music', prompt: 'a song', lyrics: 'la' })).length, 151.2);
  assert.match((await ask({ kind: 'music', prompt: 'a song', lyrics: 'ля'.repeat(2000) })).error, /4000 characters/);
  assert.match((await ask({ kind: 'sound', prompt: 'a bell', seconds: 500 })).error, /1 to 120/);
});

test('an error of the model is reported, not retried', async () => {
  await assert.rejects(gen(['image', 'boom', '--out', out('x')]), (e) => e.code === 1 && /KSampler: out of memory/.test(e.message));
});

test('a game: the job is stopped, waits and starts again', async () => {
  const running = gen(['image', 'hang', '--out', out('y')]);
  const outcome = running.then(() => 'done', (e) => e.message);
  const calls = path.join(work, 'output', 'calls.json');
  const called = async (what) => { for (let i = 0; i < 400 && !(fs.existsSync(calls) && fs.readFileSync(calls, 'utf8').includes(what)); i++) await new Promise((r) => setTimeout(r, 50)); };
  await called('hang');
  paused = true;
  await called('/interrupt');
  assert.match(fs.readFileSync(calls, 'utf8'), /interrupt/, 'ComfyUI is told to stop');
  assert.equal(await Promise.race([outcome, new Promise((r) => setTimeout(r, 300, 'waiting'))]), 'waiting');
  // it starts again after the game; the media server going away ends it with an error
  paused = false;
  await new Promise((r) => setTimeout(r, 300));
  assert.equal(await Promise.race([outcome, new Promise((r) => setTimeout(r, 100, 'waiting'))]), 'waiting');
  stopMedia();
  assert.notEqual(await outcome, 'done');
});

test('arguments', () => {
  assert.deepEqual(parse(['image', 'p', '--size', '1280x720']).req, { kind: 'image', prompt: 'p', width: 1280, height: 720 });
  assert.deepEqual(parse(['music', 'p', '--lyrics', words]).req, { kind: 'music', prompt: 'p', lyrics: '[Verse]\nСнег идёт' });
  for (const bad of [['music', 'p', '--lyrics', 'nowhere.txt'], ['sound'], [], ['image'], ['3d'], ['edit', 'p'], ['image', 'p', 'extra.png'], ['other', 'x'], ['image', 'p', '--size', 'big'], ['image', 'p', '--nope', '1'], ['3d', 'a', 'b']]) assert.throws(() => parse(bad), { code: 2 });
  assert.deepEqual(fitSize(1920, 1080, 1280 * 720), [1280, 720]);
  assert.deepEqual(fitSize(1000, 1000, 2048 * 2048), [992, 992]);
  assert.throws(() => fitSize(10, 5000, 1e6));
});
