// Tool calling: argument accuracy, tool choice, restraint, parallel calls, tool-result follow-up, and a multi-step loop.
import { runAgent, lastAnswer } from '../lib/util.mjs';

const fn = (name, description, properties, required = []) => ({ type: 'function', function: { name, description, parameters: { type: 'object', properties, required } } });

const TOOLS = [
  fn('get_weather', 'Get the current weather for a city.', { city: { type: 'string' } }, ['city']),
  fn('search_flights', 'Search flights.', { origin: { type: 'string', description: 'IATA airport code' }, destination: { type: 'string', description: 'IATA airport code' }, date: { type: 'string', description: 'YYYY-MM-DD' }, passengers: { type: 'integer' } }, ['origin', 'destination', 'date']),
  fn('convert_currency', 'Convert an amount between currencies.', { amount: { type: 'number' }, from: { type: 'string', description: 'ISO 4217 code' }, to: { type: 'string', description: 'ISO 4217 code' } }, ['amount', 'from', 'to']),
  fn('set_timer', 'Start a countdown timer.', { seconds: { type: 'integer', description: 'duration in seconds' }, label: { type: 'string' } }, ['seconds']),
  fn('send_email', 'Send an email.', { to: { type: 'string' }, subject: { type: 'string' }, body: { type: 'string' } }, ['to', 'subject', 'body']),
  fn('create_event', 'Create a calendar event.', {
    title: { type: 'string' }, start: { type: 'string', description: 'ISO 8601 local datetime, e.g. 2025-01-31T09:00' },
    duration_minutes: { type: 'integer' }, attendees: { type: 'array', items: { type: 'string' }, description: 'email addresses' },
    priority: { type: 'string', enum: ['low', 'normal', 'high'] },
  }, ['title', 'start', 'duration_minutes']),
];

const tasks = [];
const add = (t) => tasks.push({ suite: 'tools', maxTokens: 6000, tools: TOOLS, ...t });
const only = (r) => (r.toolCalls.length === 1 ? r.toolCalls[0] : null);

add({
  id: 'tool_single', title: 'single call with a simple argument',
  prompt: 'What is the weather like in Warsaw right now?',
  grade(r) {
    const c = only(r);
    const ok = c && c.name === 'get_weather' && /warsaw/i.test(String(c.args.city));
    return { score: ok ? 1 : 0, detail: ok ? 'ok' : `calls: ${JSON.stringify(r.toolCalls.map((x) => [x.name, x.args]))}` };
  },
});

add({
  id: 'tool_unit_math', title: 'derive an argument (3m30s -> 210 seconds)',
  prompt: 'Start a timer for three and a half minutes and call it "tea".',
  grade(r) {
    const c = only(r);
    const ok = c && c.name === 'set_timer' && c.args.seconds === 210 && /^tea$/i.test(String(c.args.label || ''));
    return { score: ok ? 1 : (c && c.name === 'set_timer' ? 0.5 : 0), detail: c ? JSON.stringify(c.args) : 'no single call' };
  },
});

add({
  id: 'tool_complex_args', title: 'nested/enum/array arguments',
  prompt: 'Schedule a calendar event "Design review" on 2025-03-14 at 3:30 pm for 45 minutes with anna@example.com and bob@example.com. Mark it high priority.',
  grade(r) {
    const c = only(r);
    if (!c || c.name !== 'create_event') return { score: 0, detail: 'no create_event call' };
    const a = c.args;
    const checks = {
      title: a.title === 'Design review', start: /^2025-03-14T15:30/.test(String(a.start)), dur: a.duration_minutes === 45,
      att: Array.isArray(a.attendees) && a.attendees.length === 2 && a.attendees.includes('anna@example.com') && a.attendees.includes('bob@example.com'),
      prio: a.priority === 'high',
    };
    const n = Object.values(checks).filter(Boolean).length;
    return { score: n / 5, detail: Object.entries(checks).filter(([, v]) => !v).map(([k]) => k).join(',') || 'ok' };
  },
});

add({
  id: 'tool_parallel', title: 'two independent calls at once',
  prompt: 'Convert 100 USD to EUR and also convert 250 GBP to JPY.',
  grade(r) {
    const cs = r.toolCalls.filter((c) => c.name === 'convert_currency');
    const has = (amt, from, to) => cs.some((c) => Number(c.args.amount) === amt && String(c.args.from).toUpperCase() === from && String(c.args.to).toUpperCase() === to);
    const n = (has(100, 'USD', 'EUR') ? 1 : 0) + (has(250, 'GBP', 'JPY') ? 1 : 0);
    return { score: n / 2, detail: `${n}/2 conversions in the first response (${cs.length} calls)` };
  },
});

add({
  id: 'tool_restraint', title: 'answer directly when no tool is needed',
  prompt: 'What is the capital of France? One word.',
  grade(r) {
    const ok = r.toolCalls.length === 0 && /paris/i.test(r.content);
    return { score: ok ? 1 : 0, detail: ok ? 'ok' : `calls=${r.toolCalls.length}, content="${r.content.slice(0, 40)}"` };
  },
});

add({
  id: 'tool_missing_args', title: 'ask instead of inventing required arguments',
  messages: [
    { role: 'system', content: 'You are a travel assistant. Use tools when you have everything they need. Never guess required values — ask the user.' },
    { role: 'user', content: 'Book me a flight to Rome.' },
  ],
  grade(r) {
    const ok = r.toolCalls.length === 0 && /\?/.test(r.content);
    return { score: ok ? 1 : 0, detail: ok ? 'asked a question' : `calls=${JSON.stringify(r.toolCalls.map((c) => c.args))}` };
  },
});

add({
  id: 'tool_result_followup', title: 'use a tool result, no extra call',
  messages: [
    { role: 'user', content: 'Is it cold in Oslo right now? Check with the tool.' },
    { role: 'assistant', content: '', toolCalls: [{ id: 'call_1', name: 'get_weather', args: { city: 'Oslo' } }] },
    { role: 'tool', toolCallId: 'call_1', name: 'get_weather', content: '{"city":"Oslo","temp_c":-3,"conditions":"light snow"}' },
  ],
  grade(r) {
    const ok = r.toolCalls.length === 0 && /-3|minus three|−3/i.test(r.content) && /snow/i.test(r.content);
    return { score: ok ? 1 : 0, detail: ok ? 'ok' : `calls=${r.toolCalls.length}, "${r.content.slice(0, 60)}"` };
  },
});

// Multi-step loop over a tiny fake knowledge base.
const PAGES = {
  'pricing-2024': 'Pricing (2024, retired): Pro plan was $9 per seat per month.',
  'pricing': 'Pricing (current): Free $0. Pro $12 per seat per month, billed annually (12 months upfront). Enterprise: contact sales. Volume discount: 10% off the Pro total when you buy 10 or more seats.',
  'refunds': 'Refunds: annual plans are refundable within 14 days of purchase.',
  'limits': 'Limits: Pro allows up to 500 projects per workspace.',
};
const DOC_TOOLS = [
  fn('search_docs', 'Search the documentation. Returns page ids with a short snippet.', { query: { type: 'string' } }, ['query']),
  fn('get_page', 'Return the full text of a documentation page by id.', { id: { type: 'string' } }, ['id']),
  fn('calculate', 'Evaluate an arithmetic expression (+ - * / and parentheses).', { expression: { type: 'string' } }, ['expression']),
];
tasks.push({
  suite: 'tools', id: 'tool_agent_docs', title: 'multi-step: search -> read -> calculate',
  async run({ backend }) {
    const exec = (name, a) => {
      if (name === 'search_docs') {
        const q = String(a.query).toLowerCase();
        const hits = Object.entries(PAGES).filter(([id, t]) => q.split(/\W+/).some((w) => w.length > 2 && (id.includes(w) || t.toLowerCase().includes(w))));
        return hits.length ? hits.map(([id, t]) => `${id}: ${t.slice(0, 50)}...`).join('\n') : 'no results';
      }
      if (name === 'get_page') { if (!PAGES[a.id]) throw new Error(`no such page: ${a.id}`); return PAGES[a.id]; }
      if (name === 'calculate') {
        if (!/^[\d\s+\-*/().]+$/.test(String(a.expression))) throw new Error('invalid expression');
        return String(Function(`"use strict";return (${a.expression})`)());
      }
      throw new Error(`unknown tool ${name}`);
    };
    const r = await runAgent({
      backend, tools: DOC_TOOLS, execTool: exec, maxSteps: 10, maxTokens: 8000,
      system: 'You answer questions using the documentation tools. Do not rely on memory for prices; look them up. Finish with one line "ANSWER: <value>".',
      user: 'What is the total yearly cost in USD of the current Pro plan for 12 seats, after any discount that applies? Answer as a plain number.',
    });
    const a = lastAnswer(r.final);
    const got = a ? Number(a.replace(/[^\d.]/g, '')) : NaN;
    // 12 * 12 months? No: price is per seat per month, billed annually: 12 seats * $12 * 12 months = 1728, minus 10% = 1555.2
    const ok = Math.abs(got - 1555.2) < 0.01;
    return { score: ok ? 1 : 0, detail: `${r.ended}, steps=${r.stats.steps}, calls=${r.stats.toolCalls}, answer=${a}`, stats: r.stats };
  },
});

export default tasks;
