// Commands of "Copy as cURL" in Safari, for crates/formats/tests/fixtures/transfer/safari.json.
//
//   node gen-safari.mjs <ResourceUtilities.js> <safari.json>
//
// The first file is Source/WebInspectorUI/UserInterface/Models/ResourceUtilities.js of WebKit
// (BSD-2-Clause). Only its function runs here; nothing of it is copied into the fixture.
import fs from 'node:fs';
import vm from 'node:vm';

const [, , source, out] = process.argv;
const text = fs.readFileSync(source, 'utf8');
const from = text.indexOf('static generateCURLCommand');
const body = text.slice(from, text.indexOf('\n    }\n', from) + 6).replace('static generateCURLCommand', 'function');
const generate = vm.runInNewContext(`(${body})`, {
  console: { assert() {} },
  WI: { Resource: Object, Redirect: Object, HTTPUtilities: { RequestMethod: { GET: 'GET' } } },
});

const UA = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.1 Safari/605.1.15';
const B = '----WebKitFormBoundaryAbC123';
const requests = [
  { method: 'GET', url: 'https://shop.test/list?q=a%20b&page=2&arr[]=1&f={x}#top', headers: { Accept: '*/*', 'Accept-Language': 'en-US,en;q=0.9', Cookie: 'a=1; b="x y"; c=%7B1%7D', 'User-Agent': UA } },
  { method: 'GET', url: 'https://shop.test/', headers: {} },
  { method: 'POST', url: 'https://api.test/v1/items?dry=true&x=1', headers: { 'Content-Type': 'application/json', Authorization: 'Bearer a.b-c_d==' }, body: '{"name":"it\'s \\"new\\"!","path":"C:\\\\dir","price":"$5 `x` $(y)","list":[1,2,{"a":null}]}' },
  { method: 'POST', url: 'https://api.test/pretty', headers: { 'Content-Type': 'application/json;charset=UTF-8' }, body: '{\n  "a": "b",\r\n  "tab": "x\ty"\n}\n' },
  { method: 'POST', url: 'https://api.test/unicode', headers: { 'Content-Type': 'text/plain', 'X-Note': 'caf\u00e9 \u65e5\u672c' }, body: 'caf\u00e9 \u65e5\u672c \ud83d\ude00 \u0001\u007f\u0085 end!' },
  // Safari writes \xe9 for é. The text Ã© would become \xc3\xa9, which is é in every shell and here.
  { method: 'POST', url: 'https://api.test/latin', headers: { 'Content-Type': 'text/plain' }, body: '\u00e9\u00e8 1\u00e9f \u00ff' },
  { method: 'POST', url: 'https://api.test/login', headers: { 'Content-Type': 'application/x-www-form-urlencoded' }, body: 'user=a%40b.c&pass=p%26w%21+x&remember=&t%5B%5D=1' },
  { method: 'PUT', url: 'https://api.test/x', headers: { 'Content-Type': 'text/xml' }, body: '<a b="c">d &amp; e</a>' },
  { method: 'DELETE', url: 'https://api.test/x/1', headers: { 'X-A': 'b' } },
  { method: 'OPTIONS', url: 'https://api.test/x/1', headers: { 'Access-Control-Request-Method': 'POST' } },
  { method: 'POST', url: 'https://api.test/upload', headers: { 'Content-Type': `multipart/form-data; boundary=${B}` }, body: `--${B}\r\nContent-Disposition: form-data; name="title"\r\n\r\nIt's "x" & y\r\n--${B}--\r\n` },
];
// Hard text of every kind, the same in every run.
let seed = 11;
const next = n => (seed = (seed * 1103515245 + 12345) % 2147483648) % n;
const bits = ['"', '\\', '\\\\', '\\"', '^', '%', '&', '|', '<', '>', "'", '`', '$', '$a', '!', '(', ')', '\n', '\r\n', ' ', '  ', 'a', 'B1', '{', '}', '[', ']', ';', ',', '=', '#', '~', '*', '?', '@', '\u00e9', '\u00ff', '\u20ac', '\ud83d\ude00', '\\\n'];
const hard = (n, set) => Array.from({ length: n }, () => set[next(set.length)]).join('');
const flat = bits.filter(b => !/[\r\n]/.test(b));
for (let i = 0; i < 40; i++) requests.push({ method: 'POST', url: `https://api.test/${i}`, headers: { 'Content-Type': 'text/plain', 'X-Hard': `${hard(6, flat)}.` }, body: `.${hard(12, bits)}` });

const cases = [];
for (const r of requests) {
  const now = generate({ url: r.url, requestMethod: r.method, requestHeaders: r.headers, requestDataContentType: r.headers['Content-Type'], requestData: r.body });
  const given = { method: r.method, url: r.url, headers: Object.entries(r.headers), body: r.body ?? null };
  cases.push({ browser: 'safari', command: now, ...given });
  // Until 2022 it was --data-binary for everything that is no form.
  if (now.includes('--data-raw ')) cases.push({ browser: 'safari-15', command: now.replace('--data-raw ', '--data-binary '), ...given });
}
fs.writeFileSync(out, '[\n' + cases.map(c => JSON.stringify(c)).join(',\n') + '\n]\n');
console.log(cases.length, 'commands,', fs.statSync(out).size, 'bytes');
