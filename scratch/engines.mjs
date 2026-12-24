// Throwaway: public search services that need no key, asked from this PC. No model is used.   node scratch/engines.mjs
const Q = ['Metro Warszawskie regulamin odpowiedzialność karna', 'art. 288 kodeks karny zniszczenie mienia tekst', 'курс доллара к злотому сегодня', 'llama.cpp latest release', 'погода в Варшаве завтра', 'cena biletu 30-dniowego Warszawa ZTM 2026'];
const E = { exa: ['https://mcp.exa.ai/mcp', 'web_search_exa', (q) => ({ query: q, numResults: 6 })],
  parallel: ['https://mcp.parallel.ai/mcp', 'web_search', (q) => ({ objective: q, search_queries: [q] })] };
for (const [name, [url, tool, args]] of Object.entries(E)) {
  let id = 0, session;
  const rpc = async (method, params) => {
    const r = await fetch(url, { method: 'POST', signal: AbortSignal.timeout(20000), headers: { 'content-type': 'application/json', accept: 'application/json, text/event-stream', 'user-agent': 'llm-web-reader/1.0', ...(session && { 'mcp-session-id': session }) },
      body: JSON.stringify({ jsonrpc: '2.0', id: ++id, method, params }) });
    session = r.headers.get('mcp-session-id') || session;
    return [r.status, await r.text()];
  };
  const show = async (what, cut, ...a) => {
    const t = Date.now();
    try { const [s, x] = await rpc(...a); console.log(`\n== ${name} ${what}: HTTP ${s}, ${x.length} chars, ${Date.now() - t} ms\n${x.slice(0, cut)}`); } catch (e) { console.log(`\n== ${name} ${what} failed: ${e.cause?.code ?? e.message}`); }
  };
  await show('without initialize', 300, 'tools/call', { name: tool, arguments: args('test') });
  await show('initialize', 300, 'initialize', { protocolVersion: '2025-03-26', capabilities: {}, clientInfo: { name: 'llm-web', version: '1.0' } });
  await show('list', 5000, 'tools/list', {});
  for (const q of Q) await show(q, 2200, 'tools/call', { name: tool, arguments: args(q) });
}
