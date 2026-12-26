// Writes collection-api.json: one request per group of script features.
const fs = require('node:fs');
const items = [];
const add = (name, pre, test, request = {}) => items.push({
  name, id: 'id-' + name.replace(/\W+/g, '-'),
  event: [['prerequest', pre], ['test', test]].filter((e) => e[1]).map(([listen, code]) => ({ listen, script: { id: `${name}/${listen}`, exec: code.trim().split('\n') } })),
  request: { method: 'POST', header: [{ key: 'X-A', value: '1' }, { key: 'x-a', value: '2' }], url: '{{base}}/echo/path?a=1&b=2&b=3', body: { mode: 'raw', raw: '{"k":[1,2,{"z":null}]}', options: { raw: { language: 'json' } } }, ...request }
});
const T = (name, body) => `try { console.log(${JSON.stringify(name)}, ${body}); } catch (e) { console.log(${JSON.stringify(name)}, 'threw', e.name, e.message); }`;

add('variables', `
pm.environment.set('n', 5); pm.environment.set('o', { a: [1, { b: 2 }] }); pm.environment.set('nul', null); pm.environment.set('und', undefined); pm.environment.set('b', false);
pm.globals.set('g', '{{n}}'); pm.collectionVariables.set('c', 'cv'); pm.variables.set('l', 'local');
${T('get', "['n','o','nul','und','b'].map((k) => pm.environment.get(k))")}
${T('has', "[pm.environment.has('n'), pm.environment.has('zz'), pm.variables.has('g')]")}
${T('replaceIn', "pm.variables.replaceIn('{{l}} {{c}} {{g}} {{n}} {{o}} {{missing}}')")}
${T('replaceIn dynamic', "/^[0-9a-f-]{36} \\\\d{10}$/.test(pm.variables.replaceIn('{{$guid}} {{$timestamp}}'))")}
${T('toObject', 'pm.environment.toObject()')}
${T('toObject all', 'pm.variables.toObject()')}
${T('name', '[pm.environment.name, pm.info.eventName, pm.info.requestName, pm.info.requestId]')}
pm.environment.unset('b'); pm.environment.set('typed', '1', 'secret'); pm.environment.set('longer', 'x'.repeat(3000));
`, `
${T('after', "[pm.environment.has('b'), pm.variables.get('l'), pm.variables.get('g'), pm.globals.toObject()]")}
pm.globals.clear(); pm.environment.clear();
${T('cleared', '[pm.environment.toObject(), pm.globals.toObject()]')}
pm.globals.set('port', 'again');
`);
add('request', `
${T('headers', 'pm.request.headers.toJSON()')}
${T('header get', "[pm.request.headers.get('X-A'), pm.request.headers.has('x-a'), pm.request.headers.count()]")}
${T('url', '[pm.request.url.toString(), pm.request.url.getHost(), pm.request.url.getPath(), pm.request.url.getQueryString(), pm.request.url.query.toObject(false, true, true)]')}
${T('body', '[pm.request.body.mode, pm.request.body.raw, pm.request.body.toString(), pm.request.method, String(pm.request.auth)]')}
pm.request.headers.remove('X-A'); pm.request.addHeader({ key: 'X-New', value: 'é' }); pm.request.addQueryParams('z=9&y=ü'); pm.request.removeQueryParams(['a']);
${T('changed', '[pm.request.headers.toJSON(), pm.request.url.toString()]')}
pm.request.update({ url: pm.request.url.toString(), method: 'PATCH', header: [{ key: 'Only', value: 'one' }], body: { mode: 'urlencoded', urlencoded: [{ key: 'q', value: 'a b' }] } });
${T('size', 'pm.request.size()')}
${T('response absent', 'typeof pm.response')}
`, `
${T('sent', '[pm.request.method, pm.request.url.toString(), pm.request.headers.get("Only"), pm.request.body.urlencoded.toString()]')}
`);
add('response', null, `
${T('basics', '[pm.response.code, pm.response.status, pm.response.reason(), pm.response.size(), typeof pm.response.responseTime, pm.response.text().length]')}
${T('headers', "[pm.response.headers.get('content-type'), pm.response.headers.has('Date'), pm.response.headers.toObject()['content-type'], pm.response.headers.one('date')]")}
${T('json', 'pm.response.json()')}
${T('dataURI', 'pm.response.dataURI().slice(0, 60)')}
${T('mime', '[pm.response.mime(), pm.response.contentInfo()]')}
const check = (name, fn) => pm.test(name, fn);
check('ok', () => pm.response.to.be.ok); check('success', () => pm.response.to.be.success); check('error', () => pm.response.to.be.error); check('notFound', () => pm.response.to.be.notFound);
check('json', () => pm.response.to.be.json); check('withBody', () => pm.response.to.be.withBody);
check('status text', () => pm.response.to.have.status('OK')); check('status bad', () => pm.response.to.have.status(404)); check('statusCode', () => pm.response.to.have.statusCode(201));
check('header', () => pm.response.to.have.header('content-type')); check('header value', () => pm.response.to.have.header('content-type', 'text/html')); check('no header', () => pm.response.to.have.header('nope'));
check('body', () => pm.response.to.have.body('x')); check('body re', () => pm.response.to.have.body(/日本/)); check('jsonBody', () => pm.response.to.have.jsonBody('method', 'POST')); check('jsonBody bad', () => pm.response.to.have.jsonBody('nope.deep'));
check('schema', () => pm.response.to.have.jsonSchema({ type: 'object', required: ['method', 'q'], properties: { n: { type: 'string' } } }));
check('schema ok', () => pm.response.to.have.jsonSchema({ type: 'object', properties: { n: { type: 'number', minimum: 12 } } }));
check('time', () => pm.expect(pm.response.responseTime).to.be.below(5000)); check('responseTime', () => pm.response.to.have.responseTime.above(100000));
`);
add('expect', null, `
const bad = { equal: () => pm.expect(1).to.equal(2), eql: () => pm.expect({ a: [1, { b: 2 }] }).to.eql({ a: [1, { b: 3 }] }), include: () => pm.expect('abc').to.include('z'), keys: () => pm.expect({ a: 1 }).to.have.all.keys('a', 'b'),
 type: () => pm.expect([]).to.be.an('object'), len: () => pm.expect([1]).to.have.lengthOf(2), match: () => pm.expect('x').to.match(/y/i), oneOf: () => pm.expect(5).to.be.oneOf([1, 2]), nested: () => pm.expect({ a: { b: 1 } }).to.have.nested.property('a.c'),
 throws: () => pm.expect(() => { throw new RangeError('r'); }).to.throw(TypeError), members: () => pm.expect([1, 2]).to.have.members([1, 3]), close: () => pm.expect(1.5).to.be.closeTo(1, 0.2), message: () => pm.expect(false, 'my message').to.be.true, fail: () => pm.expect.fail('failed'),
 undef: () => pm.expect(undefined).to.exist, date: () => pm.expect(new Date(0)).to.eql(new Date(1)), nan: () => pm.expect(NaN).to.equal(1), sym: () => pm.expect(Symbol('q')).to.equal(1), fn: () => pm.expect(function named () {}).to.equal(1), map: () => pm.expect(new Map([[1, 2]])).to.eql(new Map()), arr: () => pm.expect([undefined, null, 'q', 1.5, [], {}]).to.equal(0) };
for (const [k, f] of Object.entries(bad)) pm.test(k, f);
pm.test('good', () => { pm.expect({ a: 1 }).to.deep.equal({ a: 1 }); pm.expect([3, 1]).to.include.members([1]); pm.expect('é').to.have.lengthOf(1); });
pm.test('no function'); pm.test.skip('skip me', () => {}); pm.test('string throw', () => { throw 'text'; }); pm.test('null throw', () => { throw null; });
${T('index', 'pm.test.index()')}
pm.test('bigint', () => pm.expect(10n).to.equal(11n));
`);
add('libraries', `
${T('lodash', "(() => { const _ = require('lodash'); return [_.VERSION, _.chunk([1, 2, 3], 2), _.camelCase('foo bar'), _.get({ a: [{ b: 1 }] }, 'a[0].b'), _.template('<%= a %>!')({ a: 1 }), _.sortBy([3, 1, 2]), _.isNative(Map)]; })()")}
${T('moment', "(() => { const m = require('moment'); return [m.version, m.utc('2026-12-24T01:02:03Z').format('dddd, MMMM Do YYYY, h:mm:ss a'), m.utc(0).add(1, 'month').toISOString(), m.utc('24/12/2026', 'DD/MM/YYYY').unix(), m.duration(90, 'minutes').humanize(), m('2026-01-01').isValid()]; })()")}
${T('crypto-js', "(() => { const C = require('crypto-js'); const e = C.AES.encrypt('msg', C.enc.Hex.parse('00112233445566778899aabbccddeeff'), { iv: C.enc.Hex.parse('00'.repeat(16)) }); return [C.MD5('a') + '', C.SHA1('a') + '', C.SHA256('é') + '', C.SHA512('a') + '', C.SHA3('a') + '', C.RIPEMD160('a') + '', C.HmacSHA256('m', 'k').toString(C.enc.Base64), C.HmacSHA1('m', 'k') + '', e.toString(), C.AES.decrypt(e.toString(), C.enc.Hex.parse('00112233445566778899aabbccddeeff'), { iv: C.enc.Hex.parse('00'.repeat(16)) }).toString(C.enc.Utf8), C.PBKDF2('p', 's', { keySize: 4, iterations: 10 }) + '', C.TripleDES.encrypt('a', C.enc.Utf8.parse('012345678901234567890123'), { mode: C.mode.ECB }) + '', C.enc.Base64.stringify(C.enc.Utf8.parse('é✓'))]; })()")}
${T('uuid', "(() => { const u = require('uuid'); return [/^[0-9a-f-]{36}$/.test(u.v4()), /^[0-9a-f-]{36}$/.test(u())]; })()")}
${T('ajv', "(() => { const A = require('ajv'); const a = new A({ allErrors: true }); const v = a.compile({ type: 'object', properties: { a: { type: 'integer' }, m: { format: 'email' } }, required: ['b'], additionalProperties: false }); return [v({ a: 'x', m: 'q', z: 1 }), v.errors, a.errorsText(v.errors)]; })()")}
${T('chai', "(() => { const c = require('chai'); return [c.version, typeof c.assert.equal]; })()")}
${T('cheerio', "(() => { const $ = require('cheerio').load('<ul><li class=a>x &amp; y</li><li>é</li></ul>'); return [$('li.a').text(), $('li').length, $.html()]; })()")}
${T('csv', "require('csv-parse/lib/sync')('a,b\\n1,\"x,y\"', { columns: true })")}
${T('tv4', "(() => { const t = require('tv4'); return [t.validate({ a: 1 }, { properties: { a: { type: 'string' } } }), t.error && t.error.message]; })()")}
${T('xml2js', "(() => { let r; require('xml2js').parseString('<a x=\"1\"><b>t</b><b/></a>', (e, v) => { r = [e, v]; }); return r; })()")}
${T('atob', "[require('atob')('YQ=='), require('btoa')('a'), atob('w6k='), btoa('é')]")}
${T('sdk', "(() => { const s = require('postman-collection'); return [new s.Url('http://a.b:1/c?d=e#f').toString(), new s.Header('A: b').toString(), s.QueryParam.parse('a=b&c')]; })()")}
${T('node modules', "[require('path').join('/a', '..', 'b'), require('querystring').stringify({ a: [1, 2] }), require('url').parse('http://u:p@h:1/p?q#z').host, require('util').format('%s %d %j', 'a', 1, { b: 2 }), require('string_decoder').StringDecoder.name, typeof require('events'), typeof require('stream').Readable, typeof require('timers').setTimeout, typeof require('punycode').encode]")}
${T('util.inspect', "require('util').inspect({ a: [1, { b: new Map([[1, 2]]) }], s: 'x', f () {}, d: new Date(0), n: null, u: undefined })")}
${T('assert', "require('assert').strictEqual(1, 2)")}
${T('missing', "require('nope')")}
${T('buffer', "[Buffer.from('é✓').toString('hex'), Buffer.from('4pyT', 'base64').toString(), Buffer.concat([Buffer.from([1]), Buffer.alloc(2, 'a')]), Buffer.from([0xff, 0xe2, 0x9c]).toString(), Buffer.from('abc').readUInt16BE(1), Buffer.byteLength('é'), Buffer.from('ab').equals(Buffer.from('ab')), Buffer.from('zz', 'hex').length, Buffer.from('a\\u0000b', 'latin1').toString('base64'), Buffer.from('aé', 'utf16le').toString('hex'), Buffer.from('abc').toString('utf8', 1, 2), JSON.stringify(Buffer.from('a'))]")}
`);
add('legacy', `
${T('names', "[typeof _, typeof CryptoJS, typeof cheerio, typeof tv4, typeof xml2Json, typeof Backbone, typeof iteration, typeof environment, typeof globals, typeof request, typeof data, typeof responseBody, typeof btoa]")}
postman.setGlobalVariable('pg', 'x'); postman.setEnvironmentVariable('pe', 'y');
${T('get', "[postman.getGlobalVariable('pg'), postman.getEnvironmentVariable('pe'), environment.pe, globals.pg, request.method, request.url, request.headers, _.VERSION]")}
`, `
${T('xml2Json', "xml2Json('<a><b>1</b><c d=\"e\"/></a>')")}
${T('response', "[responseCode, typeof responseTime, responseHeaders['Content-Type'], postman.getResponseHeader('content-type'), JSON.parse(responseBody).method, responseCookies.length]")}
tests['num'] = 1; tests['zero'] = 0; tests.str = 'x';
postman.clearGlobalVariables(); postman.clearEnvironmentVariable('pe'); postman.setNextRequest('timers');
`);
add('jumped', "console.log('must not run')");
add('timers', `
const out = []; const say = (x) => { out.push(x); };
setTimeout(() => say('t0'), 0); setTimeout(() => say('t5'), 5); setImmediate(() => say('imm')); Promise.resolve().then(() => say('p1')).then(() => say('p2')); queueMicrotask(() => say('q'));
(async () => { say('a1'); await null; say('a2'); await new Promise((r) => setTimeout(r, 12)); say('a3'); })();
let n = 0; const iv = setInterval(() => { say('iv' + ++n); if (n === 3) clearInterval(iv); }, 20);
const dead = setTimeout(() => say('never'), 30); clearTimeout(dead); clearTimeout(undefined); clearInterval('x');
setTimeout((a, b) => say(['args', a, b]), 45, 1, 2);
await new Promise((r) => setTimeout(r, 90)); say('end'); console.log(out);
`, `
setTimeout(() => { console.log('last'); pm.test('late test', () => pm.expect(1).to.equal(1)); }, 10);
return 5;
`);
add('errors', `
const tryIt = (f) => { try { f(); return 'no error'; } catch (e) { return [e.name, e.message, e instanceof Error, typeof e.stack]; } };
console.log('own', tryIt(() => { throw new Error('x'); }), tryIt(() => { throw new RangeError('y'); }), tryIt(() => { const e = new Error('c', { cause: 1 }); throw e; }));
class My extends Error { constructor (m) { super(m); this.name = 'My'; } } console.log('class', tryIt(() => { throw new My('z'); }));
console.log('engine undefined', tryIt(() => { undefined.x; })); console.log('engine null', tryIt(() => { null.f(); })); console.log('engine not fn', tryIt(() => { const o = {}; o.f(); }));
console.log('engine ref', tryIt(() => { nope; })); console.log('engine const', tryIt(() => { const a = 1; a = 2; })); console.log('engine json', tryIt(() => JSON.parse('{"a":}'))); console.log('engine json html', tryIt(() => JSON.parse('<html>')));
console.log('engine json empty', tryIt(() => JSON.parse(''))); console.log('engine iter', tryIt(() => { const [a] = {}; })); console.log('engine new', tryIt(() => { new (() => {})(); })); console.log('engine range', tryIt(() => { new Array(-1); })); console.log('engine cyc', tryIt(() => { const a = {}; a.a = a; JSON.stringify(a); }));
console.log('stack', new Error('first line').stack.split('\\n')[0]);
`, `
pm.test('assert message', () => { const j = pm.response.json(); pm.expect(j.a.b).to.equal(1); });
pm.response.json().missing.deep;
`);
add('send', `
const u = 'http://127.0.0.1:' + pm.collectionVariables.get('p');
const r1 = await pm.sendRequest({ url: u + '/a?x=1', method: 'PUT', header: ['A: b', 'C: d'], body: { mode: 'urlencoded', urlencoded: [{ key: 'k', value: 'v w' }] } });
console.log('r1', r1.code, r1.json(), r1.headers.get('content-type'), typeof r1.responseTime, r1.text().length, r1.cookies.count());
const r2 = await pm.sendRequest({ url: u + '/b', method: 'GET', header: { 'X-J': '1' }, body: { mode: 'raw', raw: 'get with body' } });
console.log('r2', r2.json().body, r2.status);
await new Promise((ok) => pm.sendRequest(u + '/c?status=500', function (err, res) { if (!res) { console.log('r3', err); return ok(); } console.log('r3', err, res.code, res.to.be.a, typeof this.test); ok(); }));
const many = await Promise.all([1, 2, 3].map((i) => pm.sendRequest(u + '/m' + i))); console.log('many', many.map((r) => r.json().url));
try { await pm.sendRequest(); } catch (e) { console.log('empty', e.message); }
pm.sendRequest(u + '/cookie-set', (e, r, h) => console.log('cookie', r.headers.all().filter((x) => /set-cookie/i.test(x.key)).length, h.cookies.toObject()));
pm.test('in callback', (done) => pm.sendRequest(u + '/d', (e, r) => { pm.expect(r).to.have.property('code', 200); done(); }));
`, `
${T('jar', 'pm.cookies.toObject()')}
`);
add('console', `
console.log(); console.log('a', 1, true, null, undefined, -0, 1e21, 0.1 + 0.2, 123456789012345680000, 'é✓\\u0000'); console.info({ a: { b: { c: { d: [1, [2, [3]]] } } } }); console.warn([]); console.debug('%s fmt', 'x'); console.clear();
const each = { u8: () => new Uint8Array([1, 2]), f32: () => new Float32Array([1.5]), buffer: () => Buffer.from('hi'), ab: () => new ArrayBuffer(3), weak: () => [new WeakMap(), new WeakSet()], cls: () => class A {}, asyncFn: () => async () => {}, gen: () => function* g () {}, bigO: () => Object(1n), bool: () => new Boolean(false), str: () => new String('s'), num: () => new Number(3),
 req: () => pm.request, env: () => pm.environment, info: () => pm.info, inh: () => Object.create({ inherited: 1 }), nul: () => Object.create(null), getter: () => ({ get x () { return 1; } }), toJSON: () => ({ toJSON () { return 'json'; } }), err: () => new Error('e').message, nan: () => [new Date(NaN), NaN, Infinity, -Infinity], date: () => new Date(5),
 proxy: () => new Proxy({ a: 1 }, {}), sym: () => [Symbol.iterator, Symbol('named')], big: () => 5n ** 30n, set: () => new Set([1, 'a']), map: () => new Map([[{ k: 1 }, new Set([1])]]), re: () => /a\\/b/gi, sparse: () => [,1], empty: () => Array(3), dataview: () => new DataView(new ArrayBuffer(2)), promise: () => Promise.resolve(1), url: () => new URL('http://a/b'), params: () => new URLSearchParams('a=1'), args: () => (function () { return arguments; })(1, 2), long: () => 'x'.repeat(100000).length };
for (const [k, f] of Object.entries(each)) { try { console.log(k, f()); } catch (e) { console.log(k, 'threw', e.name); } }
`);
add('globals', `
${T('typeof', "['URL', 'URLSearchParams', 'TextEncoder', 'TextDecoder', 'structuredClone', 'crypto', 'Blob', 'File', 'atob', 'queueMicrotask', 'AbortController', 'AbortSignal', 'Event', 'EventTarget', 'DOMException', 'Intl', 'WeakRef', 'SharedArrayBuffer', 'Atomics', 'ReadableStream', 'CompressionStream', 'SubtleCrypto', 'CryptoKey', 'fetch', 'process', 'require', 'globalThis', 'window', 'global', 'setTimeout', 'module', 'exports', 'console', 'Iterator', 'eval', 'Function'].map((n) => n + ':' + eval('typeof ' + n))")}
${T('url', "(() => { const x = new URL('../b?x=1&x=2#h', 'https://u:p@Exämple.com:443/a/c'); x.searchParams.append('y', 'a b'); x.pathname = '/é'; x.port = '8080'; return [x.href, x.host, x.origin, x.searchParams.getAll('x'), String(x.searchParams), x.hash, x.username]; })()")}
${T('bad url', "new URL('nope')")}
${T('params', "[...new URLSearchParams({ a: 1, b: 'é &' })].concat(new URLSearchParams('?q=1&q=2&z').toString())")}
${T('text', "[Array.from(new TextEncoder().encode('é✓')), new TextDecoder().decode(new Uint8Array([0xef, 0xbb, 0xbf, 0xc3, 0xa9, 0xff])), new TextDecoder('iso-8859-1').decode(new Uint8Array([0xe9])), new TextDecoder('utf-16le').encoding]")}
${T('clone', "(() => { const a = { d: new Date(0), m: new Map([[1, { z: 1 }]]), s: new Set([1]), r: /x/g, u: new Uint8Array([1, 2]), n: [1, , 3] }; a.self = a; const c = structuredClone(a); return [c.self === c, c.d instanceof Date, c.m.get(1), [...c.s], String(c.r), c.u, c.n.length, c !== a]; })()")}
${T('clone fn', 'structuredClone(() => {})')}
${T('crypto', "[/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(crypto.randomUUID()), crypto.getRandomValues(new Uint8Array(4)).length]")}
const hex = (b) => Array.from(new Uint8Array(b), (x) => x.toString(16).padStart(2, '0')).join('');
console.log('digest', hex(await crypto.subtle.digest('SHA-256', new TextEncoder().encode('a'))), hex(await crypto.subtle.digest('SHA-512', new Uint8Array(0))));
const hk = await crypto.subtle.importKey('raw', new TextEncoder().encode('k'), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign', 'verify']); const sig = await crypto.subtle.sign('HMAC', hk, new TextEncoder().encode('m')); console.log('hmac', hex(sig), await crypto.subtle.verify('HMAC', hk, sig, new TextEncoder().encode('m')), hk.type, hk.extractable, hk.algorithm);
const ak = await crypto.subtle.importKey('raw', new Uint8Array(16), 'AES-CBC', true, ['encrypt', 'decrypt']); const ct = await crypto.subtle.encrypt({ name: 'AES-CBC', iv: new Uint8Array(16) }, ak, new TextEncoder().encode('hello')); console.log('aes', hex(ct), new TextDecoder().decode(await crypto.subtle.decrypt({ name: 'AES-CBC', iv: new Uint8Array(16) }, ak, ct)));
const gk = await crypto.subtle.importKey('raw', new Uint8Array(32), 'AES-GCM', false, ['encrypt', 'decrypt']); console.log('gcm', hex(await crypto.subtle.encrypt({ name: 'AES-GCM', iv: new Uint8Array(12), additionalData: new Uint8Array([1]) }, gk, new TextEncoder().encode('hello'))));
const pk = await crypto.subtle.importKey('raw', new TextEncoder().encode('pw'), 'PBKDF2', false, ['deriveBits']); console.log('pbkdf2', hex(await crypto.subtle.deriveBits({ name: 'PBKDF2', hash: 'SHA-256', salt: new Uint8Array(8), iterations: 1000 }, pk, 256)));
const blob = new Blob(['é', new Uint8Array([65])], { type: 'Text/Plain' }); console.log('blob', blob.size, blob.type, await blob.text(), (await blob.slice(2).arrayBuffer()).byteLength); const file = new File(['x'], 'n.txt', { lastModified: 5 }); console.log('file', file.name, file.size, file.lastModified, file instanceof Blob);
console.log('regexp', 'abc'.replace(/(b)/, '[$1]'), RegExp.$1 === 'b', /(?<y>\\d{4})/.exec('in 2026').groups.y, 'aBc'.match(/(?<=a)B/)[0], '\\u{1F600}'.match(/\\p{Emoji}/u) !== null);
console.log('dates', new Date(2026, 0, 2, 3, 4, 5).toString(), new Date(0).toISOString(), new Date('2026-12-24').getTime(), Date.parse('24 Dec 2026 10:00:00 GMT'), Date.parse('2026-12-24T10:00'), new Date(1e12).toUTCString(), new Date(1e12).toJSON(), new Date(1e12).getTimezoneOffset());
console.log('sort', [5, 1, 10].sort(), ['é', 'z', 'a', 'E', 'e'].sort(), ['b', 'a'].toSorted(), Object.groupBy([1, 2, 3], (x) => x % 2 ? 'odd' : 'even'), [1, 2, 3].at(-1), 'x'.padStart(3, '-'), (25).toString(36), (1234.5678).toFixed(2), 0.000001234, 1e-7, (255).toString(2), parseFloat('3.14abc'), Number('0x1f'), Math.round(-0.5), 5 % -3, 2 ** 53 + 1);
`);
const col = { info: { name: 'API surface', schema: 'https://schema.getpostman.com/json/collection/v2.1.0/collection.json' }, variable: [{ key: 'base', value: 'http://127.0.0.1:{{p}}' }, { key: 'p', value: process.argv[2] || '0' }], item: items };
fs.writeFileSync(require('node:path').join(__dirname, 'collection-api.json'), JSON.stringify(col, null, 1));
