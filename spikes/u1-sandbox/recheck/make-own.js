// Writes own.json: ordinary scripts that the spike's collections do not contain.
const items = [];
const add = (name, pre, test, request = {}) => items.push({ name, id: 'id-' + name, event: [['prerequest', pre], ['test', test]].filter((e) => e[1]).map(([listen, code]) => ({ listen, script: { id: `${name}/${listen}`, exec: code.trim().split('\n') } })),
  request: { method: 'POST', header: [], url: '{{base}}/x?a=1', body: { mode: 'raw', raw: '{"k":[1,2]}' }, ...request } });
const T = (n, b) => `try { console.log(${JSON.stringify(n)}, ${b}); } catch (e) { console.log(${JSON.stringify(n)}, 'threw', e.name); }`;
add('dates', [
  T('space', "[new Date('2026-12-24 10:00').getTime(), new Date('2026-12-24 10:00:30.5').getTime()]"),
  T('us', "[Date.parse('Dec 24, 2026'), Date.parse('12/24/2026'), Date.parse('24 December 2026 10:00 GMT+0700'), Date.parse('Thu, 24 Dec 2026 10:00:00 GMT')]"),
  T('odd', "[Date.parse('2026-12-24T10:00:00+07'), Date.parse('2026/12/24 10:00 PM'), Date.parse('Thu Dec 24 2026 10:00:00 GMT+0700 (Western Indonesia Time)'), Date.parse('nope'), Date.parse('2026-13-01')]"),
  T('parts', "(() => { const d = new Date(2026, 11, 31, 23, 59); d.setMonth(1); return [d.getTime(), d.getTimezoneOffset(), d.toISOString(), d.toJSON(), d.toDateString()]; })()"),
  T('moment local', "(() => { const m = require('moment'); return [m('2026-12-24T01:02:03').format(), m('2026-12-24').startOf('week').format('YYYY-MM-DD ddd'), m('Dec 24 2026', 'MMM DD YYYY').format('L LT'), m('2026-12-24').add(1, 'month').endOf('month').format('LLLL'), m('2026-12-20').from('2026-12-24')]; })()"),
].join('\n'));
add('language', [
  T('numbers', "[(1.005).toFixed(2), (1e21).toFixed(2), (123.456).toPrecision(4), (0.000001234).toString(), (255).toString(16), (0.1).toString(3), 0.1 + 0.2, 1e300 * 10, 5e-324, 123456789012345680000, (25).toString(36), parseFloat('1.5abc'), Number('0x1f'), Number(''), 9007199254740993]"),
  T('regex', "['2026-12-24'.replace(/(?<y>\\d+)-(?<m>\\d+)/u, '$<m>/$<y>'), 'aBc'.match(/(?<=a)b/i)?.index, [...'a1b22'.matchAll(/\\d+/g)].map((m) => [m[0], m.index]), /\\p{L}+/u.exec('é日本 x')[0], 'x'.replace('x', () => '$&'), 'a,b;c'.split(/([,;])/), /a.c/s.test('a\\nc'), /[\\p{L}--[a-z]]/v.test('a')]"),
  T('strings', "['İ'.toLowerCase().length, 'ß'.toUpperCase(), 'e\\u0301'.normalize('NFC').length, 'abc'.at(-1), 'x'.padStart(4, 'ab'), '\\ud800'.isWellFormed(), 'a-b-a'.replaceAll('a', 'z'), encodeURIComponent('é &=!\\'()*'), escape('é ✓'), decodeURI('%E2%9C%93%26')]"),
  T('new array', "[[3, 1, 2].toSorted(), [1, 2, 3].findLast((x) => x < 3), Object.groupBy([1, 2, 3], (x) => (x % 2 ? 'odd' : 'even')), [1, [2, [3]]].flat(Infinity), Array.from({ length: 3 }, (_, i) => i), [10, 9, 1].sort(), [1, 2, 3].with(1, 9), new Set([1, 2]).union?.(new Set([3])).size]"),
  T('objects', "[Object.fromEntries(new Map([['b', 1], ['a', 2]])), JSON.stringify({ 2: 1, 1: 2, z: undefined, f () {}, d: new Date(0), n: NaN, u: [undefined] }), JSON.stringify({ a: [1, { b: 2 }] }, null, 2), JSON.stringify('\\u2028\\ud800'), Object.entries({ b: 1, a: 2, 1: 3 })]"),
  T('classes', "(() => { class A { #p = 1; static s = 2; get p () { return this.#p; } static { A.t = 3; } } const o = { ...new A(), x: null ?? 5 }; o.y ||= 6; label: for (const i of [1, 2]) { for (;;) { if (i === 1) continue label; break label; } } return [new A().p, A.s, A.t, o, typeof A, A.name, (() => {}).name]; })()"),
  T('eval', "[eval('1 + 1'), new Function('a', 'return a * 2')(4), typeof globalThis, typeof window, typeof process, typeof require, typeof module, this === undefined]"),
  T('random', "[typeof Math.random(), Math.max(), Math.hypot(3, 4), Math.sign(-0), Math.fround(5.5), Math.trunc(-1.5), Math.cbrt(27), Math.sin(1), Math.exp(1), Math.pow(2, 0.5), Math.atan2(1, 2), Math.log10(1000), Math.tan(10)]"),
].join('\n'), [
  "const j = pm.response.json(); console.log('dest', (({ method, ...rest }) => [method, Object.keys(rest)])(j));",
  "pm.test(`tpl ${j.method}`, function () { pm.expect(j).to.have.property('method').that.is.a('string'); pm.expect(j.url).to.match(/x\\?a=1$/); });",
  "pm.test('deep fail', () => pm.expect(j).to.deep.include({ method: 'GET' }));",
  "pm.test('array fail', () => pm.expect([1, 2, 3]).to.include(4)); pm.test('long', () => pm.expect({ a: 'x'.repeat(60), b: [1, 2, 3, 4, 5, 6] }).to.equal(1));",
].join('\n'));
add('flow a', "pm.variables.set('i', Number(pm.variables.get('i') || 0) + 1); console.log('pass', pm.variables.get('i'));", "if (pm.variables.get('i') < 3) pm.execution.setNextRequest('flow a'); else pm.execution.setNextRequest('flow c');");
add('flow b', "console.log('must be jumped');");
add('flow c', "pm.sendRequest({ url: pm.variables.replaceIn('{{base}}/token'), method: 'POST', header: { A: 'b', 'Content-Type': 'application/x-www-form-urlencoded' }, body: { mode: 'urlencoded', urlencoded: [{ key: 'grant', value: 'x y' }] } }, (e, r) => { const t = r.json(); pm.environment.set('token', t.method + t.body); pm.request.headers.add('Authorization: Bearer ' + pm.environment.get('token')); });", "console.log(pm.request.headers.get('Authorization')); pm.execution.setNextRequest(null);");
add('after stop', "console.log('must not run');");
require('fs').writeFileSync(__dirname + '/own.json', JSON.stringify({ info: { name: 'Own', schema: 'https://schema.getpostman.com/json/collection/v2.1.0/collection.json' }, variable: [{ key: 'p', value: '0' }, { key: 'base', value: 'http://127.0.0.1:{{p}}' }], item: items }, null, 1));
