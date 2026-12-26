import fs from 'node:fs'; import { listen, close, shellWords, send } from './lib.mjs';
let seed = Number(process.argv[4] || 5); const next = n => (seed = (seed * 1103515245 + 12345) % 2147483648) % n; const pick = l => l[next(l.length)];
const port = await listen();
const urls = ['http://api.test', 'http://api.test/', 'http://api.test/a', 'http://api.test/a/', "'http://api.test/a?x=1'", "'http://api.test/a?'", "'http://api.test/?x=1&'", "'http://api.test/a?x=1#f'", "'http://api.test#f'", "'http://api.test?x'", 'api.test/b', 'http://u:p@api.test/a', 'http://u@api.test/a', "'http://api.test/%20%41'", "'http://api.test/a?q=%zz'"];
const text = ['a=1', 'a=1&b=2', "''", "'x y'", "'a=x y'", "'{\"a\":1}'", "'a=%20+%zz'", "'&a=1&'", "'=v'", "'a'", "'a&b=1'", "'a=b=c'", "'é=ü'", "$'l1\\r\\nl2'", "'<x a=\"1\"/>'", "'a=1;b=2'", "'%41=%42'", "'a=\"q\"'", "'@'", "'a[]=1'"];
const enc = [...text.filter(t => t !== "'@'"), "'a b=c d'", "'==x'", "'a%=1'"];
const head = ["'A: 1'", "'a:2'", "'Content-Type: application/json'", "'content-type: application/x-www-form-urlencoded'", "'Content-Type: text/plain; charset=utf-8'", "'Content-Type;'", "'Content-Type:'", "'Accept: x/y'", "'Accept;'", "'Host: h.test'", "'Cookie: z=1'", "'User-Agent: me'", "'Referer: r'", "'Authorization: tok'", "'X:'", "'X-E;'", "'V:   a  b  '", "'Range: bytes=1-2'"];
const form = ['a=1', "'b=x y'", "'c=1;type=text/html'", "'d=@f.txt'", "'e=@f.txt;filename=g.bin;type=a/b'", "'f=\"x;y\"'", "'g= lead'", "'h=x;filename=n'", "'i='", "'j=a\\\\b'", "'k=1;type=text/plain; charset=utf-8'", "'l=\"a\\\"b\"'", "'m=a=b'", "'n=x ; type=a/b'"];
const opts = [() => `-d ${pick(text)}`, () => `--data-raw ${pick(text)}`, () => `--data-urlencode ${pick(enc)}`, () => `--data-binary ${pick(text)}`, () => `-H ${pick(head)}`, () => `-H ${pick(head)}`, () => `-F ${pick(form)}`, () => '-G', () => '-I', () => `-X ${pick(['PUT', 'GET', 'DELETE', 'foo'])}`, () => `-u ${pick(['a:b', 'a:', ':b', 'a:b:c'])}`, () => `-A ${pick(['ua', "''", "'u a'"])}`, () => `-e ${pick(['ref', "''"])}`, () => `-b ${pick(['a=1', "'a=1; b=2'", "'c='"])}`, () => `--json ${pick(["'{}'", 'a=1', "''"])}`, () => '-T f.txt', () => '--compressed', () => `--url-query ${pick(["'a=b c'", "'+r%20'", "'x&y'", "'=v'"])}`, () => `-r ${pick(['1-2', '5', '-3'])}`, () => `--oauth2-bearer tok`, () => `--digest`, () => '--basic', () => '-g'];
const cases = [];
for (let i = 0; i < Number(process.argv[5] || 500); i++) {
  const parts = Array.from({ length: 1 + next(5) }, () => pick(opts)()); parts.splice(next(parts.length + 1), 0, pick(urls));
  const command = `curl ${parts.join(' ')}`;
  if (/ -X (GET|DELETE|foo|PUT).* -I|-I .*-X/.test(command) && / -X/.test(command)) continue;
  if (/oauth2/.test(command) && /--(basic|digest)/.test(command)) continue;
  if (/-F/.test(command) && /-H 'content-type/i.test(command)) continue;
  const w = await shellWords(command); if (w.error) throw new Error(w.error);
  const wire = await send(w.words, port, w.stdin);
  if (/Malformed input/.test(wire.error || '') || /[^ -~]/.test(wire.target)) continue;
  if (wire.headers) wire.headers = wire.headers.filter(h => h[0] !== 'Content-Range');
  if (wire.target && wire.target.includes('?')) { const [a, ...b] = wire.target.split('?'); wire.target = a + '?' + b.join('?').replace(/%[0-9a-f]{2}/g, x => x.toUpperCase()); }
  cases.push({ id: `f${i}`, command, wire, postman: {} });
}
fs.writeFileSync(process.argv[3], '[\n' + cases.map(c => JSON.stringify(c)).join(',\n') + '\n]\n'); close();
console.log(cases.length, cases.filter(c => c.wire.error).length);
