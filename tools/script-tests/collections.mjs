// The collections that are recorded, one for each subject. A script is written as text, because
// the engine of `script-host` runs it, not Node.
//
// Rules for new ones: nothing that depends on the time, the time zone or the language of the
// computer. Two requests or timers that end in an order need 200 ms between them (`delay=` of the
// server), because the comparison also runs on busy computers. Names of requests are different
// within a collection.

const schema = 'https://schema.getpostman.com/json/collection/v2.1.0/collection.json';
const lines = (code) => code.trim().split('\n').map((line) => line.trimEnd());
const event = (listen, code) => ({ listen, script: { type: 'text/javascript', exec: lines(code) } });
/** One script or a list of them for each of the two events. */
const events = ({ pre = [], test = [] }) => [...[pre].flat().map((code) => event('prerequest', code)), ...[test].flat().map((code) => event('test', code))];
const request = (name, { pre, test, method = 'GET', url = '{{base}}/echo', header = [], ...rest } = {}) => ({
  name, id: `id ${name}`, event: events({ pre, test }), request: { method, url, header, ...rest },
});
const folder = (name, scripts, ...item) => ({ name, id: `id ${name}`, event: events(scripts), item });
const collection = (name, { variable = [], ...scripts }, ...item) => ({
  info: { name, schema },
  variable: [{ key: 'base', value: 'http://127.0.0.1:{{port}}' }, ...variable],
  event: events(scripts),
  item,
});
/** Logs a value, or the error that it gives. */
const T = (name, code) => `try { console.log(${JSON.stringify(name)}, ${code}); } catch (e) { console.log(${JSON.stringify(name)}, 'threw', e && e.name, e && e.message); }`;

export const environment = {
  id: 'env-1',
  name: 'Env',
  values: [
    { key: 'envOnly', value: 'env-value' },
    { key: 'shadow', value: 'environment' },
    { key: 'off', value: 'x', disabled: true },
  ],
};

export const collections = {};

// --- order, changes and errors over three levels ------------------------------------------------
collections.levels = collection('Three levels', {
  variable: [{ key: 'cv', value: 'from-collection' }, { key: 'shadow', value: 'collection' }],
  pre: String.raw`
console.log('col-pre', pm.info.requestName, pm.info.eventName, pm.info.iteration, pm.info.iterationCount);
console.log('path', pm.execution.location, pm.execution.location.current);
pm.variables.set('trail', (pm.variables.get('trail') || '') + 'C');
pm.collectionVariables.set('cvSet', 'by-col-pre');
pm.request.headers.add({ key: 'X-Col', value: 'c' });`,
  test: String.raw`
pm.test('collection test ' + pm.response.code, () => pm.expect(pm.response.code).to.be.within(200, 499));
pm.variables.set('trail', pm.variables.get('trail') + 'c');
console.info('col-test', pm.variables.get('trail'), pm.response.headers.get('content-type'));`,
},
folder('Outer', {
  pre: [
    `console.log('outer-pre'); pm.variables.set('trail', pm.variables.get('trail') + 'O');
pm.environment.set('fromOuter', { a: 1 });
pm.globals.set('g1', 'global-1');`,
    `console.warn('outer-pre-2', undefined, NaN, 10n, new Date(0), /re/g, new Map([['k', [1]]]), new Set([1, 'x']), Symbol('s'), () => 1, null, [1, { b: 'x' }]);
const c = { name: 'loop' }; c.self = c; console.debug(c);`,
  ],
  test: `console.log('outer-test'); pm.variables.set('trail', pm.variables.get('trail') + 'o');`,
},
folder('Inner', {
  pre: [
    `console.log('inner-pre', pm.environment.get('fromOuter'), pm.variables.get('shadow'));
pm.request.url.query.add({ key: 'inner', value: '{{cvSet}}' });
pm.collectionVariables.unset('shadow');`,
    '',
  ],
  test: `console.log('inner-test'); pm.variables.set('trail', pm.variables.get('trail') + 'i');`,
},
request('Mutate and send', {
  header: [{ key: 'X-Own', value: '{{shadow}}-{{cv}}' }, { key: 'X-Off', value: 'no', disabled: true }],
  url: { raw: '{{base}}/one/:id?q=1', host: ['{{base}}'], path: ['one', ':id'], query: [{ key: 'q', value: '1' }], variable: [{ key: 'id', value: '77' }] },
  body: { mode: 'raw', raw: 'start' },
  pre: String.raw`
pm.request.method = 'POST';
pm.request.body.update({ mode: 'raw', raw: JSON.stringify({ trail: pm.variables.get('trail'), v: '{{envOnly}}' }) });
pm.request.headers.upsert({ key: 'Content-Type', value: 'application/json' });
pm.sendRequest('http://127.0.0.1:' + pm.globals.get('port') + '/side?from=r1&delay=400', (err, res, his) => {
  console.log('side', err, res.code, res.json().url, his.cookies.count());
  pm.environment.set('sideDone', true);
  setTimeout(() => { console.log('late timer'); pm.environment.set('late', 42); }, 20);
});
console.log('after sendRequest');
Promise.resolve().then(() => console.log('microtask'));
setImmediate(() => console.log('immediate'));`,
  test: String.raw`
pm.test('status', () => pm.response.to.have.status(200));
pm.test('fails', () => pm.expect(pm.response.json().method).to.equal('PUT'));
pm.test.skip('skipped');
pm.test('async', (done) => { setTimeout(done, 80); });
pm.test('async promise', async () => { await new Promise((r) => setTimeout(r, 1)); });
tests['legacy ok'] = responseCode.code === 200;
tests['legacy bad'] = responseBody.includes('nope');
console.log(pm.response.json(), JSON.stringify(pm.request.headers.toObject()), pm.request.url.toString(), pm.request.body.raw);
postman.setEnvironmentVariable('legacyEnv', 'yes');
pm.visualizer.set('<b>{{x}}</b>', { x: 1 });`,
}),
request('Throws', {
  method: 'POST',
  url: '{{base}}/two?status=404',
  body: { mode: 'urlencoded', urlencoded: [{ key: 'a', value: '{{fromOuter}}' }, { key: 'b', value: 'x y&z' }, { key: 'off', value: '1', disabled: true }] },
  pre: `console.log('before throw'); pm.environment.set('beforeThrow', 1);
throw new TypeError('boom');`,
  test: [
    `console.log('test still runs', pm.response.code);
Promise.reject(new Error('lost rejection'));
setTimeout(() => { undefinedFn(); }, 1);
await new Promise((r) => setTimeout(r, 15)); console.log('end');`,
    'let x = ;',
  ],
})),
request('Skipped', {
  pre: `console.log('will skip'); pm.environment.set('skipSaw', 'yes'); pm.execution.skipRequest(); console.log('not reached?');`,
  test: `console.log('must not run');`,
})),
request('Jumps', { test: `pm.execution.setNextRequest('Last');` }),
request('Last', {
  method: 'PUT',
  url: '{{base}}/last?u=é b',
  header: [{ key: 'X-Env', value: '{{envOnly}}' }],
  body: { mode: 'raw', raw: 'plain {{late}}' },
  pre: String.raw`
pm.variables.set('envOnly', 'local wins'); pm.environment.unset('fromOuter');
const r = await pm.sendRequest({ url: 'http://127.0.0.1:' + pm.globals.get('port') + '/upload', method: 'POST', header: { 'X-A': 'b' }, body: { mode: 'formdata', formdata: [{ key: 't', value: 'text' }, { key: 'f', type: 'file', src: '/etc/hosts' }] } });
console.log('upload', r.code, r.json().body.includes('hosts'));
try { await pm.sendRequest('http://127.0.0.1:1/refused'); } catch (e) { console.log('failed', e.message, e.code, typeof e.stack); }
console.error(new Error('logged error'));`,
  test: `const _ = require('lodash'); console.log(_.size(pm.environment.toObject()), pm.variables.toObject().trail, pm.variables.replaceIn('{{envOnly}}/{{cv}}'));`,
}));

// --- an error in each kind of script, at each level, in each way -------------------------------
const LEVELS = ['collection', 'outer', 'inner', 'request'];
const failing = (level) => {
  const code = (phase) => `
console.log('${level} ${phase} runs', pm.variables.get('last'));
pm.variables.set('last', '${level} ${phase}');
pm.environment.set('seen', (pm.environment.get('seen') || 0) + 1);
if (pm.info.requestName === 'throws in ${level}') throw new Error('thrown in ${level} ${phase}');
if (pm.info.requestName === 'rejects in ${level}') await Promise.reject(new TypeError('rejected in ${level} ${phase}'));
if (pm.info.requestName === 'late in ${level}') setTimeout(() => { console.log('late'); throw new RangeError('late in ${level} ${phase}'); }, 5);
pm.environment.set('done', '${level} ${phase}');`;
  return { pre: code('pre'), test: code('test') };
};
collections.errors = collection('Errors', failing('collection'),
  folder('Outer', failing('outer'), folder('Inner', failing('inner'),
    ...LEVELS.flatMap((level) => ['throws', 'rejects', 'late'].map((how) => request(`${how} in ${level}`, failing('request')))))));

// Out of the folders, so that only one script speaks.
collections['error-values'] = collection('Error values', {},
  request('texts and numbers', { pre: [`throw 'text';`, `throw 5;`, `throw true;`, `throw { code: 7, message: 'an object' };`, `throw { name: 'Own', message: 'with a name' };`], test: [`throw undefined;`, `throw null;`, `throw 0;`, `throw '';`, `throw NaN;`] }),
  request('classes', { pre: [
    `class Mine extends Error { constructor (m) { super(m); this.name = 'Mine'; } } throw new Mine('own class');`,
    `const e = new Error('with a cause', { cause: 'x' }); e.code = 'E_CODE'; throw e;`,
    `throw Object.assign(new Error('one'), { message: 'two', name: 'Changed' });`,
    `throw new AggregateError([new Error('a'), new Error('b')], 'both');`,
    `throw new Error();`,
  ] }),
  request('many in one script', { test: `
setTimeout(() => { throw new Error('timer 1'); }, 60);
setTimeout(() => { throw new Error('timer 2'); }, 120);
Promise.reject(new Error('promise'));
setImmediate(() => { console.log('immediate'); });
pm.test('before', () => {});
throw new Error('first');` }),
  request('caught later', { test: `
const p = Promise.reject(new Error('caught')); setTimeout(() => p.catch((e) => console.log('in time?', e.message)), 60);
const q = new Promise((_, no) => setTimeout(no, 90, new Error('handled'))); q.catch((e) => console.log(e.message));
try { await Promise.any([Promise.reject(1)]); } catch (e) { console.log(e.name, e.errors); }` }),
  request('in tests', { test: `
pm.test('sync', () => { throw new RangeError('r'); });
pm.test('text', () => { throw 'only a text'; });
pm.test('object', () => { throw { message: 'an object', name: 'N' }; });
pm.test('done with error', (done) => done(new Error('given to done')));
pm.test('done twice', (done) => { done(); done(); });
pm.test('late', (done) => setTimeout(() => done('text for done'), 80));
pm.test('throws and waits', (done) => { throw new Error('before done'); });
pm.test('rejects', async () => { throw new Error('a promise nobody waits for'); });
pm.test('expects', () => pm.expect([1, 2]).to.include(3));
pm.test(undefined, () => {}); pm.test(5, () => {}); pm.test('', () => {});` }),
  request('no connection', { url: 'http://127.0.0.1:1/', pre: `console.log('pre');`, test: `
console.log(typeof pm.response, pm.request.url.toString(), pm.request.method);
pm.test('without a response', () => pm.expect(pm.response).to.be.undefined);
pm.test('uses it', () => pm.response.to.have.status(200));` }),
  request('syntax', { pre: [`const a = 1;\nconst a = 2;`, `if (true) {`, `await await;`, `return 5; console.log('never');`, `console.log(this === undefined, typeof this);`] }));

// --- skipRequest at each level --------------------------------------------------------------------
const skipping = (level) => ({
  pre: `
console.log('${level} pre');
pm.environment.set('at', '${level}'); pm.variables.set('local', '${level}');
if (pm.info.requestName === 'skip in ${level}') { pm.globals.set('skipped', '${level}'); pm.execution.skipRequest(); console.log('after the skip'); pm.globals.set('skipped', 'too late'); }`,
  test: `console.log('${level} test', pm.environment.get('at'), pm.variables.get('local'));`,
});
collections.skip = collection('Skip', skipping('collection'),
  folder('Outer', skipping('outer'), folder('Inner', skipping('inner'),
    ...LEVELS.map((level) => request(`skip in ${level}`, skipping('request'))),
    request('not skipped', skipping('request')))),
  request('in the second script', { pre: [`console.log('one');`, `pm.execution.skipRequest();`, `console.log('three');`] }),
  request('after an await', { pre: `await new Promise((go) => setTimeout(go, 5)); console.log('waited'); pm.execution.skipRequest(); console.log('after');` }),
  request('in a timer', { pre: [`setTimeout(() => { console.log('timer'); pm.execution.skipRequest(); }, 5); console.log('sync');`, `console.log('next script');`] }),
  request('caught', { pre: `try { pm.execution.skipRequest(); } catch (e) { console.log('caught', e.name); } console.log('goes on');` }),
  request('with a next request', { pre: `pm.execution.setNextRequest('caught'); pm.execution.skipRequest();` }),
  request('while a request runs', { pre: `pm.sendRequest('http://127.0.0.1:' + pm.globals.get('port') + '/slow?delay=2000', () => console.log('answer')); await new Promise((go) => setTimeout(go, 400)); pm.execution.skipRequest();` }),
  request('in a test', { test: `console.log(typeof pm.execution.skipRequest); pm.execution.skipRequest(); console.log('after');` }));

// --- variables ----------------------------------------------------------------------------------------
const where = '{{base}}/{{x}}';
const all = T('all', `[pm.variables.get('x'), pm.environment.get('x'), pm.collectionVariables.get('x'), pm.globals.get('x'), pm.variables.replaceIn('{{x}}')]`);
collections.scopes = collection('Scopes', { variable: [{ key: 'x', value: 'collection' }, { key: 'twice', value: 'first' }, { key: 'twice', value: 'second' }, { key: 'twice', value: 'off', disabled: true }, { key: 'number', value: 5, type: 'number' }, { key: 'hidden', value: 'h', disabled: true }], pre: all, test: all },
  request('collection only', { url: where }),
  request('globals below', { url: where, pre: `pm.globals.set('x', 'globals');` }),
  request('environment above', { url: where, pre: `pm.environment.set('x', 'environment');` }),
  request('local above all', { url: where, pre: [`pm.variables.set('x', 'local');`, all, `pm.variables.unset('x');`], test: [`pm.variables.set('x', 'after');`, all] }),
  request('local is gone again', { url: where, pre: [`pm.variables.set('x', 'local');`] }),
  request('unset one after the other', { url: where, pre: [`pm.environment.unset('x');`, all, `pm.collectionVariables.unset('x');`, all, `pm.globals.unset('x');`, all], test: `pm.collectionVariables.set('x', 'again');` }),
  request('two rows with one name', { url: '{{base}}/{{twice}}', pre: [T('get', `[pm.collectionVariables.get('twice'), pm.collectionVariables.toObject()]`), `pm.collectionVariables.set('twice', 'changed');`] }),
  request('two rows, unset', { url: '{{base}}/{{twice}}', pre: [`pm.collectionVariables.unset('twice');`, T('get', `pm.collectionVariables.get('twice')`)] }),
  request('rows that are off', { url: '{{base}}/{{hidden}}/{{off}}', pre: [T('get', `[pm.collectionVariables.get('hidden'), pm.collectionVariables.has('hidden'), pm.environment.get('off')]`), `pm.environment.set('off', 'on');`], test: T('get', `pm.environment.get('off')`) }),
  request('values that are no text', { url: '{{base}}/{{number}}/{{list}}/{{yes}}/{{nothing}}/{{object}}', pre: [
    `pm.environment.set('list', [1, [2, null], 'x']); pm.environment.set('yes', true); pm.environment.set('nothing', null); pm.environment.set('missing', undefined); pm.environment.set('object', { a: { b: [1] } }); pm.environment.set('date', new Date(0)); pm.environment.set('fraction', 0.1); pm.environment.set('large', 1e21); pm.environment.set('nan', NaN);`,
    T('types', `['number', 'list', 'yes', 'nothing', 'missing', 'object', 'date', 'fraction', 'large', 'nan'].map((k) => { const v = pm.variables.get(k); return [k, typeof v, v]; })`),
    `const o = pm.environment.get('object'); o.a.b.push(2); pm.environment.set('object', o); const l = pm.environment.get('list'); l.push('not stored');`,
  ], test: T('later', `[pm.environment.get('object'), pm.environment.get('list'), pm.variables.replaceIn('{{object}} {{list}} {{nothing}} {{date}}')]`) }),
  request('names', { url: '{{base}}/{{a b}}/{{ x }}/{{ünicode}}', pre: [`pm.environment.set('a b', 'space'); pm.environment.set('a.b', 'dot'); pm.environment.set('', 'empty'); pm.environment.set('ünicode', 'u'); pm.environment.set('X', 'large'); pm.environment.set(5, 'five'); pm.environment.set('__proto__', 'p'); pm.environment.set('constructor', 'c');`,
    T('names', `['a b', 'a.b', '', 'ünicode', 'X', 5, '5', '__proto__', 'constructor', 'toString'].map((k) => pm.environment.get(k))`)] }),
  request('nested', { url: '{{base}}/{{n1}}', pre: [`pm.environment.set('n1', '{{n2}}-1'); pm.environment.set('n2', '{{x}}-2'); pm.environment.set('loop', '{{loop}}');`, T('nested', `[pm.variables.get('n1'), pm.variables.replaceIn('{{n1}} {{loop}} {{none}} {{{x}}} {{')]`)] }),
  request('clear', { pre: `pm.environment.clear(); pm.environment.set('after', 'clear'); pm.globals.set('kept', 1);`, test: [T('objects', `[pm.environment.toObject(), pm.variables.toObject()]`), `pm.environment.unset('after'); pm.environment.unset('after'); pm.environment.unset('never');`] }));

// --- changes of the request ---------------------------------------------------------------------------
const full = {
  url: { raw: '{{base}}/a/:id/c?one=1&two=2&off=3#hash', host: ['{{base}}'], path: ['a', ':id', 'c'], query: [{ key: 'one', value: '1' }, { key: 'two', value: '2' }, { key: 'off', value: '3', disabled: true }], hash: 'hash', variable: [{ key: 'id', value: '7' }] },
  header: [{ key: 'A', value: '1' }, { key: 'B', value: '2' }, { key: 'B', value: '3' }, { key: 'Off', value: '4', disabled: true }],
};
const raw = { method: 'POST', body: { mode: 'raw', raw: '{"a":"{{envOnly}}"}', options: { raw: { language: 'json' } } } };
const form = { method: 'POST', body: { mode: 'urlencoded', urlencoded: [{ key: 'a', value: '1' }, { key: 'b', value: '{{envOnly}}' }, { key: 'c', value: '3', disabled: true }] } };
const sees = T('sees', `[pm.request.method, pm.request.url.toString(), pm.request.headers.toObject(), pm.request.body && pm.request.body.mode]`);
const change = (name, pre, more = {}) => request(name, { ...full, ...more, pre: [pre, sees].flat(), test: T('sent', `[pm.request.method, pm.request.url.toString(), pm.request.headers.get('A'), pm.request.headers.get('B'), String(pm.request.body)]`) });
collections.changes = collection('Changes', {},
  change('nothing', `pm.request.url.toString(); pm.request.headers.toObject();`),
  change('url as text', `pm.request.url = 'http://127.0.0.1:' + pm.globals.get('port') + '/new?x=1&y={{envOnly}}';`),
  change('url update', `pm.request.url.update('{{base}}/updated/:p?q=1'); pm.request.url.variables.add({ key: 'p', value: 'v' });`),
  change('query', `pm.request.url.query.add({ key: 'three', value: '{{envOnly}}' }); pm.request.url.query.remove('one'); pm.request.url.query.upsert({ key: 'two', value: '22' });`),
  change('query helpers', `pm.request.addQueryParams([{ key: 'z', value: '9' }, 'y=8']); pm.request.addQueryParams('w=é &v'); pm.request.removeQueryParams(['one', 'nope']);`),
  change('path and variables', `pm.request.url.path.push('d'); pm.request.url.variables.upsert({ key: 'id', value: 'eight' });`),
  change('method', [`pm.request.method = 'delete';`, `pm.request.method = 'PATCH';`]),
  change('own method', `pm.request.method = 'PURGE';`),
  change('headers', `pm.request.headers.add({ key: 'C', value: '{{envOnly}}' }); pm.request.headers.upsert({ key: 'A', value: 'new' }); pm.request.headers.remove('B'); pm.request.addHeader('D: dd'); pm.request.headers.upsert({ key: 'off', value: 'now on' });`),
  change('headers of the client', `pm.request.headers.add({ key: 'User-Agent', value: 'mine' }); pm.request.headers.add({ key: 'accept', value: 'text/x' }); pm.request.removeHeader('a', { ignoreCase: true });`),
  change('no headers', `pm.request.headers.clear();`),
  change('raw body', `const b = JSON.parse(pm.request.body.raw); b.more = [1, 'é']; pm.request.body.raw = JSON.stringify(b);`, raw),
  change('body as text', `pm.request.body.update('only text');`, raw),
  change('no body', [`pm.request.body = null;`, `console.log(pm.request.body && pm.request.body.isEmpty());`], raw),
  change('hidden body', [`pm.request.body = undefined;`, `console.log(typeof pm.request.body);`], raw),
  change('deleted body', `delete pm.request.body; delete pm.request.method;`, raw),
  change('empty body', `pm.request.body.raw = '';`, raw),
  change('body for a GET', `pm.request.body = { mode: 'raw', raw: 'not sent' };`),
  change('form', `pm.request.body.urlencoded.add({ key: 'd', value: 'é&=' }); pm.request.body.urlencoded.remove('a');`, form),
  change('form to raw', `pm.request.body.update({ mode: 'raw', raw: '<x/>', options: { raw: { language: 'xml' } } });`, form),
  change('raw to form', `pm.request.body.update({ mode: 'urlencoded', urlencoded: 'p=1&q=2' });`, raw),
  change('raw to multipart', `pm.request.body.update({ mode: 'formdata', formdata: [{ key: 'p', value: '{{envOnly}}' }] });`, raw),
  change('everything', `pm.request.update({ url: '{{base}}/all', method: 'PUT', header: [{ key: 'Only', value: 'one' }], body: { mode: 'raw', raw: 'all' } });`, raw),
  change('one after the other', [`pm.request.headers.add({ key: 'N', value: '1' });`, `pm.request.headers.upsert({ key: 'N', value: pm.request.headers.get('N') + '2' });`, `pm.request.url.query.add({ key: 'n', value: pm.request.headers.get('N') });`]),
  change('in a callback', `pm.sendRequest('http://127.0.0.1:' + pm.globals.get('port') + '/token', (e, r) => { pm.request.headers.add({ key: 'Token', value: r.json().url }); pm.variables.set('envOnly', 'from the callback'); });`, raw),
  change('and an error', `pm.request.headers.add({ key: 'Before', value: '1' }); throw new Error('after the change');`),
  request('only a text', { url: undefined, pre: `pm.request.headers.add({ key: 'X', value: '1' });` }));
collections.changes.item.at(-1).request = '{{base}}/only-a-text?a=1';

// --- pm.sendRequest ----------------------------------------------------------------------------------
const at = `const at = (path) => 'http://127.0.0.1:' + pm.globals.get('port') + path;`;
collections.requests = collection('Requests', {},
  request('a chain', { pre: `${at}
pm.sendRequest(at('/1?delay=300'), (e, r) => { console.log(1, e, r.json().url);
  pm.sendRequest(at('/2'), (e, r) => { console.log(2, e, r.json().url);
    pm.sendRequest(at('/3?status=404'), (e, r) => { console.log(3, e, r.code, r.status); pm.environment.set('chain', r.code); }); }); });
console.log('sync end');`, test: `${at}
let url = '/start'; for (let i = 0; i < 4; i++) { const r = await pm.sendRequest(at(url + '?i=' + i)); url = '/next' + r.json().url.length; } console.log(url);
pm.test('in a chain', (done) => pm.sendRequest(at('/last'), (e, r) => { pm.expect(r.code).to.equal(200); done(); }));` }),
  request('at the same time', { pre: `${at}
const order = []; let left = 3;
for (const ms of [1800, 300, 900]) pm.sendRequest(at('/p?delay=' + ms), (e, r) => { order.push(ms); if (--left === 0) console.log(order); });
const all = await Promise.all([1200, 5, 600].map((ms) => pm.sendRequest(at('/q?delay=' + ms)))); console.log(all.map((r) => r.json().url));
console.log(await Promise.race([pm.sendRequest(at('/r?delay=1200')), pm.sendRequest(at('/s?delay=200'))]).then((r) => r.json().url));`, test: `
const u = 'http://127.0.0.1:' + pm.globals.get('port');
const r = await Promise.all(Array.from({ length: 15 }, (_, i) => pm.sendRequest(u + '/' + i + '?delay=' + 100 * i))); console.log(r.map((x) => x.json().url));` }),
  request('forms of a request', { pre: `${at}
const show = async (name, request) => { try { const r = await pm.sendRequest(request); const { method, body } = r.json(); console.log(name, r.code, method, body); } catch (e) { console.log(name, 'threw', e.message); } };
await show('text', at('/f'));
await show('object', { url: at('/f'), method: 'PUT' });
await show('small method', { url: at('/f'), method: 'post' });
await show('header text', { url: at('/f'), header: 'A: 1\\nB: 2' });
await show('header list', { url: at('/f'), header: ['A: 1', { key: 'B', value: '2' }, { key: 'C', value: '3', disabled: true }] });
await show('header object', { url: at('/f'), header: { A: '1', 'Content-Type': 'text/x' }, method: 'POST', body: { mode: 'raw', raw: 'é' } });
await show('raw json', { url: at('/f'), method: 'POST', body: { mode: 'raw', raw: { a: [1] } } });
await show('raw json text', { url: at('/f'), method: 'POST', header: { 'content-type': 'application/json' }, body: { mode: 'raw', raw: JSON.stringify({ a: [1] }) } });
await show('body text', { url: at('/f'), method: 'POST', body: 'plain' });
await show('urlencoded', { url: at('/f'), method: 'POST', body: { mode: 'urlencoded', urlencoded: [{ key: 'a', value: '1 2' }, { key: 'b', value: '&', disabled: true }] } });
await show('urlencoded text', { url: at('/f'), method: 'POST', body: { mode: 'urlencoded', urlencoded: 'a=1&b=2' } });
await show('formdata', { url: at('/f'), method: 'POST', body: { mode: 'formdata', formdata: [{ key: 'a', value: '1' }] } });
await show('get with a body', { url: at('/f'), body: { mode: 'raw', raw: 'kept' } });
await show('url object', { url: { protocol: 'http', host: ['127', '0', '0', '1'], port: pm.globals.get('port'), path: ['o', 'p'], query: [{ key: 'a', value: 'é' }] } });
await show('variables', { url: at('/{{envOnly}}'), header: { X: '{{envOnly}}' } });
await show('nothing', undefined); await show('empty', {}); await show('no url', { method: 'GET' });` }),
  request('what is wrong', { pre: `${at}
const why = async (request) => { try { return (await pm.sendRequest(request)).code; } catch (e) { return [e.name, e.message, e.code]; } };
console.log(await why('http://127.0.0.1:1/')); console.log(await why('http://127.0.0.1:1/a?b=1'));
pm.sendRequest('http://127.0.0.1:1/', (e, r) => { console.log(e.message, r); throw new Error('in the callback'); });`, test: `
await pm.sendRequest('http://127.0.0.1:1/nobody-catches');
console.log('never');` }),
  request('answers', { test: `${at}
for (const path of ['/a?status=204', '/a?status=500', '/a?status=302&to=/b?x=1', '/a?status=301&to=/c']) { const r = await pm.sendRequest(at(path)); console.log(path, r.code, r.text().length > 0, r.headers.get('location')); }
const h = await pm.sendRequest({ url: at('/h'), method: 'HEAD' }); console.log(h.code, h.text());
const r = await pm.sendRequest(at('/t')); console.log(r.json().text, r.responseSize, r.size(), typeof r.responseTime, r.reason(), r.headers.count() > 2, Object.keys(r).sort());
pm.test('expect', () => pm.expect(r).to.have.status(200)); pm.test('no to', () => r.to.have.status(200));
pm.sendRequest(at('/h'), (e, r, history) => console.log(Object.keys(history), history.cookies.count()));` }),
  request('nobody waits', { pre: `${at}
pm.sendRequest(at('/lost?delay=700')); pm.sendRequest(at('/lost-promise?delay=300')).then((r) => pm.environment.set('then', r.code)); console.log('end');`, test: T('then', `pm.environment.get('then')`) }));

// --- cookies --------------------------------------------------------------------------------------------
const jar = `const port = ':' + pm.globals.get('port'), main = 'http://127.0.0.1' + port, other = 'http://other.test' + port, second = 'http://main.test' + port;
const jar = pm.cookies.jar();
const call = (name, ...args) => new Promise((go) => jar[name](...args, (e, v) => go(e ? [name, 'error', e.message || e] : [name, v && v.name ? v.name + '=' + v.value : Array.isArray(v) || (v && v.map) ? v.map((c) => c.name + '=' + c.value) : v])));`;
collections.cookies = collection('Cookies', {},
  request('set and get', { pre: `${jar}
console.log(await call('set', main, 'a', '1')); console.log(await call('get', main, 'a')); console.log(await call('get', main, 'nope'));
console.log(await call('set', main, { name: 'b', value: '2', path: '/', httpOnly: true })); console.log(await call('getAll', main));
console.log(await call('set', main, 'a', 'changed')); console.log(await call('unset', main, 'b')); console.log(await call('getAll', main));
jar.set(main, 'late', 'x', (e, c) => console.log('callback', e, c.name, c.path, c.domain, c.hostOnly));`, test: T('cookies', `[pm.cookies.toObject(), pm.cookies.has('a'), pm.cookies.get('a'), pm.cookies.get('nope'), pm.cookies.count(), pm.request.headers.get('Cookie')]`) }),
  request('from the server', { url: '{{base}}/cookie', test: T('cookies', `[pm.cookies.toObject(), pm.cookies.one('session').name, pm.cookies.all().length]`) }),
  request('sent again', { test: T('cookies', `[pm.cookies.toObject(), pm.request.headers.get('Cookie')]`) }),
  request('paths', { url: '{{base}}/deep/er', pre: `${jar}
console.log(await call('set', main + '/deep/x', { name: 'deep', value: '1', path: '/deep' })); console.log(await call('set', main, { name: 'elsewhere', value: '1', path: '/else' }));
console.log(await call('getAll', main + '/deep/y')); console.log(await call('getAll', main + '/'));`, test: T('cookies', `pm.cookies.toObject()`) }),
  request('the end', { pre: `${jar}
console.log(await call('set', main, { name: 'past', value: '1', expires: new Date(0) })); console.log(await call('set', main, { name: 'future', value: '1', expires: new Date(4e12) })); console.log(await call('set', main, { name: 'age', value: '1', maxAge: 1000 }));
console.log((await call('getAll', main))[1].filter((c) => /past|future|age/.test(c)));` }),
  request('in pm.sendRequest', { pre: `${jar}
pm.sendRequest(main + '/cookie', (e, r, h) => { console.log(h.cookies.toObject(), r.headers.filter((x) => x.key.toLowerCase() === 'set-cookie').length); });
pm.sendRequest(main + '/plain?delay=400', (e, r, h) => console.log(Object.keys(h.cookies.toObject()).sort()));` }),
  request('hosts', { pre: `${jar}
console.log(await call('set', second, 'mine', 'm')); console.log(await call('getAll', second)); console.log(await call('set', other, 'x', '1')); console.log(await call('get', other, 'x')); console.log(await call('getAll', other)); console.log(await call('unset', other, 'x')); console.log(await call('clear', other));
console.log(await call('set', main, { name: 'wide', value: '1', domain: 'other.test' }));` }),
  request('of the other host', { url: 'http://main.test:{{port}}/cookie', test: T('cookies', `[pm.cookies.toObject(), pm.request.headers.get('Cookie')]`) }),
  request('clear', { pre: `${jar}
console.log(await call('clear', main)); console.log(await call('getAll', main)); console.log(await call('getAll', second));
console.log((await call('set', 'not a url', 'a', '1'))[1]); try { jar.set(main); } catch (e) { console.log(e.name, e.message); } try { jar.get(); } catch (e) { console.log(e.name, e.message); }` }));

// --- the interface from before `pm` --------------------------------------------------------------------
collections.legacy = collection('Old interface', { variable: [{ key: 'c', value: 'cv' }] },
  request('variables', { url: '{{base}}/{{pe}}/{{pg}}', pre: [`
postman.setEnvironmentVariable('pe', 'y'); postman.setGlobalVariable('pg', 'x'); postman.setEnvironmentVariable('object', { a: 1 });
console.log(postman.getEnvironmentVariable('pe'), postman.getGlobalVariable('pg'), environment.pe, globals.pg, environment.object);`,
    `console.log(environment.pe, globals.pg, typeof data, iteration); environment.direct = 'not stored'; console.log(pm.environment.get('direct'));`],
  test: `postman.clearEnvironmentVariable('pe'); postman.clearGlobalVariable('pg'); console.log(pm.environment.get('pe'), pm.globals.get('pg'), pm.environment.get('object'));` }),
  request('response', { url: '{{base}}/cookie', method: 'POST', header: [{ key: 'H', value: '{{c}}' }], body: { mode: 'raw', raw: 'b' }, test: `
console.log(responseCode, responseBody.length > 10, JSON.parse(responseBody).method, typeof responseTime, responseHeaders['Content-Type']);
console.log(postman.getResponseHeader('content-type'), postman.getResponseHeader('nope'), postman.getResponseCookie('session').value, responseCookies.map((c) => c.name));
console.log(request.method, request.url.includes('/cookie'), request.headers.H, request.data, request.name, request.id);` }),
  request('tests', { test: `
tests['yes'] = true; tests['no'] = false; tests.number = 1; tests.zero = 0; tests.text = 'x'; tests['responds'] = responseCode.code === 200;
pm.test('new and old', () => {}); setTimeout(() => { tests.late = true; }, 5);` }),
  request('the rest', { pre: `console.log(typeof _, typeof CryptoJS, typeof cheerio, typeof tv4, typeof Backbone, typeof btoa, typeof atob, typeof responseBody, typeof tests);
console.log(xml2Json('<a x="1"><b>t</b><b/></a>'), CryptoJS.MD5('a').toString(), _.VERSION, tv4.validate(1, { type: 'string' }));`, test: `postman.setNextRequest('tests'); postman.clearEnvironmentVariables(); postman.clearGlobalVariables(); console.log(pm.environment.toObject(), pm.globals.toObject()); pm.globals.set('port', 'gone');` }));

// --- how scripts are written in a file -----------------------------------------------------------------
const script = (name, ...event) => ({ name, id: `id ${name}`, event, request: { method: 'GET', url: '{{base}}/s', header: [] } });
const log = (text) => `console.log(${JSON.stringify(text)});`;
collections.forms = {
  ...collection('Forms', {},
    script('exec as one text', { listen: 'prerequest', script: { exec: `${log('one')}\n${log('two')}\nthrow new Error('line 3');` } }, { listen: 'test', script: { exec: `${log('windows')}\r\n${log('lines')}` } }),
    script('switched off', { listen: 'prerequest', disabled: true, script: { exec: [log('off')] } }, { listen: 'prerequest', script: { exec: [log('on')] } }, { listen: 'test', disabled: true, script: { exec: log('off') } }),
    script('switched on by name', { listen: 'test', disabled: false, script: { exec: [log('disabled: false')] } }, { listen: 'test', disabled: null, script: { exec: [log('disabled: null')] } }),
    script('nothing in it', { listen: 'prerequest', script: { exec: [] } }, { listen: 'prerequest', script: { exec: '' } }, { listen: 'prerequest', script: { exec: ['', '  '] } }, { listen: 'prerequest', script: {} }, { listen: 'prerequest' }, { listen: 'test', script: { exec: ['// only a comment'] } }),
    script('other events', { listen: 'other', script: { exec: [log('other')] } }, { listen: 'test', script: { exec: [log('test')] } }),
    script('text in place of a script', { listen: 'test', script: log('text') }, { listen: 'test', script: [log('list'), log('of lines')] }),
    script('test before prerequest', { listen: 'test', script: { exec: [log('test')] } }, { listen: 'prerequest', script: { exec: [log('prerequest')] } }),
    script('lines of all kinds', { listen: 'test', script: { exec: ['const a = `', 'x', '`;', '', '/* a', 'comment */ console.log(a.length, "é \\u{1f600}");', '\tconsole.log("tab");', '#!not a shebang'] } })),
};

// --- pm.visualizer ---------------------------------------------------------------------------------------
collections.visualizer = collection('Visualizer', {},
  request('a table', { test: `pm.visualizer.set('<table>{{#each rows}}<tr class="{{#if @first}}first{{/if}}"><td>{{name}}</td><td>{{{html}}}</td></tr>{{else}}none{{/each}}</table>', { rows: [{ name: '<a> & "b"', html: '<i>x</i>' }, { name: 'é', html: '' }] });` }),
  request('without data', { test: `pm.visualizer.set('plain {{missing}} text');` }),
  request('data of all kinds', { test: `pm.visualizer.set('{{n}} {{b}} {{u}} {{d}} {{o}} {{f}} {{list}} {{deep.er.est}} {{list.[1]}}', { n: 1.5, b: false, u: undefined, d: new Date(0), o: { a: 1 }, f: () => 'called', list: [1, 2], deep: { er: { est: 'deep' } } });` }),
  request('the last one wins', { pre: [`pm.visualizer.set('pre', {});`], test: [`pm.visualizer.set('one', { a: 1 });`, `pm.visualizer.set('two', { a: 2 });`, `console.log('none');`] }),
  request('from the first event', { pre: [`pm.visualizer.set('pre 1', {});`, `pm.visualizer.set('pre 2', {});`], test: `console.log('none');` }),
  request('taken back', { test: `pm.visualizer.set('x', {}); pm.visualizer.clear();` }),
  request('wrong calls', { test: [`pm.visualizer.set();`, `pm.visualizer.set(5, {});`, `pm.visualizer.set('x', 'text');`] }),
  request('helpers and options', { test: `pm.visualizer.set('{{#with a}}{{b}}{{/with}} {{lookup a "b"}} {{#unless no}}unless{{/unless}} {{{{raw}}}} {{x}} {{{{/raw}}}}', { a: { b: '&' } }, { noEscape: true });` }));

// --- one request for each group of features -----------------------------------------------------------
const surface = [];
const add = (name, pre, test, request = {}) => surface.push({
  name, id: 'id-' + name,
  event: [['prerequest', pre], ['test', test]].filter((e) => e[1]).map(([listen, code]) => event(listen, code)),
  request: { method: 'POST', header: [{ key: 'X-A', value: '1' }, { key: 'x-a', value: '2' }], url: '{{base}}/echo/path?a=1&b=2&b=3', body: { mode: 'raw', raw: '{"k":[1,2,{"z":null}]}', options: { raw: { language: 'json' } } }, ...request },
});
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
const port = pm.globals.get('port'); pm.globals.clear(); pm.environment.clear();
${T('cleared', '[pm.environment.toObject(), pm.globals.toObject()]')}
pm.globals.set('port', port);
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
check('time', () => pm.expect(pm.response.responseTime).to.be.below(5000)); check('responseTime', () => { try { pm.response.to.have.responseTime.above(100000); } catch (e) { throw new Error(e.message.replace(/[0-9]+/, 'N')); } });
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
${T('util.inspect', "require('util').inspect({ a: [1, { b: new Map([[1, 2]]) }], s: 'x', f () {}, n: null, u: undefined })")}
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
const port = pm.globals.get('port'); postman.clearGlobalVariables(); postman.setGlobalVariable('port', port); postman.clearEnvironmentVariable('pe'); postman.setNextRequest('timers');
`);
add('jumped', "console.log('must not run')");
add('timers', `
const out = []; const say = (x) => { out.push(x); };
setTimeout(() => say('t0'), 0); setTimeout(() => say('t5'), 80); setImmediate(() => say('imm')); Promise.resolve().then(() => say('p1')).then(() => say('p2')); queueMicrotask(() => say('q'));
(async () => { say('a1'); await null; say('a2'); await new Promise((r) => setTimeout(r, 35)); say('a3'); })();
let n = 0; const iv = setInterval(() => { say('iv' + ++n); if (n === 3) clearInterval(iv); }, 80);
const dead = setTimeout(() => say('never'), 30); clearTimeout(dead); clearTimeout(undefined); clearInterval('x');
setTimeout((a, b) => say(['args', a, b]), 120, 1, 2);
await new Promise((r) => setTimeout(r, 400)); say('end'); console.log(out);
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
const u = 'http://127.0.0.1:' + pm.globals.get('port');
const r1 = await pm.sendRequest({ url: u + '/a?x=1', method: 'PUT', header: ['A: b', 'C: d'], body: { mode: 'urlencoded', urlencoded: [{ key: 'k', value: 'v w' }] } });
console.log('r1', r1.code, r1.json(), r1.headers.get('content-type'), typeof r1.responseTime, r1.text().length, r1.cookies.count());
const r2 = await pm.sendRequest({ url: u + '/b', method: 'GET', header: { 'X-J': '1' }, body: { mode: 'raw', raw: 'get with body' } });
console.log('r2', r2.json().body, r2.status);
await new Promise((ok) => pm.sendRequest(u + '/c?status=500', function (err, res) { if (!res) { console.log('r3', err); return ok(); } console.log('r3', err, res.code, res.to.be.a, typeof this.test); ok(); }));
const many = await Promise.all([1, 2, 3].map((i) => pm.sendRequest(u + '/m' + i + '?delay=' + 250 * i))); console.log('many', many.map((r) => r.json().url));
try { await pm.sendRequest(); } catch (e) { console.log('empty', e.message); }
await new Promise((go) => pm.sendRequest(u + '/cookie-set', (e, r, h) => { console.log('cookie', r.headers.all().filter((x) => /set-cookie/i.test(x.key)).length, h.cookies.toObject()); go(); }));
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
console.log('dates', new Date(0).toISOString(), new Date('2026-12-24').getTime(), Date.parse('24 Dec 2026 10:00:00 GMT'), new Date(1e12).toUTCString(), new Date(1e12).toJSON());
console.log('sort', [5, 1, 10].sort(), ['é', 'z', 'a', 'E', 'e'].sort(), ['b', 'a'].toSorted(), Object.groupBy([1, 2, 3], (x) => x % 2 ? 'odd' : 'even'), [1, 2, 3].at(-1), 'x'.padStart(3, '-'), (25).toString(36), (1234.5678).toFixed(2), 0.000001234, 1e-7, (255).toString(2), parseFloat('3.14abc'), Number('0x1f'), Math.round(-0.5), 5 % -3, 2 ** 53 + 1);
`);
collections.api = { info: { name: 'API surface', schema }, variable: [{ key: 'base', value: 'http://127.0.0.1:{{port}}' }], item: surface };

// --- what needs services of the application ----------------------------------------------------------
const item = (name, test) => request(name, { url: 'http://127.0.0.1:{{port}}/x', test });
collections.services = { info: { name: 'Services', schema }, item: [
  item('vault', T('get', "await pm.vault.get('a')") + '\n' + T('set', "await pm.vault.set('a', 'b')")),
  item('runRequest', T('run', "await pm.execution.runRequest('x')")),
  item('datasets', T('typeof', 'typeof pm.datasets') + '\n' + T('call', "await pm.datasets('x').executeQuery('q')")),
  item('packages', T('npm', "pm.require('npm:lodash@4')") + '\n' + T('own', "pm.require('@team/pkg')") + '\n' + T('import', "await import('lodash')")),
  item('names', T('pm', 'Object.keys(pm).sort()') + '\n' + T('proto', "['mock', 'state', 'message', 'vault', 'visualizer', 'iterationData', 'info', 'execution', 'cookies', 'require', 'datasets'].map((k) => k + ':' + typeof pm[k])") + '\n' + T('execution', 'Object.keys(pm.execution).sort()') + '\n' + T('location', '[Array.from(pm.execution.location), pm.execution.location.current]')),
  item('cookies', `const u = 'http://127.0.0.1:' + pm.globals.get('port');\nconst jar = pm.cookies.jar();\nconst p = (m, ...a) => new Promise((r) => jar[m](...a, (e, v) => r([m, e ? (e.message || e) : null, v && v.value !== undefined ? v.value : v])));\nconsole.log(await p('set', u, 'a', '1')); console.log(await p('get', u, 'a')); console.log(await p('set', u, { name: 'b', value: '2', path: '/' })); console.log((await p('getAll', u))[2].map((c) => c.name + '=' + c.value)); console.log(await p('unset', u, 'a')); console.log(await p('get', u, 'a')); console.log(await p('clear', u)); console.log((await p('getAll', u))[2].length);\nconsole.log(await p('set', 'http://other.example/', 'a', '1')); console.log(await p('get', 'http://other.example/', 'a'));`),
  item('locale', T('date', "new Date(0).toLocaleDateString('id-ID', { timeZone: 'UTC' })") + '\n' + T('number', "(1234567.891).toLocaleString('id-ID')") + '\n' + T('compare', "['b', 'a', 'C'].sort((a, b) => a.localeCompare(b))") + '\n' + T('Intl', "new Intl.NumberFormat('id-ID').format(1234.5)"))
] };
