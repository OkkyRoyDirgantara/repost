const fs = require('fs');
const crypto = require('crypto');
const C = require('./common');
const { mock, sdk } = C;
const out = process.argv[2];
const K = JSON.parse(fs.readFileSync(__dirname + '/keys.json'));

function clean (v) { return v === undefined ? null : v; }

async function run (name, kind, params, r = {}) {
    mock.reset();
    const def = { method: r.method || 'GET', url: r.url || 'https://example.com/path?a=1&b=two', header: (r.headers || []).map(([key, value]) => ({ key, value })) };
    if (r.raw !== undefined) { def.body = { mode: 'raw', raw: r.raw }; }
    if (r.form) { def.body = { mode: 'urlencoded', urlencoded: r.form.map(([key, value]) => ({ key, value })) }; }
    const request = new sdk.Request(def);
    const rawUrl = Boolean(r.rawUrl);
    const before = { method: request.method, ...C.wire(request, rawUrl), headers: C.headerList(request), body: C.bodyBytes(request.body), form: C.formList(request.body), raw_url: rawUrl };
    const list = Object.entries(params).map(([key, value]) => ({ key, value }));
    const auth = new sdk.RequestAuth({ type: kind, [kind]: list });
    const iface = C.createAuthInterface(auth, { disableUrlEncoding: rawUrl });
    const handler = C.handlers[kind];
    let error = null;
    const go = await new Promise((res) => handler.pre(iface, (err, ok) => res(err ? (error = String(err.message || err), false) : ok)));
    if (go || r.force) {
        error = await new Promise((res) => {
            try { handler.sign(iface, request, (err) => res(err ? String(err.message || err) : null)); }
            catch (e) { res('thrown ' + (e.message || e)); }
        });
    }
    const w = C.wire(request, rawUrl);
    let headers = C.headerList(request);
    if (kind === 'awsv4' && !def.header.some((h) => h.key.toLowerCase() === 'host')) {
        headers = headers.filter(([k, v]) => !(k.toLowerCase() === 'host' && v === before.authority));
    }
    const named = (v) => { const k = Object.keys(K).find((n) => K[n] === v); return k ? { key: k } : { value: clean(v) }; };
    if (r.repeat) { before.body = { text: r.raw.slice(0, r.raw.length / r.repeat), repeat: r.repeat }; }
    else { before.body = { text: before.body, repeat: 1 }; }
    cases.push({ name, kind, params: list.map((p) => ({ name: p.key, ...named(p.value) })), request: before,
        signed: Boolean(go || r.force), error, target: w.target, headers, form: C.formList(request.body) });
}
const cases = [];
module.exports = { run, cases };

(async () => {
    require('./cases')(run, K);
    await Promise.all([]);
    for (const c of require('./cases').list) { await run(...c); }
    fs.writeFileSync(out, '[\n' + cases.map((c) => JSON.stringify(c)).join(',\n') + '\n]\n');
    const errs = cases.filter((c) => c.error);
    console.log(cases.length, 'cases,', errs.length, 'errors');
    for (const c of cases) { if (process.env.V || c.error) { console.log(c.name, '|', c.error, '|', c.target, JSON.stringify(c.headers).slice(0, 300)); } }
})();
