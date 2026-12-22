// Waiting for the desktop: shared by qexec and gen. While LLM Manager pauses the models for a game, a task waits, and one
// that a game interrupts starts again. Tasks of one machine go one at a time and are listed in LLM Manager's window.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { harnessHome, readKey, resolveBackend } from './backend.mjs';

export const QUEUED = 'queued, the models are paused on the desktop (a game, or the button in LLM Manager)';
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export const isPaused = (b) => !b.ok && (b.tried ?? []).some((t) => t.reason === 'paused');
// Is the process that wrote this file still running? After a reboot its pid may belong to another program.
export function writerAlive(file, pid) {
  if (fs.statSync(file).mtimeMs < Date.now() - os.uptime() * 1000) return false;
  try { process.kill(pid, 0); return true; } catch (e) { return e.code === 'EPERM'; }
}

// Tells LLM Manager on the desktop about a task, for the list in its window: on every change and every 20 s, because the
// manager forgets a task it has not heard of for a minute. Best effort: without the manager nothing changes.
export function taskReporter(id, title, endpoint) {
  let state = '', last = Promise.resolve(), timer = null, url, headers;
  try {
    const u = new URL(endpoint.url);
    url = endpoint.tasksUrl ?? `http://${u.hostname}:${Number(u.port || 80) + 1}/tasks`;
    headers = { 'content-type': 'application/json', authorization: `Bearer ${readKey(endpoint)}` };
  } catch { return async () => {}; }
  const post = () => {
    const body = JSON.stringify({ id, title: title.slice(0, 120), state });
    last = last.then(() => fetch(url, { method: 'POST', headers, body, signal: AbortSignal.timeout(2000) })).then((r) => r.body?.cancel()).catch(() => {});
    return last;
  };
  return (next) => {
    state = next;
    clearInterval(timer);
    if (state !== 'done') timer = setInterval(post, 20000).unref();
    return post();
  };
}

// The server has one slot, so local runs take turns. A lock left by a dead process is ignored.
export async function takeTurn(pollMs) {
  const file = path.join(harnessHome(), 'qexec.lock');
  for (;;) {
    try {
      fs.writeFileSync(file, String(process.pid), { flag: 'wx' });
      return () => fs.rmSync(file, { force: true });
    } catch (e) { if (e.code !== 'EEXIST') throw e; }
    let stale;
    try { const pid = Number(fs.readFileSync(file, 'utf8')); stale = pid && !writerAlive(file, pid); } catch { continue; /* just released */ }
    if (stale) fs.rmSync(file, { force: true }); else await sleep(pollMs);
  }
}

// Runs task(signal) and aborts it as soon as the model is paused. Resolves to { result, paused }.
export async function whileNotPaused(pollMs, task) {
  const ac = new AbortController();
  let done = false, paused = false;
  const watch = (async () => {
    while (!done) {
      await sleep(pollMs);
      if (!done && isPaused(await resolveBackend({ useCache: false }))) { paused = !done; ac.abort(); return; }
    }
  })();
  const result = await task(ac.signal);
  done = true;
  await watch;
  return { result, paused };
}

// Returns once the models are not paused; backend says whether they are up. After a pause the desktop must stay
// unreachable for several polls to count as down: a laptop that wakes from sleep needs a moment to get its network back.
export async function waitWhilePaused(pollMs, onQueued) {
  const started = Date.now();
  let waiting = false, failures = 0;
  for (;;) {
    const backend = await resolveBackend({ useCache: false });
    if (isPaused(backend)) {
      failures = 0;
      if (!waiting) { waiting = true; onQueued(); }
    } else if (backend.ok || !waiting || ++failures >= 8) {
      return { backend, waited: waiting ? Date.now() - started : 0 };
    }
    await sleep(pollMs);
  }
}
