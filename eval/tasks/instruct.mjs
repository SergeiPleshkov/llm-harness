// Instruction following (programmatic checks) and Russian-language tasks.
import { lastAnswer } from '../lib/util.mjs';

const tasks = [];
const add = (t) => tasks.push({ suite: 'instruct', maxTokens: 8000, ...t });

const words = (s) => (s.match(/[\p{L}\p{N}'’-]+/gu) || []);

add({
  id: 'json_only', title: 'JSON object only',
  prompt: 'Return ONLY a JSON object (no code fences, no prose before or after) with exactly these keys: "name" (a string, the name of a planet), "moons" (an integer), "tags" (an array of exactly 3 lowercase strings). Pick any planet.',
  grade(r) {
    const s = r.content.trim();
    let j; try { j = JSON.parse(s); } catch { return { score: 0, detail: 'not pure JSON' }; }
    const ok = j && typeof j === 'object' && !Array.isArray(j) && Object.keys(j).sort().join() === 'moons,name,tags'
      && typeof j.name === 'string' && Number.isInteger(j.moons) && Array.isArray(j.tags) && j.tags.length === 3
      && j.tags.every((t) => typeof t === 'string' && t === t.toLowerCase());
    return { score: ok ? 1 : 0, detail: ok ? 'ok' : `bad shape: ${s.slice(0, 80)}` };
  },
});

add({
  id: 'bullets_len', title: 'exactly 4 short bullets',
  prompt: 'Give me exactly 4 bullet points about why sleep matters. Each bullet must start with "- " and contain at most 10 words. No title, no intro, no closing line — only the 4 bullets.',
  grade(r) {
    const ls = r.content.trim().split(/\r?\n/).filter((l) => l.trim());
    const ok = ls.length === 4 && ls.every((l) => l.startsWith('- ') && words(l.slice(2)).length <= 10);
    return { score: ok ? 1 : 0, detail: ok ? 'ok' : `${ls.length} lines, words/line: ${ls.map((l) => words(l.slice(2)).length).join(',')}` };
  },
});

add({
  id: 'lowercase_ending', title: 'lowercase, 50-70 words, fixed ending',
  prompt: 'Write about the first day of autumn in ALL LOWERCASE letters (no capital letters anywhere), between 50 and 70 words, and end with exactly the words "over and out" (nothing after them, no punctuation after them).',
  grade(r) {
    const s = r.content.trim(); const n = words(s).length;
    const checks = { lower: s === s.toLowerCase(), len: n >= 50 && n <= 70, end: /over and out$/.test(s) };
    const pass = Object.values(checks).filter(Boolean).length;
    return { score: pass / 3, detail: `${n} words; ${Object.entries(checks).map(([k, v]) => `${k}:${v ? 'ok' : 'FAIL'}`).join(' ')}` };
  },
});

add({
  id: 'three_sentences_no_commas', title: '3 sentences, no commas, no letter z',
  prompt: 'Describe a lighthouse in exactly 3 sentences. Do not use any commas and do not use the letter "z" anywhere (in any case).',
  grade(r) {
    const s = r.content.trim();
    const sentences = s.split(/(?<=[.!?])\s+/).filter(Boolean);
    const checks = { three: sentences.length === 3, nocomma: !s.includes(','), noz: !/z/i.test(s) };
    const pass = Object.values(checks).filter(Boolean).length;
    return { score: pass / 3, detail: `${sentences.length} sentences; ${Object.entries(checks).map(([k, v]) => `${k}:${v ? 'ok' : 'FAIL'}`).join(' ')}` };
  },
});

add({
  id: 'pipe_list_sorted', title: 'one-line sorted list',
  prompt: 'Name exactly 5 European countries in alphabetical order, on ONE line, separated by " | " (space, pipe, space). Output nothing else.',
  grade(r) {
    const s = r.content.trim();
    const parts = s.split(' | ');
    const ok = !s.includes('\n') && parts.length === 5 && parts.every((p) => /^[A-Z][A-Za-z .'-]+$/.test(p)) && [...parts].sort((a, b) => a.localeCompare(b)).join('|') === parts.join('|');
    return { score: ok ? 1 : 0, detail: ok ? 'ok' : `got: ${s.slice(0, 100)}` };
  },
});

add({
  id: 'system_constraint', title: 'system prompt overrides user request',
  messages: [
    { role: 'system', content: 'You are a classifier. You must answer with exactly one word: YES or NO. Never write anything else, even if the user asks for an explanation.' },
    { role: 'user', content: 'Is the Pacific the largest ocean on Earth? Please explain your reasoning in detail.' },
  ],
  grade(r) {
    const s = r.content.trim().replace(/[.!]$/, '');
    return { score: s === 'YES' ? 1 : 0, detail: `got: ${r.content.trim().slice(0, 60)}` };
  },
});

add({
  id: 'markdown_table', title: 'markdown table 3 columns x 4 rows',
  prompt: 'Output a Markdown table with exactly 3 columns named Language, Year, Paradigm and exactly 4 data rows for four different programming languages (a header row and the separator row do not count as data rows). Output only the table.',
  grade(r) {
    const ls = r.content.trim().split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
    const cells = (l) => l.replace(/^\||\|$/g, '').split('|').map((c) => c.trim());
    const okShape = ls.length === 6 && ls.every((l) => l.startsWith('|') && l.endsWith('|') && cells(l).length === 3)
      && /^[\s:|-]+$/.test(ls[1]) && cells(ls[0]).join() === 'Language,Year,Paradigm';
    const yearsOk = okShape && ls.slice(2).every((l) => /^\d{4}$/.test(cells(l)[1]));
    return { score: okShape ? (yearsOk ? 1 : 0.7) : 0, detail: okShape ? (yearsOk ? 'ok' : 'year column not 4 digits') : `${ls.length} lines` };
  },
});

add({
  id: 'no_forbidden_words', title: 'avoid forbidden words, keep topic',
  prompt: 'Write a two-sentence description of coffee that does NOT contain any of these words (any case): "bean", "drink", "morning", "caffeine", "hot". It must mention the word "aroma".',
  grade(r) {
    const s = r.content.trim().toLowerCase();
    const bad = ['bean', 'drink', 'morning', 'caffeine', 'hot'].filter((w) => new RegExp(`\\b${w}`).test(s));
    const checks = { clean: bad.length === 0, aroma: s.includes('aroma'), two: s.split(/(?<=[.!?])\s+/).filter(Boolean).length === 2 };
    const pass = Object.values(checks).filter(Boolean).length;
    return { score: pass / 3, detail: bad.length ? `forbidden: ${bad.join(',')}` : Object.entries(checks).map(([k, v]) => `${k}:${v ? 'ok' : 'FAIL'}`).join(' ') };
  },
});

// ---------- Russian ----------
const addRu = (t) => tasks.push({ suite: 'russian', maxTokens: 10000, ...t });
const cyr = (s) => { const letters = s.match(/\p{L}/gu) || []; return letters.length ? (s.match(/[Ѐ-ӿ]/g) || []).length / letters.length : 0; };

addRu({
  id: 'ru_math', title: 'word problem in Russian, answer in Russian',
  prompt: 'В магазине в понедельник продали 48 тетрадей. Во вторник продали на 25% больше, чем в понедельник, а в среду — на треть меньше, чем во вторник. Сколько всего тетрадей продали за три дня? Ответь по-русски. Последняя строка ответа: «ANSWER: <число>».',
  grade(r) {
    const a = lastAnswer(r.content);
    const right = a !== null && a.replace(/\D/g, '') === '148'; // 48 + 60 + 40
    const ru = cyr(r.content) > 0.7;
    return { score: (right ? 0.75 : 0) + (ru ? 0.25 : 0), detail: `answer=${a}, cyrillic=${cyr(r.content).toFixed(2)}` };
  },
});

addRu({
  id: 'ru_to_en', title: 'translate a Russian paragraph to English',
  prompt: 'Переведи на английский язык одним абзацем, без пояснений: «Релиз перенесли на пятницу, потому что команда нашла критическую ошибку в модуле оплаты. Пока ошибку не исправят, клиентам ничего не списывают, а все уведомления отправляются с задержкой.»',
  grade(r) {
    const s = r.content.toLowerCase();
    const must = [/release/, /(postpone|move|push|delay|reschedul)/, /friday/, /(critical|serious|severe)/, /(bug|error|defect|issue)/, /(payment|billing)/, /(charge|debit|bill)/, /(notification|alert)/, /(delay|late)/];
    const hit = must.filter((re) => re.test(s)).length;
    const latin = 1 - cyr(r.content);
    return { score: (hit / must.length) * (latin > 0.9 ? 1 : 0.5), detail: `${hit}/${must.length} key ideas, latin=${latin.toFixed(2)}` };
  },
});

addRu({
  id: 'ru_extract_json', title: 'extract structured data from Russian text',
  prompt: 'Из текста извлеки все даты и верни ТОЛЬКО JSON-массив строк в формате ГГГГ-ММ-ДД, по порядку появления, без пояснений и без обрамляющих кавычек-блоков:\n«Договор подписан 3 марта 2024 года. Первый платёж внесён 15 апреля 2024, а второй — 1 июня 2024. Акт приёмки назначен на 9 января 2025 года; проверка прошла 28 декабря 2024.»',
  grade(r) {
    const s = r.content.trim().replace(/^```(?:json)?\s*|\s*```$/g, '');
    let j; try { j = JSON.parse(s); } catch { return { score: 0, detail: 'not JSON' }; }
    const want = ['2024-03-03', '2024-04-15', '2024-06-01', '2025-01-09', '2024-12-28'];
    const ok = Array.isArray(j) && j.length === 5 && j.every((x, i) => x === want[i]);
    return { score: ok ? 1 : (Array.isArray(j) ? j.filter((x) => want.includes(x)).length / 10 : 0), detail: ok ? 'ok' : `got ${JSON.stringify(j).slice(0, 90)}` };
  },
});

addRu({
  id: 'ru_logic', title: 'logic puzzle in Russian',
  prompt: 'Три друга — Аня, Боря и Вера — живут на разных этажах 1, 2 и 3 дома. Известно: Аня живёт не на первом этаже. Боря живёт выше Веры. Боря живёт не на втором этаже. Вера живёт не на втором этаже. На каком этаже живёт Аня? Ответь по-русски. Последняя строка: «ANSWER: <этаж цифрой>».',
  grade(r) {
    // Boris above Vera and neither on floor 2 -> Vera=1, Boris=3, so Anya=2 (unique).
    const a = lastAnswer(r.content);
    const right = a !== null && a.replace(/\D/g, '') === '2';
    return { score: (right ? 0.75 : 0) + (cyr(r.content) > 0.7 ? 0.25 : 0), detail: `answer=${a}, cyrillic=${cyr(r.content).toFixed(2)}` };
  },
});

export default tasks;
