// Random collections with scripts at every level, for `record.mjs --random`. The same seed gives
// the same collections. The rules at the top of `collections.mjs` count here, too: nothing depends
// on the time, and what ends in an order has enough time between.
//
// Errors of the engine itself are left out on purpose, because V8 words them in another way. What
// is thrown here has a text of its own.

const schema = 'https://schema.getpostman.com/json/collection/v2.1.0/collection.json';

/** mulberry32 */
function generator(seed) {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6D2B79F5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export function randomCollection(seed) {
  const next = generator(seed);
  const below = (n) => Math.floor(next() * n);
  const chance = (percent) => next() * 100 < percent;
  const pick = (list) => list[below(list.length)];
  const some = (most, make) => Array.from({ length: below(most + 1) }, make);
  const js = (value) => JSON.stringify(value);
  let count = 0;
  const id = () => `v${count++}`;

  // --- values ---------------------------------------------------------------------------------
  const NAMES = ['a', 'b', 'c', 'd', 'token', 'user id', 'x.y', 'constructor', 'é', '1', 'length', 'A'];
  const name = () => js(pick(NAMES));
  // Nothing above U+00FF: each text can get into a header, and Postman does not send it there.
  const text = () => pick(['', 'x', 'text', 'é ß', '{{a}}', '{{b}}-{{c}}', '{{none}}', ' space ', 'two\nlines', '"q"', '\\', '</script>', '0', 'true', 'null', '[1]', '{"a":1}', '{{a}}{{a}}', 'a=b&c', '%20', 'ü/ü', '{{x.y}}', '{{user id}}']);
  const plain = (deep = 2) => {
    const kind = below(deep > 0 ? 9 : 6);
    if (kind < 2) return js(text());
    if (kind === 2) return pick(['0', '1', '-1', '1.5', '1e21', '1e-7', '123456789012', '0.1']);
    if (kind === 3) return pick(['true', 'false']);
    if (kind === 4) return 'null';
    if (kind === 5) return pick(['""', '[]', '{}', '" "']);
    if (kind === 6) return `[${some(3, () => plain(deep - 1)).join(', ')}]`;
    return `{ ${some(3, () => `${name()}: ${plain(deep - 1)}`).join(', ')} }`;
  };
  // What JSON does not have. It becomes something else on its way. Not a BigInt: as a variable it
  // ends the whole program of postman-runtime.
  const odd = () => pick(['undefined', 'NaN', '-Infinity', 'new Date(0)', '/r/gi', 'new Map([["k", 1]])', 'new Set([1, "x"])', '() => 1', 'Symbol("s")', '[undefined, 1, , 2]', '{ u: undefined, f () {} }', 'new Error("as a value")', 'Object.create({ inherited: 1 })', 'new Uint8Array([1, 2])', 'Buffer.from("ab")', '-0', 'new String("boxed")', 'Object.create(null)', '{ toJSON: () => "own" }']);
  const value = () => (chance(80) ? plain() : odd());

  // --- statements -------------------------------------------------------------------------------
  const SCOPES = ['environment', 'collectionVariables', 'globals', 'variables'];
  const scope = () => `pm.${pick(SCOPES)}`;
  const at = (path) => `'http://127.0.0.1:' + pm.globals.get('port') + ${js(path)}`;
  const error = () => pick([`new Error(${js(pick(['one', 'two', '', 'é']))})`, `new TypeError('own type')`, js('only a text'), '5', `{ name: 'N', message: 'm' }`, `{ code: 7 }`, 'null', 'undefined', `Object.assign(new Error('e'), { name: 'Other' })`]);
  const show = (code) => `console.${pick(['log', 'log', 'log', 'info', 'warn', 'debug', 'error'])}(${js(id())}, ${code});`;
  const variables = [
    () => `${scope()}.set(${name()}, ${value()});`,
    () => `${scope()}.set(${name()}, ${plain()});`,
    () => `${scope()}.unset(${name()});`,
    () => show(`${scope()}.get(${name()})`),
    () => show(`${scope()}.has(${name()})`),
    () => show(`${scope()}.toObject()`),
    () => show(`pm.variables.replaceIn(${js(text())})`),
    () => show(`pm.${pick(['environment', 'collectionVariables', 'globals'])}.replaceIn(${js(text())})`),
    () => `{ const o = ${scope()}.get(${name()}); if (o && typeof o === 'object') { o.changed = 1; } ${show('o')} }`,
    () => `for (let i = 0; i < ${1 + below(4)}; i++) ${scope()}.set(${name()}, i);`,
    () => 'pm.environment.clear();',
    // Without `base` the address has no host.
    () => "pm.collectionVariables.clear(); pm.collectionVariables.set('base', 'http://127.0.0.1:{{port}}');",
  ];
  const rows = (name) => [
    () => `pm.request.${name}.add({ key: ${js(pick(['A', 'B', 'New']))}, value: ${js(text().replace(/\n/g, ' '))} });`,
    () => `pm.request.${name}.upsert({ key: ${js(pick(['A', 'B', 'New']))}, value: ${js(pick(['1', '{{a}}', 'é', '']))} });`,
    () => `pm.request.${name}.remove(${js(pick(['A', 'B', 'nope']))});`,
    () => show(`pm.request.${name}.toObject()`),
    () => show(`[pm.request.${name}.count(), pm.request.${name}.has('A'), pm.request.${name}.get('B')]`),
  ];
  const requests = [
    ...rows('headers'), ...rows('url.query'),
    () => show(`[pm.request.method, pm.request.url.toString(), String(pm.request.body)]`),
    () => show(`pm.request.url.getPath() + '|' + pm.request.url.getQueryString() + '|' + pm.request.url.getHost()`),
    () => `pm.request.method = ${js(pick(['GET', 'POST', 'PUT', 'DELETE', 'patch']))};`,
    () => `pm.request.url = ${at(pick(['/changed', '/changed?x=1', '/changed/{{a}}?y={{b}}', '/a?status=404']))};`,
    () => `pm.request.url.path.push(${js(pick(['p', 'é', '{{token}}']))});`,
    () => `pm.request.body = { mode: 'raw', raw: ${js(text())} };`,
    () => `pm.request.body.update({ mode: 'urlencoded', urlencoded: [{ key: 'k', value: ${js(text().replace(/\n/g, ' '))} }, { key: 'off', value: '1', disabled: true }] });`,
    () => `if (pm.request.body && pm.request.body.raw) pm.request.body.raw += ${js(pick(['+', '{{a}}', '\n']))};`,
    () => `pm.request.addQueryParams(${js(pick(['z=9', 'q=1&r=2', 'e=é', 'n']))});`,
    () => `pm.request.removeQueryParams(${js(pick(['A', 'one', 'z']))});`,
    () => `pm.request.addHeader({ key: ${js(pick(['X-H', 'User-Agent', 'X-I']))}, value: ${js(pick(['v', '{{a}}', '1']))} });`,
    () => `pm.request.removeHeader(${js(pick(['A', 'b', 'X-H']))}${chance(50) ? ', { ignoreCase: true }' : ''});`,
    () => show(`pm.request.toJSON().header`),
  ];
  const tests = [
    () => `pm.test(${js(id())}, () => {});`,
    () => `pm.test(${js(id())}, () => pm.expect(${plain()}).to.${pick(['eql', 'equal', 'include', 'have.property'])}(${plain()}));`,
    () => `pm.test(${js(id())}, () => { throw ${error()}; });`,
    () => `pm.test.skip(${js(id())}, () => { throw new Error('skipped'); });`,
    () => `pm.test(${js(id())}, async () => { await null; console.log('inside'); });`,
    () => `pm.test('outer ' + ${js(id())}, () => { pm.test('inner', () => { throw new Error('inner fails'); }); console.log('after inner'); });`,
    () => `pm.test(${js(id())}, () => pm.expect(pm.environment.get(${name()})).to.be.${pick(['undefined', 'null', 'ok', "a('string')", 'an("object")'])});`,
    () => show('pm.test.index()'),
    () => `tests[${js(id())}] = ${plain(0)};`,
  ];
  // Each with a time of its own, and not in a script with requests: these take any time.
  let time = 0;
  const timers = [
    () => `setTimeout(() => { ${show("'timer'")} }, ${chance(30) ? 0 : (time += 15)});`,
    () => `pm.test(${js(id())}, (done) => setTimeout(() => done(${chance(50) ? '' : error()}), ${(time += 15)}));`,
    () => `await new Promise((go) => setTimeout(go, ${(time += 15) + 7}));`,
  ];
  const control = [
    () => `Promise.resolve().then(() => { ${show("'micro'")} });`,
    () => `await (async () => { ${show("'async'")} })();`,
    () => `Promise.reject(${error()}).catch((e) => { ${show('String(e && e.message)')} });`,
    () => `try { throw ${error()}; } catch (e) { ${show('e && e.message')} }`,
    () => show(`[pm.info.eventName, pm.info.requestName, pm.info.iteration, pm.info.iterationCount, pm.info.requestId]`),
    () => show(`[pm.execution.location, pm.execution.location.current]`),
    () => `shared = (typeof shared === 'undefined' ? 0 : shared) + 1; ${show('shared')}`,
    () => show(value()),
    () => show(`${value()}, ${value()}`),
    () => show("'日本 ✓ 😀'"),
    () => show(`_.${pick(['chunk([1, 2, 3], 2)', "camelCase('foo bar')", 'range(4)', "get({ a: [5] }, 'a[0]')", 'sortBy([3, 1, 2])'])}`),
    () => show(`CryptoJS.${pick(['MD5', 'SHA256'])}(${js(text())}).toString()`),
    () => `pm.visualizer.set(${js(pick(['<b>{{x}}</b>', '{{#each list}}{{this}},{{/each}}', '{{{x}}}{{y.z}}', '{{#if x}}yes{{/if}}']))}, { x: ${plain(1)}, list: ${`[${some(3, () => plain(0)).join(', ')}]`} });`,
    // A request that names itself would be sent for ever.
    () => `pm.execution.setNextRequest(${pick(['null', js('nobody')])});`,
    () => `postman.set${pick(['Environment', 'Global'])}Variable(${name()}, ${js(text())});`,
    () => show(`postman.get${pick(['Environment', 'Global'])}Variable(${name()})`),
    () => `postman.clear${pick(['Environment', 'Global'])}Variable(${name()});`,
    () => show('Object.keys(environment).sort()'),
  ];
  const network = [
    () => `{ const r = await pm.sendRequest(${at(pick(['/s', '/s?status=404', '/s?q=é', '/cookie-s']))}); ${show('[r.code, r.json().url, r.headers.get("content-type")]')} }`,
    () => `await new Promise((go) => pm.sendRequest({ url: ${at('/s')}, method: ${js(pick(['POST', 'PUT', 'DELETE', 'GET']))}, header: ${pick(['{ X: "1" }', '[{ key: "X", value: "{{a}}" }]', '["X: 1", "Y: 2"]', '"X: 1"'])}, body: ${pick([`{ mode: 'raw', raw: ${js(text())} }`, `{ mode: 'urlencoded', urlencoded: [{ key: 'k', value: ${js(text().replace(/\n/g, ' '))} }] }`, js(text()), 'undefined'])} }, (e, r) => { ${show('[e, r && r.code, r && r.json().method, r && r.json().body]')} go(); }));`,
    () => `pm.sendRequest(${at(`/late?delay=${(time += 100)}`)}, (e, r) => { ${show('[e, r.code]')} ${pick(variables)()} });`,
    () => `try { await pm.sendRequest('http://127.0.0.1:1/'); } catch (e) { ${show('[e.name, e.message, e.code]')} }`,
    () => `await Promise.all([${some(3, () => `pm.sendRequest(${at('/all')})`).join(', ')}]).then((all) => { ${show('all.map((r) => r.code)')} });`,
    () => `await new Promise((go) => pm.cookies.jar().set(${at('/')}, ${js(pick(['one', 'two']))}, ${js(pick(['1', 'é', '']))}, (e, c) => { ${show('[e && e.message, c && c.name, c && c.value]')} go(); }));`,
    () => `await new Promise((go) => pm.cookies.jar().getAll(${at('/')}, (e, list) => { ${show('[e && e.message, list && list.map((c) => c.name + "=" + c.value).sort()]')} go(); }));`,
    () => `await new Promise((go) => pm.cookies.jar().${pick(['get', 'unset'])}(${at('/')}, 'one', (e, v) => { ${show('[e && e.message, v]')} go(); }));`,
    () => `await new Promise((go) => pm.cookies.jar().set('http://other.test/', 'x', '1', (e) => { ${show('e && e.message')} go(); }));`,
    () => show('pm.cookies.toObject()'),
  ];
  const responses = [
    () => show('[pm.response.code, pm.response.status, pm.response.json().method]'),
    () => show('pm.response.json()'),
    () => `pm.test(${js(id())}, () => pm.response.to.have.status(${pick([200, 404, "'OK'"])}));`,
    () => `pm.test(${js(id())}, () => pm.response.to.be.${pick(['ok', 'json', 'error', 'notFound', 'withBody'])});`,
    () => `pm.test(${js(id())}, () => pm.response.to.have.${pick(["header('content-type')", "header('nope')", "jsonBody('method')", "jsonBody('nope')", "jsonBody('method', 'GET')"])});`,
    () => show("[responseCode.code, responseBody.length > 5, responseHeaders['Content-Type']]"),
    () => show("pm.response.headers.get('content-type')"),
  ];
  const statement = (phase, waits) => {
    const kinds = [variables, variables, requests, tests, control, waits, ...(phase === 'test' ? [responses, responses] : [requests])];
    return pick(pick(kinds))();
  };
  const ending = (phase, waits) => {
    if (chance(8)) return [`throw ${error()};`, ...some(1, () => statement(phase, waits))];
    if (chance(4)) return [`Promise.reject(${error()});`];
    if (chance(4) && waits === timers) return [`setTimeout(() => { throw ${error()}; }, 1);`];
    if (chance(2)) return [`await Promise.reject(${error()});`];
    if (chance(3) && phase === 'prerequest') return ['pm.execution.skipRequest();', ...some(1, () => statement(phase, waits))];
    if (chance(3)) return [`return ${plain(1)};`];
    if (chance(2)) return ['undefinedFunction();'];
    return [];
  };
  const script = (phase) => {
    time = 0;
    const waits = pick([timers, network]);
    const code = [...Array.from({ length: 1 + below(5) }, () => statement(phase, waits)), ...ending(phase, waits)];
    const event = { listen: phase, script: { type: 'text/javascript', exec: chance(85) ? code : code.join(pick(['\n', '\r\n'])) } };
    if (chance(5)) event.disabled = true;
    if (chance(3)) event.script.exec = pick([[], '', ['', '  ']]);
    return event;
  };
  // Not each level has scripts, and some have more than one.
  const events = (percent) => ['prerequest', 'test'].flatMap((phase) => (chance(percent) ? Array.from({ length: chance(20) ? 2 : 1 }, () => script(phase)) : []))
    .sort(() => (chance(10) ? 1 : 0));

  // --- requests and folders -----------------------------------------------------------------------
  const row = () => ({ key: pick(['A', 'B', 'C']), value: pick(['1', '{{a}}', '{{b}}', 'é', '']), ...(chance(15) ? { disabled: true } : {}) });
  const body = () => pick([
    undefined, undefined,
    { mode: 'raw', raw: pick(['text', '{"a":"{{a}}"}', '', '{{c}}', 'é']) },
    { mode: 'raw', raw: '{"n":1}', options: { raw: { language: 'json' } } },
    { mode: 'urlencoded', urlencoded: [row(), row(), row()] },
  ]);
  let requestNumber = 0;
  const request = () => {
    const query = some(3, row);
    const path = Array.from({ length: 1 + below(3) }, () => pick(['p', 'q', '{{a}}', 'r']));
    const raw = `{{base}}/${path.join('/')}${query.some((q) => !q.disabled) ? `?${query.filter((q) => !q.disabled).map((q) => `${q.key}=${q.value}`).join('&')}` : ''}`;
    const url = chance(60) ? { raw, host: ['{{base}}'], path, ...(query.length > 0 ? { query } : {}) } : raw;
    // One name of a header has one way of writing here.
    const details = { method: pick(['GET', 'GET', 'POST', 'PUT', 'DELETE', 'HEAD', 'PATCH']), url, header: some(3, row), body: body() };
    const label = `Request ${++requestNumber}`;
    return { name: label, id: `id ${label}`, event: events(70), request: details };
  };
  let folderNumber = 0;
  const folder = (deep) => {
    const label = `Folder ${++folderNumber}`;
    const item = Array.from({ length: 1 + below(2) }, () => (deep > 0 && chance(50) ? folder(deep - 1) : request()));
    return { name: label, id: `id ${label}`, event: events(60), item };
  };
  const item = Array.from({ length: 1 + below(3) }, () => (chance(65) ? folder(2) : request()));
  return {
    info: { name: `Random ${seed}`, schema },
    variable: [{ key: 'base', value: 'http://127.0.0.1:{{port}}' }, ...some(4, () => ({ key: pick(NAMES), value: pick(['cv', '{{b}}', '1', '']), ...(chance(15) ? { disabled: true } : {}) }))],
    event: events(70),
    item,
  };
}
