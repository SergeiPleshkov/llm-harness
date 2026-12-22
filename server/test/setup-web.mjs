// Stands in for the download sites and for the desktop in setup-e2e.ps1.
//   node setup-web.mjs files <folder>   makes a small file for every file of catalog.json, writes a catalog for them and
//                                       serves them slowly, so that a download can be interrupted
//   node setup-web.mjs desktop          the desktop's port 8081, which accepts every client, and a model on 8080
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';

const [mode, folder] = process.argv.slice(2);
if (mode === 'desktop') {
  http.createServer((req, res) => {
    req.resume();
    const paired = req.headers.authorization === 'Bearer e2e-Key_1';
    if (req.url === '/hello') return res.end('{"app":"llm-manager"}');
    if (req.url === '/pair') return res.end('{"key":"e2e-Key_1","model":"gemma-4-12b","context":81920}');
    if (!paired) { res.statusCode = 401; return res.end(); }
    res.end(JSON.stringify({ state: 'ready', title: 'Работает', text: 'gemma-4-12b', button: 'Освободить видеокарту', note: '', listTitle: 'Задачи', rows: [['Правка парсера', 'идёт 3 мин']] }));
  }).listen(8081, '127.0.0.1');
  // The model repeats the question.
  http.createServer(async (req, res) => {
    if (req.url === '/health') return res.end('{}');
    if (req.headers.authorization !== 'Bearer e2e-Key_1') { res.statusCode = 401; return res.end(); }
    let body = '';
    for await (const chunk of req) body += chunk;
    const { model, messages } = JSON.parse(body);
    res.end(`data: ${JSON.stringify({ choices: [{ delta: { content: `${model}: ${messages.at(-1).content}` } }] })}\n\ndata: [DONE]\n\n`);
  }).listen(8080, '127.0.0.1');
} else {
  const catalog = JSON.parse(fs.readFileSync(path.join(import.meta.dirname, '..', 'catalog.json'), 'utf8'));
  const port = 18099;
  const local = (file) => {
    const name = file.url.split('/').pop();
    const full = path.join(folder, name);
    if (!fs.existsSync(full)) fs.writeFileSync(full, crypto.randomBytes(name.includes('gemma-4') ? 30e6 : 1e5));
    const bytes = fs.readFileSync(full);
    Object.assign(file, { url: `http://127.0.0.1:${port}/${name}`, size: bytes.length, sha256: crypto.createHash('sha256').update(bytes).digest('hex') });
  };
  for (const file of [...catalog.engine, ...catalog.models.flatMap((m) => m.files)]) local(file);
  catalog.vramGiB = 32;
  http.createServer(async (req, res) => {
    const bytes = fs.readFileSync(path.join(folder, path.basename(req.url)));
    const from = Number(req.headers.range?.match(/\d+/)?.[0] ?? 0);
    res.writeHead(from ? 206 : 200, { 'content-length': bytes.length - from });
    for (let i = from; i < bytes.length && !res.destroyed; i += 250000) {
      res.write(bytes.subarray(i, i + 250000));
      await new Promise((r) => setTimeout(r, 100));
    }
    res.end();
  }).listen(port, '127.0.0.1', () => fs.writeFileSync(path.join(folder, 'catalog.json'), JSON.stringify(catalog)));
}
