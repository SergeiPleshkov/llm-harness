// Throwaway: which search engines answer from this PC.   node scratch/search.mjs
import http from 'node:http';
const { parseSearchResults, parseFeed, fetchPage } = await import('../server/mcp/web.mjs');
const UA = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36';
const Q = ['Metro Warszawskie regulamin odpowiedzialność karna', 'art. 288 kodeks karny zniszczenie mienia tekst', 'курс доллара к злотому сегодня', 'llama.cpp latest release', 'погода в Варшаве завтра', 'Kodeks wykroczeń art. 54'];
for (const q of Q) {
  for (const [name, url, opt, parse] of [
    ['ddg', 'https://html.duckduckgo.com/html/', { method: 'POST', body: new URLSearchParams({ q }) }, (t) => parseSearchResults(t)],
    ['bing', `https://www.bing.com/search?${new URLSearchParams({ q, format: 'rss', count: '8' })}`, {}, (t) => parseFeed(t)],
  ]) {
    try {
      const r = await fetch(url, { ...opt, headers: { 'user-agent': UA, 'accept-language': 'en;q=1.0, *;q=0.5' } });
      const t = await r.text(), found = parse(t);
      console.log(`${name} ${r.status} ${t.length} bytes, ${found.length} results: ${q}`);
      for (const f of found.slice(0, 4)) console.log(`    ${f.title.slice(0, 80)} | ${f.url.slice(0, 110)} | ${f.snippet.slice(0, 100)}`);
      if (!found.length) console.log('    ' + t.slice(0, 300).replace(/\s+/g, ' '));
    } catch (e) { console.log(`${name} failed: ${e.cause?.code ?? e.message}`); }
  }
  await new Promise((r) => setTimeout(r, 4000));
}
for (const u of ['https://pl.wikipedia.org/wiki/Metro_w_Warszawie', 'https://en.wikipedia.org/wiki/Warsaw_Metro']) {
  await fetchPage({ url: u }).then((t) => console.log('page ok', u, t.length), (e) => console.log('page', e.message));
  await fetch(u, { headers: { 'user-agent': 'llm-web-reader/1.0' } }).then((r) => console.log('  with a plain name', r.status));
}
