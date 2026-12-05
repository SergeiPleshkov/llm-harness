// Chat backends for the eval: llama.cpp (OpenAI-compatible streaming) and Ollama (native /api/chat streaming).
// Tasks speak one neutral message format; each adapter converts it.
//   {role:'system'|'user', content: string | [{type:'text',text}|{type:'image',b64,mime}]}
//   {role:'assistant', content, toolCalls:[{id,name,args}]}
//   {role:'tool', toolCallId, name, content}
// chat() returns {content, reasoning, toolCalls, finish, promptTokens, completionTokens, ttftMs, totalMs,
//                 decodeTps, prefillTps, assistantMessage}
import fs from 'node:fs';

export function makeBackend(cfg) {
  const key = cfg.keyFile && fs.existsSync(cfg.keyFile) ? fs.readFileSync(cfg.keyFile, 'utf8').trim() : cfg.apiKey || '';
  const impl = cfg.kind === 'ollama' ? ollamaChat : llamacppChat;
  return { cfg, chat: (req) => impl({ ...cfg, key }, req) };
}

const SAMPLING = { temperature: 0.6, top_p: 0.95, top_k: 20 };

async function* lines(res) {
  const dec = new TextDecoder();
  let buf = '';
  for await (const chunk of res.body) {
    buf += dec.decode(chunk, { stream: true });
    let i;
    while ((i = buf.indexOf('\n')) >= 0) {
      const line = buf.slice(0, i).trim();
      buf = buf.slice(i + 1);
      if (line) yield line;
    }
  }
  if (buf.trim()) yield buf.trim();
}

function stripThink(content) {
  // A template without a reasoning parser leaves <think>...</think> in the content.
  const m = content.match(/^[\s\S]*?<\/think>\s*/);
  return m ? { content: content.slice(m[0].length), reasoning: m[0] } : { content, reasoning: '' };
}

function finish(out, t0, tFirst) {
  const totalMs = Date.now() - t0;
  const split = stripThink(out.content);
  out.content = split.content;
  out.reasoning = (out.reasoning || '') + split.reasoning;
  out.totalMs = totalMs;
  out.ttftMs = tFirst ? tFirst - t0 : totalMs;
  if (!out.decodeTps && out.completionTokens && totalMs > out.ttftMs) {
    out.decodeTps = out.completionTokens / ((totalMs - out.ttftMs) / 1000);
  }
  out.assistantMessage = { role: 'assistant', content: out.content, toolCalls: out.toolCalls };
  return out;
}

function toOpenAI(m) {
  if (m.role === 'tool') return { role: 'tool', tool_call_id: m.toolCallId, content: m.content };
  if (m.role === 'assistant') {
    const o = { role: 'assistant', content: m.content || '' };
    if (m.toolCalls?.length) {
      o.tool_calls = m.toolCalls.map((c) => ({ id: c.id, type: 'function', function: { name: c.name, arguments: JSON.stringify(c.args) } }));
    }
    return o;
  }
  if (typeof m.content === 'string') return { role: m.role, content: m.content };
  return {
    role: m.role,
    content: m.content.map((p) => (p.type === 'image'
      ? { type: 'image_url', image_url: { url: `data:${p.mime || 'image/png'};base64,${p.b64}` } }
      : { type: 'text', text: p.text })),
  };
}

async function llamacppChat(cfg, req) {
  const body = {
    model: cfg.model, stream: true, stream_options: { include_usage: true },
    messages: req.messages.map(toOpenAI), max_tokens: req.maxTokens ?? 16384,
    ...SAMPLING, temperature: req.temperature ?? SAMPLING.temperature, seed: req.seed ?? 1,
    chat_template_kwargs: { enable_thinking: req.think !== false },
  };
  if (req.tools?.length) body.tools = req.tools;
  const t0 = Date.now();
  const res = await fetch(`${cfg.baseUrl}/v1/chat/completions`, {
    method: 'POST', signal: AbortSignal.timeout(req.timeoutMs ?? 900000),
    headers: { 'content-type': 'application/json', ...(cfg.key ? { authorization: `Bearer ${cfg.key}` } : {}) },
    body: JSON.stringify(body),
  });
  if (!res.ok) throw new Error(`HTTP ${res.status}: ${(await res.text()).slice(0, 300)}`);
  const out = { content: '', reasoning: '', toolCalls: [], finish: '', promptTokens: 0, completionTokens: 0 };
  const acc = new Map();
  let tFirst = 0;
  for await (const line of lines(res)) {
    if (!line.startsWith('data:')) continue;
    const data = line.slice(5).trim();
    if (data === '[DONE]') break;
    const j = JSON.parse(data);
    const ch = j.choices?.[0];
    const d = ch?.delta;
    if (d) {
      if (d.content) { out.content += d.content; tFirst ||= Date.now(); }
      if (d.reasoning_content) { out.reasoning += d.reasoning_content; tFirst ||= Date.now(); }
      for (const tc of d.tool_calls || []) {
        const a = acc.get(tc.index ?? 0) || { id: tc.id, name: '', args: '' };
        if (tc.id) a.id = tc.id;
        if (tc.function?.name) a.name += tc.function.name;
        if (tc.function?.arguments) a.args += tc.function.arguments;
        acc.set(tc.index ?? 0, a);
        tFirst ||= Date.now();
      }
    }
    if (ch?.finish_reason) out.finish = ch.finish_reason;
    if (j.usage) { out.promptTokens = j.usage.prompt_tokens; out.completionTokens = j.usage.completion_tokens; }
    if (j.timings) { out.decodeTps = j.timings.predicted_per_second; out.prefillTps = j.timings.prompt_per_second; }
  }
  out.toolCalls = [...acc.values()].map((a, i) => {
    let args = {};
    try { args = a.args ? JSON.parse(a.args) : {}; } catch { args = { __invalid_json: a.args }; }
    return { id: a.id || `call_${i}`, name: a.name, args };
  });
  return finish(out, t0, tFirst);
}

function toOllama(m) {
  if (m.role === 'tool') return { role: 'tool', tool_name: m.name, content: m.content };
  if (m.role === 'assistant') {
    const o = { role: 'assistant', content: m.content || '' };
    if (m.toolCalls?.length) o.tool_calls = m.toolCalls.map((c) => ({ function: { name: c.name, arguments: c.args } }));
    return o;
  }
  if (typeof m.content === 'string') return { role: m.role, content: m.content };
  return {
    role: m.role,
    content: m.content.filter((p) => p.type === 'text').map((p) => p.text).join('\n'),
    images: m.content.filter((p) => p.type === 'image').map((p) => p.b64),
  };
}

async function ollamaChat(cfg, req) {
  const body = {
    model: cfg.model, stream: true, think: req.think !== false, keep_alive: '60m',
    messages: req.messages.map(toOllama),
    options: { ...SAMPLING, temperature: req.temperature ?? SAMPLING.temperature, seed: req.seed ?? 1, num_ctx: cfg.numCtx ?? 65536, num_predict: req.maxTokens ?? 16384 },
  };
  if (req.tools?.length) body.tools = req.tools;
  const t0 = Date.now();
  const res = await fetch(`${cfg.baseUrl}/api/chat`, {
    method: 'POST', signal: AbortSignal.timeout(req.timeoutMs ?? 900000),
    headers: { 'content-type': 'application/json' }, body: JSON.stringify(body),
  });
  if (!res.ok) throw new Error(`HTTP ${res.status}: ${(await res.text()).slice(0, 300)}`);
  const out = { content: '', reasoning: '', toolCalls: [], finish: '', promptTokens: 0, completionTokens: 0 };
  let tFirst = 0;
  for await (const line of lines(res)) {
    const j = JSON.parse(line);
    if (j.error) throw new Error(`ollama: ${j.error}`);
    const m = j.message;
    if (m) {
      if (m.content) { out.content += m.content; tFirst ||= Date.now(); }
      if (m.thinking) { out.reasoning += m.thinking; tFirst ||= Date.now(); }
      for (const tc of m.tool_calls || []) {
        let args = tc.function.arguments;
        if (typeof args === 'string') { try { args = JSON.parse(args); } catch { args = { __invalid_json: args }; } }
        out.toolCalls.push({ id: `call_${out.toolCalls.length}`, name: tc.function.name, args: args || {} });
        tFirst ||= Date.now();
      }
    }
    if (j.done) {
      out.finish = j.done_reason || '';
      out.promptTokens = j.prompt_eval_count || 0;
      out.completionTokens = j.eval_count || 0;
      if (j.eval_duration) out.decodeTps = j.eval_count / (j.eval_duration / 1e9);
      if (j.prompt_eval_duration && j.prompt_eval_count) out.prefillTps = j.prompt_eval_count / (j.prompt_eval_duration / 1e9);
    }
  }
  if (out.finish === 'stop' && out.toolCalls.length) out.finish = 'tool_calls';
  return finish(out, t0, tFirst);
}

export async function unloadOllama(cfg) {
  try {
    await fetch(`${cfg.baseUrl}/api/generate`, {
      method: 'POST', headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ model: cfg.model, keep_alive: 0 }),
    });
  } catch { /* best effort */ }
}
