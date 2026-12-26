// Compares snippets: original package in Node against the bundle in script-host.
const { Request } = require('postman-collection'), { HostClient, KIND } = require('../lib/host-client.js');
const fs = require('node:fs'), path = require('node:path');
const names = { 'curl/cURL': 'curl', 'javascript/Fetch': 'js-fetch', 'nodejs/Axios': 'nodejs-axios', 'python/Requests': 'python-requests', 'go/Native': 'golang', 'java/OkHttp': 'java-okhttp', 'java/Unirest': 'java-unirest', 'php/cURL': 'php-curl', 'php/Guzzle': 'php-guzzle', 'csharp/HttpClient': 'csharp-httpclient', 'csharp/RestSharp': 'csharp-restsharp' };
const h = (...l) => l.map(([key, value, disabled]) => ({ key, value, ...(disabled ? { disabled } : {}) }));
const raw = (text, language) => ({ mode: 'raw', raw: text, options: { raw: { language } } });
const requests = {
  simpleGet: { method: 'GET', url: 'https://example.com/get' },
  stringUrl: 'https://example.com/a?b=c',
  query: { method: 'GET', url: 'https://example.com/get?a=1&b=two words&c=%20x&d&e=&f=é日本&g={{var}}&h=a%2Bb+c&i=[1]&j="q"&k=\'s\'' },
  path: { method: 'GET', url: { raw: 'https://example.com:8443/a/:id/b?x=1', protocol: 'https', host: ['example', 'com'], port: '8443', path: ['a', ':id', 'b'], query: [{ key: 'x', value: '1' }, { key: 'off', value: '2', disabled: true }], variable: [{ key: 'id', value: '7 7' }] } },
  variables: { method: 'GET', url: '{{base}}/a/{{id}}', header: h(['X-Var', '{{token}}']) },
  noScheme: { method: 'GET', url: 'example.com/x' },
  headers: { method: 'GET', url: 'https://example.com', header: h(['A', '1'], ['a', '2'], ['Quote', 'say "hi" it\'s'], ['Back', 'c:\\dir'], ['Off', 'x', true], ['Empty', ''], ['Spaces ', ' v '], ['Uni', 'é✓'], ['Percent', '100%d $HOME `id` $(id)'], ['', 'no key']) },
  json: { method: 'POST', url: 'https://example.com/post', header: h(['Content-Type', 'application/json']), body: raw('{\n  "a": 1,\n  "b": "text \\"q\\" \\\\ \\n é 日本 😀",\n  "c": [true, null, 1.50, 12345678901234567890],\n  "d": {"$x": "`y` ${z}"}\n}', 'json') },
  jsonInvalid: { method: 'POST', url: 'https://example.com/post', header: h(['Content-Type', 'application/json']), body: raw('{ "a": {{value}}, }', 'json') },
  jsonNoHeader: { method: 'PUT', url: 'https://example.com/put', body: raw('{"a":"x"}', 'json') },
  text: { method: 'POST', url: 'https://example.com/post', header: h(['Content-Type', 'text/plain']), body: raw('line 1\r\nline "2"\n\ttab \\t \'single\' $var %s {0} é', 'text') },
  xml: { method: 'POST', url: 'https://example.com/post', header: h(['Content-Type', 'application/xml']), body: raw('<?xml version="1.0"?>\n<a b="c">\n  <!-- x -->&amp;\n</a>', 'xml') },
  emptyRaw: { method: 'POST', url: 'https://example.com/post', body: raw('', 'text') },
  urlencoded: { method: 'POST', url: 'https://example.com/post', header: h(['Content-Type', 'application/x-www-form-urlencoded']), body: { mode: 'urlencoded', urlencoded: [{ key: 'a', value: '1' }, { key: 'b c', value: 'x & y = "z"' }, { key: 'off', value: 'n', disabled: true }, { key: 'é', value: '%41 + \'q\'' }, { key: 'a', value: 'again' }] } },
  formdata: { method: 'POST', url: 'https://example.com/post', body: { mode: 'formdata', formdata: [{ key: 'a', value: '1', type: 'text' }, { key: 'json', value: '{"x":"y"}', type: 'text', contentType: 'application/json' }, { key: 'f', src: '/tmp/file name.txt', type: 'file' }, { key: 'many', src: ['/a/1.png', '/b/2.png'], type: 'file' }, { key: 'off', value: 'z', type: 'text', disabled: true }, { key: 'none', src: null, type: 'file' }, { key: 'q"\'', value: 'line\nbreak', type: 'text' }] } },
  file: { method: 'POST', url: 'https://example.com/post', header: h(['Content-Type', 'image/png']), body: { mode: 'file', file: { src: '/tmp/a b.png' } } },
  fileContent: { method: 'POST', url: 'https://example.com/post', body: { mode: 'file', file: { content: 'text "x"' } } },
  graphql: { method: 'POST', url: 'https://example.com/graphql', header: h(['Content-Type', 'application/json']), body: { mode: 'graphql', graphql: { query: 'query Q($id: ID!) {\n  item(id: $id) { name }\n}', variables: '{"id": "1"}' } } },
  graphqlBad: { method: 'POST', url: 'https://example.com/graphql', body: { mode: 'graphql', graphql: { query: '{ a }', variables: '{bad' } } },
  bodyDisabled: { method: 'POST', url: 'https://example.com/post', body: { ...raw('x', 'text'), disabled: true } },
  getBody: { method: 'GET', url: 'https://example.com/get', body: raw('{"a":1}', 'json') },
  custom: { method: 'PROPFIND', url: 'https://example.com/dav', header: h(['Depth', '1']) },
  head: { method: 'HEAD', url: 'https://example.com/' }, delete: { method: 'DELETE', url: 'https://example.com/x' }, options: { method: 'OPTIONS', url: 'https://example.com/x' }, patch: { method: 'PATCH', url: 'https://example.com/x', body: raw('[1,2]', 'json') },
  userInfo: { method: 'GET', url: 'https://user:pa%40ss@example.com/x#hash' }, ip: { method: 'GET', url: 'http://[::1]:8080/a' }, idn: { method: 'GET', url: 'https://exämple.com/ü' },
  big: { method: 'POST', url: 'https://example.com/post', header: h(['Content-Type', 'application/json']), body: raw(JSON.stringify(Array.from({ length: 2000 }, (_, i) => ({ i, name: `row ${i}`, ok: i % 2 === 0 })), null, 2), 'json') },
  ntlm: { method: 'GET', url: 'https://example.com/ntlm', auth: { type: 'ntlm', ntlm: [{ key: 'username', value: 'u' }, { key: 'password', value: 'p' }, { key: 'domain', value: 'd' }] } },
  profile: { method: 'POST', url: 'https://example.com/post', header: h(['Content-Type', 'application/vnd.api+json']), protocolProfileBehavior: { disableBodyPruning: true }, body: raw('{"a": "é"}', 'json') },
  // From the recordings of this spike.
  ...Object.fromEntries(['collection.json', 'collection-api.json'].flatMap((f) => { const out = []; const walk = (n) => (n.item || []).forEach((i) => (i.item ? walk(i) : out.push([`${f}/${i.name}`, i.request]))); walk(JSON.parse(fs.readFileSync(path.join(__dirname, '../../golden', f)))); return out; }))
};
const variants = (options) => {
  const base = Object.fromEntries(options.map((o) => [o.id, o.default]));
  const out = [['no options', undefined], ['defaults', base]];
  for (const o of options) {
    if (o.type === 'boolean') out.push([`${o.id}=${!o.default}`, { ...base, [o.id]: !o.default }]);
    else if (o.type === 'enum') for (const v of o.availableOptions) out.push([`${o.id}=${v}`, { ...base, [o.id]: v }]);
    else out.push([`${o.id}=7`, { ...base, [o.id]: 7 }]);
  }
  return out;
};
(async () => {
  const start = performance.now();
  const host = new HostClient({ mode: 'codegen' });
  const waiting = new Map(); let next = 0, ready;
  const isReady = new Promise((r) => { ready = r; });
  host.on('frame', (kind, payload) => {
    if (kind === KIND.Ready) ready(JSON.parse(payload));
    else if (kind === KIND.ToolResult) { const m = JSON.parse(payload); waiting.get(m.id)(m); waiting.delete(m.id); } else console.log(kind, String(payload));
  });
  const tool = (name, ...args) => new Promise((r) => { const id = next++; waiting.set(id, r); host.send(KIND.Tool, JSON.stringify({ id, name, args })); });
  console.log('ready', await isReady, (performance.now() - start).toFixed(0), 'ms');
  const listed = (await tool('list')).value;
  const sum = {}; let shown = 0, times = [];
  for (const [id, dir] of Object.entries(names)) {
    const g = require(`postman-code-generators/codegens/${dir}`);
    const s = (sum[id] = { cases: 0, equal: 0, errors: 0, options: JSON.stringify(g.getOptions()) === JSON.stringify(listed.find((l) => l.id === id).options) });
    for (const [rn, request] of Object.entries(requests)) for (const [vn, options] of variants(g.getOptions())) {
      let a, b;
      try { g.convert(new Request(JSON.parse(JSON.stringify(request))), options || {}, (e, t) => { a = e ? 'error: ' + (e.message || e) : t; }); } catch (e) { a = 'error: ' + e.message; }
      const t = performance.now();
      const r = await tool('convert', id, request, options);
      times.push(performance.now() - t);
      b = 'error' in r ? 'error: ' + r.error : r.value;
      s.cases++;
      if (String(a).startsWith('error: ')) s.errors++;
      if (a === b) s.equal++;
      else if (shown++ < 12) console.log(`${id} ${rn} ${vn}\n  node: ${JSON.stringify(a)?.slice(0, 300)}\n  host: ${JSON.stringify(b)?.slice(0, 300)}`);
    }
  }
  console.table(sum);
  times.sort((a, b) => a - b);
  console.log('snippet time ms: median', times[times.length >> 1].toFixed(2), 'max', times.at(-1).toFixed(1), 'of', times.length, '| requests', Object.keys(requests).length);
  host.child.stdin.end();
})();
