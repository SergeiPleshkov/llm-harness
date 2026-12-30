// Runs the real LLM Manager.app against a stand-in for the desktop: a new laptop is found, connected and set up, then the
// state is shown and the button works. Needs a disposable Mac (CI): it installs into ~/.claude, ~/.llm-harness and the
// Keychain, and puts a stand-in for tailscale into /usr/local/bin.  node test-mac.mjs <folder for pictures>
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';

if (!process.env.CI) { console.log('only for CI, skipped'); process.exit(0); }
const shots = path.resolve(process.argv[2] ?? 'shots');
const home = path.join(os.homedir(), '.llm-harness');
const KEY = 'e2e-Key_1';
fs.mkdirSync(shots, { recursive: true });
const status = { Peer: { a: { HostName: 'pc', OS: 'windows', Online: true, TailscaleIPs: ['127.0.0.1'] } } };
execFileSync('sudo', ['sh', '-c', 'mkdir -p /usr/local/bin && cat > /usr/local/bin/tailscale && chmod 755 /usr/local/bin/tailscale'], { input: `#!/bin/sh\necho '${JSON.stringify(status)}'\n` });

let rows = [['Правка парсера логов', 'идёт 3 мин'], ['Тесты для конфигурации', 'следующая']];
let game = false;
let accept = false, pairName = null, paused = false, opened = 0;
const actions = [];
// What the desktop has of the chat: a conversation from before.
const chats = new Map([['5.json', '{"title":"from the PC","updated":1798035007668,"messages":[{"role":"user","content":"from the PC"}]}']]);
let revision = 1;
const wanted = new Set(); // files that the desktop has asked for: "7-1.png"
const state = () => game ? JSON.stringify({ state: 'game', title: 'Идёт игра', text: '', button: '', note: '', listTitle: '', rows: [] }) : JSON.stringify({ state: paused ? 'paused' : 'ready', title: paused ? 'Пауза' : 'Работает', text: 'Qwen4-35B-A3B, 228 токенов/с\nВидеопамять: 29 из 32 ГБ',
  button: paused ? 'Вернуть модели' : 'Освободить видеокарту', note: '', listTitle: 'Задачи', rows });
const server = http.createServer(async (req, res) => {
  const parts = [];
  for await (const c of req) parts.push(c);
  const bytes = Buffer.concat(parts), body = bytes.toString();
  const answer = (code, text = '') => { res.writeHead(code); res.end(text); };
  if (req.url === '/hello') return answer(200, '{"app":"llm-manager"}');
  if (req.url === '/pair') { pairName = JSON.parse(body).name; return accept ? answer(200, JSON.stringify({ key: KEY })) : answer(202); }
  if (req.headers.authorization !== `Bearer ${KEY}`) return answer(401);
  if (req.url.startsWith('/state')) { if (req.url.endsWith('?open')) opened++; return answer(200, `{"chats":${revision},${state().slice(1)}`); }
  if (req.url === '/chats') return answer(200, JSON.stringify([...chats].filter(([f]) => f.endsWith('.json')).map(([f, text]) => {
    const { updated, deleted } = JSON.parse(text);
    const names = (files) => [...files].filter((p) => p.startsWith(`${parseInt(f)}-`)).map((p) => p.slice(p.indexOf('-') + 1));
    return { id: parseInt(f), updated, deleted: !!deleted, pictures: names(chats.keys()), wanted: names(wanted) };
  })));
  if (req.url.startsWith('/chats/')) {
    const file = req.url.slice(7).split('?')[0];
    if (req.method === 'GET') return chats.has(file) ? answer(200, chats.get(file)) : answer(404);
    chats.set(file, bytes);
    wanted.delete(file);
    revision++;
    return answer(204);
  }
  if (req.url === '/action') { actions.push(body); paused = body === 'pause'; return answer(204); }
  answer(400);
}).listen(8081, '127.0.0.1');
const questions = [], made = [];
http.createServer(async (req, res) => {
  let body = '';
  for await (const c of req) body += c;
  if (req.url === '/v1/models') return res.end('{"data":[{"id":"chat"},{"id":"media"}]}');
  if (req.url === '/upstream/media/generate') { made.push(JSON.parse(body)); return res.end(`{"status":"running","seconds":5}\n${JSON.stringify({ length: 151.2, files: [{ name: made.at(-1).kind === 'music' ? 'music_1.mp3' : 'video_1.mp4', data: Buffer.from('film').toString('base64') }] })}\n`); }
  if (req.url !== '/v1/chat/completions' || req.headers.authorization !== `Bearer ${KEY}`) { res.writeHead(401); return res.end(); }
  questions.push(JSON.parse(body).messages.at(-1).content);
  if (questions.at(-1) === 'film') return res.end(`data: ${JSON.stringify({ choices: [{ delta: { tool_calls: [{ index: 0, id: 'c', function: { name: 'make_video', arguments: '{"prompt":"a cat"}' } }] } }] })}\n\ndata: [DONE]\n\n`);
  if (questions.at(-1) === 'song') return res.end(`data: ${JSON.stringify({ choices: [{ delta: { tool_calls: [{ index: 0, id: 'c', function: { name: 'make_music', arguments: '{"style":"rock","lyrics":"la"}' } }] } }] })}\n\ndata: [DONE]\n\n`);
  const text = 'Вот **пример**:\n\n```js\nconst a = 1;\n```\n\n| Имя | Число |\n|---|---|\n| раз | 1 |\n';
  res.end(`data: ${JSON.stringify({ choices: [{ delta: { content: text } }] })}\n\ndata: [DONE]\n\n`);
}).listen(8080, '127.0.0.1').unref();
server.unref(); // the pictures in the log need time to leave after the last line

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// A CI machine can be much slower than usual: hence four times the seconds.
async function waitFor(what, test, seconds = 20) {
  for (const end = Date.now() + 4 * seconds * 1000; Date.now() < end; await sleep(200)) if (await test()) { console.log(`ok   ${what}`); return; }
  shot('timeout');
  throw new Error(`timed out: ${what}`);
}
const shot = (name) => {
  const file = path.join(shots, `${name}.png`);
  spawnSync('screencapture', ['-x', file]);
  if (process.env.SHOTS_IN_LOG) { // for a look at them where artifacts cannot be downloaded
    spawnSync('sips', ['-Z', '1000', '-s', 'format', 'jpeg', '-s', 'formatOptions', '60', file, '--out', '/tmp/shot.jpg']);
    console.log(`SHOT ${name} ${fs.readFileSync('/tmp/shot.jpg').toString('base64')}`);
  }
};
// Every element is looked at: the window's buttons are inside its groups.
// The list of elements can change while it is read, so it is looked through more than once.
const press = (name) => {
  let r;
  for (let i = 0; i < 4 && r?.stdout.trim() !== 'pressed'; i++) r = spawnSync('osascript', ['-e', `tell application "System Events" to tell process "llm-manager"
    repeat with e in (get entire contents of window 1)
      try
        if role of e is "AXButton" and ((name of e as text) is "${name}" or (description of e as text) is "${name}" or (title of e as text) is "${name}") then
          perform action "AXPress" of e
          return "pressed"
        end if
      end try
    end repeat
    set found to ""
    repeat with e in (get entire contents of window 1)
      try
        set found to found & (role of e as text) & " " & (description of e as text) & " | "
      end try
    end repeat
    return found
  end tell`], { encoding: 'utf8', timeout: 30000 });
  if (r.stdout.trim() !== 'pressed') console.log(`     ${name}: ${r.stdout.trim()} ${r.stderr.trim()}`);
};

// Another program's icon that was there first.
const other = spawn('osascript', ['-l', 'JavaScript', '-e', `ObjC.import('AppKit');
  $.NSApplication.sharedApplication.setActivationPolicy(1);
  const item = $.NSStatusBar.systemStatusBar.statusItemWithLength(-1);
  item.button.title = 'OTHER';
  $.NSApplication.sharedApplication.run;`], { stdio: 'ignore' });
other.unref();
await sleep(3000);

const zip = path.resolve(import.meta.dirname, 'target/llm-manager-mac.zip');
console.log(execFileSync('sh', [path.resolve(import.meta.dirname, '../client/install.sh')], { encoding: 'utf8', env: { ...process.env, LLM_MANAGER_ZIP: zip } }));
try {
  await sleep(5000);
  shot('1-found');
  await waitFor('the button connects', async () => { if (!pairName) press('Подключить'); await sleep(1500); return pairName; }, 40);
  shot('2-pairing');
  accept = true;
  await waitFor('the key is in the Keychain', () => spawnSync('sh', ['-c', 'security find-generic-password -a "$USER" -s llm-harness -w'], { encoding: 'utf8' }).stdout.trim() === KEY);
  await waitFor('ask is installed', () => fs.existsSync(path.join(os.homedir(), '.local/bin/ask')), 120);
  const settings = fs.readFileSync(path.join(os.homedir(), '.claude/settings.json'), 'utf8');
  if (!settings.includes('LLM Manager.app/Contents/Resources/harness/harness/hooks/session-start.mjs')) throw new Error('the hooks are not installed');
  const cfg = JSON.parse(fs.readFileSync(path.join(home, 'config.json'), 'utf8'));
  if (cfg.endpoints[0].url !== 'http://127.0.0.1:8080') throw new Error('a wrong endpoint');
  console.log('ok   Claude Code is set up');
  await sleep(3000);
  shot('3-done');
  await waitFor('the state of the desktop is shown', async () => { if (!opened) press('Готово'); await sleep(1500); return opened; });
  await sleep(2500);
  shot('4-state');
  await waitFor('the button pauses the models', async () => { if (!actions.length) press('Освободить видеокарту'); await sleep(1500); return actions[0] === 'pause'; });
  await sleep(2500);
  shot('5-paused');
  const system = (text) => spawnSync('osascript', ['-e', `tell application "System Events" to tell process "llm-manager" to ${text}`], { encoding: 'utf8', timeout: 20000 }).stdout.trim();
  const windows = () => system('count windows');
  system('set position of window 1 to {120, 160}');
  await sleep(1000);
  for (const [button, name] of [['AXMinimizeButton', 'yellow'], ['AXCloseButton', 'red']]) {
    system(`click (first button of window 1 whose subrole is "${button}")`);
    await waitFor(`the ${name} button puts the window away`, () => windows() === '0', 8);
    execFileSync('open', ['/Applications/LLM Manager.app']);
    await waitFor('opening the application again shows the window', () => windows() === '1', 8);
    await sleep(1000);
    if (system('get position of window 1') !== '120, 160') throw new Error(`the window forgot its place: ${system('get position of window 1')}`);
  }
  const place = (name) => spawnSync('osascript', ['-e', `tell application "System Events" to tell process "${name}" to get position of menu bar item 1 of menu bar ${name === 'llm-manager' ? 2 : 1}`], { encoding: 'utf8', timeout: 20000 });
  for (const name of ['llm-manager', 'osascript']) { const p = place(name); console.log(`     icon of ${name}: ${p.stdout.trim()} ${p.stderr.trim()}`); }
  // The icon is in the last menu bar: the application has another one only while its window is open.
  const click = () => {
    spawnSync('sleep', ['1']); // two quick clicks are a double click
    const r = spawnSync('osascript', ['-e', 'tell application "System Events" to tell process "llm-manager" to click menu bar item 1 of last menu bar'], { encoding: 'utf8', timeout: 20000 });
    console.log(`     click: ${r.stdout.trim()} ${r.stderr.trim()}, menu bars: ${system('count menu bars')}`);
  };
  click();
  await waitFor('a click on the icon puts the window away', () => windows() === '0', 8);
  click();
  await waitFor('the next click opens it', () => windows() === '1', 8);
  await sleep(1000);
  for (const [name, key] of [['Command-W', 'key code 13 using command down'], ['Esc', 'key code 53']]) {
    const r = spawnSync('osascript', ['-e', `tell application "System Events" to ${key}`], { encoding: 'utf8', timeout: 20000 });
    if (r.stderr) console.log(`     ${name}: ${r.stderr.trim()}`);
    await waitFor(`${name} puts the window away`, () => windows() === '0', 8);
    click();
    await waitFor('there is one window', () => windows() === '1', 8);
    await sleep(1000);
  }
  if (!fs.existsSync(path.join(os.homedir(), 'Library/LaunchAgents/io.github.sergeipleshkov.llm-manager.plist'))) throw new Error('no start at login');
  fs.mkdirSync(path.join(home, 'logs'), { recursive: true });
  fs.appendFileSync(path.join(home, 'logs/delegations.jsonl'), '{"title":"Правка парсера логов","verifyPassed":true,"files":4,"added":120,"deleted":35}\n');
  await sleep(3500);
  shot('6-notification');
  other.kill();
  // The window is as high as what it shows, and its upper edge stays where it is.
  const frame = () => system('get {position, size} of window 1').split(', ').map(Number);
  const [x, y, , high] = frame();
  const all = rows;
  rows = [];
  await waitFor('without tasks the window is lower', () => frame()[3] < high - 60, 8);
  console.log(`     window: ${[x, y, high]}, without tasks ${frame()}`);
  shot('7-no-tasks');
  if (frame()[0] !== x || frame()[1] !== y) throw new Error('the window moved');
  click();
  await waitFor('the low window goes away', () => windows() === '0', 8);
  click();
  await waitFor('the low window opens', () => windows() === '1', 8);
  await sleep(1000);
  if (frame()[1] !== y) throw new Error(`the low window opened in another place: ${frame()}`);
  paused = false;
  const openChat = (what) => waitFor(what, async () => { if (windows() === '1') press('Чат'); await sleep(1500); return windows() === '2'; });
  await openChat('the chat opens');
  await sleep(1000);
  const type = (text) => { for (const key of [`keystroke "${text}"`, 'key code 36']) { spawnSync('osascript', ['-e', `tell application "System Events" to ${key}`], { timeout: 20000 }); spawnSync('sleep', ['0.5']); } };
  type('first');
  await waitFor('a question is sent with Enter', () => questions.length === 1 && questions[0] === 'first', 8);
  await sleep(1500);
  shot('9-chat');
  system('set position of window "Чат" to {300, 90}');
  system('set size of window "Чат" to {500, 520}');
  await sleep(1000);
  const placed = system('get {position, size} of window "Чат"');
  spawnSync('osascript', ['-e', 'tell application "System Events" to key code 13 using command down'], { timeout: 20000 });
  await waitFor('Command-W closes only the chat', () => windows() === '1', 8);
  await openChat('the chat opens again');
  await sleep(1000);
  if (system('get {position, size} of window "Чат"') !== placed) throw new Error(`the chat forgot its place: ${placed}, now ${system('get {position, size} of window "Чат"')}`);
  game = true;
  await sleep(4000);
  type('second');
  await sleep(2000);
  shot('10-chat-game');
  if (questions.length !== 1) throw new Error('a question was sent during a game');
  game = false;
  await waitFor('a question from the time of a game is answered after it', () => questions[1] === 'second', 10);
  const saved = () => fs.readdirSync(path.join(home, 'chats')).filter((f) => /^\d+\.json$/.test(f)).map((f) => JSON.parse(fs.readFileSync(path.join(home, 'chats', f), 'utf8')));
  await waitFor('the conversation is on the disk', () => saved().find((c) => c.title === 'first')?.messages.length === 4, 10);
  await waitFor('a conversation of the desktop is here', () => saved().some((c) => c.title === 'from the PC'), 10);
  spawnSync('osascript', ['-e', `set the clipboard to (read (POSIX file "${path.join(shots, '9-chat.png')}") as «class PNGf»)`], { timeout: 20000 });
  spawnSync('osascript', ['-e', 'tell application "System Events" to keystroke "v" using command down'], { timeout: 20000 });
  await sleep(2000);
  shot('11-chat-picture');
  type('third');
  await waitFor('a picture from the clipboard goes with a question', () => /^data:image\/(png|jpeg);base64,/.test(questions[2]?.[1]?.image_url?.url) && questions[2][2].text === 'third', 8);
  // The conversation goes to the desktop at once, a file only when the desktop asks for it.
  const files = () => [...chats.keys()].filter((f) => !f.endsWith('.json'));
  const ask = async (what, find) => {
    let file;
    await waitFor(`the desktop gets the conversation with ${what}`, () => {
      const sent = [...chats].find(([, text]) => text.includes('"third"'));
      const name = sent && find(JSON.parse(sent[1]).messages);
      return name && (file = `${parseInt(sent[0])}-${name}`);
    }, 10);
    await sleep(3000);
    if (files().includes(file)) throw new Error(`${what} went to the desktop unasked`);
    wanted.add(file);
    revision++;
    await waitFor(`${what} comes when the desktop asks for it`, () => chats.get(file)?.equals(fs.readFileSync(path.join(home, 'chats', file))), 10);
  };
  await ask('the picture', (messages) => messages[4]?.pictures?.[0]);
  await sleep(1500);
  type('film');
  await waitFor('a video is made', () => made[0]?.kind === 'video', 10);
  await ask('the video', (messages) => messages.at(-1).made?.[0].name);
  await sleep(1000);
  shot('12-chat-video');
  type('song');
  await waitFor('a song is made', () => made[1]?.kind === 'music', 10);
  await ask('the song', (messages) => messages.at(-1).made?.[0].name);
  await sleep(1000);
  shot('13-chat-music');
  spawnSync('osascript', ['-e', 'tell application "System Events" to key code 13 using command down'], { timeout: 20000 });
  await waitFor('the main window is left', () => windows() === '1' && frame()[0] === x, 8);
  const jumps = fs.readFileSync(path.join(home, 'logs/manager.log'), 'utf8').split('\n').filter((l) => l.includes('jumped'));
  if (jumps.length) throw new Error(`the window is seen in another place first: ${jumps.join('; ')}`);
  console.log('ok   the window appears in its place at once');
  rows = [...all, ...all, ...all, ...all];
  await waitFor('with many tasks it is higher', () => frame()[3] > high + 60, 8);
  if (frame()[1] !== y) throw new Error(`the window moved: ${frame()}`);
  shot('8-many-tasks');
  const before = opened;
  await waitFor('the state is read on after a notification', () => opened > before + 1, 8);
  const ps = execFileSync('sh', ['-c', 'ps -o rss=,time= -p $(pgrep -x llm-manager)'], { encoding: 'utf8' }).trim();
  console.log(`     memory (KB) and CPU time: ${ps}`);
  const log = path.join(home, 'logs/manager.log');
  console.log(`     ${fs.existsSync(log) ? fs.readFileSync(log, 'utf8').trim() : 'nobody has answered whether notifications are allowed'}`);
} catch (e) { console.error(e.message); process.exitCode = 1; }
