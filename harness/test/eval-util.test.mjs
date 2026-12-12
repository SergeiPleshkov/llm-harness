import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { spawnSync } from 'node:child_process';
import {
  tmpDir, rmDir, extractCode, lastAnswer, mulberry32, runPython, runPythonTests, runAgent,
} from '../../eval/lib/util.mjs';

const hasPython = spawnSync('python', ['-I', '-c', '1']).status === 0;
const needPython = hasPython ? {} : { skip: 'python is not installed' };

test('tmpDir creates a prefixed directory and rmDir removes it, also when it is already gone', () => {
  const dir = tmpDir('unit');
  assert.ok(fs.statSync(dir).isDirectory());
  assert.match(dir, /llmeval-unit-/);
  fs.writeFileSync(`${dir}/f.txt`, 'x');
  rmDir(dir);
  assert.equal(fs.existsSync(dir), false);
  assert.doesNotThrow(() => rmDir(dir));
});

test('extractCode returns the last fenced block, with or without a language tag and with CRLF', () => {
  assert.equal(extractCode('a\n```python\nx = 1\n```\nb\n```js\ny = 2\n```\n'), 'y = 2\n');
  assert.equal(extractCode('```\nplain\n```'), 'plain\n');
  assert.equal(extractCode('```c++\nint a;\n```'), 'int a;\n');
  assert.equal(extractCode('```python\r\nx = 1\r\n```'), 'x = 1\r\n');
});

test('extractCode falls back to the whole text when there is no complete fence', () => {
  assert.equal(extractCode('def f(): pass'), 'def f(): pass');
  assert.equal(extractCode('```python\nunterminated'), '```python\nunterminated');
});

test('lastAnswer takes the last ANSWER line and strips markdown', () => {
  assert.equal(lastAnswer('ANSWER: 1\nthinking\nANSWER: 42'), '42');
  assert.equal(lastAnswer('**ANSWER:** `foo`'), 'foo');
  assert.equal(lastAnswer('**ANSWER: 7**'), '7');
  assert.equal(lastAnswer('  answer: Yes  '), 'Yes');
  assert.equal(lastAnswer('ANSWER 3'), '3');
});

test('lastAnswer returns null without an ANSWER line and ignores mid-line mentions', () => {
  assert.equal(lastAnswer('no marker here'), null);
  assert.equal(lastAnswer('the ANSWER: is inside a sentence'), null);
  assert.equal(lastAnswer(''), null);
});

test('mulberry32 is deterministic per seed, stays in [0,1) and differs between seeds', () => {
  const a = mulberry32(123), b = mulberry32(123), c = mulberry32(124);
  const sa = Array.from({ length: 50 }, a), sb = Array.from({ length: 50 }, b), sc = Array.from({ length: 50 }, c);
  assert.deepEqual(sa, sb);
  assert.notDeepEqual(sa, sc);
  assert.ok(sa.every((v) => v >= 0 && v < 1));
  assert.ok(new Set(sa).size > 45);
});

test('runPython returns stdout, stderr and the exit status', needPython, () => {
  const ok = runPython('print("hi")');
  assert.equal(ok.stdout.trim(), 'hi');
  assert.equal(ok.status, 0);
  const bad = runPython('raise SystemExit(3)');
  assert.equal(bad.status, 3);
  const err = runPython('import sys; sys.stderr.write("boom")');
  assert.equal(err.stderr, 'boom');
});

test('runPythonTests counts passes and failures and reports failing test names', needPython, () => {
  const solution = 'def add(a, b):\n    return a + b\n';
  const tests = `@test
def t_ok():
    assert add(1, 2) == 3
@test
def t_bad():
    assert add(1, 2) == 4
@test
def t_raises():
    raise ValueError("nope")
`;
  const r = runPythonTests(solution, tests);
  assert.equal(r.total, 3);
  assert.equal(r.passed, 1);
  assert.equal(r.failures.length, 2);
  assert.ok(r.failures.some((f) => f.startsWith('t_bad:')));
  assert.ok(r.failures.some((f) => f.startsWith('t_raises:') && f.includes('nope')));
});

test('runPythonTests does not run a __main__ demo block in the solution', needPython, () => {
  const solution = 'def f():\n    return 1\nif __name__ == "__main__":\n    raise RuntimeError("demo ran")\n';
  const r = runPythonTests(solution, '@test\ndef t():\n    assert f() == 1\n');
  assert.deepEqual([r.passed, r.total], [1, 1]);
});

test('runPythonTests reports a solution that fails to load', needPython, () => {
  const r = runPythonTests('def broken(:\n', '@test\ndef t():\n    pass\n');
  assert.equal(r.passed, 0);
  assert.equal(r.total, 1);
  assert.match(r.failures[0], /^load: SyntaxError/);
});

test('runPythonTests caps failures at four and times out on an endless loop', needPython, () => {
  const many = Array.from({ length: 6 }, (_, i) => `@test\ndef t${i}():\n    assert False\n`).join('');
  const r = runPythonTests('', many);
  assert.equal(r.total, 6);
  assert.equal(r.failures.length, 4);

  const hung = runPythonTests('', '@test\ndef t():\n    while True:\n        pass\n', 600);
  assert.equal(hung.error, 'timeout');
  assert.equal(hung.total, 0);
});

test('runPythonTests reports an error when the tests do not produce a result', needPython, () => {
  const r = runPythonTests('', 'import sys\nsys.exit(0)\n');
  assert.equal(r.total, 0);
  assert.ok(r.error);
});

// A scripted backend: each chat() call returns the next prepared reply.
function scripted(replies) {
  const calls = [];
  return {
    calls,
    async chat(args) {
      calls.push(structuredClone({ ...args, messages: args.messages.map((m) => ({ ...m })) }));
      const r = replies[Math.min(calls.length - 1, replies.length - 1)];
      return { completionTokens: 10, totalMs: 5, decodeTps: 0, toolCalls: [], finish: 'stop', content: '', assistantMessage: { role: 'assistant', content: r.content ?? '' }, ...r };
    },
  };
}

test('runAgent answers immediately when the model makes no tool calls', async () => {
  const backend = scripted([{ content: 'done' }]);
  const r = await runAgent({ backend, system: 's', user: 'u', tools: [], execTool: async () => 'x' });
  assert.equal(r.final, 'done');
  assert.equal(r.ended, 'answered');
  assert.equal(r.stats.steps, 1);
  assert.equal(r.stats.toolCalls, 0);
});

test('runAgent runs tool calls, feeds results back and counts tokens', async () => {
  const seen = [];
  const backend = scripted([
    { toolCalls: [{ id: 'c1', name: 'echo', args: { v: 1 } }], completionTokens: 200, decodeTps: 50 },
    { content: 'final', completionTokens: 5 },
  ]);
  const r = await runAgent({ backend, system: 's', user: 'u', tools: [], execTool: async (n, a) => { seen.push([n, a]); return 'echoed'; } });
  assert.deepEqual(seen, [['echo', { v: 1 }]]);
  assert.equal(r.final, 'final');
  assert.equal(r.stats.steps, 2);
  assert.equal(r.stats.toolCalls, 1);
  assert.equal(r.stats.completionTokens, 205);
  assert.deepEqual(r.stats.decodeTps, [50]);
  const toolMsg = r.messages.find((m) => m.role === 'tool');
  assert.deepEqual([toolMsg.toolCallId, toolMsg.name, toolMsg.content], ['c1', 'echo', 'echoed']);
});

test('runAgent turns a throwing tool and invalid JSON arguments into ERROR results', async () => {
  const backend = scripted([
    { toolCalls: [{ id: 'a', name: 'boom', args: {} }, { id: 'b', name: 'x', args: { __invalid_json: '{' } }] },
    { content: 'ok' },
  ]);
  const r = await runAgent({ backend, system: 's', user: 'u', tools: [], execTool: async () => { throw new Error('failed hard'); } });
  assert.equal(r.stats.badCalls, 2);
  const results = r.messages.filter((m) => m.role === 'tool').map((m) => m.content);
  assert.deepEqual(results, ['ERROR: failed hard', 'ERROR: arguments are not valid JSON']);
  assert.equal(r.ended, 'answered');
});

test('runAgent cuts long tool output, stops at maxSteps and flags a truncated answer', async () => {
  const loop = scripted([{ toolCalls: [{ id: 'c', name: 't', args: {} }] }]);
  const r = await runAgent({ backend: loop, system: 's', user: 'u', tools: [], maxSteps: 3, execTool: async () => 'z'.repeat(20000) });
  assert.equal(r.ended, 'max_steps');
  assert.equal(r.stats.steps, 3);
  assert.equal(r.final, '');
  assert.ok(r.messages.filter((m) => m.role === 'tool').every((m) => m.content.length === 8000));

  const cut = scripted([{ content: 'partial', finish: 'length' }]);
  const t = await runAgent({ backend: cut, system: 's', user: 'u', tools: [], execTool: async () => '' });
  assert.equal(t.ended, 'truncated');
  assert.equal(t.final, 'partial');
});
