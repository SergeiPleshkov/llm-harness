// Vision tasks on fixed generated PNGs (eval/assets, created by make-images.ps1).
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const dir = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'assets');
const img = (name) => ({ type: 'image', mime: 'image/png', b64: fs.readFileSync(path.join(dir, name)).toString('base64') });
const have = (name) => fs.existsSync(path.join(dir, name));

const defs = [
  ['vision_invoice', 'invoice.png', 'Read the invoice. Reply with exactly two lines: "Invoice: <number>" and "Total: <amount with currency>".',
    (s) => { const c = { inv: /INV-20931/.test(s), tot: /148[.,]50/.test(s) && /EUR/i.test(s) }; return [Object.values(c).filter(Boolean).length / 2, JSON.stringify(c)]; }],
  ['vision_count', 'shapes.png', 'How many RED CIRCLES are in this image? Do not count squares. Answer with just the number.',
    (s) => [/(^|\D)7(\D|$)/.test(s) && !/(^|\D)(10|3|4)(\D|$)/.test(s) ? 1 : 0, `got "${s.trim().slice(0, 30)}" want 7`]],
  ['vision_chart', 'chart.png', 'Which weekday has the highest value in this chart, and what is that value? Reply as "<weekday>: <value>".',
    (s) => [/thu/i.test(s) && /88/.test(s) ? 1 : (/thu/i.test(s) || /88/.test(s) ? 0.5 : 0), `got "${s.trim().slice(0, 40)}" want Thu: 88`]],
  ['vision_terminal', 'terminal.png', 'What is the exact name of the Python module that cannot be found according to this terminal screenshot? Answer with just the module name, spelled exactly as shown.',
    (s) => [/requets/.test(s) && !/requests/.test(s) ? 1 : 0, `got "${s.trim().slice(0, 40)}" want requets (typo preserved)`]],
];

export default defs.filter(([, f]) => have(f)).map(([id, file, q, check]) => ({
  id, suite: 'vision', title: file, maxTokens: 6000,
  messages: [{ role: 'user', content: [img(file), { type: 'text', text: q }] }],
  grade(r) { const [score, detail] = check(r.content); return { score, detail }; },
}));
