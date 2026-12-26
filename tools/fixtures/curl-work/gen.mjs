import fs from 'node:fs'; import path from 'node:path'; import { createRequire } from 'node:module';
import { listen, close, shellWords, send, work } from './lib.mjs'; import { own } from './own.mjs';
const [, , , c2pRoot, outDir] = process.argv;
const require = createRequire(import.meta.url);
const converter = require(path.join(c2pRoot, 'node_modules/curl-to-postmanv2/src/lib.js'));
import notes from './notes.mjs';
console.warn = () => {};
const port = await listen();

function postman(command) {
  const r = converter.convertCurlToRequest(command);
  if (r.error) return { error: r.error.message };
  const b = r.body || {}, out = { method: r.method, url: r.url, headers: (r.header || []).map(h => [h.key, h.value]) };
  if (b.mode === 'raw') { out.raw = b.raw; if (b.options) out.language = b.options.raw.language; }
  if (b.mode === 'urlencoded') out.urlencoded = b.urlencoded.map(p => [p.key, p.value]);
  if (b.mode === 'formdata') out.formdata = b.formdata.map(p => [p.key, p.value, p.type, p.contentType ?? null]);
  if (b.mode === 'graphql') out.graphql = b.graphql;
  if (r.auth) out.auth = [r.auth.type, ...r.auth[r.auth.type].map(p => p.value)];
  return out;
}
async function real(c) {
  if (c.skip) return { skipped: c.skip };
  const w = await shellWords(c.run ?? c.command);
  if (w.error) return { error: `shell: ${w.error.split('\n')[0]}` };
  return send(w.words, port, w.stdin);
}
const cases = [];
const add = async c => {
  const extra = notes[c.id] || {};
  const m = { ...c, ...extra };
  if (typeof m.run === 'function') m.run = m.run(c.command);
  const { id, command, run, why, skip, ...rest } = m;
  cases.push({ id, command, ...(run !== undefined ? { run } : {}), ...(why ? { why } : {}), ...rest, wire: await real(m), postman: postman(command) });
};
for (const c of own) await add(c);
const captured = JSON.parse(fs.readFileSync(new URL('./captured.json', import.meta.url)));
for (let i = 0; i < captured.length; i++) await add({ id: `postman-${i}`, command: captured[i].command });
fs.writeFileSync(path.join(outDir, 'commands.json'), '[\n' + cases.map(c => JSON.stringify(c)).join(',\n') + '\n]\n');
close();
