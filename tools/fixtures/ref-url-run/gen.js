// node gen.js fixture <out-dir> | node gen.js fuzz <count> <seed> <out-file>
const fs = require('fs'), path = require('path');
const { Url, QueryParam } = require('postman-collection');
const inherited = new Set(Object.getOwnPropertyNames(Object.prototype));

let seed = 1;
const rand = (n) => { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return Math.floor((seed / 4294967296) * n); };
const opt = (v) => (v === undefined ? null : v);

function url(text) {
  const u = Url.parse(text);
  return {
    url: text,
    protocol: opt(u.protocol),
    auth: u.auth ? [opt(u.auth.user), opt(u.auth.password)] : null,
    host: opt(u.host), port: opt(u.port), path: opt(u.path),
    query: u.query ? u.query.map((q) => [opt(q.key), opt(q.value)]) : null,
    hash: opt(u.hash),
    variables: (u.variable || []).map((v) => v.key)
  };
}
const TOK = ['a', 'b', 'id', ':', ':', '/', '/', '\\', '?', '&', '=', '#', '@', '.', '{', '}', '{{', '}}', '{{v}}', '{{a/b?c:d@e#f.g&h=i\\j}}',
  '://', ':/', ' ', '\u00a0', '\ufeff', '\u0085', 'é', '😀', '[', ']', '%20', 'http://', 'file://', 'FILE:', '1', '_', ':id', '\n', '//', '&&'];
const random = (max) => { let s = '', n = 1 + rand(max); while (n--) s += TOK[rand(TOK.length)]; return s; };
const usable = (r) => !r.variables.some((v) => inherited.has(v));

const URLS = [
  '', ' ', '/', '//', '///', '?', '#', '?#', ':', '@', '.', '..', '\\', '&', '=',
  'localhost', 'example.com', 'http://example.com', 'https://example.com/', 'HTTP://Example.COM/A',
  'example.com/', 'example.com//', 'example.com/a', 'example.com/a/', 'example.com//a//b/', 'example.com/a/b/c',
  'http://', 'http:///', 'http:///a', 'http:////a/b', 'http:/a', 'http:a', '://a', '://', 'a://b://c', 'a/b://c', 'a\\b://c/d',
  'file:///etc/hosts', 'file:////etc/hosts', 'file://host/a', 'FILE:///a', 'file://', 'file:\\\\\\a\\b',
  'http:\\\\example.com\\a\\b?c\\d=e\\f#g\\h', 'example.com\\a/b', '\\\\server\\share',
  ' http://a.b/c ', '\t\n http://a', '\u00a0\ufeffhttp://a', '\u0085http://a', '  ?a=b', '  ',
  'localhost:3000', 'localhost:3000/', 'localhost:', 'localhost:/a', ':80', ':80/a', 'a:b:c', 'http://a:80:90/x', 'http://a:port?x',
  '1.2.3.4', '1.2.3.4:8080/a', '[::1]', 'http://[::1]', 'http://[::1]:8080/a?b=c', 'http://[2001:db8::1%25eth0]/', 'http://u:p@[::1]:80', 'http://[::1', 'http://a]:80',
  'http://user@h', 'http://user:pw@h', 'http://user:@h', 'http://:pw@h', 'http://:@h', 'http://@h', 'http://u:p:q@h:1', 'http://u@v@h', 'http://a@b:c@d', 'user:pw@h/p', 'u:p@', 'http://u:p@/a', 'http://u:p@:80/a', 'http://h/a@b', 'http://h/a:b', 'http://h?a@b:c/d',
  '?a', '?a=', '?=b', '?=', '?&', '?&&', '?&&&', '?a&', '?&a', '?a&&b', '?a=1&a=2&a', '?a=b=c', '?a==', '?==b', '?a=1&b=2&', '?a?b=c?d', 'h?', 'h/?', 'h?a=1', 'h/?a=1#', 'h?#', 'h?#a', 'h?&#',
  '?q=a+b&r=%20%2B&s=ü&t=a b', 'h?a=/b/c&d=http://x.y/z?w', 'h?a[]=1&a[]=2&b[c]=d',
  '#a', 'h#', 'h#a', 'h#a#b', 'h#a?b=c', 'h/a#/b/c', 'http://h/#/r?x=1',
  '{{base}}', '{{base}}/a', '{{base}}/a?b={{c}}', '{{base}}:{{port}}/{{path}}', 'http://{{host}}', 'http://{{host.name}}.com/x', '{{protocol}}://{{host}}', '{{a/b}}', '{{a?b}}', '{{a:b}}', '{{a@b}}', '{{a#b}}', '{{a.b}}', '{{a\\b}}/c\\d', '{{a b}}', '{{ a }}', '{{}}', '{{}}/{{}}',
  'protocol://{{user}}:{{p@ssw?rd}}@{{host.name}}.com:{{#port}}/p/a/t/h?q=query#hash', 'http://{{u:x}}:{{p:y}}@{{h:z}}:{{p/q}}/{{a/b}}/c?{{k&l}}={{v&w}}&x={{y#z}}#{{h#i}}', '{{a://b}}://c', '{{a}}://{{b}}://{{c}}',
  '?{{a=b}}', '?{{a=b}}=c', '?{{a&b=c}}&d', '?{{a}}{{b}}={{c}}{{d}}', '?{{a#b=c}}#d',
  '{{{a}}}', '{{{a/b}}}', '{{a{{b/c}}}}', '{{a{{b}}/c}}', '{{a', '{{a/b', '{{a/b}', '{a/b}', 'a}}/{{b', '{{a}/b}}', '{{a?b}}?c', '{{a?b}?c}}', '{ {a/b} }', '{{a\n/b}}',
  'h/:id', 'h/:id/', 'h/:id/x/:name', 'h/:id/:id', 'h/:id.json', 'h/:id.json/:id', 'h/:a.b.c', 'h/:', 'h/:.x', 'h/::a', 'h/a:b', 'h/:a:b', 'h/:{{a}}', 'h/:{{a.b}}', 'h/{{x}}:a', 'h/:a-b_c', 'h/:a b', 'h/:é', 'h?x=/:id', 'h#/:id', '/:id', ':id/:x', '/:a?:b', 'h/:a%20b', 'h//:a', 'h\\:a\\:b',
  'http://пример.рф/путь?ключ=значение#якорь', 'http://😀.com/😀?😀=😀', 'mailto:a@b.c', 'ws://h/s', 'a_b.c_d/_?_=_#_', '_{{a/b}}_/_', 'http://a..b./c/../d/./e', 'curl http://a/b', 'http://a/b c?d e=f g',
];

const PIECES = [
  [null, null], ['', null], ['', ''], [null, ''], [null, 'b'], ['a', null], ['a', ''], ['a', 'b'],
  ['a&b', 'c&d'], ['a=b', 'c=d'], ['a#b', 'c#d'], ['a=b&c#d', null], ['a%26b', '%3D'], ['a?b', 'c?d'], ['a b', 'c+d'], ['a:b/c', 'd:e/f'],
  ['{{a}}', '{{b}}'], ['{{a&b}}', '{{c&d}}'], ['{{a=b}}', '{{c=d}}'], ['{{a#b}}', '{{c#d}}'], ['x&{{a&b}}&y', '{{c}}&{{d#}}#'], ['{{a=b}}=', '={{c}}='],
  ['{{{a&b}}}', '{{c{{d&e}}&f}}'], ['{{a&b', 'c'], ['a', '{{b&c'], ['a&b}}', 'c&d}}'], ['é&é', '😀#😀'], ['&', '&'], ['=', '='], ['#', '#'], ['==', '&&##']
];
const piece = ([k, v]) => ({ key: k, value: v, text: QueryParam.unparseSingle({ key: k, value: v }) });

const [mode, ...args] = process.argv.slice(2);
if (mode === 'fixture') {
  seed = 20261224;
  const texts = new Set(URLS);
  while (texts.size < URLS.length + 150) { const t = random(14); if (usable(url(t))) texts.add(t); }
  const lines = (list) => '[\n' + list.map((x) => '  ' + JSON.stringify(x)).join(',\n') + '\n]\n';
  fs.writeFileSync(path.join(args[0], 'url_parse.json'), lines([...texts].map(url)));
  fs.writeFileSync(path.join(args[0], 'query_unparse.json'), lines(PIECES.map(piece)));
} else {
  seed = +args[1];
  const out = [];
  for (let i = 0; i < +args[0]; i++) { const r = url(random(24)); if (usable(r)) out.push(JSON.stringify(r)); }
  fs.writeFileSync(args[2], out.join('\n'));
}
