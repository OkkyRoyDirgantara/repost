// Records what postman-runtime does when each request of a collection is sent once, in the order
// of the collection, as with the Send button of Postman. See README.md.
//   node record.mjs [--modules <folder that has node_modules>] [--check] [name ...]
//   node record.mjs [--modules ..] --random <seeds, like 1-20,30> --data <folder>
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { parseArgs } from 'node:util';
import { collections, environment } from './collections.mjs';
import { randomCollection } from './random.mjs';
import { startServer } from './server.mjs';

// Scripts can see the time zone and the language.
process.env.TZ = 'UTC';
process.env.LANG = 'en_US.UTF-8';

const here = import.meta.dirname;
const { values: options, positionals: names } = parseArgs({
  allowPositionals: true,
  options: {
    modules: { type: 'string', default: here },
    check: { type: 'boolean', default: false },
    random: { type: 'string' },
    data: { type: 'string', default: path.join(here, 'data') },
  },
});
const require = createRequire(path.join(path.resolve(options.modules), 'package.json'));
const runtime = require('postman-runtime'), sdk = require('postman-collection'), { jar } = require('postman-request');
const { version } = require('postman-runtime/package.json');

// Other names of this computer, for cookies. Scripts may use the cookies of the first two.
const HOSTS = ['127.0.0.1', 'main.test', 'other.test'];

const plainError = (e) => (typeof e === 'object' && e !== null ? [e.name, e.message] : ['Error', e]);
const rows = (scope) => (scope.toJSON().values ?? []).map(({ key, value, disabled }) => (disabled ? [key, value, 'disabled'] : [key, value]));

/** The events of one send. */
function send(collection, item, state, server) {
  const events = [];
  const log = (...event) => events.push(event);
  let failed = false;
  const callbacks = {
    beforeScript: (_, cursor, script, event) => { failed = false; log('started', `${event.parent().name} ${event.listen}`); },
    console: (cursor, level, text) => log('log', level, text),
    assertion: (cursor, list) => {
      for (const { name, skipped, passed, error } of list) {
        log('test', name, ...(skipped ? ['skipped'] : passed ? ['passed'] : ['failed', ...plainError(error)]));
      }
    },
    exception: (cursor, error) => { failed = true; log('error', ...plainError(error)); },
    script: (error, cursor, result) => {
      const next = result?.return?.nextRequest;
      log('finished', error || failed ? 'failed' : 'fine', ...(next === undefined ? [] : [next]));
    },
    request: (error, cursor, response, request) => log('request', request.method, request.url.toString(), error ? error.message : response.code),
    item: (_, cursor, item, visualizer, extra) => {
      if (extra?.isSkipped) log('skipped');
      if (visualizer) log('visualizer', visualizer.error ? `error: ${visualizer.error.message}` : visualizer.processedTemplate, visualizer.data ?? null);
    },
  };
  return new Promise((ready, fail) => {
    new runtime.Runner().run(collection, {
      entrypoint: { execute: item.id, lookupStrategy: 'idOrName' },
      environment: state.environment,
      globals: state.globals,
      // The application of Postman encodes addresses like this, too.
      requester: { cookieJar: state.cookieJar, useWhatWGUrlParser: true },
      network: { hostLookup: { type: 'hostIpMap', hostIpMap: Object.fromEntries(HOSTS.slice(1).map((host) => [host, HOSTS[0]])) } },
      script: { serializeLogs: true, variableMutationsOnly: true },
      timeout: { script: 5000 },
    }, (error, run) => {
      if (error) return fail(error);
      callbacks.done = (error) => {
        if (error) return fail(error);
        state.collection = run.state.collectionVariables;
        ready({
          request: item.name,
          events,
          arrived: server.takeLog(),
          environment: rows(state.environment),
          collection: rows(state.collection),
          globals: rows(state.globals),
        });
      };
      run.start(callbacks);
    });
  });
}

async function record(source) {
  const server = await startServer();
  const port = String(server.port);
  const cookieJar = jar();
  cookieJar.allowProgrammaticAccess = (domain) => domain === HOSTS[0] || domain === HOSTS[1];
  const state = {
    cookieJar,
    environment: new sdk.VariableScope(environment),
    globals: new sdk.VariableScope({ values: [{ key: 'port', value: port }] }),
    collection: new sdk.VariableScope({ values: source.variable ?? [] }),
  };
  const sends = [];
  const items = [];
  new sdk.Collection(source).forEachItem((item) => items.push(item));
  for (const { id } of items) {
    // A new collection each time, because the runtime changes the one that it gets.
    const collection = new sdk.Collection({ ...source, variable: state.collection.toJSON().values });
    sends.push(await send(collection, collection.oneDeep(id), state, server));
  }
  server.stop();
  return { sends, port };
}

/** One event in a line, so that a change of the record can be read. */
function print({ sends, port }) {
  const list = (items) => (items.length === 0 ? '[]' : `[\n   ${items.map((item) => JSON.stringify(item)).join(',\n   ')}\n  ]`);
  const members = (send) => Object.entries(send).map(([name, value]) => `  ${JSON.stringify(name)}: ${Array.isArray(value) ? list(value) : JSON.stringify(value)}`);
  const text = `{\n "runtime": ${JSON.stringify(version)},\n "sends": [\n${sends.map((send) => ` {\n${members(send).join(',\n')}\n }`).join(',\n')}\n]}\n`;
  return text
    // Only as a port or as a whole text, because a hash can have the same digits.
    .replace(new RegExp(`(?<=[:"])${port}\\b`, 'g'), 'PORT')
    .replace(/\b[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}\b/g, 'UUID')
    .replace(/-{26}\d{24}/g, 'BOUNDARY');
}

let wrong = 0;
function put(file, text) {
  const target = path.join(options.data, file);
  if (!options.check) return fs.writeFileSync(target, text);
  const [old, now] = [fs.readFileSync(target, 'utf8'), text].map((text) => text.split('\n'));
  const line = now.findIndex((text, i) => text !== old[i]);
  if (line < 0 && old.length === now.length) return;
  wrong++;
  console.log(`${file}:${line + 1} is different\n  stored ${old[line]}\n  now    ${now[line]}`);
}

/** One collection for each number of a list like `1-20,30`, as read from a file: without `undefined`. */
function* randomOnes(range) {
  for (const part of range.split(',')) {
    const [first, last = first] = part.split('-').map(Number);
    for (let seed = first; seed <= last; seed++) yield [`random-${seed}`, JSON.parse(JSON.stringify(randomCollection(seed)))];
  }
}

fs.mkdirSync(options.data, { recursive: true });
if (!options.random) put('environment.json', `${JSON.stringify(environment, null, 1)}\n`);
for (const [name, source] of options.random ? randomOnes(options.random) : Object.entries(collections)) {
  if (names.length > 0 && !names.includes(name)) continue;
  put(`${name}.collection.json`, `${JSON.stringify(source, null, 1)}\n`);
  put(`${name}.record.json`, print(await record(source)));
  console.log(`${name}: ${options.check ? 'checked' : 'recorded'}`);
}
process.exit(wrong > 0 ? 1 : 0);
