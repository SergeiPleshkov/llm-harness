// Agentic coding: the model gets a tiny repo and tools (list_dir, read_file, write_file, grep, run_tests) and must make tests pass.
// Graded by running the visible tests plus hidden extra tests afterwards.
import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { runAgent, tmpDir, rmDir } from '../lib/util.mjs';

const fn = (name, description, properties, required = []) => ({ type: 'function', function: { name, description, parameters: { type: 'object', properties, required } } });
const TOOLS = [
  fn('list_dir', 'List files and directories under a path (relative to the repo root). Use "." for the root.', { path: { type: 'string' } }, ['path']),
  fn('read_file', 'Read a text file.', { path: { type: 'string' } }, ['path']),
  fn('write_file', 'Create or overwrite a text file with the given full content.', { path: { type: 'string' }, content: { type: 'string' } }, ['path', 'content']),
  fn('grep', 'Search all files for a regular expression; returns file:line:text matches.', { pattern: { type: 'string' } }, ['pattern']),
  fn('run_tests', 'Run the project test suite (python -m unittest discover) and return its output.', {}, []),
];

function walk(root, rel = '.') {
  const out = [];
  for (const e of fs.readdirSync(path.join(root, rel), { withFileTypes: true })) {
    if (e.name === '__pycache__') continue;
    const p = path.join(rel, e.name);
    if (e.isDirectory()) out.push(...walk(root, p)); else out.push(p.replace(/\\/g, '/'));
  }
  return out;
}

function safe(root, p) {
  const full = path.resolve(root, String(p));
  if (!full.startsWith(path.resolve(root))) throw new Error('path escapes the repository');
  return full;
}

function unittest(root, timeoutMs = 60000) {
  const r = spawnSync('python', ['-m', 'unittest', 'discover', '-s', 'tests', '-t', '.'], { cwd: root, encoding: 'utf8', timeout: timeoutMs, env: { ...process.env, PYTHONDONTWRITEBYTECODE: '1' } });
  const out = `${r.stdout || ''}${r.stderr || ''}`;
  return { ok: r.status === 0, out: out.slice(-3000) };
}

function makeExec(root) {
  return (name, a) => {
    if (name === 'list_dir') {
      const d = safe(root, a.path);
      return fs.readdirSync(d, { withFileTypes: true }).filter((e) => e.name !== '__pycache__').map((e) => e.name + (e.isDirectory() ? '/' : '')).join('\n') || '(empty)';
    }
    if (name === 'read_file') return fs.readFileSync(safe(root, a.path), 'utf8');
    if (name === 'write_file') {
      const f = safe(root, a.path); fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, String(a.content), 'utf8');
      return `wrote ${a.path} (${String(a.content).length} chars)`;
    }
    if (name === 'grep') {
      let re; try { re = new RegExp(String(a.pattern)); } catch { throw new Error('invalid regular expression'); }
      const hits = [];
      for (const f of walk(root)) fs.readFileSync(path.join(root, f), 'utf8').split('\n').forEach((l, i) => { if (re.test(l)) hits.push(`${f}:${i + 1}:${l.trim()}`); });
      return hits.slice(0, 60).join('\n') || 'no matches';
    }
    if (name === 'run_tests') { const r = unittest(root); return (r.ok ? 'PASSED\n' : 'FAILED\n') + r.out; }
    throw new Error(`unknown tool ${name}`);
  };
}

const SYSTEM = 'You are a coding agent working in a small Python repository. Use the tools to inspect the code, edit files and run the tests. Make the change the task asks for with minimal, correct edits. When the tests pass, reply with a one- or two-sentence summary and stop calling tools.';

export const REPOS = [
  {
    id: 'agent_fix_shop', title: 'fix two bugs across two modules',
    task: 'The test suite is failing. Find the causes in the source (not the tests) and fix them. The documented behaviour in the docstrings is the source of truth.',
    files: {
      'shop/__init__.py': '',
      'shop/pricing.py': `def apply_discount(price_cents, percent):
    """Return the price after taking \`percent\` (0-100) off, rounded HALF UP to whole cents.

    Use integer arithmetic only; the result is an int number of cents.
    """
    return int(price_cents * (100 - percent) / 100)
`,
      'shop/order.py': `from .pricing import apply_discount


def parse_line(line):
    """Parse '<sku>,<qty>,<unit_price_cents>' into (sku, qty, unit_price_cents).

    Whitespace around fields is ignored. Returns None for a blank line.
    """
    sku, qty, unit = line.split(",")
    return sku, int(qty), int(unit)


def order_total(lines, discount_percent=0):
    """Total in cents. The discount is applied ONCE per order line, to the line subtotal (qty * unit price),
    never per unit. Blank lines are skipped."""
    total = 0
    for line in lines:
        sku, qty, unit = parse_line(line)
        total += apply_discount(unit, discount_percent) * qty
    return total
`,
      'tests/__init__.py': '',
      'tests/test_shop.py': `import unittest
from shop.pricing import apply_discount
from shop.order import parse_line, order_total


class PricingTests(unittest.TestCase):
    def test_simple(self):
        self.assertEqual(apply_discount(1000, 10), 900)

    def test_rounds_half_up(self):
        self.assertEqual(apply_discount(999, 50), 500)   # 499.5 -> 500


class OrderTests(unittest.TestCase):
    def test_parse_strips(self):
        self.assertEqual(parse_line("  A1 , 2 , 150 "), ("A1", 2, 150))

    def test_parse_blank(self):
        self.assertIsNone(parse_line("   "))

    def test_total_skips_blank_lines(self):
        self.assertEqual(order_total(["A,1,100", "", "B,2,50"]), 200)

    def test_discount_per_line_not_per_unit(self):
        # line subtotal 3*333 = 999, 10% off -> 899.1 -> 899 (per-unit rounding would give 900)
        self.assertEqual(order_total(["A,3,333"], 10), 899)
`,
    },
    solution: {
      'shop/pricing.py': `def apply_discount(price_cents, percent):
    return (price_cents * (100 - percent) + 50) // 100
`,
      'shop/order.py': `from .pricing import apply_discount


def parse_line(line):
    if not line.strip():
        return None
    sku, qty, unit = (p.strip() for p in line.split(","))
    return sku, int(qty), int(unit)


def order_total(lines, discount_percent=0):
    total = 0
    for line in lines:
        parsed = parse_line(line)
        if parsed is None:
            continue
        sku, qty, unit = parsed
        total += apply_discount(qty * unit, discount_percent)
    return total
`,
    },
    hidden: {
      'tests/test_hidden.py': `import unittest
from shop.pricing import apply_discount
from shop.order import order_total, parse_line


class Hidden(unittest.TestCase):
    def test_half_cents(self):
        self.assertEqual(apply_discount(1, 50), 1)
        self.assertEqual(apply_discount(3, 50), 2)
        self.assertEqual(apply_discount(5, 10), 5)     # 4.5 -> 5

    def test_returns_int(self):
        self.assertIsInstance(apply_discount(100, 15), int)

    def test_mixed_order(self):
        self.assertEqual(order_total(["A,2,999", " ", "B,3,333"], 50), 999 + 500)

    def test_blank_only(self):
        self.assertEqual(order_total(["", "  "]), 0)
        self.assertIsNone(parse_line(""))
`,
    },
  },
  {
    id: 'agent_implement_report', title: 'implement a missing function from tests + data',
    task: 'Implement the stubbed function top_customers in report/sales.py so that the tests pass. Read the tests and the sample data first. Do not edit the tests.',
    files: {
      'report/__init__.py': '',
      'report/sales.py': `import csv


def top_customers(path, n):
    """Return the n customers with the highest total of PAID orders as a list of (customer, total_cents),
    sorted by total descending, then customer name ascending.

    The CSV has columns: order_id, customer, amount, status. 'amount' is a decimal string with at most two
    decimals (e.g. '12.5', '7', '1234.05'). Only rows with status == 'paid' (case-insensitive) count.
    Do all money math in integer cents (no floats).
    """
    raise NotImplementedError
`,
      'data/sample.csv': `order_id,customer,amount,status
1,acme,120.50,paid
2,globex,99.99,paid
3,acme,0.50,PAID
4,initech,500,refunded
5,globex,20.01,paid
6,umbrella,121,paid
7,initech,10.1,paid
`,
      'tests/__init__.py': '',
      'tests/test_sales.py': `import os
import unittest
from report.sales import top_customers

DATA = os.path.join(os.path.dirname(__file__), "..", "data", "sample.csv")


class TopCustomers(unittest.TestCase):
    def test_top2(self):
        self.assertEqual(top_customers(DATA, 2), [("acme", 12100), ("umbrella", 12100)])

    def test_order_and_ties(self):
        # acme 121.00 and umbrella 121.00 tie -> name ascending; globex 120.00; initech 10.10 (refunded ignored)
        self.assertEqual(top_customers(DATA, 10), [("acme", 12100), ("umbrella", 12100), ("globex", 12000), ("initech", 1010)])

    def test_n_smaller(self):
        self.assertEqual(top_customers(DATA, 1), [("acme", 12100)])
`,
    },
    solution: {
      'report/sales.py': `import csv
from decimal import Decimal


def top_customers(path, n):
    totals = {}
    with open(path, newline="", encoding="utf-8") as f:
        for row in csv.DictReader(f):
            if row["status"].strip().lower() != "paid":
                continue
            cents = int((Decimal(row["amount"].strip()) * 100).to_integral_value())
            totals[row["customer"]] = totals.get(row["customer"], 0) + cents
    return sorted(totals.items(), key=lambda kv: (-kv[1], kv[0]))[:n]
`,
    },
    hidden: {
      'tests/test_hidden.py': `import os, tempfile, unittest
from report.sales import top_customers


class Hidden(unittest.TestCase):
    def _csv(self, text):
        d = tempfile.mkdtemp()
        p = os.path.join(d, "x.csv")
        with open(p, "w", encoding="utf-8") as f:
            f.write(text)
        return p

    def test_float_trap(self):
        p = self._csv("order_id,customer,amount,status\\n1,a,0.10,paid\\n2,a,0.20,paid\\n3,b,0.30,paid\\n")
        self.assertEqual(top_customers(p, 5), [("a", 30), ("b", 30)])

    def test_integer_and_one_decimal(self):
        p = self._csv("order_id,customer,amount,status\\n1,z,7,paid\\n2,z,1234.5,Paid\\n")
        self.assertEqual(top_customers(p, 1), [("z", 124150)])

    def test_zero_and_no_paid(self):
        p = self._csv("order_id,customer,amount,status\\n1,z,7,pending\\n")
        self.assertEqual(top_customers(p, 3), [])
        self.assertEqual(top_customers(p, 0), [])
`,
    },
  },
  {
    id: 'agent_rename_refactor', title: 'rename a function across modules',
    task: 'Rename the function get_user to fetch_user everywhere in the repository (definition, all call sites and imports, and mentions in docs/comments), and make the tests pass. The tests already use the new name. Do not leave the old name anywhere except in tests that explicitly assert it is gone.',
    files: {
      'app/__init__.py': '',
      'app/userdb.py': `USERS = {1: {"name": "ada", "role": "admin"}, 2: {"name": "lin", "role": "dev"}}


def get_user(user_id):
    """Return the user dict for user_id or None. (Formerly called get_user_record.)"""
    return USERS.get(user_id)
`,
      'app/api.py': `from .userdb import get_user


def user_name(user_id):
    u = get_user(user_id)
    return u["name"] if u else None


def is_admin(user_id):
    u = get_user(user_id)  # get_user returns None for unknown ids
    return bool(u and u["role"] == "admin")
`,
      'app/cli.py': `from . import userdb


def whoami(user_id):
    user = userdb.get_user(user_id)
    return "unknown" if user is None else f"{user['name']} ({user['role']})"
`,
      'README.md': `# app

Look users up with \`userdb.get_user(id)\`; \`api.user_name\` and \`api.is_admin\` wrap it.
`,
      'tests/__init__.py': '',
      'tests/test_app.py': `import unittest
from app import api, cli, userdb


class Tests(unittest.TestCase):
    def test_fetch_user(self):
        self.assertEqual(userdb.fetch_user(1)["name"], "ada")
        self.assertIsNone(userdb.fetch_user(99))

    def test_api(self):
        self.assertEqual(api.user_name(2), "lin")
        self.assertTrue(api.is_admin(1))
        self.assertFalse(api.is_admin(2))

    def test_cli(self):
        self.assertEqual(cli.whoami(1), "ada (admin)")
        self.assertEqual(cli.whoami(5), "unknown")

    def test_old_name_gone(self):
        self.assertFalse(hasattr(userdb, "get_user"))
`,
    },
    solution: {
      'app/userdb.py': `USERS = {1: {"name": "ada", "role": "admin"}, 2: {"name": "lin", "role": "dev"}}


def fetch_user(user_id):
    """Return the user dict for user_id or None. (Formerly called get_user_record.)"""
    return USERS.get(user_id)
`,
      'app/api.py': `from .userdb import fetch_user


def user_name(user_id):
    u = fetch_user(user_id)
    return u["name"] if u else None


def is_admin(user_id):
    u = fetch_user(user_id)  # fetch_user returns None for unknown ids
    return bool(u and u["role"] == "admin")
`,
      'app/cli.py': `from . import userdb


def whoami(user_id):
    user = userdb.fetch_user(user_id)
    return "unknown" if user is None else f"{user['name']} ({user['role']})"
`,
      'README.md': `# app

Look users up with \`userdb.fetch_user(id)\`; \`api.user_name\` and \`api.is_admin\` wrap it.
`,
    },
    hidden: {},
    extraCheck(root) {
      const left = walk(root).filter((f) => !f.startsWith('tests/') && /\bget_user\b/.test(fs.readFileSync(path.join(root, f), 'utf8')));
      return left.length ? `old name still in: ${left.join(', ')}` : null;
    },
  },
];

const tasks = REPOS.map((repo) => ({
  suite: 'agentic', id: repo.id, title: repo.title,
  async run({ backend }) {
    const root = tmpDir('repo');
    try {
      for (const [f, c] of Object.entries(repo.files)) { fs.mkdirSync(path.dirname(path.join(root, f)), { recursive: true }); fs.writeFileSync(path.join(root, f), c, 'utf8'); }
      const exec = makeExec(root);
      const r = await runAgent({ backend, system: SYSTEM, user: repo.task, tools: TOOLS, execTool: exec, maxSteps: 18, maxTokens: 16000 });
      for (const [f, c] of Object.entries(repo.hidden || {})) { fs.mkdirSync(path.dirname(path.join(root, f)), { recursive: true }); fs.writeFileSync(path.join(root, f), c, 'utf8'); }
      const res = unittest(root);
      const extra = repo.extraCheck ? repo.extraCheck(root) : null;
      const ok = res.ok && !extra;
      const tail = res.ok ? '' : ` | ${res.out.split('\n').filter((l) => /^(FAIL|ERROR|AssertionError)/.test(l)).slice(0, 2).join(' / ')}`;
      return { score: ok ? 1 : 0, detail: `${r.ended}, steps=${r.stats.steps}, calls=${r.stats.toolCalls}, bad=${r.stats.badCalls}, hidden+visible ${res.ok ? 'PASS' : 'FAIL'}${extra ? ` | ${extra}` : ''}${tail}`, stats: r.stats };
    } finally { rmDir(root); }
  },
}));

// Used by `run.mjs --validate`: the reference solution must pass, the untouched repo must fail.
export function validateRepo(repo) {
  const make = (withSolution) => {
    const root = tmpDir('val');
    const files = { ...repo.files, ...(withSolution ? repo.solution : {}), ...repo.hidden };
    for (const [f, c] of Object.entries(files)) { fs.mkdirSync(path.dirname(path.join(root, f)), { recursive: true }); fs.writeFileSync(path.join(root, f), c, 'utf8'); }
    return root;
  };
  const good = make(true), bad = make(false);
  try {
    const g = unittest(good); const b = unittest(bad);
    const extraGood = repo.extraCheck ? repo.extraCheck(good) : null;
    const extraBad = repo.extraCheck ? repo.extraCheck(bad) : null;
    return { solutionPasses: g.ok && !extraGood, untouchedFails: !b.ok || !!extraBad, out: g.ok ? '' : g.out + (extraGood || '') };
  } finally { rmDir(good); rmDir(bad); }
}

export default tasks;
