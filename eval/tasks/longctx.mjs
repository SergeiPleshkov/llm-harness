// Long-context retrieval: facts hidden at fixed depths in generated filler. Prompt sizes are approximate
// (≈3.6 chars per token); the real prompt_tokens is recorded from the server.
import { mulberry32 } from '../lib/util.mjs';

const SUBJ = ['The maintenance crew', 'A visiting auditor', 'The night shift', 'Our regional manager', 'The procurement team', 'A junior engineer', 'The facilities office', 'The courier service'];
const VERB = ['reviewed', 'logged', 'rescheduled', 'documented', 'inspected', 'archived', 'escalated', 'approved'];
const OBJ = ['the quarterly inventory sheet', 'a batch of pallet labels', 'the cooling system report', 'an updated visitor policy', 'the loading dock schedule', 'a set of safety posters', 'the invoice reconciliation file', 'a stack of badge requests'];
const TAIL = ['before the weekly meeting', 'after a short delay', 'without any objections', 'in line with the old procedure', 'while the other team was away', 'and filed a follow-up note', 'as part of routine work', 'twice during the month'];

export function filler(chars, seed) {
  const rnd = mulberry32(seed);
  const pick = (a) => a[Math.floor(rnd() * a.length)];
  const out = [];
  let n = 0;
  while (n < chars) {
    const para = [];
    for (let i = 0; i < 4 + Math.floor(rnd() * 4); i++) para.push(`${pick(SUBJ)} ${pick(VERB)} ${pick(OBJ)} ${pick(TAIL)} (ref ${Math.floor(rnd() * 90000) + 10000}).`);
    const p = para.join(' ');
    out.push(p); n += p.length + 2;
  }
  return out;
}

function build(targetTokens, seed, needles) {
  const paras = filler(targetTokens * 3.6, seed);
  const place = (frac, text) => paras.splice(Math.floor(paras.length * frac), 0, text);
  // insert from the back so earlier fractions stay valid
  [...needles].sort((a, b) => b.at - a.at).forEach((nd) => place(nd.at, nd.text));
  return paras.join('\n\n');
}

const tasks = [];
// 'longctx_big' is not in the default run: it needs a server with a context window above 128K.
const SIZES = [['8k', 8000, 11, 'longctx'], ['32k', 32000, 22, 'longctx'], ['64k', 64000, 33, 'longctx'], ['110k', 130000, 44, 'longctx_big'], ['200k', 230000, 55, 'longctx_big']];
for (const [label, tokens, seed, suite] of SIZES) {
  const needles = [
    { at: 0.1, text: 'NOTE FROM THE SAFE-KEEPER: the vault code for Alpha Depot is 4471-GLASS.' },
    { at: 0.5, text: 'NOTE FROM THE SAFE-KEEPER: the vault code for Bravo Depot is 9082-REED.' },
    { at: 0.9, text: 'NOTE FROM THE SAFE-KEEPER: the vault code for Charlie Depot is 2635-MOSS.' },
    { at: 0.3, text: 'OUTDATED NOTE (superseded, ignore): the vault code for Bravo Depot used to be 1111-OLD.' },
  ];
  const doc = build(tokens, seed, needles);
  tasks.push({
    id: `longctx_${label}`, suite, title: `retrieve 3 facts from ~${label} tokens`, maxTokens: 6000,
    prompt: `Below is a long internal log. Read it and answer the question at the end.\n\n<log>\n${doc}\n</log>\n\nQuestion: What are the CURRENT vault codes for Alpha Depot, Bravo Depot and Charlie Depot? Reply with exactly three lines in the form "Alpha: <code>", "Bravo: <code>", "Charlie: <code>" and nothing else.`,
    grade(r) {
      const s = r.content;
      const checks = { alpha: /4471-GLASS/.test(s), bravo: /9082-REED/.test(s) && !/1111-OLD/.test(s), charlie: /2635-MOSS/.test(s) };
      const n = Object.values(checks).filter(Boolean).length;
      return { score: n / 3, detail: `${n}/3 codes; ${r.promptTokens} prompt tokens` };
    },
  });
}

export default tasks;
