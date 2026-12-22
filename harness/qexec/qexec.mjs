// qexec: delegate a written plan to a headless executor in an isolated git worktree, run the plan's verify
// command, commit the result on a qexec/<id> branch and print a compact report for the reviewing model.
// Executor: Qwen Code on the local llama-server; falls back to `claude -p --model sonnet` when it is unavailable
// (--executor auto, the default). --executor qwen uses only the local model, --executor claude only Sonnet.
// While the desktop pauses the model for a game, a run waits and starts by itself afterwards; a run interrupted by a
// game starts over from a clean worktree. Local runs go one at a time.
//   node qexec.mjs run <plan.md> [--repo DIR] [--base REF] [--executor auto|qwen|claude] [--timeout-min N] [--max-turns N]
//   node qexec.mjs list | report <id> | discard <id> | resume <id> (a run whose process ended before its report)
// Exit code of `run`: 0 verify passed, 1 verify failed, 2 harness error.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn, execFileSync, execSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { harnessHome, loadConfig, resolveBackend, readKey, appendLog } from '../lib/backend.mjs';
import { isMain } from '../lib/io.mjs';
import { parsePlan, slugify } from './plan.mjs';

const isWin = process.platform === 'win32';
const SELF = fileURLToPath(import.meta.url);

function git(cwd, args) {
  return execFileSync('git', args, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim();
}
function tryGit(cwd, args) {
  try { return { ok: true, out: git(cwd, args) }; } catch (e) { return { ok: false, out: String(e.stderr || e.message).trim() }; }
}

function stamp() {
  const d = new Date(), p = (n) => String(n).padStart(2, '0');
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
}
const tail = (text, n) => text.replace(/\r\n/g, '\n').trimEnd().split('\n').slice(-n).join('\n');
const fmtDur = (ms) => { const s = Math.round(ms / 1000); return s >= 60 ? `${Math.floor(s / 60)}m${String(s % 60).padStart(2, '0')}s` : `${s}s`; };
const runsDir = () => path.join(harnessHome(), 'runs');

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const isPaused = (b) => !b.ok && (b.tried ?? []).some((t) => t.reason === 'paused');
const onThisMachine = (url) => ['127.0.0.1', 'localhost', '[::1]'].includes(new URL(url).hostname);
// Is the process that wrote this file still running? After a reboot its pid may belong to another program.
function writerAlive(file, pid) {
  if (fs.statSync(file).mtimeMs < Date.now() - os.uptime() * 1000) return false;
  try { process.kill(pid, 0); return true; } catch (e) { return e.code === 'EPERM'; }
}

// Tells LLM Manager on the desktop about a task, for the list in its window: on every change and every 20 s, because the
// manager forgets a task it has not heard of for a minute. Best effort: without the manager nothing changes.
function taskReporter(id, title, endpoint) {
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

function setState(runDir, state) {
  fs.writeFileSync(path.join(runDir, 'state.json'), JSON.stringify({ state, pid: process.pid, since: new Date().toISOString() }));
}
function readState(id) {
  try {
    const file = path.join(runsDir(), id, 'state.json');
    const s = JSON.parse(fs.readFileSync(file, 'utf8'));
    return writerAlive(file, s.pid) ? s.state : 'interrupted';
  } catch { return null; }
}

// The server has one slot, so local runs take turns. A lock left by a dead process is ignored.
async function takeTurn(pollMs) {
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
async function whileNotPaused(pollMs, task) {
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

// Spawn with optional stdin text, tee output to files, kill the whole process tree on timeout or abort.
function runProcess({ cmd, args, cwd, env, input, timeoutMs, outFile, errFile, signal }) {
  return new Promise((resolve) => {
    const started = Date.now();
    const out = fs.createWriteStream(outFile), err = fs.createWriteStream(errFile);
    let stdout = '', stderr = '', timedOut = false;
    // its own process group, so that the tests or servers it started can be killed with it
    const child = spawn(cmd, args, { cwd, env, windowsHide: true, detached: !isWin });
    const kill = () => {
      try { if (isWin) execFileSync('taskkill', ['/pid', String(child.pid), '/T', '/F'], { stdio: 'ignore' }); else process.kill(-child.pid, 'SIGKILL'); } catch { /* already gone */ }
    };
    const quit = () => { kill(); process.exit(2); };
    const signals = ['SIGINT', 'SIGTERM', 'SIGHUP'];
    for (const s of signals) process.once(s, quit);
    const timer = setTimeout(() => { timedOut = true; kill(); }, timeoutMs);
    signal?.addEventListener('abort', kill, { once: true });
    child.stdout.on('data', (d) => { out.write(d); stdout += d; });
    child.stderr.on('data', (d) => { err.write(d); stderr += d; });
    child.on('error', (e) => { stderr += `\n[spawn error] ${e.message}`; });
    child.on('close', (code) => {
      clearTimeout(timer); out.end(); err.end();
      for (const s of signals) process.off(s, quit);
      resolve({ code: timedOut ? 124 : (code ?? 1), timedOut, stdout, stderr, ms: Date.now() - started });
    });
    child.stdin.on('error', () => { /* child exited before reading stdin */ });
    child.stdin.end(input ?? '');
  });
}

function qwenEntry() {
  if (process.env.QEXEC_QWEN_ENTRY) return process.env.QEXEC_QWEN_ENTRY;
  return path.join(execSync('npm root -g', { encoding: 'utf8' }).trim(), '@qwen-code', 'qwen-code', 'cli-entry.js');
}
// Known install locations first (hooks and GUI apps may run with a short PATH), then PATH.
function claudeExe() {
  if (process.env.QEXEC_CLAUDE) return process.env.QEXEC_CLAUDE;
  const home = os.homedir();
  const candidates = isWin
    ? [path.join(process.env.LOCALAPPDATA || '', 'Microsoft', 'WinGet', 'Links', 'claude.exe'), path.join(home, '.local', 'bin', 'claude.exe')]
    : [path.join(home, '.local', 'bin', 'claude'), path.join(home, '.claude', 'local', 'claude'), '/opt/homebrew/bin/claude', '/usr/local/bin/claude'];
  return candidates.find((c) => fs.existsSync(c)) || 'claude';
}

const EXECUTORS = {
  qwen: (ctx) => ({
    label: `${ctx.endpoint.model} via qwen-code (local)`,
    cmd: process.execPath,
    args: [qwenEntry(), '--auth-type', 'openai', '-m', ctx.endpoint.model, '-o', 'json', '--approval-mode', 'yolo',
      '--max-wall-time', `${ctx.timeoutMin}m`, '--max-session-turns', String(ctx.maxTurns), 'Execute the task described in the input above.'],
    // the key goes through the environment, never the command line
    env: { ...process.env, OPENAI_API_KEY: readKey(ctx.endpoint), OPENAI_BASE_URL: `${ctx.endpoint.url}/v1`, OPENAI_MODEL: ctx.endpoint.model },
  }),
  claude: (ctx) => ({
    label: 'claude sonnet via claude -p (subscription)',
    cmd: claudeExe(),
    args: ['-p', '--model', 'sonnet', '--output-format', 'json', '--permission-mode', 'acceptEdits',
      '--allowedTools', 'Bash,Edit,Write,Read,Glob,Grep', '--max-turns', String(ctx.maxTurns)],
    env: process.env,
  }),
};

function buildExecutor(name, ctx) {
  // tests replace the real CLIs with a script: node <fake> <executor name>
  if (process.env.QEXEC_FAKE_EXECUTOR) return { label: `fake ${name}`, cmd: process.execPath, args: [process.env.QEXEC_FAKE_EXECUTOR, name], env: process.env };
  return EXECUTORS[name](ctx);
}

// Both CLIs print a final {type: "result", result, num_turns, usage, ...} object (Qwen Code inside an event array).
function parseExecutorOutput(stdout) {
  try {
    const j = JSON.parse(stdout);
    const r = Array.isArray(j) ? j.findLast((e) => e.type === 'result') : j;
    if (!r) return {};
    // claude -p counts cached prompt tokens separately from input_tokens
    const u = r.usage ?? {};
    const inTokens = u.input_tokens == null ? undefined : u.input_tokens + (u.cache_read_input_tokens ?? 0) + (u.cache_creation_input_tokens ?? 0);
    return { summary: r.result ?? '', isError: !!r.is_error, turns: r.num_turns, inTokens, outTokens: u.output_tokens, costUsd: r.total_cost_usd };
  } catch { return { summary: tail(stdout, 20) }; }
}

function verifyShell(command) {
  if (process.env.QEXEC_SHELL) return { cmd: process.env.QEXEC_SHELL, args: ['-c', command] };
  const gitBash = 'C:\\Program Files\\Git\\bin\\bash.exe';
  if (isWin && fs.existsSync(gitBash)) return { cmd: gitBash, args: ['-c', command] };
  if (isWin) return { cmd: 'cmd.exe', args: ['/d', '/s', '/c', command] };
  return { cmd: '/bin/sh', args: ['-c', command] };
}

function buildPrompt(plan) {
  return [
    'You are the executor in a plan -> execute -> review workflow. Another model wrote the plan below and will review your diff.',
    '',
    'Rules:',
    '- Work only inside the current directory: a fresh git worktree made for this task. Dependencies (node_modules, venv) may need installing.',
    '- Implement what the plan asks and nothing more. Do not refactor unrelated code.',
    '- Run the command from the "Verify" section and iterate until it passes or you are sure it cannot pass.',
    '- Do not commit, push or change git config: the harness commits your changes itself.',
    '- Do not touch files outside this directory and do not install global tools.',
    '- Finish with a short summary: what you changed, the verify result, anything unfinished or uncertain.',
    '',
    '=== PLAN ===',
    plan.text,
  ].join('\n');
}

function diffInfo(wt, base, committed) {
  const range = committed ? [base, 'HEAD'] : ['--cached', base];
  const numstat = git(wt, ['diff', '--numstat', ...range]);
  let added = 0, deleted = 0, files = 0;
  for (const line of numstat.split('\n').filter(Boolean)) {
    const [a, d] = line.split('\t');
    files++; added += Number(a) || 0; deleted += Number(d) || 0;
  }
  return { files, added, deleted, stat: git(wt, ['diff', '--stat=100', ...range]) };
}

export async function run(planPath, opts = {}) {
  const repo = git(opts.repo || process.cwd(), ['rev-parse', '--show-toplevel']);
  const plan = parsePlan(fs.readFileSync(planPath, 'utf8'));
  const name0 = `${stamp()}-${slugify(plan.title, 24)}`;
  let id = name0;
  fs.mkdirSync(runsDir(), { recursive: true });
  for (let n = 2; fs.existsSync(path.join(runsDir(), id)); n++) id = `${name0}-${n}`;
  const branch = `qexec/${id}`;
  const wt = path.join(harnessHome(), 'worktrees', path.basename(repo), id);
  const runDir = path.join(runsDir(), id);
  const timeoutMin = opts.timeoutMin ?? 20, maxTurns = opts.maxTurns ?? 80;
  const warnings = [];
  const cfg = loadConfig();
  const pausePollMs = cfg.qexec?.pausePollMs ?? 15000, watchMs = cfg.qexec?.watchMs ?? 3000;
  let waitedMs = 0, restarts = 0, report = async () => {};

  // pick the executor: local Qwen when it is healthy, otherwise Claude. --executor qwen never uses Claude:
  // it stops here when the model is down (before any worktree exists) and keeps a failed Qwen run as is.
  const strict = opts.executor === 'qwen';
  const withKey = (b) => ({ ...cfg.endpoints.find((e) => e.url === b.url), ...b });
  let name = opts.executor === 'claude' ? 'claude' : 'qwen', fallbackReason = null, endpoint = null;
  if (name === 'qwen') {
    const b = await resolveBackend({ useCache: false });
    if (b.ok) endpoint = withKey(b);
    else if (isPaused(b)) endpoint = withKey(b.tried.find((t) => t.reason === 'paused')); // wait for the game to end, below
    else if (strict) throw new Error(`local model unavailable: ${b.reason} (--executor qwen does not fall back to Claude)`);
    else { name = 'claude'; fallbackReason = `local model unavailable: ${b.reason}`; }
  }

  fs.mkdirSync(runDir, { recursive: true });
  fs.copyFileSync(planPath, path.join(runDir, 'plan.md'));
  const base = git(repo, ['rev-parse', opts.base || 'HEAD']);
  fs.writeFileSync(path.join(runDir, 'job.json'), JSON.stringify({ repo, branch, worktree: wt, title: plan.title, opts: { ...opts, repo, base } }, null, 2));
  if (name === 'qwen') report = taskReporter(id, plan.title, endpoint);
  const enter = (state, shown = state) => { setState(runDir, state); report(shown); };
  enter(name === 'qwen' ? 'queued' : 'running');
  if (git(repo, ['status', '--porcelain'])) warnings.push(`uncommitted changes in ${repo} are not in the worktree (it starts from ${base.slice(0, 7)})`);
  fs.mkdirSync(path.dirname(wt), { recursive: true });
  git(repo, ['worktree', 'add', '-q', '-b', branch, wt, base]);

  const prompt = buildPrompt(plan);
  fs.writeFileSync(path.join(runDir, 'prompt.md'), prompt);

  // Returns once the model is not paused; the result says whether it is up. After a pause it must stay unreachable for
  // several polls to count as down: a laptop that wakes from sleep needs a moment to get its network back.
  const waitForModel = async () => {
    const started = Date.now();
    let waiting = false, failures = 0;
    for (;;) {
      const b = await resolveBackend({ useCache: false });
      if (isPaused(b)) {
        failures = 0;
        if (!waiting) {
          waiting = true;
          enter('queued', restarts ? 'restart' : 'queued');
          console.error(`qexec ${id}: queued, the model is paused on the desktop (a game, or the button in LLM Manager)`);
        }
      } else if (b.ok || !waiting || ++failures >= 8) {
        if (waiting) waitedMs += Date.now() - started;
        return b;
      }
      await sleep(pausePollMs);
    }
  };

  const attempt = async (n, signal) => {
    const ex = buildExecutor(n, { endpoint, timeoutMin, maxTurns });
    const res = await runProcess({ cmd: ex.cmd, args: ex.args, cwd: wt, env: ex.env, input: prompt,
      timeoutMs: (timeoutMin + 1) * 60000, signal, outFile: path.join(runDir, `${n}.out`), errFile: path.join(runDir, `${n}.err`) });
    return { name: n, label: ex.label, res, parsed: parseExecutorOutput(res.stdout) };
  };
  // One local run, started over for as long as games interrupt it.
  const runLocal = async () => {
    const release = await takeTurn(watchMs);
    try {
      for (;;) {
        const b = await waitForModel();
        if (!b.ok) return { unavailable: b.reason };
        endpoint = withKey(b);
        enter('running');
        const { result, paused } = await whileNotPaused(watchMs, (signal) => attempt('qwen', signal));
        const interrupted = paused || (result.res.code !== 0 && isPaused(await resolveBackend({ useCache: false })));
        if (!interrupted) return result;
        restarts++;
        git(wt, ['reset', '-q', '--hard', base]);
        git(wt, ['clean', '-ffdxq']);
      }
    } finally { release(); }
  };

  let exec;
  if (name === 'qwen') {
    exec = await runLocal();
    if (exec.unavailable) {
      if (strict) throw new Error(`local model unavailable: ${exec.unavailable} (--executor qwen does not fall back to Claude)`);
      fallbackReason = `local model unavailable: ${exec.unavailable}`;
      name = 'claude';
    }
  }
  if (name === 'claude') { report('done'); report = async () => {}; setState(runDir, 'running'); exec = await attempt('claude'); }
  if (exec.name === 'qwen' && !strict && exec.res.code !== 0 && !git(wt, ['status', '--porcelain'])) {
    // Qwen failed before changing anything (server died, API error, timeout): hand the task to Claude
    fallbackReason = `qwen-code exited with ${exec.res.code}${exec.res.timedOut ? ' (timeout)' : ''} without changes: ${tail(exec.res.stderr || exec.parsed.summary || '', 1).slice(0, 200)}`;
    exec = await attempt('claude');
  }

  const sh = verifyShell(plan.verify);
  const verify = (signal) => runProcess({ cmd: sh.cmd, args: sh.args, cwd: wt, env: process.env, input: null, signal,
    timeoutMs: (opts.verifyTimeoutMin ?? 10) * 60000, outFile: path.join(runDir, 'verify.out'), errFile: path.join(runDir, 'verify.err') });
  let v;
  if (exec.name === 'qwen' && onThisMachine(endpoint.url)) {
    // On the gaming PC itself tests must not load the CPU during a game either.
    for (let paused = true; paused;) {
      await waitForModel();
      enter('running');
      ({ result: v, paused } = await whileNotPaused(watchMs, verify));
    }
  } else v = await verify();

  git(wt, ['add', '-A']);
  let head = base, committed = false;
  if (git(wt, ['diff', '--cached', '--name-only'])) {
    const c = tryGit(wt, ['commit', '-q', '-m', `qexec: ${plan.title}`, '-m', `Executor: ${exec.label}\nVerify: ${plan.verify.split('\n')[0]} -> exit ${v.code}\nRun: ${id}`]);
    if (c.ok) { committed = true; head = git(wt, ['rev-parse', 'HEAD']); }
    else warnings.push(`commit in the worktree failed, changes are only staged: ${c.out.split('\n')[0]}`);
  }

  await report('done');
  const result = {
    id, repo, branch, worktree: wt, base, head, committed,
    plan: { title: plan.title, verify: plan.verify, path: path.resolve(planPath) },
    executor: { name: exec.name, label: exec.label, exitCode: exec.res.code, timedOut: exec.res.timedOut, ms: exec.res.ms, ...exec.parsed },
    fallbackReason, waitedMs, restarts,
    verify: { passed: v.code === 0, exitCode: v.code, timedOut: v.timedOut, ms: v.ms, tail: tail(`${v.stdout}\n${v.stderr}`, 25) },
    changes: diffInfo(wt, base, committed),
    warnings,
  };
  fs.writeFileSync(path.join(runDir, 'report.json'), JSON.stringify(result, null, 2));
  const md = renderReport(result);
  fs.writeFileSync(path.join(runDir, 'report.md'), md);
  appendLog('delegations.jsonl', {
    id, repo, title: plan.title, executor: exec.name, label: exec.label, fallbackReason, waitedMs, restarts,
    executorMs: exec.res.ms, verifyPassed: result.verify.passed, files: result.changes.files,
    added: result.changes.added, deleted: result.changes.deleted, turns: exec.parsed.turns,
    inTokens: exec.parsed.inTokens, outTokens: exec.parsed.outTokens, costUsd: exec.parsed.costUsd,
  });
  return { report: result, md };
}

export function renderReport(r) {
  const e = r.executor, b7 = r.base.slice(0, 7);
  const tokens = e.inTokens != null ? `, tokens ${e.inTokens}/${e.outTokens}` : '';
  const summary = (e.summary || '(no summary)').trim();
  const lines = [
    `## qexec ${r.id}: ${r.verify.passed ? 'PASS' : 'FAIL'}`,
    `- plan: ${r.plan.title}`,
    `- executor: ${e.label}, exit ${e.exitCode}${e.timedOut ? ' (timeout)' : ''}, ${fmtDur(e.ms)}${e.turns != null ? `, ${e.turns} turns` : ''}${tokens}`,
    ...(r.fallbackReason ? [`- fallback: ${r.fallbackReason}`] : []),
    ...(r.waitedMs ? [`- waited ${fmtDur(r.waitedMs)} while the model was paused${r.restarts ? `, started over ${r.restarts} time(s)` : ''}`] : []),
    `- verify: \`${r.plan.verify.split('\n')[0]}\` -> exit ${r.verify.exitCode}${r.verify.timedOut ? ' (timeout)' : ''} in ${fmtDur(r.verify.ms)}`,
    `- changes: ${r.changes.files} files, +${r.changes.added} -${r.changes.deleted} on \`${r.branch}\` (${r.head.slice(0, 7)}, base ${b7})${r.committed ? '' : ', not committed'}`,
    `- worktree: ${r.worktree}`,
    '', '### diff stat', '```', r.changes.stat || '(no changes)', '```',
    '', '### verify output (tail)', '```', r.verify.tail || '(empty)', '```',
    '', '### executor summary', summary.length > 1500 ? `${summary.slice(0, 1500)}…` : summary,
    ...(r.warnings.length ? ['', '### warnings', ...r.warnings.map((w) => `- ${w}`)] : []),
    '', '### next',
    `- review: \`git -C "${r.worktree}" diff ${b7} ${r.committed ? 'HEAD' : '--cached'}\``,
    `- merge: \`git -C "${r.repo}" merge --squash ${r.branch}\`, then commit`,
    `- discard: \`node "${SELF}" discard ${r.id}\``,
  ];
  return lines.join('\n') + '\n';
}

function readReport(id) {
  const f = path.join(runsDir(), id, 'report.json');
  if (!fs.existsSync(f)) throw new Error(`no qexec run ${id}`);
  return { f, r: JSON.parse(fs.readFileSync(f, 'utf8')) };
}

export function discard(id) {
  const dir = path.join(runsDir(), id), job = path.join(dir, 'job.json');
  const unfinished = !fs.existsSync(path.join(dir, 'report.json')) && fs.existsSync(job);
  if (unfinished && readState(id) !== 'interrupted') throw new Error(`run ${id} is still active: stop its process first`);
  const { f, r } = unfinished ? { f: job, r: JSON.parse(fs.readFileSync(job, 'utf8')) } : readReport(id);
  if (fs.existsSync(r.worktree)) git(r.repo, ['worktree', 'remove', '--force', r.worktree]);
  tryGit(r.repo, ['worktree', 'prune']);
  const del = tryGit(r.repo, ['branch', '-D', r.branch]);
  r.discarded = new Date().toISOString();
  fs.writeFileSync(f, JSON.stringify(r, null, 2));
  return `discarded ${id}: worktree removed, branch ${del.ok ? 'deleted' : 'already gone'} (logs kept in ${path.dirname(f)})`;
}

// Starts a run again whose process ended before it wrote a report (closed terminal, reboot). Drops its partial work.
export async function resume(id) {
  const dir = path.join(runsDir(), id), f = path.join(dir, 'job.json');
  if (!fs.existsSync(f)) throw new Error(`no qexec run ${id} to resume`);
  if (fs.existsSync(path.join(dir, 'report.json'))) throw new Error(`run ${id} has finished, see: report ${id}`);
  if (readState(id) !== 'interrupted') throw new Error(`run ${id} is still active`);
  const job = JSON.parse(fs.readFileSync(f, 'utf8'));
  if (job.discarded) throw new Error(`run ${id} was discarded`);
  if (fs.existsSync(job.worktree)) git(job.repo, ['worktree', 'remove', '--force', job.worktree]);
  tryGit(job.repo, ['worktree', 'prune']);
  tryGit(job.repo, ['branch', '-D', job.branch]);
  const result = await run(path.join(dir, 'plan.md'), job.opts);
  fs.rmSync(f);
  return result;
}

export function list() {
  if (!fs.existsSync(runsDir())) return 'no qexec runs';
  return fs.readdirSync(runsDir()).sort().map((id) => {
    try {
      const { r } = readReport(id);
      const state = r.discarded ? 'discarded' : fs.existsSync(r.worktree) ? 'open' : 'worktree gone';
      return `${id}  ${r.verify.passed ? 'PASS' : 'FAIL'}  ${r.executor.name}  ${state}  ${path.basename(r.repo)}`;
    } catch { return `${id}  ${readState(id) ?? '(no report)'}`; }
  }).join('\n');
}

function parseArgs(argv) {
  const pos = [], opt = {};
  for (let i = 0; i < argv.length; i++) {
    const m = argv[i].match(/^--([\w-]+)$/);
    if (m) opt[m[1].replace(/-(\w)/g, (_, c) => c.toUpperCase())] = argv[++i]; else pos.push(argv[i]);
  }
  return { pos, opt };
}

if (isMain(import.meta.url)) {
  const { pos: [cmd, arg], opt } = parseArgs(process.argv.slice(2));
  try {
    if ((cmd === 'run' || cmd === 'resume') && arg) {
      const { report, md } = cmd === 'resume' ? await resume(arg) : await run(arg, {
        repo: opt.repo, base: opt.base, executor: opt.executor,
        timeoutMin: opt.timeoutMin ? Number(opt.timeoutMin) : undefined, maxTurns: opt.maxTurns ? Number(opt.maxTurns) : undefined,
      });
      process.stdout.write(md);
      process.exit(report.verify.passed ? 0 : 1);
    } else if (cmd === 'report' && arg) {
      process.stdout.write(fs.readFileSync(path.join(runsDir(), arg, 'report.md'), 'utf8'));
    } else if (cmd === 'discard' && arg) {
      console.log(discard(arg));
    } else if (cmd === 'list') {
      console.log(list());
    } else {
      console.log('usage: qexec.mjs run <plan.md> [--repo DIR] [--base REF] [--executor auto|qwen|claude] [--timeout-min N] [--max-turns N]\n       qexec.mjs list | report <id> | discard <id> | resume <id>');
      process.exit(2);
    }
  } catch (e) {
    console.error(`qexec error: ${e.message}`);
    process.exit(2);
  }
}
