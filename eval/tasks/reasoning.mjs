// Reasoning tasks with exact answers computed at load time (python traces, brute force, DP).
import { runPython, lastAnswer } from '../lib/util.mjs';

const tasks = [];
const ANS = '\n\nThink it through carefully. End your reply with one final line of the form "ANSWER: <value>" and nothing after it.';

// --- program-trace tasks: the truth is what real python prints ---
const traces = [
  ['trace_defaults_closures', `def add(x, acc=[]):
    acc.append(x)
    return len(acc)
a = add(1); b = add(2); c = add(3, []); d = add(4)
fs = [lambda n=i: n * a for i in range(3)]
gs = [lambda: i + b for i in range(3)]
print(a, b, c, d, [f() for f in fs], [g() for g in gs])`],
  ['trace_divmod_slices', `xs = [-7, 7, -8, 8]
print([x // 3 for x in xs], [x % 3 for x in xs], [divmod(x, -3) for x in xs][:2], "abcdefgh"[::-3], "abcdefgh"[-2:1:-2])`],
  ['trace_generator', `log = []
def gen():
    for i in range(5):
        log.append(i)
        yield i * i
g = gen()
a = next(g); b = next(g)
tail = [x for x in g if x % 2 == 0]
print(a, b, tail, log, list(g))`],
  ['trace_sorting_dicts', `words = ["pear", "fig", "apple", "kiwi", "plum", "date", "lime"]
s = sorted(words, key=lambda w: len(w))
t = sorted(words, key=lambda w: (-len(w), w[-1]))
d = {}
for w in words:
    d.setdefault(len(w), []).append(w[0])
print(s[:4], t[:3], d)`],
  ['trace_class_attrs', `class A:
    n = 0
    def __init__(self):
        self.__class__.n += 1
        self.id = A.n
    def who(self):
        return "A%d" % self.id
class B(A):
    n = 10
    def who(self):
        return "B" + super().who()
x, y, z = A(), B(), B()
print(x.who(), y.who(), z.who(), A.n, B.n)`],
  ['trace_eval_order', `def f(x, log):
    log.append(x)
    return x
log = []
r = f(1, log) < f(3, log) < f(2, log) < f(9, log)
v = (f(5, log) or f(6, log)) and f(0, log) or f(7, log)
print(r, v, log, 7 ^ 3, ~5 & 0xF, 1 << 3 | 1, -17 >> 2)`],
];
for (const [id, src] of traces) {
  let truth;
  tasks.push({
    id, suite: 'reasoning', title: 'predict program output', maxTokens: 32000,
    prompt: `What exactly does this Python 3 program print to stdout? Reproduce the output character for character (spacing, brackets, quotes as Python prints them), on a single line.\n\n\`\`\`python\n${src}\n\`\`\`${ANS}`,
    grade(r) {
      truth ??= runPython(src).stdout.trim();
      const a = lastAnswer(r.content);
      if (a === null) return { score: 0, detail: r.finish === 'length' ? 'truncated' : 'no ANSWER line' };
      const norm = (s) => s.replace(/\s+/g, ' ').trim();
      return { score: norm(a) === norm(truth) ? 1 : 0, detail: `got "${a.slice(0, 70)}" want "${truth.slice(0, 70)}"` };
    },
  });
}

// --- math / logic with brute-force truth ---
function count(limit, pred) { let n = 0; for (let i = 1; i <= limit; i++) if (pred(i)) n++; return n; }

function knights() {
  // A: "B is a knave". B: "exactly two of the five of us are knights". C: "A and D are the same type".
  // D: "C is a knave". E: "B and C are different types". Knights tell the truth, knaves lie.
  const sols = [];
  for (let m = 0; m < 32; m++) {
    const [A, B, C, D, E] = [0, 1, 2, 3, 4].map((i) => !!(m >> i & 1));
    const k = A + B + C + D + E;
    const st = [!B, k === 2, A === D, !C, B !== C];
    if ([A, B, C, D, E].every((t, i) => t === st[i])) sols.push(k);
  }
  return sols;
}

function torch(times) {
  // minimum total time for everyone to cross a bridge in pairs with one torch (Dijkstra over states)
  const n = times.length, full = (1 << n) - 1;
  const dist = new Map([[`0,0`, 0]]);
  const pq = [[0, 0, 0]];
  while (pq.length) {
    pq.sort((x, y) => x[0] - y[0]);
    const [d, mask, side] = pq.shift();
    if (mask === full) return d;
    if (d > (dist.get(`${mask},${side}`) ?? Infinity)) continue;
    const here = []; for (let i = 0; i < n; i++) if (((mask >> i) & 1) === side) here.push(i);
    const moves = [];
    if (side === 0) { for (const i of here) for (const j of here) if (j >= i) moves.push([i, j]); }
    else for (const i of here) { moves.push([i, i]); for (const j of here) if (j > i) moves.push([i, j]); }
    for (const [i, j] of moves) {
      const nm = mask ^ (1 << i) ^ (i === j ? 0 : 1 << j);
      const nd = d + Math.max(times[i], times[j]);
      const key = `${nm},${1 - side}`;
      if (nd < (dist.get(key) ?? Infinity)) { dist.set(key, nd); pq.push([nd, nm, 1 - side]); }
    }
  }
}

function gridPaths(n, blocked) {
  const dp = Array.from({ length: n }, () => Array(n).fill(0));
  for (let r = 0; r < n; r++) for (let c = 0; c < n; c++) {
    if (blocked.has(`${r},${c}`)) { dp[r][c] = 0; continue; }
    dp[r][c] = r === 0 && c === 0 ? 1 : (r ? dp[r - 1][c] : 0) + (c ? dp[r][c - 1] : 0);
  }
  return dp[n - 1][n - 1];
}

function noRuns() {
  let n = 0;
  for (let m = 0; m < 1 << 18; m++) {
    const s = m.toString(2).padStart(18, '0');
    if (!s.includes('111') && !s.includes('0000')) n++;
  }
  return n;
}

const blocked = new Set(['1,2', '2,4', '3,1', '4,3', '5,5', '0,4', '6,2', '3,5']);
const grid = Array.from({ length: 8 }, (_, r) => Array.from({ length: 8 }, (_, c) => blocked.has(`${r},${c}`) ? '#' : '.').join('')).join('\n');
const kn = knights();
const math = [
  ['math_divisible', `How many integers from 1 to 5000 inclusive are divisible by exactly one of 6 and 14 (that is, by one of them but not by both)?`, String(count(5000, (i) => (i % 6 === 0) !== (i % 14 === 0)))],
  ['math_knights', `Five people A, B, C, D, E each are either a knight (always tells the truth) or a knave (always lies). They say:
A: "B is a knave."
B: "Exactly two of the five of us are knights."
C: "A and D are the same type (both knights or both knaves)."
D: "C is a knave."
E: "B and C are of different types."
How many of the five are knights?`, kn.length === 1 ? String(kn[0]) : 'AMBIGUOUS'],
  ['math_bridge', `Five hikers must cross a rope bridge at night with one torch. At most two can cross at a time, and they must carry the torch; a pair moves at the speed of the slower hiker; someone must bring the torch back for the next group. Individual crossing times in minutes: 3, 4, 9, 11, 17. What is the minimum total time in minutes for all five to get across?`, String(torch([3, 4, 9, 11, 17]))],
  ['math_modpow', `What are the last two digits of 7^2025 (as a number from 00 to 99; answer with just the two-digit number, e.g. 07)?`, String(Number((7n ** 2025n) % 100n)).padStart(2, '0')],
  ['math_binary_strings', `How many binary strings of length 18 contain neither three consecutive 1s ("111") nor four consecutive 0s ("0000")?`, String(noRuns())],
  ['math_grid', `An 8x8 grid is shown below ('.' is free, '#' is blocked). Starting at the top-left cell (row 0, column 0), how many distinct paths reach the bottom-right cell (row 7, column 7) if you can only move one cell right or one cell down and can never enter a blocked cell? (The start and end cells are free.)\n\n${grid}`, String(gridPaths(8, blocked))],
];
for (const [id, q, truth] of math) {
  tasks.push({
    id, suite: 'reasoning', title: 'math / logic', maxTokens: 32000, prompt: q + ANS,
    grade(r) {
      const a = lastAnswer(r.content);
      if (a === null) return { score: 0, detail: r.finish === 'length' ? 'truncated' : 'no ANSWER line' };
      const got = a.replace(/[^\d]/g, '');
      return { score: got === truth ? 1 : 0, detail: `got ${a.slice(0, 30)} want ${truth}` };
    },
  });
}

export default tasks;
export { knights };
