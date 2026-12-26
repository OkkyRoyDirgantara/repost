// node vars.js <count> <seed> <out>
const { Property, VariableList } = require('postman-collection');
let s = +process.argv[3];
const rnd = n => { s |= 0; s = s + 0x6D2B79F5 | 0; let t = Math.imul(s ^ s >>> 15, 1 | s); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) % n; };
const pick = a => a[rnd(a.length)];
const SC = ['local', 'data', 'environment', 'collection', 'globals'];
const N = ['a', 'b', 'c', 'ab', 'a-b', 'aa', '', ' ', ' a', 'a.b', 'a[0]', '$a', '$randomCatsImage', '$guid', 'é', '😀', 'A', '\n', 'a\r\n', '0', '-1', 'null', 'undefined', '$1', '$&', '"a"', '\\', '$', 'a$b', 'x y'];
const DYN = ['$randomImageUrl', '$randomCatsImage', '$randomFoodImage', '$random'];
const P = ['{', '}', '{{', '}}', 'a', 'b', 'c', '-', '.', ' ', '$', '$&', '$1', '\\', '\n', '{"k":', ':', '"', 'é', '😀', '0', '\0'];
const v = () => '{{' + pick([...N, ...DYN]) + '}}';
const str = max => { let r = '', n = rnd(max) + 1; while (n--) r += rnd(5) < 2 ? v() : rnd(6) === 0 ? '{{' + pick(['a', 'b', '-', '$random', '']) + v() + pick(['', '-', 'b', 'Image']) + '}}' : pick(P); return r; };
// A guard so that a text that explodes is skipped.
const RX = /{{([^{}]*?)}}/g;
const boom = (text, sc) => { const find = n => { for (const k of SC) { const r = (sc[k] || []).filter(x => x[0] === n && x[2] !== false); if (r.length) return r[r.length - 1][1]; } };
  for (let i = 0; i < 19; i++) { text = text.replace(RX, (m, n) => { const r = find(n); return r === undefined ? m : r; }); if (text.length > 20000) return true; } return false; };
const out = []; let changed = 0;
while (out.length < +process.argv[2]) {
  const scopes = {};
  for (const k of SC) if (rnd(3) === 0) { scopes[k] = []; for (let i = rnd(6) + 1; i > 0; i--) { const r = [pick(N), rnd(8) ? str(3) : '']; rnd(4) === 0 && r.push(false); scopes[k].push(r); } }
  const text = str(8); if (boom(text, scopes)) continue;
  const lists = SC.map(k => new VariableList(null, (scopes[k] || []).map(([key, value, on]) => on === false ? { key, value, disabled: true } : { key, value })));
  const result = String(Property.replaceSubstitutions(text, lists));
  if (/^[^]*[0-9a-f]{8}-[0-9a-f]{4}-4/.test(result)) continue; // a real $guid
  if (result !== text) changed++;
  out.push(JSON.stringify({ text, ...scopes, result }));
}
require('fs').writeFileSync(process.argv[4], out.join('\n')); console.log(out.length, changed);
