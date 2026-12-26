// node url.js <count> <seed> <out>   (run with NODE_PATH to the reference packages)
const { Url, QueryParam } = require('postman-collection');
let s = +process.argv[3];
const rnd = n => { s |= 0; s = s + 0x6D2B79F5 | 0; let t = Math.imul(s ^ s >>> 15, 1 | s); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) % n; };
const pick = a => a[rnd(a.length)], opt = v => v === undefined ? null : v;
const inh = new Set(Object.getOwnPropertyNames(Object.prototype));
const seg = ['', 'a', 'users', ':id', ':id.json', ':a:b', '::', ':', ':{{v}}', ':a{{v.w}}', '{{a/b}}', '{{a?b}}', '{{x.y}}', '..', '.', 'a b', 'é', '😀', '%2F', '%3A', ';p=1', '{{', '}}', '{x}', '{{a\nb}}', '\u2028', '\u180e', 'a@b', 'a:b', '*', '\\', '\t', '{{{{n}}}}', ':é', ':😀.x', '{{a{b}}'];
const host = ['localhost', 'example.com', '{{host}}', '{{h.i}}.com', 'a..b', '[::1]', '[fe80::1%25en0]', '[', ']', '', '1.2.3.4', '{{a@b}}', 'x_y', 'ü.de', '{{h}}{{i}}', '.', 'a:b', '[{{v6}}]', '{{a]b}}'];
const proto = ['', '', 'http://', 'https://', 'HTTP:\\\\', 'file:///', 'FiLe:////', 'ws:///', '{{p}}://', '{{p://q}}', '//', 'a b://', 'file:\\\\\\', '{{p}}:', ' http://', '\ufeff\u3000http://', '\u200bhttp://', '\u0085', 'http:/', 'fi{{l}}e:///', '\\://'];
const auth = ['', '', '', 'u@', 'u:p@', ':@', 'u:@', '{{u:v}}:{{p@q}}@', 'a@b@', 'u:p:q@', '{{@}}', '@', 'u%40:p%3A@', '{{u}}{{v}}@'];
const port = ['', '', ':80', ':', ':{{port}}', ':{{#p}}', ':a:b', ':80]', ':0x1'];
const q = ['a', 'a=1', 'a=', '=1', '', '', 'a=b=c', '{{q=r}}', '{{q&r}}=1', 'x={{y#z}}', 'x?y', 'a[]=1', 'x={{', '}}', 'é=😀', ' =+', '{{a}}{{b}}={{c}}', '{{a=b}}={{c=d}}', '{{{a&b}}}', 'a=%26%3D%23', '\n', '=', '=='];
const many = (a, max, j) => Array.from({ length: rnd(max) + 1 }, () => pick(a)).join(j);
const raw = ['{', '}', '{{', '}}', '/', '\\', '?', '#', '&', '=', ':', '@', '.', '://', 'a', ']', '[', ' ', '\u00a0', '_', '{{_}}', '{{/}}', '{{a}', '{a}}', '{{}}', 'FILE', 'file', '//', '\0'];
const gen = () => {
  if (rnd(3) === 0) return many(raw, 40, '');
  let t = pick(proto) + pick(auth) + pick(host) + pick(port);
  if (rnd(4)) t += pick(['/', '/', '\\', '//']) + many(seg, 6, pick(['/', '/', '/', '\\', '//']));
  if (rnd(2)) t += '?' + many(q, 6, '&');
  if (rnd(4) === 0) t += '#' + many([...seg, ...q], 3, pick(['#', '/', '?', '&']));
  if (rnd(6) === 0) { const c = [...t], i = rnd(c.length + 1); c.splice(i, rnd(3), pick(raw)); t = c.join(''); }
  return t;
};
const out = [];
for (let i = 0; i < +process.argv[2]; i++) {
  const text = gen(), u = Url.parse(text);
  const variables = (u.variable || []).map(v => v.key);
  const k = rnd(8) ? many([...raw, 'k', ...q], 4, '') : null, v = rnd(5) ? many([...raw, 'v', ...q], 4, '') : null;
  out.push(JSON.stringify({ url: text, protocol: opt(u.protocol), auth: u.auth ? [opt(u.auth.user), opt(u.auth.password)] : null, host: opt(u.host), port: opt(u.port), path: opt(u.path),
    query: u.query ? u.query.map(x => [opt(x.key), opt(x.value)]) : null, hash: opt(u.hash), variables,
    skip_vars: (u.path || []).some(x => inh.has(x.slice(1).split('.')[0])), piece: { k, v, t: QueryParam.unparseSingle({ key: k, value: v }) } }));
}
require('fs').writeFileSync(process.argv[4], out.join('\n'));
