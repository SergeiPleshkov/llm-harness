// Shared helpers: python sandbox, answer extraction, tool-use loop, seeded RNG.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';

export function tmpDir(prefix) {
  return fs.mkdtempSync(path.join(os.tmpdir(), `llmeval-${prefix}-`));
}

export function rmDir(dir) {
  try { fs.rmSync(dir, { recursive: true, force: true }); } catch { /* ignore */ }
}

// Last fenced code block (any language tag); falls back to the whole text when there is no fence.
export function extractCode(text) {
  const blocks = [...text.matchAll(/```[a-zA-Z0-9_+-]*\r?\n([\s\S]*?)```/g)].map((m) => m[1]);
  if (blocks.length) return blocks[blocks.length - 1];
  return text;
}

// Runs solution + tests in a temp dir. The test source is appended after the solution is exec'd with
// __name__ != '__main__', so a demo block in the answer does not run. Returns {passed,total,failures,error}.
export function runPythonTests(solution, testSource, timeoutMs = 30000) {
  const dir = tmpDir('py');
  try {
    fs.writeFileSync(path.join(dir, 'solution.py'), solution, 'utf8');
    const runner = `import json, sys, traceback
ns = {'__name__': 'solution'}
try:
    exec(compile(open('solution.py', encoding='utf-8').read(), 'solution.py', 'exec'), ns)
except BaseException as e:
    print('RESULT ' + json.dumps({'passed': 0, 'total': 1, 'failures': ['load: ' + repr(e)[:200]]}))
    sys.exit(0)
globals().update(ns)
_tests = []
def test(f):
    _tests.append(f); return f
${testSource}
_passed = 0; _fail = []
for _f in _tests:
    try:
        _f(); _passed += 1
    except BaseException as e:
        _fail.append(_f.__name__ + ': ' + repr(e)[:160])
print('RESULT ' + json.dumps({'passed': _passed, 'total': len(_tests), 'failures': _fail[:4]}))
`;
    fs.writeFileSync(path.join(dir, 'run_tests.py'), runner, 'utf8');
    const r = spawnSync('python', ['-I', 'run_tests.py'], { cwd: dir, timeout: timeoutMs, encoding: 'utf8', env: { ...process.env, PYTHONDONTWRITEBYTECODE: '1' } });
    if (r.error?.code === 'ETIMEDOUT' || r.signal === 'SIGTERM') return { passed: 0, total: 0, failures: [], error: 'timeout' };
    const m = (r.stdout || '').match(/RESULT (.*)/);
    if (!m) return { passed: 0, total: 0, failures: [], error: (r.stderr || r.stdout || 'no output').slice(-300) };
    return JSON.parse(m[1]);
  } finally { rmDir(dir); }
}

// Runs a python snippet and returns stdout (used to compute ground truth for trace tasks).
export function runPython(source, timeoutMs = 20000) {
  const dir = tmpDir('run');
  try {
    fs.writeFileSync(path.join(dir, 's.py'), source, 'utf8');
    const r = spawnSync('python', ['-I', 's.py'], { cwd: dir, timeout: timeoutMs, encoding: 'utf8' });
    return { stdout: r.stdout || '', stderr: r.stderr || '', status: r.status };
  } finally { rmDir(dir); }
}

// "ANSWER: 42" on the last matching line (case-insensitive); returns the raw captured text or null.
export function lastAnswer(text) {
  const all = [...text.matchAll(/^\s*\**\s*ANSWER\s*:?\**\s*(.+?)\s*$/gim)];
  return all.length ? all[all.length - 1][1].replace(/[*`]/g, '').trim() : null;
}

export function mulberry32(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

// Tool-use loop. execTool(name, args) -> string. Stops when the model answers without tool calls or after maxSteps.
export async function runAgent({ backend, system, user, tools, execTool, maxSteps = 14, maxTokens = 12000, think = true }) {
  const messages = [{ role: 'system', content: system }, { role: 'user', content: user }];
  const stats = { steps: 0, toolCalls: 0, badCalls: 0, completionTokens: 0, totalMs: 0, decodeTps: [] };
  let final = '';
  let ended = 'max_steps';
  for (let step = 0; step < maxSteps; step++) {
    const r = await backend.chat({ messages, tools, maxTokens, think });
    stats.steps++;
    stats.completionTokens += r.completionTokens;
    stats.totalMs += r.totalMs;
    if (r.decodeTps && r.completionTokens > 100) stats.decodeTps.push(r.decodeTps);
    messages.push(r.assistantMessage);
    if (!r.toolCalls.length) { final = r.content; ended = r.finish === 'length' ? 'truncated' : 'answered'; break; }
    for (const c of r.toolCalls) {
      stats.toolCalls++;
      let result;
      try {
        if (c.args?.__invalid_json !== undefined) throw new Error('arguments are not valid JSON');
        result = String(await execTool(c.name, c.args));
      } catch (e) { stats.badCalls++; result = `ERROR: ${e.message}`; }
      messages.push({ role: 'tool', toolCallId: c.id, name: c.name, content: result.slice(0, 8000) });
    }
  }
  return { final, ended, messages, stats };
}
