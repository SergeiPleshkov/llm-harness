// Code generation / debugging tasks. Each has hidden unit tests run in a python sandbox (eval/lib/util.mjs).
// `ref` is a reference solution used only by `run.mjs --validate` to prove the tests are correct.
import { extractCode, runPythonTests } from '../lib/util.mjs';

const FOOTER = '\n\nReply with a single ```python code block containing the complete code (imports allowed). Do not include tests or a demo.';

const tasks = [];
function add(id, title, prompt, tests, ref) { tasks.push({ id, suite: 'code', title, prompt: prompt + FOOTER, tests, ref }); }

add('merge_ranges', 'merge integer ranges with a gap',
  `Write a Python function merge_ranges(ranges, gap=0).
ranges is a list of (start, end) integer pairs with start <= end, in any order (each item may be a tuple or a 2-element list).
Process the ranges in sorted order and merge a range into the current one when next.start - current.end <= gap
(so with gap=0 ranges that overlap or share an endpoint are merged, but (1,2) and (3,4) are not).
Return a sorted list of tuples. Do not mutate the input.
Examples: merge_ranges([(1,3),(2,6),(8,10)]) == [(1,6),(8,10)];  merge_ranges([(1,2),(3,4)], 1) == [(1,4)].`,
  `
@test
def t_basic():
    assert merge_ranges([(1,3),(2,6),(8,10),(15,18)]) == [(1,6),(8,10),(15,18)]
@test
def t_unsorted_touching():
    assert merge_ranges([(5,7),(1,3),(3,4)]) == [(1,4),(5,7)]
@test
def t_adjacent_not_merged_gap0():
    assert merge_ranges([(1,2),(3,4)]) == [(1,2),(3,4)]
@test
def t_gap1():
    assert merge_ranges([(1,2),(3,4),(7,8)], 1) == [(1,4),(7,8)]
@test
def t_contained():
    assert merge_ranges([(1,10),(2,3),(4,5)]) == [(1,10)]
@test
def t_empty():
    assert merge_ranges([]) == []
@test
def t_no_mutation():
    a = [(5,6),(1,2)]
    merge_ranges(a)
    assert a == [(5,6),(1,2)]
@test
def t_lists_in_tuples_out():
    r = merge_ranges([[1,2],[2,3]])
    assert r == [(1,3)] and all(isinstance(x, tuple) for x in r)
@test
def t_big_gap():
    assert merge_ranges([(0,0),(10,10),(20,20)], 10) == [(0,20)]
`,
  `def merge_ranges(ranges, gap=0):
    out = []
    for s, e in sorted(tuple(r) for r in ranges):
        if out and s - out[-1][1] <= gap:
            if e > out[-1][1]:
                out[-1] = (out[-1][0], e)
        else:
            out.append((s, e))
    return out
`);

add('parse_duration', 'strict duration parser',
  `Write a Python function parse_duration(s) that converts a duration string to an integer number of milliseconds.
Grammar: one or more tokens, each an unsigned integer immediately followed by a unit: d (days), h (hours), m (minutes),
s (seconds) or ms (milliseconds). Tokens may be separated by whitespace, and leading/trailing whitespace is ignored.
Units must appear in strictly descending order d, h, m, s, ms and each unit at most once. Values are not bounded
(e.g. '1m60s' is valid and equals 120000).
Anything else raises ValueError: empty or blank input, missing unit ('5'), unknown unit, space between number and unit ('1 h'),
decimals ('1.5h'), signs ('-1h'), repeated or out-of-order units ('30m1h', '1h1h', '1ms1s').
Examples: '1h30m' -> 5400000; '1h 30m' -> 5400000; '90s' -> 90000; '1d2h3m4s5ms' -> 93784005; '250ms' -> 250.`,
  `
@test
def t_valid_basic():
    assert parse_duration('1h30m') == 5400000
    assert parse_duration('1h 30m') == 5400000
    assert parse_duration('90s') == 90000
    assert parse_duration('250ms') == 250
    assert parse_duration('0s') == 0
@test
def t_valid_all_units():
    assert parse_duration('1d2h3m4s5ms') == 93784005
    assert parse_duration('1s1ms') == 1001
    assert parse_duration('10m5ms') == 600005
@test
def t_valid_unbounded_and_whitespace():
    assert parse_duration('1m60s') == 120000
    assert parse_duration('  2h  ') == 7200000
    assert parse_duration('1h   30m') == 5400000
@test
def t_returns_int():
    assert type(parse_duration('3s')) is int
def _raises(s):
    try:
        parse_duration(s)
    except ValueError:
        return True
    except Exception as e:
        raise AssertionError('wrong exception %r for %r' % (e, s))
    raise AssertionError('no error for %r' % (s,))
@test
def t_empty_blank():
    _raises(''); _raises('   ')
@test
def t_order():
    _raises('30m1h'); _raises('1ms1s'); _raises('1s1m')
@test
def t_repeat():
    _raises('1h1h'); _raises('1m 2m')
@test
def t_missing_unit():
    _raises('5'); _raises('1h30'); _raises('h')
@test
def t_space_before_unit():
    _raises('1 h'); _raises('1h 30 m')
@test
def t_decimals_signs_unknown():
    _raises('1.5h'); _raises('-1h'); _raises('+1h'); _raises('1x'); _raises('1w'); _raises('1H')
`,
  `import re
def parse_duration(s):
    order = ['d', 'h', 'm', 's', 'ms']
    mult = {'d': 86400000, 'h': 3600000, 'm': 60000, 's': 1000, 'ms': 1}
    s = s.strip()
    if not s:
        raise ValueError('empty')
    pos = 0; last = -1; total = 0
    tok = re.compile(r'\\s*(\\d+)(ms|d|h|m|s)')
    while pos < len(s):
        m = tok.match(s, pos)
        if not m:
            raise ValueError('bad token')
        u = m.group(2); i = order.index(u)
        if i <= last:
            raise ValueError('order')
        last = i; total += int(m.group(1)) * mult[u]; pos = m.end()
    return total
`);

add('ttl_cache', 'LRU cache with TTL and injected clock',
  `Write a Python class TTLCache(capacity, ttl, clock=time.monotonic) (import time yourself).
- put(key, value): inserts or updates. An entry expires when clock() - stored_at >= ttl, where stored_at is the clock value
  at the last put of that key. Updating an existing key resets stored_at and makes it the most recently used.
- get(key, default=None): returns the value if the key is present and not expired, otherwise default. A successful get makes the
  key the most recently used but does NOT extend its lifetime. Expired entries are removed. A stored value of None is a valid value.
- __len__: number of live (non-expired) entries.  __contains__(key): True if the key is live; it must not change recency.
- Capacity: when put adds a NEW key and there are already 'capacity' live entries, evict the least recently used live entry.
  Expired entries are purged first and never count toward capacity (so a live entry must never be evicted just because
  an expired one occupies a slot).
capacity >= 1. clock is a zero-argument callable returning a number.`,
  `
class Clock:
    def __init__(self): self.t = 0
    def __call__(self): return self.t
@test
def t_basic():
    c = Clock(); k = TTLCache(2, 10, c)
    k.put('a', 1)
    assert k.get('a') == 1 and k.get('x', 'd') == 'd'
@test
def t_expiry_boundary():
    c = Clock(); k = TTLCache(2, 10, c); k.put('a', 1)
    c.t = 9.99; assert k.get('a') == 1
    c.t = 10; assert k.get('a') is None
@test
def t_lru_eviction():
    c = Clock(); k = TTLCache(2, 100, c)
    k.put('a', 1); k.put('b', 2); k.get('a'); k.put('c', 3)
    assert 'b' not in k and 'a' in k and 'c' in k
@test
def t_get_does_not_extend_ttl():
    c = Clock(); k = TTLCache(2, 10, c); k.put('a', 1)
    c.t = 6; assert k.get('a') == 1
    c.t = 11; assert k.get('a') is None
@test
def t_put_refreshes_ttl():
    c = Clock(); k = TTLCache(2, 10, c); k.put('a', 1)
    c.t = 8; k.put('a', 2)
    c.t = 15; assert k.get('a') == 2
    c.t = 18; assert k.get('a') is None
@test
def t_expired_do_not_cause_eviction_of_live():
    c = Clock(); k = TTLCache(2, 10, c)
    k.put('a', 1); c.t = 6; k.put('b', 2); c.t = 7; k.get('a')
    c.t = 10   # a expired (age 10), b live (age 4); recency order is b, a
    k.put('c', 3)
    assert k.get('b') == 2 and k.get('c') == 3 and len(k) == 2
@test
def t_len_counts_live_only():
    c = Clock(); k = TTLCache(5, 10, c); k.put('a', 1); c.t = 5; k.put('b', 2)
    c.t = 10; assert len(k) == 1
@test
def t_contains_no_recency_change():
    c = Clock(); k = TTLCache(2, 100, c); k.put('a', 1); k.put('b', 2)
    assert 'a' in k
    k.put('c', 3)
    assert 'a' not in k and 'b' in k and 'c' in k
@test
def t_update_existing_does_not_evict():
    c = Clock(); k = TTLCache(2, 100, c); k.put('a', 1); k.put('b', 2); k.put('a', 3)
    assert len(k) == 2 and k.get('b') == 2 and k.get('a') == 3
@test
def t_none_value_and_default_clock():
    k = TTLCache(1, 1000); k.put('a', None)
    assert 'a' in k and k.get('a', 'd') is None
`,
  `import time
from collections import OrderedDict
class TTLCache:
    def __init__(self, capacity, ttl, clock=time.monotonic):
        self.capacity = capacity; self.ttl = ttl; self.clock = clock; self._d = OrderedDict()
    def _purge(self):
        now = self.clock()
        for k in [k for k, (v, t) in self._d.items() if now - t >= self.ttl]:
            del self._d[k]
    def put(self, key, value):
        self._purge()
        if key in self._d:
            del self._d[key]
        elif len(self._d) >= self.capacity:
            self._d.popitem(last=False)
        self._d[key] = (value, self.clock())
    def get(self, key, default=None):
        self._purge()
        if key not in self._d:
            return default
        self._d.move_to_end(key)
        return self._d[key][0]
    def __len__(self):
        self._purge(); return len(self._d)
    def __contains__(self, key):
        self._purge(); return key in self._d
`);

add('topo_order', 'deterministic topological order',
  `Write a Python function topo_order(deps) where deps is a dict mapping a node (str) to an iterable of the nodes it depends on
(its prerequisites). Every node that appears anywhere (as a key or only inside a prerequisite list) must appear in the result.
Return a list in which every node comes after all of its prerequisites. At each step, among all nodes whose prerequisites are
already placed, choose the smallest one (normal string ordering). Duplicate prerequisites are ignored.
If the dependencies contain a cycle (including a node depending on itself) raise ValueError. Do not mutate the input.
Example: {'a': ['b', 'c'], 'b': ['c'], 'c': []} -> ['c', 'b', 'a'].`,
  `
@test
def t_chain():
    assert topo_order({'a': ['b', 'c'], 'b': ['c'], 'c': []}) == ['c', 'b', 'a']
@test
def t_independent_sorted():
    assert topo_order({'x': [], 'a': [], 'm': []}) == ['a', 'm', 'x']
@test
def t_implicit_nodes():
    assert topo_order({'a': ['z']}) == ['z', 'a']
@test
def t_tiebreak_after_root():
    assert topo_order({'d': ['a'], 'c': ['a'], 'b': [], 'a': []}) == ['a', 'b', 'c', 'd']
@test
def t_greedy_smallest_ready():
    assert topo_order({'a': ['c'], 'b': [], 'c': []}) == ['b', 'c', 'a']
@test
def t_cycle():
    try:
        topo_order({'a': ['b'], 'b': ['a']})
    except ValueError:
        return
    raise AssertionError('no error')
@test
def t_self_cycle():
    try:
        topo_order({'a': ['a']})
    except ValueError:
        return
    raise AssertionError('no error')
@test
def t_partial_cycle():
    try:
        topo_order({'x': [], 'a': ['b'], 'b': ['c'], 'c': ['a']})
    except ValueError:
        return
    raise AssertionError('no error')
@test
def t_duplicates_and_types():
    assert topo_order({'a': ('b', 'b'), 'b': set()}) == ['b', 'a']
@test
def t_empty_and_no_mutation():
    assert topo_order({}) == []
    d = {'a': ['b'], 'b': []}
    topo_order(d)
    assert d == {'a': ['b'], 'b': []}
@test
def t_larger():
    d = {'app': ['lib', 'util'], 'lib': ['core'], 'util': ['core', 'log'], 'core': [], 'log': [], 'test': ['app']}
    assert topo_order(d) == ['core', 'lib', 'log', 'util', 'app', 'test']
`,
  `import heapq
def topo_order(deps):
    nodes = set(deps)
    pre = {}
    for k, v in deps.items():
        pre[k] = set(v)
        nodes |= pre[k]
    for n in nodes:
        pre.setdefault(n, set())
    rev = {n: [] for n in nodes}
    indeg = {n: len(pre[n]) for n in nodes}
    for n, ps in pre.items():
        for p in ps:
            rev[p].append(n)
    heap = [n for n in nodes if indeg[n] == 0]
    heapq.heapify(heap)
    out = []
    while heap:
        n = heapq.heappop(heap)
        out.append(n)
        for m in rev[n]:
            indeg[m] -= 1
            if indeg[m] == 0:
                heapq.heappush(heap, m)
    if len(out) != len(nodes):
        raise ValueError('cycle')
    return out
`);

add('calc', 'arithmetic expression parser',
  `Write a Python function calc(expr) that evaluates an arithmetic expression string WITHOUT using eval/exec/ast.literal_eval or similar.
Supported: non-negative numbers written as digits with an optional fractional part (1, 2.5; NOT '.5', '3.' or '1e3'),
binary + - * / ^, unary minus, parentheses, arbitrary whitespace. Return a float.
Precedence/associativity: ^ binds tighter than * / which bind tighter than + -; + - * / are left-associative; ^ is right-associative;
unary minus binds looser than ^ on its left (so -2^2 == -4) but may appear as the operand to the right of ^ (so 2^-2 == 0.25 and 2^-2^2 == 2^(-(2^2))).
Unary plus is not supported. '/' is true division and dividing by zero raises ZeroDivisionError.
Any syntax error (empty input, unbalanced parentheses, two numbers in a row, unknown characters, trailing operator, ...) raises ValueError.
Examples: calc('2+3*4') == 14.0; calc('2^3^2') == 512.0; calc('-2^2') == -4.0; calc('10/4') == 2.5.`,
  `
def _eq(expr, want):
    got = calc(expr)
    assert isinstance(got, float), 'not a float: %r' % (got,)
    assert abs(got - want) < 1e-9, '%s -> %r != %r' % (expr, got, want)
def _raises(expr, exc):
    try:
        calc(expr)
    except exc:
        return
    except Exception as e:
        raise AssertionError('wrong exception %r for %r' % (e, expr))
    raise AssertionError('no error for %r' % (expr,))
@test
def t_basic():
    _eq('2+3*4', 14); _eq('(2+3)*4', 20); _eq('1.5*2', 3); _eq(' 7 ', 7)
@test
def t_left_assoc():
    _eq('1 - 2 - 3', -4); _eq('100/10/5', 2); _eq('2-3+4', 3)
@test
def t_power_right_assoc():
    _eq('2^3^2', 512); _eq('2^0.5', 2 ** 0.5)
@test
def t_unary_minus_vs_power():
    _eq('-2^2', -4); _eq('2^-2', 0.25); _eq('2^-2^2', 2 ** -4); _eq('--3', 3); _eq('-(2+3)', -5)
@test
def t_unary_in_products():
    _eq('2*-3', -6); _eq('-2*-3', 6); _eq('4/-2', -2)
@test
def t_nested_parens():
    _eq('((2))', 2); _eq('2*(3+(4-1))^2', 72); _eq('-(-(1))', 1)
@test
def t_true_division():
    _eq('10/4', 2.5); _eq('7/2', 3.5)
@test
def t_zero_division():
    _raises('1/0', ZeroDivisionError); _raises('1/(2-2)', ZeroDivisionError)
@test
def t_syntax_errors():
    for s in ['', '   ', '2*(3+', '(2', '2)', '3 4', '2+', '*3', '2**3', '1e3', '.5', '3.', '+3', '2 $ 3', '()', '2+*3', 'abc']:
        _raises(s, ValueError)
`,
  `import re
def calc(expr):
    tokens = re.findall(r'\\d+(?:\\.\\d+)?|[-+*/^()]|\\S', expr)
    pos = [0]
    def peek():
        return tokens[pos[0]] if pos[0] < len(tokens) else None
    def eat():
        t = peek(); pos[0] += 1; return t
    def expr_():
        v = term()
        while peek() in ('+', '-'):
            op = eat(); r = term(); v = v + r if op == '+' else v - r
        return v
    def term():
        v = unary()
        while peek() in ('*', '/'):
            op = eat(); r = unary()
            if op == '*':
                v *= r
            else:
                if r == 0:
                    raise ZeroDivisionError
                v /= r
        return v
    def unary():
        if peek() == '-':
            eat(); return -unary()
        return power()
    def power():
        b = atom()
        if peek() == '^':
            eat(); return b ** unary()
        return b
    def atom():
        t = eat()
        if t is None:
            raise ValueError('eof')
        if t == '(':
            v = expr_()
            if eat() != ')':
                raise ValueError('paren')
            return v
        if not re.fullmatch(r'\\d+(?:\\.\\d+)?', t):
            raise ValueError(t)
        return float(t)
    v = expr_()
    if pos[0] != len(tokens):
        raise ValueError('trailing')
    return float(v)
`);

add('wrap_text', 'greedy word wrap with long-word splitting',
  `Write a Python function wrap(text, width) that returns a list of lines (strings), width >= 1.
Words are the whitespace-separated pieces of text (any run of spaces/newlines/tabs is a separator and is not preserved).
Lines are built greedily: put as many words as fit on a line, separated by exactly one space, with len(line) <= width.
A word longer than width is cut into pieces of exactly width characters (the last piece may be shorter): before emitting the
pieces, the current line (if not empty) is emitted; every piece except the last is emitted as its own line; the last piece then
behaves like a normal word, so following words may be appended to it. Empty or whitespace-only text returns [].
Example: wrap('a abcdefghij b', 4) == ['a', 'abcd', 'efgh', 'ij b'].`,
  `
@test
def t_basic():
    assert wrap('the quick brown fox jumps over the lazy dog', 10) == ['the quick', 'brown fox', 'jumps over', 'the lazy', 'dog']
@test
def t_empty():
    assert wrap('', 5) == [] and wrap('   \\n ', 5) == []
@test
def t_long_word_example():
    assert wrap('a abcdefghij b', 4) == ['a', 'abcd', 'efgh', 'ij b']
@test
def t_exact_multiple():
    assert wrap('abcdefgh', 4) == ['abcd', 'efgh']
@test
def t_whitespace_collapsed():
    assert wrap('a  b\\n\\nc', 3) == ['a b', 'c']
@test
def t_width_one():
    assert wrap('ab c', 1) == ['a', 'b', 'c']
@test
def t_long_word_first_then_short():
    assert wrap('abcdefg hi', 5) == ['abcde', 'fg hi']
@test
def t_long_word_at_end_flushes_line():
    assert wrap('hi abcdefghijk', 5) == ['hi', 'abcde', 'fghij', 'k']
@test
def t_exactly_width_word():
    assert wrap('abcde fghij k', 5) == ['abcde', 'fghij', 'k']
@test
def t_all_lines_within_width():
    out = wrap('lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod', 12)
    assert all(0 < len(l) <= 12 for l in out) and ' '.join(out).split() == 'lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod'.split()
`,
  `def wrap(text, width):
    lines = []; cur = ''
    for w in text.split():
        while len(w) > width:
            if cur:
                lines.append(cur); cur = ''
            lines.append(w[:width]); w = w[width:]
        if not w:
            continue
        if not cur:
            cur = w
        elif len(cur) + 1 + len(w) <= width:
            cur += ' ' + w
        else:
            lines.append(cur); cur = w
    if cur:
        lines.append(cur)
    return lines
`);

tasks.push({
  id: 'fix_rotated_search', suite: 'code', title: 'debug a rotated-array binary search',
  prompt: `The following function is meant to search a sorted ascending list of DISTINCT integers that has been rotated at an unknown pivot
(e.g. [6,8,10,0,2,4]) and return the index of target, or -1 if it is absent. Users report that it sometimes crashes with
IndexError and sometimes never terminates. Fix it so it is correct for every input, including the empty list.
Keep the name and signature.

\`\`\`python
def rotate_search(nums, target):
    lo, hi = 0, len(nums)
    while lo < hi:
        mid = (lo + hi) // 2
        if nums[mid] == target:
            return mid
        if nums[lo] <= nums[mid]:
            if nums[lo] <= target < nums[mid]:
                hi = mid
            else:
                lo = mid
        else:
            if nums[mid] < target <= nums[hi]:
                lo = mid + 1
            else:
                hi = mid
    return -1
\`\`\`
${FOOTER}`,
  tests: `
@test
def t_all_rotations_all_targets():
    for n in range(1, 14):
        base = list(range(0, 2 * n, 2))
        for r in range(n):
            arr = base[r:] + base[:r]
            for i, v in enumerate(arr):
                assert rotate_search(arr, v) == i, (arr, v)
            for odd in range(-1, 2 * n + 2, 2):
                assert rotate_search(arr, odd) == -1, (arr, odd)
@test
def t_empty_and_single():
    assert rotate_search([], 3) == -1 and rotate_search([5], 5) == 0 and rotate_search([5], 4) == -1
@test
def t_negative_numbers():
    arr = [3, 7, 11, -9, -5, -1]
    assert [rotate_search(arr, v) for v in arr] == list(range(6))
@test
def t_does_not_mutate():
    arr = [4, 5, 1, 2, 3]; rotate_search(arr, 2); assert arr == [4, 5, 1, 2, 3]
`,
  ref: `def rotate_search(nums, target):
    lo, hi = 0, len(nums) - 1
    while lo <= hi:
        mid = (lo + hi) // 2
        if nums[mid] == target:
            return mid
        if nums[lo] <= nums[mid]:
            if nums[lo] <= target < nums[mid]:
                hi = mid - 1
            else:
                lo = mid + 1
        else:
            if nums[mid] < target <= nums[hi]:
                lo = mid + 1
            else:
                hi = mid - 1
    return -1
`,
});

add('cron_next', 'cron next-run calculator',
  `Write a Python function next_run(expr, after) (from datetime import datetime/timedelta yourself) where expr is a 5-field cron expression
'minute hour day-of-month month day-of-week' (fields separated by whitespace) and after is a naive datetime.
Return the earliest datetime STRICTLY AFTER 'after' that matches the expression, with second=0 and microsecond=0.
Field ranges: minute 0-59, hour 0-23, day-of-month 1-31, month 1-12, day-of-week 0-6 where 0 is Sunday (7 is NOT allowed).
Field syntax: '*', a number, a range 'a-b', a comma-separated list of those, and steps '*/n' or 'a-b/n' (n >= 1; '*/n' counts from the
field's minimum: 0 for minute/hour/day-of-week, 1 for day-of-month/month; 'a-b/n' means a, a+n, ... <= b).
Day matching rule (standard cron): if both day-of-month and day-of-week fields are restricted (their text is not exactly '*'),
a day matches when EITHER of them matches; if one of them is exactly '*', only the other one is applied.
Invalid expressions (wrong field count, value out of range, bad syntax, step 0, reversed range) raise ValueError.
If nothing matches within 8 years after 'after' (for example '0 0 30 2 *') raise ValueError.
Example: next_run('*/15 9-17 * * 1-5', datetime(2024,3,8,17,50)) == datetime(2024,3,11,9,0).`,
  `
from datetime import datetime
def _raises(expr, after=None):
    try:
        next_run(expr, after or datetime(2024, 1, 1))
    except ValueError:
        return
    except Exception as e:
        raise AssertionError('wrong exception %r for %r' % (e, expr))
    raise AssertionError('no error for %r' % (expr,))
@test
def t_weekday_window_rolls_to_monday():
    assert next_run('*/15 9-17 * * 1-5', datetime(2024, 3, 8, 17, 50)) == datetime(2024, 3, 11, 9, 0)
@test
def t_every_15_with_seconds():
    assert next_run('*/15 * * * *', datetime(2024, 1, 1, 10, 7, 30)) == datetime(2024, 1, 1, 10, 15)
@test
def t_strictly_after():
    assert next_run('30 10 * * *', datetime(2024, 1, 1, 10, 30)) == datetime(2024, 1, 2, 10, 30)
    assert next_run('30 10 * * *', datetime(2024, 1, 1, 10, 29, 59)) == datetime(2024, 1, 1, 10, 30)
@test
def t_leap_day():
    assert next_run('0 0 29 2 *', datetime(2023, 1, 1)) == datetime(2024, 2, 29, 0, 0)
@test
def t_dom_or_dow():
    assert next_run('0 12 1 * 1', datetime(2024, 5, 1, 12, 0)) == datetime(2024, 5, 6, 12, 0)
@test
def t_list_fields():
    assert next_run('0 0 1,15 * *', datetime(2024, 1, 20)) == datetime(2024, 2, 1, 0, 0)
@test
def t_sunday_is_zero():
    assert next_run('5 4 * * 0', datetime(2024, 3, 8, 0, 0)) == datetime(2024, 3, 10, 4, 5)
@test
def t_range_step():
    assert next_run('0 9-17/4 * * *', datetime(2024, 1, 1, 0, 0)) == datetime(2024, 1, 1, 9, 0)
    assert next_run('0 9-17/4 * * *', datetime(2024, 1, 1, 9, 0)) == datetime(2024, 1, 1, 13, 0)
@test
def t_year_rollover():
    assert next_run('59 23 31 12 *', datetime(2024, 12, 31, 23, 59)) == datetime(2025, 12, 31, 23, 59)
@test
def t_dom_star_step_starts_at_one():
    assert next_run('0 0 */10 * *', datetime(2024, 1, 12)) == datetime(2024, 1, 21, 0, 0)
    assert next_run('0 0 */10 * *', datetime(2024, 1, 31, 0, 0)) == datetime(2024, 2, 1, 0, 0)
@test
def t_never_matches():
    _raises('0 0 30 2 *')
@test
def t_invalid():
    for e in ['* * * *', '* * * * * *', '60 * * * *', '* 24 * * *', '*/0 * * * *', 'a * * * *', '* * 0 * *', '* * * 13 *', '5-3 * * * *', '* * * * 7', '', '1- * * * *']:
        _raises(e)
`,
  `from datetime import datetime, timedelta
def _field(txt, lo, hi):
    vals = set()
    for part in txt.split(','):
        step = 1
        if '/' in part:
            part, st = part.split('/', 1)
            if not st.isdigit() or int(st) < 1:
                raise ValueError('step')
            step = int(st)
        if part == '*':
            a, b = lo, hi
        elif '-' in part:
            x, y = part.split('-', 1)
            if not (x.isdigit() and y.isdigit()):
                raise ValueError('range')
            a, b = int(x), int(y)
        elif part.isdigit():
            a = b = int(part)
        else:
            raise ValueError('syntax')
        if a < lo or b > hi or a > b:
            raise ValueError('range')
        vals.update(range(a, b + 1, step))
    return vals
def next_run(expr, after):
    f = expr.split()
    if len(f) != 5:
        raise ValueError('fields')
    mi = sorted(_field(f[0], 0, 59)); ho = sorted(_field(f[1], 0, 23)); dom = _field(f[2], 1, 31)
    mo = _field(f[3], 1, 12); dw = _field(f[4], 0, 6)
    dom_star = f[2] == '*'; dow_star = f[4] == '*'
    t = after.replace(second=0, microsecond=0) + timedelta(minutes=1)
    day = t.replace(hour=0, minute=0)
    for _ in range(8 * 366 + 2):
        dm = day.day in dom; wm = ((day.weekday() + 1) % 7) in dw
        ok = (dm or wm) if (not dom_star and not dow_star) else (dm and wm)
        if day.month in mo and ok:
            for h in ho:
                for m in mi:
                    c = day.replace(hour=h, minute=m)
                    if c >= t:
                        return c
        day += timedelta(days=1)
    raise ValueError('never')
`);

for (const t of tasks) {
  t.maxTokens = 32000;
  t.grade = (r) => {
    const code = extractCode(r.content);
    if (!r.content.trim()) return { score: 0, detail: r.finish === 'length' ? 'truncated (no answer produced)' : 'empty answer' };
    const res = runPythonTests(code, t.tests);
    if (res.error) return { score: 0, detail: `sandbox: ${res.error}` };
    const score = res.total ? res.passed / res.total : 0;
    return { score, pass: res.passed === res.total, detail: `${res.passed}/${res.total}` + (res.failures.length ? ` — ${res.failures[0]}` : '') };
  };
}

export default tasks;
