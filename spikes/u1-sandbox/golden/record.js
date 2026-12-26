// Records what postman-runtime 7.57.0 does with the collection.
const path = require('node:path'), fs = require('node:fs'), http = require('node:http');
const req = require('node:module').createRequire(path.join(__dirname, '../node/package.json'));
const runtime = req('postman-runtime'), sdk = req('postman-collection');
const [,, collectionFile, port, outFile] = process.argv;
const raw = JSON.parse(fs.readFileSync(collectionFile));
for (const v of raw.variable || []) if (v.key === 'p') v.value = String(port);
const collection = new sdk.Collection(raw);
const environment = new sdk.VariableScope(JSON.parse(fs.readFileSync(path.join(__dirname, 'environment.json'))));
const globals = new sdk.VariableScope({ values: [{ key: 'port', value: String(port) }] });
const events = [];
const err = (e) => (e === null || e === undefined ? null : typeof e === 'object' ? { name: e.name, message: e.message } : { name: 'Error', message: e });
const ids = new Map();
const sid = (cursor) => cursor && cursor.scriptId;
const vars = (s) => { const j = s.toJSON(); return (j.values || []).map(({ key, value, type, disabled, enabled }) => ({ key, value, type, disabled: Boolean(disabled) || enabled === false })); };
new runtime.Runner().run(collection, { environment, globals, script: { serializeLogs: true, variableMutationsOnly: process.env.FULL ? false : true }, timeout: { script: 5000 } }, (e, run) => {
  if (e) throw e;
  const cb = {
    beforeItem: (e, c, item) => events.push({ t: 'beforeItem', item: item.name }),
    beforeScript: (e, c, script) => events.push({ t: 'beforeScript', script: script.id }),
    script: (e, c, result, script) => events.push({ t: 'script', script: script.id, error: err(e), async: result ? result.return.async : null }),
    console: (cursor, level, text) => events.push({ t: 'console', script: sid(cursor), level, text }),
    assertion: (cursor, list) => events.push({ t: 'assertion', script: sid(cursor), list: list.map((a) => ({ name: a.name, index: a.index, async: a.async, skipped: a.skipped, passed: a.passed, error: err(a.error) })) }),
    exception: (cursor, e) => events.push({ t: 'exception', script: sid(cursor), error: err(e) }),
    request: (e, c, response, request, item) => events.push({ t: 'request', item: item.name, error: err(e), method: request && request.method, code: response && response.code }),
    item: (e, c, item, visualizer, extra) => events.push({ t: 'item', item: item.name, skipped: Boolean(extra && extra.isSkipped), visualizer: visualizer ? visualizer.processedTemplate : null }),
    done: (e) => {
      http.get(`http://127.0.0.1:${port}/__log`, (res) => {
        let t = ''; res.on('data', (d) => { t += d; }); res.on('end', () => {
          const out = { error: err(e), events, environment: vars(environment), globals: vars(globals), collectionVariables: vars(run.state.collectionVariables), sent: JSON.parse(t) };
          fs.writeFileSync(outFile, JSON.stringify(out, null, 1));
          process.exit(0);
        });
      });
    }
  };
  run.start(cb);
});
