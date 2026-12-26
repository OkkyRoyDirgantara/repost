// Runs the generators over real requests from the surveyed collections, Node against host.
const { Request } = require('postman-collection'), { HostClient, KIND } = require('../node/lib/host-client.js');
const fs = require('fs'), path = require('path');
const dir = path.join(__dirname, '../../u1-isolation/survey/corpus');
const names = { 'curl/cURL': 'curl', 'javascript/Fetch': 'js-fetch', 'nodejs/Axios': 'nodejs-axios', 'python/Requests': 'python-requests', 'go/Native': 'golang', 'java/OkHttp': 'java-okhttp', 'java/Unirest': 'java-unirest', 'php/cURL': 'php-curl', 'php/Guzzle': 'php-guzzle', 'csharp/HttpClient': 'csharp-httpclient', 'csharp/RestSharp': 'csharp-restsharp' };
const reqs = [];
for (const f of fs.readdirSync(dir).filter((f) => f.endsWith('.json'))) {
  let doc; try { doc = JSON.parse(fs.readFileSync(path.join(dir, f))); } catch { continue; }
  const mine = []; const walk = (n) => (n.item || []).filter(Boolean).forEach((i) => (i.item ? walk(i) : i.request && mine.push([f + '/' + i.name, i.request])));
  walk(doc.collection || doc); for (let k = 0; k < Math.min(6, mine.length); k++) reqs.push(mine[Math.floor(k * mine.length / Math.min(6, mine.length))]);
}
(async () => {
  const host = new HostClient({ mode: 'codegen' }); const waiting = new Map(); let next = 0, ready; const isReady = new Promise((r) => { ready = r; });
  host.on('frame', (k, p) => { if (k === KIND.Ready) ready(); else if (k === KIND.ToolResult) { const m = JSON.parse(p); waiting.get(m.id)(m); waiting.delete(m.id); } else console.log(k, String(p).slice(0, 200)); });
  host.on('close', (c, s) => { if (waiting.size) { console.log('HOST CLOSED', c, s); process.exit(1); } });
  const tool = (name, ...args) => new Promise((r) => { const id = next++; waiting.set(id, r); host.send(KIND.Tool, JSON.stringify({ id, name, args })); });
  await isReady; let n = 0, same = 0, errs = 0, shown = 0;
  console.log = ((l) => (...a) => (String(a[0]).includes("isn't supported") ? 0 : l(...a)))(console.log);
  for (const [name, r] of reqs) for (const [id, d] of Object.entries(names)) {
    const g = require(`postman-code-generators/codegens/${d}`); const o = Object.fromEntries(g.getOptions().map((x) => [x.id, x.default])); let a;
    try { g.convert(new Request(JSON.parse(JSON.stringify(r))), o, (e, t) => { a = e ? 'error: ' + (e.message || e) : t; }); } catch (e) { a = 'error: ' + e.message; }
    const x = await tool('convert', id, r, o); const b = 'error' in x ? 'error: ' + x.error : x.value; n++; if (String(a).startsWith('error: ')) errs++;
    if (a === b) same++; else if (shown++ < 8) console.log(id, name, '\n  node', JSON.stringify(a)?.slice(0, 250), '\n  host', JSON.stringify(b)?.slice(0, 250));
  }
  console.log(`requests ${reqs.length}, snippets ${n}, equal ${same}, node errors ${errs}`); host.child.stdin.end();
})();
