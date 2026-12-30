// Stand-in for ComfyUI in the media-server tests: "generates" by writing a file named after the class of each node that saves one.
// The prompt text picks the behaviour: "hang" never finishes, "boom" reports an error.
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';

const arg = (n) => process.argv[process.argv.indexOf(`--${n}`) + 1];
const history = {}, log = [];
const note = (what) => { log.push(what); fs.writeFileSync(path.join(arg('output-directory'), 'calls.json'), JSON.stringify(log)); };
const EXT = { SaveImage: 'png', SaveVideo: 'mp4', Save3DAdvanced: 'glb', SaveAudioAdvanced: 'mp3' };
http.createServer((req, res) => {
  let body = '';
  req.on('data', (d) => { body += d; });
  req.on('end', () => {
    const json = (o) => { res.writeHead(200, { 'content-type': 'application/json' }); res.end(JSON.stringify(o)); };
    if (req.url === '/interrupt' || req.url === '/queue') { note(req.url); return json({}); }
    if (req.url.startsWith('/history/')) return json(history);
    if (req.url !== '/prompt') return json({});
    const graph = JSON.parse(body).prompt, id = `p${Object.keys(history).length + 1}`;
    const text = JSON.stringify(graph);
    for (const n of Object.values(graph)) {
      if (['LoadImage', 'LoadAudio'].includes(n.class_type) && !fs.existsSync(path.join(arg('input-directory'), n.inputs.image ?? n.inputs.audio))) { res.writeHead(400); return res.end('no input picture'); }
      for (const v of Object.values(n.inputs)) if (Array.isArray(v) && !graph[v[0]]) { res.writeHead(400); return res.end('broken link'); }
    }
    if (text.includes('boom')) history[id] = { status: { status_str: 'error', messages: [['execution_error', { node_type: 'KSampler', exception_message: 'out of memory' }]] } };
    else if (text.includes('hang')) note('hang');
    else {
      const outputs = {};
      for (const [node, n] of Object.entries(graph)) if (n.class_type === 'PreviewAny') outputs[node] = { text: ['151.2'] };
      for (const [node, { class_type: by, inputs }] of Object.entries(graph).filter(([, n]) => EXT[n.class_type])) {
        const name = `${inputs.filename_prefix}_1.${EXT[by]}`;
        fs.writeFileSync(path.join(arg('output-directory'), name), `made by ${by}`);
        outputs[node] = by === 'Save3DAdvanced' ? { result: [name, null] } : by === 'SaveAudioAdvanced' ? { audio: [{ filename: name, subfolder: '', type: 'output' }] } : { images: [{ filename: name, subfolder: '', type: 'output' }] };
      }
      history[id] = { status: { status_str: 'success' }, outputs };
    }
    json({ prompt_id: id });
  });
}).listen(Number(arg('port')), '127.0.0.1');
