import fs from 'node:fs'; import path from 'node:path'; import vm from 'node:vm'; import { stripTypeScriptTypes } from 'node:module';
const [, , src, out] = process.argv;
function chrome(file) {
  const text = fs.readFileSync(path.join(src, file), 'utf8');
  const from = text.indexOf('static async generateCurlCommand');
  const to = text.indexOf('\n  }\n', from) + 4;
  let fn = text.slice(from, to).replace('static async', 'async function').replace('NetworkLogView.#getValidClipboardUrl(request.url())', 'request.url()');
  fn = stripTypeScriptTypes(fn, { mode: 'strip' }).replace('async function generateCurlCommand', 'async function').replace(/^async function/, 'async function');
  const ctx = vm.createContext({ Protocol: { Security: { SecurityState: { Insecure: 'insecure' } } } });
  const f = vm.runInContext(`(${fn})`, ctx);
  return (r, platform) => f({
    url: () => r.url, requestFormData: async () => r.body ?? null, requestMethod: r.method,
    requestHeaders: () => r.headers.map(([name, value]) => ({ name, value })), securityState: () => r.insecure ? 'insecure' : 'secure',
  }, platform);
}
function firefox(file) {
  const ctx = vm.createContext({ exports: {} });
  const f = vm.runInContext(fs.readFileSync(path.join(src, file), 'utf8') + '\nCurl', ctx);
  return (r, platform) => f.generateCommand({
    url: r.url, method: r.method, headers: r.headers.map(([name, value]) => ({ name, value })), httpVersion: 'HTTP/2',
    postDataText: r.body, responseHeaders: [{ name: 'content-encoding', value: 'gzip' }],
  }, platform === 'win' ? 'WINNT' : 'Darwin');
}
const browsers = { 'chrome': chrome('NetworkLogView.ts'), 'chrome-109': chrome('NetworkLogView-109.ts'), 'firefox': firefox('curl-firefox.js') };
// What cannot be written in a Windows command line at all.
const line = s => s.replace(/\r?\n|\r/g, '\n');
const lost = {
  'chrome': s => line(s.replace(/[^ -~\r\n]/g, ' ')),
  // It puts a ^ between the two halves of an emoji.
  'chrome-109': s => s.replace(/\r?\n/g, '\n').replace(/[\ud800-\udfff]/g, '\ufffd'),
  'firefox': s => line(s.replace(/[\x00-\x08\x0B\x0E-\x1F\x7F-\x9F]/g, '').replace(/[^\S\r\n]/g, ' ')),
};
const UA = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36';
const B = '----WebKitFormBoundaryAbC123';
const requests = [
  { method: 'GET', url: 'https://shop.test/list?q=a%20b&page=2&arr[]=1&f={x}#top', headers: [['accept', '*/*'], ['accept-language', 'en-US,en;q=0.9'], ['cookie', 'a=1; b="x y"; c=%7B1%7D'], ['sec-ch-ua', '"Not_A Brand";v="99", "Chromium";v="143"'], ['user-agent', UA], ['x-empty', ''], ['if-none-match', 'W/"a\\b"']] },
  { method: 'GET', url: 'https://shop.test/', headers: [] },
  { method: 'POST', url: 'https://api.test/v1/items?dry=true&x=1', insecure: true, headers: [['content-type', 'application/json'], ['authorization', 'Bearer a.b-c_d=='], ['origin', 'https://shop.test']], body: '{"name":"it\'s \\"new\\"!","path":"C:\\\\dir\\\\%PATH%\\\\","price":"$5 `x` $(y) ^z^ & | < >","list":[1,2,{"a":null}],"pct":"100% 5%d"}' },
  { method: 'POST', url: 'https://api.test/pretty', headers: [['content-type', 'application/json;charset=UTF-8']], body: '{\n  "a": "b",\r\n  "tab": "x\ty"\n}\n' },
  { method: 'POST', url: 'https://api.test/unicode', headers: [['content-type', 'text/plain'], ['x-note', 'caf\u00e9 \u65e5\u672c']], body: 'caf\u00e9 \u65e5\u672c \ud83d\ude00 \u0001\u007f\u0085 end!' },
  { method: 'POST', url: 'https://api.test/login', headers: [['content-type', 'application/x-www-form-urlencoded']], body: 'user=a%40b.c&pass=p%26w%21+x&remember=&t%5B%5D=1' },
  { method: 'PUT', url: 'https://api.test/x', headers: [['content-type', 'text/xml']], body: '<a b="c">d &amp; e</a>' },
  { method: 'PATCH', url: 'https://api.test/x', headers: [['content-type', 'application/graphql']], body: 'query { a(b: "c\\\\") }\\' },
  { method: 'DELETE', url: 'https://api.test/x/1', headers: [['x-a', 'b']] },
  { method: 'OPTIONS', url: 'https://api.test/x/1', headers: [['access-control-request-method', 'POST']] },
  { method: 'POST', url: 'https://api.test/upload', headers: [['content-type', `multipart/form-data; boundary=${B}`]], body: `--${B}\r\nContent-Disposition: form-data; name="title"\r\n\r\nIt's "x" & y\r\n--${B}\r\nContent-Disposition: form-data; name="photo"; filename="a b.png"\r\nContent-Type: image/png\r\n\r\n\r\n--${B}--\r\n` },
];
// Hard text of every kind, the same in every run.
let seed = 7; const next = n => (seed = (seed * 1103515245 + 12345) % 2147483648) % n;
const bits = ['"', '""', '\\', '\\\\', '\\"', '^', '^^', '%', '%A%', '%%', '&', '|', '<', '>', "'", '`', '$', '$a', '!', '(', ')', '\n', '\r\n', '\n\n', ' ', '  ', 'a', 'B1', '{', '}', '[', ']', ';', ',', '=', '#', '~', '*', '?', '@', '\u00e9', '^"', '"^', '\\\n'];
const hard = (n, set) => Array.from({ length: n }, () => set[next(set.length)]).join('');
const flat = bits.filter(b => !/[\r\n]/.test(b));
for (let i = 0; i < 25; i++) requests.push({ method: 'POST', url: `https://api.test/${i}`, headers: [['content-type', 'text/plain'], ['x-hard', `${hard(6, flat)}.`]], body: `.${hard(12, bits)}` });

const cases = [];
for (const [browser, make] of Object.entries(browsers)) for (const platform of ['unix', 'win']) for (const given of requests) {
  // Firefox writes "-H 'x-empty: '", which removes the header.
  const r = browser === 'firefox' ? { ...given, headers: given.headers.filter(h => h[1]) } : given;
  // Firefox writes only the last line of a body that is no multipart body.
  const shown = browser === 'firefox' && r.body && !r.body.startsWith('--') ? r.body.split('\r\n').at(-1) : r.body;
  if (browser === 'firefox' && r.body && !shown) continue;
  const f = platform === 'win' ? lost[browser] : s => s;
  cases.push({ browser, platform, command: (await make(r, platform)).toWellFormed(), method: r.method, url: r.url, headers: r.headers.map(h => h.map(v => f(v).trim())), body: shown === undefined ? null : f(shown), insecure: Boolean(r.insecure) && browser !== 'firefox' });
}
fs.writeFileSync(out, '[\n' + cases.map(c => JSON.stringify(c)).join(',\n') + '\n]\n');
console.log(cases.length, fs.statSync(out).size);
