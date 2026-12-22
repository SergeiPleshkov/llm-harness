// Harder code tasks, for comparing two models that both score near 100% on the default suites.
// Most hidden tests compare the answer with a slow but obviously correct oracle on random input, and limit the run time.
import { extractCode, runPythonTests } from '../lib/util.mjs';

const FOOTER = '\n\nUse only the Python standard library. Reply with a single ```python code block containing the complete code. Do not include tests or a demo.';

const tasks = [];
function add(id, title, prompt, tests, ref) { tasks.push({ id, suite: 'hard', title, prompt: prompt + FOOTER, tests, ref }); }

add('hard_regex', 'regular expression matcher',
  `Write a Python function full_match(pattern, text) that returns True if the whole text matches the regular expression, else False.
Do not import re or any other module that matches patterns.
Syntax, with the same meaning as in Python's re.fullmatch:
literals; . (any character except newline); character classes [abc], [a-z0-9], [^a-z] (a ']' never appears inside a class, a '-' at
the start or end of a class is literal); groups ( ) and alternation | (an alternative may be empty); the quantifiers * + ?
and {m}, {m,}, {m,n} on a character, a class or a group; a backslash makes the next character literal, also inside a class.
The pattern is always valid. A quantified group may match the empty string, e.g. (a*)*.
The running time must stay polynomial: full_match('(a|a)*b', 'a' * 2000) and full_match('(a*)*b', 'a' * 2000) must each finish within 2 seconds.`,
  `
import re as _re, random, time
def _same(p, s):
    want = _re.fullmatch(p, s) is not None
    assert full_match(p, s) is want, (p, s, want)
@test
def t_no_re():
    src = open('solution.py', encoding='utf-8').read()
    assert not _re.search(r'^\\s*(import|from)\\s+(re|fnmatch|sre_\\w+|regex)\\b', src, _re.M)
@test
def t_basic():
    for p, s in [('abc', 'abc'), ('abc', 'ab'), ('a.c', 'a\\nc'), ('', ''), ('', 'a'), ('a|b|', ''), ('(a|bc)*d', 'abcad'), ('x(|y)z', 'xz')]: _same(p, s)
@test
def t_classes():
    for p in ['[a-c]+', '[^a-c]+', '[-a]+', '[a-]+', '[a\\\\-z]+', '[.*]+', '[\\\\\\\\x]+', '[^-]']:
        for s in ['abc', 'xyz', '-a-', 'a-z', 'b', '.*.', '\\\\x', '-', '\\n']: _same(p, s)
@test
def t_escapes():
    for p, s in [('a\\\\.b', 'a.b'), ('a\\\\.b', 'axb'), ('\\\\(\\\\)', '()'), ('\\\\\\\\', '\\\\'), ('a\\\\{2\\\\}', 'a{2}'), ('\\\\|', '|')]: _same(p, s)
@test
def t_counts():
    for p in ['a{3}', 'a{2,}', 'a{1,3}', '(ab){2}', '(a|b){0,2}', 'a{0}', '(a{2}){2,3}', '(a?){3}b']:
        for n in range(8):
            _same(p, 'a' * n); _same(p, 'ab' * n); _same(p, 'a' * n + 'b')
@test
def t_random():
    r = random.Random(5)
    def gen(d):
        k = r.random()
        if d == 0 or k < .3: return r.choice(['a', 'b', '.', '[ab]', '[^a]', 'c'])
        if k < .55: return gen(d - 1) + gen(d - 1)
        if k < .75: return '(' + gen(d - 1) + '|' + gen(d - 1) + ')'
        return '(' + gen(d - 1) + ')' + r.choice(['*', '+', '?', '{2}', '{1,2}', '{0,1}', '{1,}'])
    for _ in range(1500):
        p = gen(4)
        for _ in range(4): _same(p, ''.join(r.choice('abc') for _ in range(r.randint(0, 6))))
@test
def t_time():
    for p in ['(a|a)*b', '(a*)*b', '(a|aa)+b']:
        t = time.time(); assert full_match(p, 'a' * 2000) is False; assert time.time() - t < 4
        assert full_match(p, 'a' * 2000 + 'b') is True
`,
  `def full_match(pattern, text):
    trans, eps = [], []
    def new():
        trans.append(None); eps.append([]); return len(eps) - 1
    n = len(pattern)
    pos = 0
    def alt():
        nonlocal pos
        items = [seq()]
        while pos < n and pattern[pos] == '|':
            pos += 1; items.append(seq())
        return ('alt', items)
    def seq():
        nonlocal pos
        out = []
        while pos < n and pattern[pos] not in '|)':
            node = atom()
            while pos < n and pattern[pos] in '*+?{':
                c = pattern[pos]
                if c == '{':
                    end = pattern.index('}', pos)
                    a, sep, b = pattern[pos + 1:end].partition(',')
                    lo = int(a or 0); hi = lo if not sep else (int(b) if b else None)
                    pos = end + 1
                else:
                    lo, hi = {'*': (0, None), '+': (1, None), '?': (0, 1)}[c]; pos += 1
                node = ('rep', node, lo, hi)
            out.append(node)
        return ('seq', out)
    def atom():
        nonlocal pos
        c = pattern[pos]; pos += 1
        if c == '(':
            x = alt(); pos += 1; return x
        if c == '.': return ('ch', lambda t: t != '\\n')
        if c == '\\\\':
            d = pattern[pos]; pos += 1; return ('ch', lambda t: t == d)
        if c == '[':
            neg = pattern[pos] == '^'
            if neg: pos += 1
            toks = []
            while pattern[pos] != ']':
                if pattern[pos] == '\\\\': toks.append((pattern[pos + 1], True)); pos += 2
                else: toks.append((pattern[pos], False)); pos += 1
            pos += 1
            rs = []; i = 0
            while i < len(toks):
                if i + 2 < len(toks) and toks[i + 1] == ('-', False): rs.append((toks[i][0], toks[i + 2][0])); i += 3
                else: rs.append((toks[i][0], toks[i][0])); i += 1
            return ('ch', lambda t: any(a <= t <= b for a, b in rs) != neg)
        return ('ch', lambda t: t == c)
    def build(x, s):
        if x[0] == 'ch':
            e = new(); trans[s] = (x[1], e); return e
        if x[0] == 'seq':
            for y in x[1]:
                m = new(); eps[s].append(m); s = build(y, m)
            e = new(); eps[s].append(e); return e
        if x[0] == 'alt':
            e = new()
            for y in x[1]:
                m = new(); eps[s].append(m); eps[build(y, m)].append(e)
            return e
        _, y, lo, hi = x
        for _ in range(lo):
            m = new(); eps[s].append(m); s = build(y, m)
        e = new()
        if hi is None:
            l = new(); eps[s].append(l); m = new(); eps[l] += [m, e]; eps[build(y, m)].append(l)
        else:
            eps[s].append(e)
            for _ in range(hi - lo):
                m = new(); eps[s].append(m); s = build(y, m); eps[s].append(e)
        return e
    tree = alt(); start = new(); final = build(tree, start)
    def close(st):
        seen = set(st); stack = list(st)
        while stack:
            for t in eps[stack.pop()]:
                if t not in seen: seen.add(t); stack.append(t)
        return seen
    cur = close({start})
    for ch in text:
        cur = close({trans[s][1] for s in cur if trans[s] and trans[s][0](ch)})
        if not cur: return False
    return final in cur
`);

add('hard_sheet', 'spreadsheet with formulas, errors and cycles',
  `Write a Python class Sheet with two methods: set(ref, text) and get(ref). ref is like 'A1' or 'AB12' (upper case).
set stores a cell. text '' clears the cell. Text that starts with '=' is a formula. Text that is a decimal integer or decimal number
('12', '-3', '4.5') is a number. Anything else is a string.
get returns the current value: 0 for an empty cell, a number, a string, or for errors one of the strings '#CYCLE!', '#DIV/0!', '#VALUE!', '#PARSE!'.
Formula grammar: + - * / with the usual precedence and left associativity, unary minus (binds tighter than * and /, may be repeated),
parentheses, unsigned decimal numbers, cell references, and the functions SUM, MIN, MAX, COUNT, IF. Function names are upper case. Spaces are allowed between tokens.
SUM, MIN, MAX and COUNT take one or more arguments separated by commas; an argument is an expression or a range such as A1:B3 (the corners may be
given in any order). Inside ranges, empty cells and strings are skipped; COUNT counts the numbers. MIN or MAX without any number gives 0.
A range is only allowed directly as an argument of those four functions. IF(cond, a, b) takes exactly three expressions, returns a if cond is not 0, else b, and evaluates only the chosen branch.
Errors: a formula that does not follow the grammar gives '#PARSE!'. Using a string as an operand of an operator, as a direct (non-range) argument of SUM/MIN/MAX/COUNT or as
the condition of IF gives '#VALUE!'. Division by zero gives '#DIV/0!'. A formula that evaluates a cell with an error gives that same error, also from
inside a range; if several apply, the first one in evaluation order (left to right, ranges row by row) wins. Both operands of an operator are evaluated before it is applied.
A cell whose evaluation needs its own value gives '#CYCLE!', and so do all cells on the cycle and all cells that evaluate them.
A plain reference formula '=A1' returns the referenced value, also when it is a string. '/' is true division.
A chain of 5000 cells, each '=<previous cell>+1', must work, and values must be up to date after every set. Reading all cells of a 60-cell chain in which every cell is '=<prev>+<prev>' must be fast.`,
  `
import time
def S(**kw):
    s = Sheet()
    for k, v in kw.items(): s.set(k, v)
    return s
@test
def t_values():
    s = S(A1='12', A2='-3', A3='4.5', A4='hello', A5='1e5', A6='--1')
    assert [s.get('A%d' % i) for i in range(1, 8)] == [12, -3, 4.5, 'hello', '1e5', '--1', 0]
@test
def t_arith():
    for f, v in [('=1+2*3', 7), ('=(1+2)*3', 9), ('=10-4-3', 3), ('=16/4/2', 2), ('=-2*-3', 6), ('=--2', 2), ('= 1 + 2 ', 3), ('=2--2', 4), ('=1.5*2', 3), ('=-(1+2)', -3)]:
        assert S(A1=f).get('A1') == v, f
@test
def t_refs_update():
    s = S(A1='1', B1='=A1+1', C1='=B1*2')
    assert s.get('C1') == 4
    s.set('A1', '5'); assert s.get('C1') == 12
    s.set('B1', ''); assert s.get('C1') == 0
    s.set('A1', 'x'); s.set('B1', '=A1'); assert s.get('B1') == 'x' and s.get('C1') == '#VALUE!'
@test
def t_functions():
    s = S(A1='1', A2='2', A3='x', B1='10', B3='-4', AA1='7')
    for f, v in [('=SUM(A1:B3)', 9), ('=SUM(B3:A1)', 9), ('=SUM(A3:B1)', 9), ('=COUNT(A1:B3)', 4), ('=MIN(A1:B3)', -4), ('=MAX(A1:B3, 99)', 99), ('=MIN(A3:A3)', 0), ('=SUM(1,2,A1:A2)', 6), ('=SUM(Z1:AA1)', 7), ('=COUNT(1,D1,A1:A3)', 4), ('=SUM( A1 : A2 )', 3)]:
        s.set('E9', f); assert s.get('E9') == v, (f, s.get('E9'))
@test
def t_parse_errors():
    s = S(A1='1')
    for f in ['=', '=1+', '=(1', '=1 2', '=A1:A2', '=SUM()', '=SUM(A1:A2+1)', '=FOO(1)', '=IF(1,2)', '=IF(1,2,3,4)', '=IF(A1:A2,1,2)', '=1..2', '=A', '=sum(1)', '=+1', '=SUM(1,)', '=a1', '=A1B', '=1)', '=SUM', '=A 1']:
        s.set('B1', f); assert s.get('B1') == '#PARSE!', (f, s.get('B1'))
@test
def t_error_order():
    s = S(A1='=1/0', A2='x', A3='=1+', B1='=A3+A1', B2='=A1+A3', B3='=A2+A1', B4='=SUM(A1:A3)', B5='=SUM(A3:A3,A1)', B6='=A2*2', B7='=SUM(A2)', B8='=IF(A2,1,2)', B9='=-A2')
    assert [s.get('B%d' % i) for i in range(1, 10)] == ['#PARSE!', '#DIV/0!', '#DIV/0!', '#DIV/0!', '#PARSE!', '#VALUE!', '#VALUE!', '#VALUE!', '#VALUE!']
@test
def t_error_text_is_not_an_error():
    s = S(A1='#DIV/0!', B1='=SUM(A1:A2)', B2='=A1+1')
    assert s.get('B1') == 0 and s.get('B2') == '#VALUE!'
@test
def t_lazy_if():
    s = S(A1='0', B1='=IF(A1,1/0,5)', B2='=IF(A1,B2,7)', B3='=IF(1/0,1,2)', B4="=IF(A1-1,A5,1/0)", A5='text')
    assert [s.get('B%d' % i) for i in range(1, 5)] == [5, 7, '#DIV/0!', 'text']
    s.set('A1', '1'); assert s.get('B1') == '#DIV/0!' and s.get('B2') == '#CYCLE!'
@test
def t_cycles():
    s = S(A1='=B1', B1='=C1+1', C1='=A1', D1='=C1*2', E1='=SUM(E1:E3)', F1='=1')
    for order in ['ABCD', 'DCBA', 'CADB']:
        for c in order: assert s.get(c + '1') == '#CYCLE!', c
    assert s.get('E1') == '#CYCLE!' and s.get('F1') == 1
    s.set('C1', '4'); assert s.get('A1') == 5 and s.get('D1') == 8
@test
def t_deep_chain():
    s = Sheet(); s.set('A1', '1')
    for i in range(2, 5001): s.set('A%d' % i, '=A%d+1' % (i - 1))
    t = time.time(); assert s.get('A5000') == 5000; s.set('A1', '2'); assert s.get('A5000') == 5001; assert time.time() - t < 5
@test
def t_doubling():
    s = Sheet(); s.set('A1', '1')
    for i in range(2, 61): s.set('A%d' % i, '=A%d+A%d' % (i - 1, i - 1))
    t = time.time(); assert [s.get('A%d' % i) for i in range(1, 61)] == [2 ** i for i in range(60)]; assert time.time() - t < 3
`,
  `import re
class _Err(Exception): pass
_num = re.compile(r'-?\\d+(\\.\\d+)?$')
_tok = re.compile(r'\\s*(?:(\\d+(?:\\.\\d+)?)|([A-Z]+[1-9]\\d*)|(SUM|MIN|MAX|COUNT|IF)|([-+*/(),:]))')
def _col(s):
    n = 0
    for c in s: n = n * 26 + ord(c) - 64
    return n
def _name(n):
    s = ''
    while n: n, r = divmod(n - 1, 26); s = chr(65 + r) + s
    return s
class _P:
    def __init__(self, s):
        self.t = []; i = 0; s = s.rstrip()
        while i < len(s):
            m = _tok.match(s, i)
            if not m: raise _Err('#PARSE!')
            i = m.end()
            if i < len(s) and s[i].isalnum() and s[i-1].isalnum(): raise _Err('#PARSE!')
            self.t.append((m.lastindex, m.group(m.lastindex)))
        self.i = 0
    def peek(self): return self.t[self.i] if self.i < len(self.t) else (0, '')
    def next(self): x = self.peek(); self.i += 1; return x
    def need(self, v):
        if self.next() != (4, v): raise _Err('#PARSE!')
    def top(self):
        e = self.expr()
        if self.i != len(self.t): raise _Err('#PARSE!')
        return e
    def expr(self):
        a = self.term()
        while self.peek() in ((4, '+'), (4, '-')): o = self.next()[1]; a = ('op', o, a, self.term())
        return a
    def term(self):
        a = self.un()
        while self.peek() in ((4, '*'), (4, '/')): o = self.next()[1]; a = ('op', o, a, self.un())
        return a
    def un(self):
        if self.peek() == (4, '-'): self.next(); return ('neg', self.un())
        k, v = self.next()
        if k == 1: return ('n', float(v) if '.' in v else int(v))
        if k == 2: return ('ref', v)
        if k == 3:
            self.need('('); args = [self.arg(v != 'IF')]
            while self.peek() == (4, ','): self.next(); args.append(self.arg(v != 'IF'))
            self.need(')')
            if v == 'IF' and len(args) != 3: raise _Err('#PARSE!')
            return ('fn', v, args)
        if (k, v) == (4, '('): e = self.expr(); self.need(')'); return e
        raise _Err('#PARSE!')
    def arg(self, rng):
        if rng and self.peek()[0] == 2 and self.i + 1 < len(self.t) and self.t[self.i + 1] == (4, ':'):
            a = self.next()[1]; self.next(); k, b = self.next()
            if k != 2: raise _Err('#PARSE!')
            pa, pb = (re.match(r'([A-Z]+)(\\d+)', x).groups() for x in (a, b))
            c = sorted((_col(pa[0]), _col(pb[0]))); r = sorted((int(pa[1]), int(pb[1])))
            return ('rng', [_name(x) + str(y) for y in range(r[0], r[1] + 1) for x in range(c[0], c[1] + 1)])
        return self.expr()
class Sheet:
    def __init__(self): self.c = {}; self.v = {}
    def set(self, ref, text):
        self.v = {}
        if text == '': self.c.pop(ref, None); return
        if text[0] == '=':
            try: self.c[ref] = ('f', _P(text[1:]).top())
            except _Err as e: self.c[ref] = ('e', str(e))
        elif _num.match(text): self.c[ref] = ('v', float(text) if '.' in text else int(text))
        else: self.c[ref] = ('v', text)
    # every evaluator is a generator that yields the cells it needs; get() runs them on an explicit stack
    def ev(self, x):
        k = x[0]
        if k == 'n': return x[1]
        if k == 'ref':
            e, v = yield x[1]
            if e: raise _Err(v)
            return v
        def num(y):
            v = yield from self.ev(y)
            return v
        def chk(v):
            if isinstance(v, str): raise _Err('#VALUE!')
            return v
        if k == 'neg': return -chk((yield from num(x[1])))
        if k == 'op':
            a = yield from num(x[2]); b = yield from num(x[3]); chk(a); chk(b)
            if x[1] == '+': return a + b
            if x[1] == '-': return a - b
            if x[1] == '*': return a * b
            if b == 0: raise _Err('#DIV/0!')
            return a / b
        f, args = x[1], x[2]
        if f == 'IF':
            c = chk((yield from num(args[0])))
            return (yield from num(args[1] if c != 0 else args[2]))
        vals = []
        for a in args:
            if a[0] == 'rng':
                for r in a[1]:
                    if r not in self.c: continue
                    e, v = yield r
                    if e: raise _Err(v)
                    if not isinstance(v, str): vals.append(v)
            else: vals.append(chk((yield from num(a))))
        if f == 'SUM': return sum(vals)
        if f == 'COUNT': return len(vals)
        return (min if f == 'MIN' else max)(vals) if vals else 0
    def get(self, ref):
        if ref not in self.v: self.run(ref)
        return self.v[ref][1]
    def start(self, ref):
        c = self.c.get(ref)
        if c is None: self.v[ref] = (False, 0)
        elif c[0] == 'v': self.v[ref] = (False, c[1])
        elif c[0] == 'e': self.v[ref] = (True, c[1])
        else: return self.ev(c[1])
    def run(self, ref):
        g = self.start(ref)
        if g is None: return
        stack = [(ref, g)]; on = {ref: 0}; send = None; cyc = -1
        while stack:
            r, g = stack[-1]
            try: want = g.send(send)
            except StopIteration as e: res = (False, e.value)
            except _Err as e: res = (True, str(e))
            else:
                if want in self.v: send = self.v[want]; continue
                if want in on:
                    for q, _ in stack: self.v[q] = (True, '#CYCLE!')
                    return
                g2 = self.start(want)
                if g2 is None: send = self.v[want]; continue
                on[want] = len(stack); stack.append((want, g2)); send = None; continue
            self.v[r] = res; stack.pop(); del on[r]; send = res
`);

add('hard_cron', 'next time of a cron expression',
  `Write a Python function next_run(expr, after) that returns the first datetime strictly later than the naive datetime after (seconds and microseconds of the
result are 0) that matches the cron expression, or None if there is none within 30 years.
expr has five fields separated by white space: minute 0-59, hour 0-23, day of month 1-31, month 1-12 or JAN-DEC, day of week 0-7 or SUN-SAT (0 and 7 are both Sunday).
Names are case-insensitive. A field is a comma-separated list of items; an item is *, a value or a range a-b, each with an optional step /n (n >= 1). A single value with a step, 'a/n', means from a to the maximum of the field.
A range may not wrap around (a <= b, where 7 counts as 7: '5-7' is Friday to Sunday).
Extra forms for day of month: L (last day of the month) and LW (last weekday, Monday to Friday, of the month) and <n>W, the weekday nearest to day n within the same month (if day n is a Saturday, use the Friday before, or the
Monday after when the Friday is in the previous month; if it is a Sunday, use the Monday after, or the Friday before when the Monday is in the next month; if the month has no day n, no match).
Extra forms for day of week: <d>#<k>, the k-th (1-5) weekday d of the month, and <d>L, the last weekday d of the month; d is a number or a name.
The extra forms are allowed as list items, without a step or range.
If both the day of month and the day of week field do not start with '*', a day matches when either of them matches; otherwise both must match.
Raise ValueError for an invalid expression: wrong number of fields, values out of range, step 0, empty list items, unknown names.
Calls must be fast: '0 0 29 2 *' and impossible dates such as '0 0 31 2 *' must finish within 0.5 seconds.`,
  `
import time, random, calendar
from datetime import datetime as D, timedelta as TD
def eq(e, a, w):
    g = next_run(e, a); assert g == w, (e, a, g, w)
A = D(2026, 12, 22, 4, 30, 15)
@test
def t_simple():
    eq('* * * * *', A, D(2026,12,22,4,31)); eq('30 4 * * *', D(2026,12,22,4,30), D(2026,12,23,4,30)); eq('30 4 * * *', D(2026,12,22,4,29,59,5), D(2026,12,22,4,30))
    eq('*/15 9-17 * * MON-FRI', A, D(2026,12,22,9,0)); eq('5/20 * * * *', A, D(2026,12,22,4,45)); eq('0 0 1 jan *', A, D(2027,1,1))
@test
def t_day_or():
    eq('0 0 13 * FRI', A, D(2026,12,25)); eq('0 0 */2 * 1', A, D(2027,1,11)); eq('0 0 1-31 * 1', A, D(2026,12,23)); eq('0 0 25 * *', A, D(2026,12,25)); eq('0 0 13 * */5', A, D(2027,6,13))
@test
def t_sunday():
    for f in ['0', '7', 'SUN', 'sun', '6-7']: assert next_run('0 0 * * ' + f, A) == (D(2026,12,26) if f == '6-7' else D(2026,12,27)), f
    eq('0 0 * * 5-7/2', A, D(2026,12,25)); eq('0 0 * * 5-7/2', D(2026,12,25), D(2026,12,27))
@test
def t_last():
    eq('0 0 L * *', D(2027,2,1), D(2027,2,28)); eq('0 0 L 2 *', D(2027,3,1), D(2028,2,29)); eq('0 0 LW * *', D(2027,1,1), D(2027,1,29)); eq('0 0 LW * *', D(2027,1,29), D(2027,2,26))
    eq('0 0 1,L * *', D(2027,1,2), D(2027,1,31))
@test
def t_nearest():
    eq('0 0 15W * *', D(2027,5,1), D(2027,5,14)); eq('0 0 1W * *', D(2027,4,30), D(2027,5,3)); eq('0 0 15W 8 *', D(2027,1,1), D(2027,8,16)); eq('0 0 31W * *', D(2027,1,1), D(2027,1,29)); eq('0 0 31W * *', D(2027,1,29), D(2027,3,31)); eq('0 0 30W 5 *', D(2027,1,1), D(2027,5,31)); eq('0 0 28W 2 *', D(2027,1,1), D(2027,2,26))
@test
def t_nth():
    eq('0 0 * * FRI#2', D(2027,1,1), D(2027,1,8)); eq('0 0 * * 1#5', D(2027,1,1), D(2027,3,29)); eq('0 0 * * 5L', D(2027,1,1), D(2027,1,29)); eq('0 0 * * monL', D(2027,1,26), D(2027,2,22)); eq('0 0 * * 7#1', D(2027,1,1), D(2027,1,3))
    eq('0 0 10 * 1#1', D(2027,1,5), D(2027,1,10))
@test
def t_random_against_brute_force():
    r = random.Random(3)
    def ok(e, d):
        f = e.split()
        def m(s, v, lo, hi):
            for it in s.split(','):
                b, _, st = it.partition('/')
                a, z = (lo, hi) if b == '*' else (int(b.split('-')[0]), int(b.split('-')[-1]))
                if st and b != '*' and '-' not in b: z = hi
                if v in range(a, z + 1, int(st or 1)): return True
            return False
        w = d.isoweekday() % 7
        dm, dw = m(f[2], d.day, 1, 31), (m(f[4], w, 0, 7) or (w == 0 and m(f[4], 7, 0, 7) and f[4][0] != '*'))
        day = (dm or dw) if f[2][0] != '*' and f[4][0] != '*' else (dm and dw)
        return m(f[0], d.minute, 0, 59) and m(f[1], d.hour, 0, 23) and m(f[3], d.month, 1, 12) and day
    def fld(lo, hi):
        k = r.random(); a = r.randint(lo, hi); b = r.randint(a, hi)
        return '*' if k < .35 else str(a) if k < .55 else '%d-%d' % (a, b) if k < .7 else '%d-%d/%d' % (a, b, r.randint(1, 4)) if k < .85 else '%d,%d' % (a, b)
    for _ in range(60):
        e = '%s %s %s * %s' % (r.choice(['0', '7,30', '*/20']), fld(0, 23), fld(1, 28), fld(0, 6))
        s = D(2026, r.randint(1, 12), r.randint(1, 28), r.randint(0, 23), r.randint(0, 59))
        d = s + TD(minutes=1)
        for _ in range(60 * 24 * 40):
            if ok(e, d): break
            d += TD(minutes=1)
        else: continue
        eq(e, s, d)
@test
def t_rare_fast():
    t = time.time(); eq('0 0 29 2 *', D(2096,3,1), D(2104,2,29)); assert next_run('0 0 31 2 *', A) is None; assert next_run('59 23 30 2 *', A) is None; assert time.time() - t < 2
@test
def t_invalid():
    for e in ['', '* * * *', '* * * * * *', '60 * * * *', '* 24 * * *', '* * 0 * *', '* * 32 * *', '* * * 13 *', '* * * 0 *', '* * * * 8', '*/0 * * * *', '1,,2 * * * *', ',1 * * * *', '5-3 * * * *', '* * * FOO *', '* * * * 1#6', '* * * * 1#0', 'a * * * *', '-1 * * * *', '* * 0W * *', '* * 32W * *', 'L * * * *', '1/ * * * *', '* * * MON *', '* * L-3 * *', '1.5 * * * *']:
        try: x = next_run(e, A)
        except ValueError: continue
        raise AssertionError('no ValueError for %r: %r' % (e, x))
`,
  `import calendar
from datetime import datetime, timedelta, date
_M = {n: i + 1 for i, n in enumerate('JAN FEB MAR APR MAY JUN JUL AUG SEP OCT NOV DEC'.split())}
_W = {n: i for i, n in enumerate('SUN MON TUE WED THU FRI SAT'.split())}
def _int(s, lo, hi, names):
    s = s.upper()
    if s in names: return names[s]
    if not (s.isascii() and s.isdigit()): raise ValueError(s)
    v = int(s)
    if not lo <= v <= hi: raise ValueError(s)
    return v
def _field(f, lo, hi, names, special):
    vals, extra = set(), []
    for it in f.split(','):
        if not it: raise ValueError(f)
        x = special(it.upper()) if special else None
        if x: extra.append(x); continue
        base, sl, st = it.partition('/')
        step = 1
        if sl:
            if not (st.isascii() and st.isdigit()) or int(st) < 1: raise ValueError(it)
            step = int(st)
        if base == '*': a, b = lo, hi
        elif '-' in base:
            p = base.split('-')
            if len(p) != 2: raise ValueError(it)
            a, b = (_int(q, lo, hi, names) for q in p)
            if a > b: raise ValueError(it)
        else:
            a = _int(base, lo, hi, names); b = hi if sl else a
        vals.update(range(a, b + 1, step))
    return vals, extra
def _dom(s):
    if s in ('L', 'LW'): return (s, 0)
    if s.endswith('W') : return ('W', _int(s[:-1], 1, 31, {}))
def _dow(s):
    if '#' in s:
        d, k = s.split('#', 1); return ('#', _int(d, 0, 7, _W) % 7, _int(k, 1, 5, {}))
    if s.endswith('L'): return ('L', _int(s[:-1], 0, 7, _W) % 7)
def next_run(expr, after):
    f = expr.split()
    if len(f) != 5: raise ValueError(expr)
    mi, _ = _field(f[0], 0, 59, {}, None); ho, _ = _field(f[1], 0, 23, {}, None)
    dm, dmx = _field(f[2], 1, 31, {}, _dom); mo, _ = _field(f[3], 1, 12, _M, None)
    dw, dwx = _field(f[4], 0, 7, _W, _dow)
    if f[4][0] == '*': dw.discard(7)
    dw = {x % 7 for x in dw}
    either = f[2][0] != '*' and f[4][0] != '*'
    def days(y, m):
        n = calendar.monthrange(y, m)[1]
        wd = lambda d: date(y, m, d).isoweekday() % 7
        a = {d for d in dm if d <= n}
        for k, v in dmx:
            if k == 'L': a.add(n); continue
            if k == 'LW':
                d = n
                while wd(d) in (0, 6): d -= 1
            else:
                if v > n: continue
                d = v
                if wd(d) == 6: d = d - 1 if d > 1 else d + 2
                elif wd(d) == 0: d = d + 1 if d < n else d - 2
            a.add(d)
        b = {d for d in range(1, n + 1) if wd(d) in dw}
        for x in dwx:
            c = [d for d in range(1, n + 1) if wd(d) == x[1]]
            if x[0] == 'L': b.add(c[-1])
            elif x[2] <= len(c): b.add(c[x[2] - 1])
        return sorted(a | b if either else a & b)
    y, m = after.year, after.month
    for _ in range(12 * 30 + 1):
        if m in mo:
            for d in days(y, m):
                if (y, m, d) < (after.year, after.month, after.day): continue
                for h in sorted(ho):
                    for q in sorted(mi):
                        t = datetime(y, m, d, h, q)
                        if t > after: return t
        m += 1
        if m == 13: y, m = y + 1, 1
    return None
`);

add('hard_resolver', 'dependency resolver with backtracking',
  `Write a Python function resolve(registry, wanted) that picks one version for every needed package.
registry maps a package name to a dict {version: dependencies}; a version is a string 'major.minor.patch'; dependencies is a dict {package: constraint}.
wanted is a dict {package: constraint} for the top level.
A constraint is a comma-separated list of parts that must all hold, spaces are ignored. A part is '*' or an operator (==, !=, >=, <=, >, <, ^, ~) followed by a version.
^1.2.3 means >=1.2.3 and <2.0.0; ^0.2.3 means >=0.2.3 and <0.3.0; ^0.0.3 means exactly 0.0.3. ~1.2.3 means >=1.2.3 and <1.3.0. Versions are compared numerically.
Return a dict {package: version} that contains exactly the packages reachable from wanted through the dependencies of the picked versions, with every constraint satisfied, or None if there is no solution.
Dependencies may be circular. A package that is missing from the registry makes the version that needs it unusable.
If there are several solutions, compare them package by package in alphabetical order of the names in registry: at the first package where two solutions differ, the one that has the higher version is better, and any version is better than the package being absent. Return the best one.
Tests have up to 12 packages with up to 6 versions each and limit the time to a few seconds.`,
  `
import random, itertools, time
def V(s): return tuple(map(int, s.split('.')))
def sat(v, c):
    v = V(v)
    for p in c.replace(' ', '').split(','):
        if p == '*': continue
        op = p[:2] if p[:2] in ('==', '!=', '>=', '<=') else p[0]; w = V(p[len(op):])
        if op == '^': hi = (w[0]+1,0,0) if w[0] else (0,w[1]+1,0) if w[1] else (0,0,w[2]+1); ok = w <= v < hi
        elif op == '~': ok = w <= v < (w[0], w[1]+1, 0)
        else: ok = {'==': v == w, '!=': v != w, '>=': v >= w, '<=': v <= w, '>': v > w, '<': v < w}[op]
        if not ok: return False
    return True
def valid(reg, want, sol):
    need = set(); st = [want]
    while st:
        for p, c in st.pop().items():
            if p not in sol or not sat(sol[p], c): return False
            if p not in need: need.add(p); st.append(reg[p][sol[p]])
    return need == set(sol)
def brute(reg, want):
    names = sorted(reg)
    for combo in itertools.product(*[sorted(reg[n], key=V, reverse=True) + [None] for n in names]):
        s = {n: v for n, v in zip(names, combo) if v}
        if valid(reg, want, s): return s
    return None
@test
def t_simple():
    reg = {'a': {'1.0.0': {}, '1.10.0': {}, '1.9.0': {}}, 'b': {'1.0.0': {'a': '<1.10.0'}}}
    assert resolve(reg, {'a': '*'}) == {'a': '1.10.0'}
    assert resolve(reg, {'b': '*'}) == {'a': '1.9.0', 'b': '1.0.0'}
    assert resolve(reg, {}) == {}
    assert resolve(reg, {'a': '>= 1.0.0 , < 1.9.0'}) == {'a': '1.0.0'}
    assert resolve(reg, {'zzz': '*'}) is None
@test
def t_caret_tilde():
    reg = {'a': {v: {} for v in ['0.0.3', '0.0.4', '0.2.3', '0.2.9', '0.3.0', '1.2.3', '1.2.9', '1.9.0', '2.0.0']}}
    for c, v in [('^0.0.3', '0.0.3'), ('^0.2.3', '0.2.9'), ('^1.2.3', '1.9.0'), ('~1.2.3', '1.2.9'), ('~0.2.0', '0.2.9'), ('^0.0.0', None), ('!=2.0.0', '1.9.0'), ('>2.0.0', None)]:
        r = resolve(reg, {'a': c}); assert r == (v and {'a': v}), (c, r)
@test
def t_backtrack():
    reg = {'a': {'2.0.0': {'c': '^2.0.0'}, '1.0.0': {'c': '^1.0.0'}}, 'b': {'1.0.0': {'c': '<2.0.0'}}, 'c': {'1.5.0': {}, '2.0.0': {}}}
    assert resolve(reg, {'a': '*', 'b': '*'}) == {'a': '1.0.0', 'b': '1.0.0', 'c': '1.5.0'}
@test
def t_present_beats_absent():
    reg = {'a': {'1.0.0': {}}, 'b': {'2.0.0': {}, '1.0.0': {'a': '*'}}}
    assert resolve(reg, {'b': '*'}) == {'a': '1.0.0', 'b': '1.0.0'}
@test
def t_cycle_and_no_orphans():
    reg = {'a': {'1.0.0': {'b': '*'}}, 'b': {'1.0.0': {'a': '*'}}, 'c': {'1.0.0': {}}}
    assert resolve(reg, {'c': '*'}) == {'c': '1.0.0'}
    assert resolve(reg, {'a': '*'}) == {'a': '1.0.0', 'b': '1.0.0'}
@test
def t_missing_dependency():
    reg = {'a': {'2.0.0': {'nope': '*'}, '1.0.0': {}}}
    assert resolve(reg, {'a': '*'}) == {'a': '1.0.0'}
def _rand(r, n, m, p):
    names = 'abcdefghijkl'[:n]; reg = {}
    vs = ['0.1.0', '0.2.0', '1.0.0', '1.1.0', '2.0.0', '2.10.0']
    for x in names:
        reg[x] = {}
        for v in r.sample(vs, r.randint(1, m)):
            reg[x][v] = {y: r.choice(['*', '^', '>=', '<', '!=', '<=']) for y in names if y != x and r.random() < p}
            for y, o in reg[x][v].items():
                if o != '*': reg[x][v][y] = o + r.choice(vs)
    return reg, {y: '*' for y in r.sample(names, min(2, n))}
@test
def t_random_against_brute_force():
    r = random.Random(11); some = 0
    for i in range(400):
        reg, want = _rand(r, 5, 3, .3)
        b = brute(reg, want); some += b is not None
        g = resolve(reg, want); assert g == b, (reg, want, g, b)
    assert some > 50
@test
def t_large():
    r = random.Random(4); t = time.time()
    for i in range(12):
        reg, want = _rand(r, 12, 6, .2)
        g = resolve(reg, want); assert g is None or valid(reg, want, g)
    assert time.time() - t < 20
`,
  `def resolve(registry, wanted):
    V = lambda s: tuple(int(x) for x in s.split('.'))
    cache = {}
    def ok(v, c):
        k = (v, c)
        if k not in cache: cache[k] = chk(V(v), c)
        return cache[k]
    def chk(v, c):
        for p in c.replace(' ', '').split(','):
            if p in ('*', ''): continue
            op = p[:2] if p[:2] in ('==', '!=', '>=', '<=') else p[0]
            w = V(p[len(op):])
            if op == '^':
                hi = (w[0] + 1, 0, 0) if w[0] else (0, w[1] + 1, 0) if w[1] else (0, 0, w[2] + 1)
                r = w <= v < hi
            elif op == '~': r = w <= v < (w[0], w[1] + 1, 0)
            else: r = {'==': v == w, '!=': v != w, '>=': v >= w, '<=': v <= w, '>': v > w, '<': v < w}[op]
            if not r: return False
        return True
    names = sorted(registry)
    vers = {n: sorted(registry[n], key=V, reverse=True) for n in names}
    def feasible(fixed):
        # fixed: name -> version or None (absent); find any completion where everything needed is consistent
        # and every fixed present package is reachable
        def search(sol, cons):
            todo = [p for p in cons if p not in sol]
            if not todo: 
                return all(n in sol for n, v in fixed.items() if v)
            p = min(todo, key=lambda q: len(opts(q, cons)))
            for v in opts(p, cons):
                c2 = dict(cons); good = True
                for q, c in registry[p][v].items():
                    if q not in registry or fixed.get(q, 1) is None: good = False; break
                    c2[q] = c2.get(q, ()) + (c,)
                    w = v if q == p else sol.get(q)
                    if w and not ok(w, c): good = False; break
                if good and all(q in sol or q == p or opts(q, c2) for q in registry[p][v]):
                    sol[p] = v
                    if search(sol, c2): return True
                    del sol[p]
            return False
        def opts(q, cons):
            if q not in registry: return []
            if q in fixed:
                if fixed[q] is None: return []
                cand = [fixed[q]]
            else: cand = vers[q]
            return [v for v in cand if all(ok(v, c) for c in cons[q])]
        return search({}, {p: (c,) for p, c in wanted.items()})
    if not feasible({}): return None
    fixed = {}
    for n in names:
        for v in vers[n] + [None]:
            fixed[n] = v
            if feasible(fixed): break
    return {n: v for n, v in fixed.items() if v}
`);

add('hard_lisp', 'small Lisp with closures and tail calls',
  `Write a Python function run(source) that evaluates a program in a small Lisp and returns the value of its last expression.
Tokens: ( ) ' integers (optional leading -), #t, #f, strings in double quotes with the escapes \\" \\\\ \\n, symbols (anything else without white space, parentheses, quotes or ;). ; starts a comment until the end of the line.
Values: Python int, bool, str; lists are Python lists; functions are opaque; a quoted symbol evaluates to a str with its name.
Special forms: (quote x) and 'x; (if c a) and (if c a b), without b the value of a false if is []; (define name expr) and (define (name args...) body...); (set! name expr) changes the nearest existing binding, NameError if there is none;
(lambda (args...) body...); (let ((name expr)...) body...); (begin e...); (and e...), (or e...) with short circuit returning the last evaluated value ((and) is #t, (or) is #f); (cond (test e...)... (else e...)), value [] if nothing matches.
define returns []. set! returns []. Only #f counts as false; 0 and the empty list count as true. A body with several expressions returns the last. define inside a body makes a local binding.
Built-in functions: + * (any number of arguments), - (one or more; one negates), quotient and remainder (truncate toward zero, the remainder has the sign of the dividend, ZeroDivisionError for 0), = < > <= >= (two or more arguments, chained), not, list, cons, car, cdr, null?, length, append (any number of lists), map (function and one list), apply (function and list).
Built-ins are ordinary values: they can be passed, shadowed and redefined. Lists are never mutated.
Errors: unbound name NameError, wrong number of arguments for a lambda TypeError, unbalanced parentheses or an unterminated string SyntaxError, calling something that is not a function TypeError.
Tail calls must not grow the stack: a loop of 200000 iterations through if, cond, begin, let, and, or, also between two mutually recursive functions, must work. Ordinary (non-tail) recursion must work at least 20000 levels deep, so do not rely on Python's recursion. Do not change the recursion limit or start threads.
An empty program returns [].`,
  `
def eq(s, w):
    g = run(s); assert g == w and type(g) is type(w), (s, str(g)[:80], w)
def err(s, E):
    try: g = run(s)
    except E: return
    raise AssertionError('no %s for %s: %r' % (E.__name__, s, g))
@test
def t_atoms():
    eq('', []); eq('42', 42); eq('-7', -7); eq('#t', True); eq('"a\\\\"b\\\\n"', 'a"b\\n'); eq("'abc", 'abc'); eq("'(1 (2 x) \\"s\\" #f)", [1, [2, 'x'], 's', False]); eq('1 2 ; three\\n', 2); eq("''a", ['quote', 'a']); eq("(car '(- 1))", '-')
@test
def t_arith():
    eq('(+)', 0); eq('(*)', 1); eq('(- 5)', -5); eq('(- 10 1 2)', 7); eq('(quotient -7 2)', -3); eq('(remainder -7 2)', -1); eq('(remainder 7 -2)', 1); eq('(quotient 100000000000000000001 -3)', -33333333333333333333); eq('(< 1 2 3)', True); eq('(< 1 3 2)', False); eq('(= 2 2 2)', True)
    err('(quotient 1 0)', ZeroDivisionError)
@test
def t_truth():
    eq('(if 0 1 2)', 1); eq("(if '() 1 2)", 1); eq('(if #f 1)', []); eq('(and)', True); eq('(or)', False); eq('(and 1 2)', 2); eq('(and 1 #f (car 5))', False); eq('(or #f 3 (car 5))', 3); eq('(not 0)', False); eq('(cond (#f 1))', []); eq('(cond (#f 1) ((= 1 1) 5 6) (else 7))', 6); eq('(cond (3))', 3)
@test
def t_scope():
    eq('(define x 1) (define (f) x) (define (g x) (f)) (g 5)', 1)
    eq('(define (mk) (let ((n 0)) (lambda () (set! n (+ n 1)) n))) (define a (mk)) (define b (mk)) (a) (a) (b) (+ (* 10 (a)) (b))', 32)
    eq('(define x 1) (define (f) (define x 2) (set! x 3) x) (+ (* 10 (f)) x)', 31)
    eq('(define x 5) (let ((x 1) (y x)) (+ x y))', 6)
    eq('(define (f) (define (e? n) (if (= n 0) #t (o? (- n 1)))) (define (o? n) (if (= n 0) #f (e? (- n 1)))) (e? 10)) (f)', True)
@test
def t_builtins_are_values():
    eq("(map (lambda (x) (* x x)) '(1 2 3))", [1, 4, 9]); eq("(apply + '(1 2 3))", 6); eq("(map - '(1 2))", [-1, -2]); eq('(define (f + a) (+ a)) (f - 4)', -4); eq('(define + -) (+ 5 3)', 2); eq("((lambda (list) (list 3)) -)", -3); eq("(apply apply (list + '(1 2)))", 3); eq("(apply map (list car '((1) (2))))", [1, 2])
@test
def t_shadowed_special_values():
    eq("(define (f if) (+ if 1)) (f 2)", 3)
@test
def t_lists():
    eq("(cons 1 '(2))", [1, 2]); eq("(append '(1) '() '(2 3))", [1, 2, 3]); eq('(append)', []); eq("(length '(1 2))", 2); eq("(null? '())", True); eq("(null? 0)", False); eq("(define a '(1 2)) (define b (cons 0 a)) (cdr a) (list a b)", [[1, 2], [0, 1, 2]])
@test
def t_errors():
    err('x', NameError); err('(set! q 1)', NameError); err('((lambda (a) a))', TypeError); err('((lambda (a) a) 1 2)', TypeError); err('(1 2)', TypeError); err('("f")', TypeError); err('(+ 1', SyntaxError); err('1)', SyntaxError); err('"abc', SyntaxError); err('(let ((a 1) (b a)) b)', NameError); err("('car '(1))", TypeError)
@test
def t_tail():
    eq('(define (f n a) (if (= n 0) a (f (- n 1) (+ a 1)))) (f 200000 0)', 200000)
    eq('(define (e n) (cond ((= n 0) #t) (else (o (- n 1))))) (define (o n) (and #t (or #f (begin 1 (let ((m (- n 1))) (if (< n 1) #f (e m))))))) (e 200000)', True)
    eq("(define (g n) (if (= n 0) 'ok (apply g (list (- n 1))))) (g 200000)", 'ok')
@test
def t_deep():
    eq('(define (s n) (if (= n 0) 0 (+ n (s (- n 1))))) (s 20000)', 200010000)
    eq("(define (r n) (if (= n 0) '() (cons n (r (- n 1))))) (length (r 5000))", 5000)
    eq("(define (d n) (if (= n 0) 0 (+ 1 (car (map d (list (- n 1))))))) (d 20000)", 20000)
    n = 20000
    eq('(+ 1 ' * n + '0' + ')' * n, n)
@test
def t_higher():
    eq("(define (fold f a l) (if (null? l) a (fold f (f a (car l)) (cdr l)))) (define (rev l) (fold (lambda (a x) (cons x a)) '() l)) (define (compose f g) (lambda (x) (f (g x)))) (list (rev '(1 2 3)) ((compose car cdr) '(7 8)))", [[3, 2, 1], 8])
    eq("(define Y (lambda (f) ((lambda (x) (f (lambda (v) ((x x) v)))) (lambda (x) (f (lambda (v) ((x x) v))))))) ((Y (lambda (fac) (lambda (n) (if (= n 0) 1 (* n (fac (- n 1))))))) 20)", 2432902008176640000)
@test
def t_no_recursion_limit():
    src = open('solution.py', encoding='utf-8').read(); assert 'setrecursionlimit' not in src and 'threading' not in src
`,
  `import re
class _Sym(str): __slots__ = ()
class _Str(str): __slots__ = ()
class _Lam:
    def __init__(s, p, b, e): s.p, s.b, s.e = p, b, e
class _Env:
    __slots__ = ('d', 'up')
    def __init__(s, d, up): s.d, s.up = d, up
    def find(s, k):
        e = s
        while e is not None:
            if k in e.d: return e.d
            e = e.up
        raise NameError(k)
_T = re.compile(r'\\s+|;[^\\n]*|(?P<p>[()\\'])|(?P<s>"(?:[^"\\\\]|\\\\.)*")|(?P<a>[^\\s()\\'";]+)', re.S)
def _parse(src):
    i = 0; stack = [[]]; quotes = [[]]
    def put(x):
        q = quotes[-1]
        while q: q.pop(); x = [_Sym('quote'), x]
        stack[-1].append(x)
    while i < len(src):
        m = _T.match(src, i)
        if not m: raise SyntaxError('bad token')
        i = m.end()
        if m.group('p') == '(' : stack.append([]); quotes.append([])
        elif m.group('p') == ')':
            if len(stack) == 1 or quotes[-1]: raise SyntaxError(')')
            quotes.pop(); x = stack.pop(); put(x)
        elif m.group('p'): quotes[-1].append(1)
        elif m.group('s'): put(_Str(re.sub(r'\\\\(.)', lambda k: '\\n' if k.group(1) == 'n' else k.group(1), m.group('s')[1:-1], flags=re.S)))
        elif m.group('a'):
            a = m.group('a')
            put(True if a == '#t' else False if a == '#f' else int(a) if re.fullmatch(r'-?\\d+', a) else _Sym(a))
    if len(stack) != 1 or quotes[0]: raise SyntaxError('unbalanced')
    return stack[0]
def _datum(x):
    # turn quoted data into plain values without recursion
    if isinstance(x, str): return str(x)
    if not isinstance(x, list): return x
    out = []; st = [(x, out)]
    while st:
        a, b = st.pop()
        for y in a:
            if isinstance(y, list): c = []; b.append(c); st.append((y, c))
            else: b.append(str(y) if isinstance(y, str) else y)
    return out
def _chain(f): return lambda *a: all(f(x, y) for x, y in zip(a, a[1:]))
def _prod(*a):
    r = 1
    for x in a: r *= x
    return r
def _quo(a, b):
    q = abs(a) // abs(b); return q if (a < 0) == (b < 0) else -q
def _app(*a):
    r = []
    for x in a: r = r + x
    return r
def _globals():
    import operator as o
    return {'+': lambda *a: sum(a), '*': _prod, '-': lambda a, *b: a - sum(b) if b else -a, 'quotient': _quo, 'remainder': lambda a, b: a - b * _quo(a, b),
            '=': _chain(o.eq), '<': _chain(o.lt), '>': _chain(o.gt), '<=': _chain(o.le), '>=': _chain(o.ge), 'not': lambda x: x is False,
            'list': lambda *a: list(a), 'cons': lambda a, b: [a] + b, 'car': lambda l: l[0], 'cdr': lambda l: l[1:], 'null?': lambda l: l == [] and isinstance(l, list),
            'length': len, 'append': _app, 'map': 'MAP', 'apply': 'APPLY'}
class _B:
    def __init__(s, f): s.f = f
_FORMS = {'quote', 'if', 'define', 'set!', 'lambda', 'let', 'begin', 'and', 'or', 'cond'}
def run(source):
    g = _Env({k: _B(v) for k, v in _globals().items()}, None)
    val = []
    for top in _parse(source): val = _eval(top, g)
    return val
def _eval(x, env):
    K = []; ev = True; val = None
    while True:
        if ev:
            ev = False
            if isinstance(x, _Sym): val = env.find(x)[x]
            elif isinstance(x, str): val = str(x)
            elif not isinstance(x, list): val = x
            elif not x: raise SyntaxError('()')
            else:
                h = x[0]
                if isinstance(h, _Sym) and h in _FORMS:
                    if h == 'quote': val = _datum(x[1])
                    elif h == 'if': K.append(('if', x, env)); x = x[1]; ev = True; continue
                    elif h == 'lambda': val = _Lam(x[1], x[2:], env)
                    elif h == 'define':
                        if isinstance(x[1], list): env.d[x[1][0]] = _Lam(x[1][1:], x[2:], env); val = []
                        else: K.append(('def', x[1], env)); x = x[2]; ev = True; continue
                    elif h == 'set!': K.append(('set', x[1], env)); x = x[2]; ev = True; continue
                    elif h == 'let':
                        x = [_Lam([b[0] for b in x[1]], x[2:], env)] + [b[1] for b in x[1]]
                        K.append(('args', x, 0, [], env)); val = x[0]
                    elif h == 'begin':
                        if len(x) == 1: val = []
                        else:
                            if len(x) > 2: K.append(('seq', x, 2, env))
                            x = x[1]; ev = True; continue
                    elif h in ('and', 'or'):
                        if len(x) == 1: val = h == 'and'
                        else:
                            if len(x) > 2: K.append((str(h), x, 2, env))
                            x = x[1]; ev = True; continue
                    else:
                        if len(x) == 1: val = []
                        elif x[1][0] == 'else' and isinstance(x[1][0], _Sym): x = [_Sym('begin')] + x[1][1:]; ev = True; continue
                        else: K.append(('cond', x, 1, env)); x = x[1][0]; ev = True; continue
                else:
                    K.append(('args', x, 0, [], env)); x = h; ev = True; continue
        # return val to the top continuation
        if not K: return val
        k = K.pop(); t = k[0]
        if t == 'if':
            _, x, env = k
            if val is not False: x = x[2]; ev = True
            elif len(x) > 3: x = x[3]; ev = True
            else: val = []
        elif t == 'def': k[2].d[k[1]] = val; val = []
        elif t == 'set': k[2].find(k[1])[k[1]] = val; val = []
        elif t == 'seq':
            _, x, i, env = k
            if i + 1 < len(x): K.append(('seq', x, i + 1, env))
            x = x[i]; ev = True
        elif t in ('and', 'or'):
            _, x, i, env = k
            if (val is False) == (t == 'and'): continue
            if i + 1 < len(x): K.append((t, x, i + 1, env))
            x = x[i]; ev = True
        elif t == 'cond':
            _, x, i, env = k
            if val is not False:
                if len(x[i]) == 1: continue
                x = [_Sym('begin')] + x[i][1:]; ev = True
            elif i + 1 < len(x):
                c = x[i + 1]
                if c[0] == 'else' and isinstance(c[0], _Sym): x = [_Sym('begin')] + c[1:]
                else: K.append(('cond', x, i + 1, env)); x = c[0]
                ev = True
            else: val = []
        else:
            if t == 'args':
                _, x, i, acc, env = k
                acc.append(val)
                if i + 1 < len(x): K.append(('args', x, i + 1, acc, env)); x = x[i + 1]; ev = True; continue
                f, a = acc[0], acc[1:]
            else:
                _, f0, l, i, acc = k
                acc.append(val)
                if i == len(l): val = acc; continue
                K.append(('map', f0, l, i + 1, acc)); f, a = f0, [l[i]]
            while isinstance(f, _B) and f.f == 'APPLY': f, a = a[0], list(a[1])
            if isinstance(f, _B) and f.f == 'MAP':
                f0, l = a
                if not l: val = []; continue
                K.append(('map', f0, l, 1, [])); f, a = f0, [l[0]]
            if isinstance(f, _B): val = f.f(*a); continue
            if not isinstance(f, _Lam): raise TypeError('not a function')
            if len(a) != len(f.p): raise TypeError('arguments')
            env = _Env(dict(zip(f.p, a)), f.e)
            if len(f.b) > 1: K.append(('seq', f.b, 1, env))
            x = f.b[0]; ev = True
`);

add('hard_sequence', 'sequence with range updates and aggregates',
  `Write a Python class Track(values) for a list of integers with these methods (l and r are 0-based, r is exclusive, 0 <= l < r <= n):
negate(l, r): change the sign of every element of the range.
assign(l, r, x): set every element of the range to x.
reverse(l, r): reverse the order of the elements of the range.
total(l, r): the sum of the range.
best(l, r): the largest sum of a non-empty contiguous part of the range.
insert(i, x): insert x before position i (0 <= i <= n). delete(i): delete and return element i.
to_list(): all elements.
Every operation except to_list must take O(log n) expected time: 12000 mixed operations on 20000 elements must finish within 20 seconds.`,
  `
import random, time
def _best(a):
    b = c = a[0]
    for x in a[1:]: c = max(x, c + x); b = max(b, c)
    return b
def _mix(n, ops, seed, check):
    r = random.Random(seed); a = [r.randint(-20, 20) for _ in range(n)]; t = Track(list(a))
    for _ in range(ops):
        k = r.randrange(8)
        if k == 6 or not a:
            i = r.randint(0, len(a)); x = r.randint(-20, 20); a.insert(i, x); t.insert(i, x); continue
        l = r.randrange(len(a)); q = r.randint(l + 1, len(a)); x = r.randint(-20, 20)
        if k == 0: a[l:q] = [-v for v in a[l:q]]; t.negate(l, q)
        elif k == 1:
            q = min(q, l + 4); a[l:q] = [x] * (q - l); t.assign(l, q, x)
        elif k == 2: a[l:q] = a[l:q][::-1]; t.reverse(l, q)
        elif k == 3: assert t.total(l, q) == sum(a[l:q])
        elif k == 4 or k == 5: assert t.best(l, q) == _best(a[l:q]), (a[l:q])
        else: g = t.delete(l); assert g == a.pop(l)
        if check: assert t.to_list() == a
@test
def t_example():
    t = Track([1, -2, 3]); assert t.best(0, 3) == 3 and t.total(0, 3) == 2; t.negate(0, 2); assert t.to_list() == [-1, 2, 3] and t.best(0, 3) == 5
@test
def t_negative_best():
    t = Track([-5, -2, -9]); assert t.best(0, 3) == -2 and t.best(2, 3) == -9; t.assign(0, 3, -1); assert t.best(0, 3) == -1; t.negate(0, 3); assert t.best(0, 3) == 3
@test
def t_empty():
    t = Track([]); assert t.to_list() == []; t.insert(0, 4); assert t.to_list() == [4]; assert t.delete(0) == 4; assert t.to_list() == []
@test
def t_no_alias():
    a = [1, 2]; t = Track(a); t.assign(0, 2, 9); assert a == [1, 2]
@test
def t_small():
    for s in range(150): _mix(1 + s % 7, 40, s, True)
@test
def t_medium(): _mix(60, 3000, 77, False)
@test
def t_speed():
    r = random.Random(1); n = 20000; t = Track([r.randint(-9, 9) for _ in range(n)]); s = time.time()
    for i in range(12000):
        l = r.randrange(n - 1); q = r.randint(l + 1, n - 1)
        [lambda: t.negate(l, q), lambda: t.assign(l, q, -2), lambda: t.reverse(l, q), lambda: t.total(l, q), lambda: t.best(l, q), lambda: (t.insert(l, 5), t.delete(q))][i % 6]()
        if i % 600 == 599: assert time.time() - s < 25, 'too slow'
`,
  `import random
class _N:
    __slots__ = ('v', 'p', 'l', 'r', 'n', 's', 'hi', 'lo', 'st', 'ng', 'rv')
    def __init__(self, v):
        self.v = v; self.p = random.random(); self.l = self.r = None; self.n = 1; self.s = v
        self.hi = (v, v, v); self.lo = (v, v, v); self.st = None; self.ng = self.rv = False
def _assign(t, v):
    if t:
        t.st = v; t.ng = False; t.v = v; t.s = v * t.n
        a, b = max(v, t.s), min(v, t.s); t.hi = (a, a, a); t.lo = (b, b, b)
def _neg(t):
    if t:
        t.ng = not t.ng; t.v = -t.v; t.s = -t.s
        t.hi, t.lo = tuple(-x for x in t.lo), tuple(-x for x in t.hi)
def _rev(t):
    if t:
        t.rv = not t.rv; t.l, t.r = t.r, t.l
        t.hi = (t.hi[0], t.hi[2], t.hi[1]); t.lo = (t.lo[0], t.lo[2], t.lo[1])
def _join(f, a, sa, b, sb):
    return (f(a[0], b[0], a[2] + b[1]), f(a[1], sa + b[1]), f(b[2], sb + a[2]))
def _up(t):
    v = t.v; t.n = 1; t.s = v; t.hi = t.lo = (v, v, v); l, r = t.l, t.r
    if l: t.hi = _join(max, l.hi, l.s, t.hi, v); t.lo = _join(min, l.lo, l.s, t.lo, v); t.n += l.n; t.s += l.s
    if r: t.hi = _join(max, t.hi, t.s, r.hi, r.s); t.lo = _join(min, t.lo, t.s, r.lo, r.s); t.n += r.n; t.s += r.s
def _push(t):
    if t.rv: _rev(t.l); _rev(t.r); t.rv = False
    if t.st is not None: _assign(t.l, t.st); _assign(t.r, t.st); t.st = None
    if t.ng: _neg(t.l); _neg(t.r); t.ng = False
def _split(t, k):
    if not t: return None, None
    _push(t); m = t.l.n if t.l else 0
    if k <= m: a, t.l = _split(t.l, k); _up(t); return a, t
    t.r, b = _split(t.r, k - m - 1); _up(t); return t, b
def _merge(a, b):
    if not a or not b: return a or b
    if a.p > b.p: _push(a); a.r = _merge(a.r, b); _up(a); return a
    _push(b); b.l = _merge(a, b.l); _up(b); return b
class Track:
    def __init__(self, values):
        self.t = None
        for v in values: self.t = _merge(self.t, _N(v))
    def _on(self, l, r, f):
        a, c = _split(self.t, r); a, b = _split(a, l); g = f(b); self.t = _merge(_merge(a, b), c); return g
    def negate(self, l, r): self._on(l, r, _neg)
    def assign(self, l, r, x): self._on(l, r, lambda t: _assign(t, x))
    def reverse(self, l, r): self._on(l, r, _rev)
    def total(self, l, r): return self._on(l, r, lambda t: t.s)
    def best(self, l, r): return self._on(l, r, lambda t: t.hi[0])
    def insert(self, i, x): a, b = _split(self.t, i); self.t = _merge(_merge(a, _N(x)), b)
    def delete(self, i):
        a, c = _split(self.t, i + 1); a, b = _split(a, i); self.t = _merge(a, c); return b.v
    def to_list(self):
        out = []; st = []; t = self.t
        while st or t:
            while t: _push(t); st.append(t); t = t.l
            t = st.pop(); out.append(t.v); t = t.r
        return out
`);

for (const t of tasks) {
  t.maxTokens = 48000;
  t.grade = (r) => {
    if (!r.content.trim()) return { score: 0, detail: r.finish === 'length' ? 'truncated (no answer produced)' : 'empty answer' };
    const res = runPythonTests(extractCode(r.content), t.tests, 90000);
    if (res.error) return { score: 0, detail: `sandbox: ${res.error}` };
    return { score: res.total ? res.passed / res.total : 0, pass: res.passed === res.total, detail: `${res.passed}/${res.total}${res.failures.length ? ` — ${res.failures[0]}` : ''}` };
  };
}

export default tasks;
