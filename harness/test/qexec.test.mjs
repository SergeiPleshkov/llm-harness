import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'qexec-test-'));
process.env.LLM_HARNESS_HOME = path.join(tmp, 'home');
process.env.QEXEC_FAKE_EXECUTOR = path.join(path.dirname(fileURLToPath(import.meta.url)), 'fixtures', 'fake-executor.mjs');
const { parsePlan, slugify } = await import('../qexec/plan.mjs');
const { run, discard, resume, list } = await import('../qexec/qexec.mjs');

const servers = [];
after(() => { for (const s of servers) { s.closeAllConnections(); s.close(); } fs.rmSync(tmp, { recursive: true, force: true }); });

const git = (cwd, ...args) => execFileSync('git', args, { cwd, encoding: 'utf8' }).trim();

function makeRepo(name) {
  const dir = path.join(tmp, name);
  fs.mkdirSync(dir, { recursive: true });
  git(dir, 'init', '-q', '-b', 'main');
  git(dir, 'config', 'user.name', 'test');
  git(dir, 'config', 'user.email', 'test@example.com');
  fs.writeFileSync(path.join(dir, 'README.md'), 'toy\n');
  git(dir, 'add', '-A');
  git(dir, 'commit', '-q', '-m', 'init');
  return dir;
}

const PLAN = `# Write the answer file

Create answer.txt in the repository root.

## Verify
\`\`\`bash
node -e "process.exit(require('fs').existsSync('answer.txt') ? 0 : 1)"
\`\`\`
`;
const planFile = path.join(tmp, 'plan.md');
fs.writeFileSync(planFile, PLAN);

// backend config: a fake llama-server (up) or a closed port (down)
let offline = false; // the fake server drops connections, like a laptop without network
let paused = false; // what the fake server reports, like llama-swap during a game
async function setBackend(up) {
  let url;
  if (up) {
    const s = http.createServer((req, res) => {
      if (offline) return req.socket.destroy();
      if (req.url === '/health') { res.writeHead(200); return res.end('{}'); }
      if (req.url === '/api/events') {
        res.writeHead(200, { 'content-type': 'text/event-stream' });
        return res.write(`data:${JSON.stringify({ type: 'pauseChanged', data: JSON.stringify({ paused, models: {} }) })}\n\n`);
      }
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(JSON.stringify({ data: [{ id: 'qwen4-35b-a3b' }] }));
    });
    servers.push(s);
    await new Promise((r) => s.listen(0, '127.0.0.1', r));
    url = `http://127.0.0.1:${s.address().port}`;
  } else {
    const s = http.createServer();
    await new Promise((r) => s.listen(0, '127.0.0.1', r));
    url = `http://127.0.0.1:${s.address().port}`;
    await new Promise((r) => s.close(r));
  }
  const home = process.env.LLM_HARNESS_HOME;
  fs.mkdirSync(home, { recursive: true });
  fs.writeFileSync(path.join(home, 'config.json'), JSON.stringify({ endpoints: [{ name: 't', url, model: 'qwen4-35b-a3b' }], probeTimeoutMs: 20000, cacheTtlMs: 0, qexec: { pausePollMs: 50, watchMs: 50 } }));
}

test('parsePlan extracts title and verify command', () => {
  const p = parsePlan(PLAN);
  assert.equal(p.title, 'Write the answer file');
  assert.match(p.verify, /existsSync\('answer.txt'\)/);
});

test('parsePlan stops at the next heading and accepts "Проверка"', () => {
  assert.throws(() => parsePlan('# T\n## Verify\nrun tests\n## Notes\n```\nnot this\n```\n'), /no fenced command/);
  assert.equal(parsePlan('# T\n### Проверка\n~~~\nnpm test\n~~~\n').verify, 'npm test');
  assert.throws(() => parsePlan('# T\nno verify here\n'), /no "## Verify"/);
});

test('slugify', () => {
  assert.equal(slugify('Add slugify() to utils!'), 'add-slugify-to-utils');
  assert.equal(slugify('Тест'), 'task');
});

test('healthy local model: qwen executes, verify passes, result committed on the branch', async () => {
  await setBackend(true);
  process.env.QEXEC_FAKE_MODE = 'ok';
  const repo = makeRepo('repo-ok');
  const { report, md } = await run(planFile, { repo });
  assert.equal(report.executor.name, 'qwen');
  assert.equal(report.fallbackReason, null);
  assert.equal(report.verify.passed, true);
  assert.equal(report.committed, true);
  assert.equal(report.changes.files, 1);
  assert.match(report.executor.summary, /plan received: true/);
  assert.equal(report.executor.inTokens, 1110, 'cached prompt tokens are counted as input');
  assert.equal(git(repo, 'show', `${report.branch}:answer.txt`), 'done by qwen');
  assert.equal(fs.existsSync(path.join(repo, 'answer.txt')), false, 'main working tree must stay untouched');
  assert.match(md, /: PASS/);
  const log = fs.readFileSync(path.join(process.env.LLM_HARNESS_HOME, 'logs', 'delegations.jsonl'), 'utf8').trim().split('\n');
  assert.equal(JSON.parse(log.at(-1)).id, report.id);
});

test('local model down: falls back to claude and says why', async () => {
  await setBackend(false);
  process.env.QEXEC_FAKE_MODE = 'ok';
  const { report } = await run(planFile, { repo: makeRepo('repo-down') });
  assert.equal(report.executor.name, 'claude');
  assert.match(report.fallbackReason, /unavailable: down/);
  assert.equal(report.verify.passed, true);
});

test('qwen crashes without changes: falls back to claude', async () => {
  await setBackend(true);
  process.env.QEXEC_FAKE_MODE = 'qwen-crash';
  const { report } = await run(planFile, { repo: makeRepo('repo-crash') });
  assert.equal(report.executor.name, 'claude');
  assert.match(report.fallbackReason, /exited with 3/);
  assert.equal(report.verify.passed, true);
});

test('--executor qwen never uses claude: refuses when the model is down, keeps a failed qwen run', async () => {
  await setBackend(false);
  process.env.QEXEC_FAKE_MODE = 'ok';
  const repo = makeRepo('repo-strict-down');
  await assert.rejects(run(planFile, { repo, executor: 'qwen' }), /local model unavailable: down \(--executor qwen does not fall back/);
  assert.equal(git(repo, 'branch', '--list', 'qexec/*'), '', 'no branch or worktree is created');
  await setBackend(true);
  process.env.QEXEC_FAKE_MODE = 'qwen-crash';
  const { report } = await run(planFile, { repo: makeRepo('repo-strict-crash'), executor: 'qwen' });
  assert.equal(report.executor.name, 'qwen');
  assert.equal(report.fallbackReason, null);
  assert.equal(report.verify.passed, false);
});

test('executor changes nothing: verify fails, nothing committed', async () => {
  await setBackend(true);
  process.env.QEXEC_FAKE_MODE = 'fail';
  const { report, md } = await run(planFile, { repo: makeRepo('repo-fail') });
  assert.equal(report.verify.passed, false);
  assert.equal(report.committed, false);
  assert.equal(report.changes.files, 0);
  assert.match(md, /: FAIL/);
});

test('dirty main tree is reported; discard removes worktree and branch', async () => {
  await setBackend(true);
  process.env.QEXEC_FAKE_MODE = 'ok';
  const repo = makeRepo('repo-dirty');
  fs.writeFileSync(path.join(repo, 'scratch.txt'), 'local edit\n');
  const { report } = await run(planFile, { repo });
  assert.match(report.warnings.join('\n'), /uncommitted changes/);
  assert.ok(fs.existsSync(report.worktree));
  discard(report.id);
  assert.equal(fs.existsSync(report.worktree), false);
  assert.equal(git(repo, 'branch', '--list', report.branch), '');
});

const until = async (test) => { for (let i = 0; i < 600; i++) { if (test()) return; await new Promise((r) => setTimeout(r, 50)); } throw new Error('timed out'); };

test('a game is running: the run waits in the queue and starts by itself, without claude', async () => {
  await setBackend(true);
  process.env.QEXEC_FAKE_MODE = 'ok';
  paused = true;
  const running = run(planFile, { repo: makeRepo('repo-wait') });
  await until(() => /queued/.test(list()));
  await new Promise((r) => setTimeout(r, 200));
  offline = true; // a short network loss in the queue is not a reason to go to claude
  await new Promise((r) => setTimeout(r, 120));
  offline = false;
  paused = false;
  const { report, md } = await running;
  assert.equal(report.executor.name, 'qwen');
  assert.equal(report.fallbackReason, null);
  assert.equal(report.verify.passed, true);
  assert.ok(report.waitedMs >= 200);
  assert.match(md, /waited .* while the model was paused/);
});

test('a game interrupts a run: it starts over from a clean worktree', async () => {
  await setBackend(true);
  process.env.QEXEC_FAKE_MODE = 'slow-once';
  process.env.QEXEC_FAKE_MARK = path.join(tmp, 'mark');
  const running = run(planFile, { repo: makeRepo('repo-interrupted') });
  await until(() => fs.existsSync(process.env.QEXEC_FAKE_MARK));
  paused = true;
  await until(() => /queued/.test(list()));
  paused = false;
  const { report } = await running;
  assert.equal(report.executor.name, 'qwen');
  assert.equal(report.restarts, 1);
  assert.equal(report.verify.passed, true);
  assert.equal(report.changes.files, 1, 'partial.txt of the first attempt is gone');
});

test('local runs go one at a time; a lock of a dead process is ignored', async () => {
  await setBackend(true);
  process.env.QEXEC_FAKE_MODE = 'ok';
  const lock = path.join(process.env.LLM_HARNESS_HOME, 'qexec.lock');
  fs.writeFileSync(lock, String(process.pid));
  let finished = false;
  const running = run(planFile, { repo: makeRepo('repo-turn') }).then((r) => { finished = true; return r; });
  await new Promise((r) => setTimeout(r, 500));
  assert.equal(finished, false);
  fs.writeFileSync(lock, '999999999');
  assert.equal((await running).report.verify.passed, true);
  assert.equal(fs.existsSync(lock), false);
});

test('resume starts an interrupted run again and refuses a finished one', async () => {
  await setBackend(true);
  process.env.QEXEC_FAKE_MODE = 'ok';
  const repo = makeRepo('repo-resume');
  const { report } = await run(planFile, { repo });
  await assert.rejects(resume(report.id), /has finished/);
  const dir = path.join(process.env.LLM_HARNESS_HOME, 'runs', report.id);
  fs.rmSync(path.join(dir, 'report.json'));
  fs.writeFileSync(path.join(dir, 'state.json'), JSON.stringify({ state: 'running', pid: 999999999 }));
  assert.match(list(), new RegExp(`${report.id}  interrupted`));
  const again = await resume(report.id);
  assert.notEqual(again.report.id, report.id);
  assert.equal(again.report.verify.passed, true);
  assert.equal(git(repo, 'branch', '--list', report.branch), '');
});

test('discard drops an interrupted run', async () => {
  await setBackend(true);
  process.env.QEXEC_FAKE_MODE = 'ok';
  const repo = makeRepo('repo-drop');
  const { report } = await run(planFile, { repo });
  const dir = path.join(process.env.LLM_HARNESS_HOME, 'runs', report.id);
  fs.rmSync(path.join(dir, 'report.json'));
  assert.throws(() => discard(report.id), /still active/);
  fs.writeFileSync(path.join(dir, 'state.json'), JSON.stringify({ state: 'queued', pid: 999999999 }));
  discard(report.id);
  assert.equal(fs.existsSync(report.worktree), false);
  assert.equal(git(repo, 'branch', '--list', 'qexec/*'), '');
});

test('LLM Manager hears about the task: queued, interrupted, running, done', async () => {
  await setBackend(true);
  const posts = [];
  const manager = http.createServer((req, res) => {
    let body = '';
    req.on('data', (d) => { body += d; });
    req.on('end', () => { posts.push({ auth: req.headers.authorization, ...JSON.parse(body) }); res.writeHead(204); res.end(); });
  });
  servers.push(manager);
  await new Promise((r) => manager.listen(0, '127.0.0.1', r));
  const file = path.join(process.env.LLM_HARNESS_HOME, 'config.json');
  const cfg = JSON.parse(fs.readFileSync(file, 'utf8'));
  process.env.QEXEC_TEST_KEY = 'k-test';
  Object.assign(cfg.endpoints[0], { keyEnv: 'QEXEC_TEST_KEY', tasksUrl: `http://127.0.0.1:${manager.address().port}/tasks` });
  fs.writeFileSync(file, JSON.stringify(cfg));
  process.env.QEXEC_FAKE_MODE = 'slow-once';
  process.env.QEXEC_FAKE_MARK = path.join(tmp, 'mark-manager');
  const running = run(planFile, { repo: makeRepo('repo-manager') });
  await until(() => fs.existsSync(process.env.QEXEC_FAKE_MARK));
  paused = true;
  await until(() => posts.some((p) => p.state === 'restart'));
  paused = false;
  await running;
  const states = posts.map((p) => p.state).filter((s, i, all) => s !== all[i - 1]);
  assert.deepEqual(states, ['queued', 'running', 'restart', 'running', 'done']);
  assert.ok(posts.every((p) => p.title === 'Write the answer file' && p.auth === 'Bearer k-test'));
});
