// Whole collections in both formats, for crates/formats/tests/fixtures/transfer/v2_documents.jsonl.
//
//   node gen-v2-documents.cjs <folder with node_modules/postman-collection-transformer 4.1.14> \
//        <v2_documents.jsonl> [folder with collections...]
//
// postman-collection-transformer writes 2.0 and 2.1 from the same version 1 document. What the app
// makes of the first has to be the second. One pair in a line: {"v2_0": .., "v2_1": ..}. Without a
// folder only the collection below is used.
'use strict';
const fs = require('node:fs');
const path = require('node:path');

const [, , modules, out, ...folders] = process.argv;
const transformer = require(path.resolve(modules, 'node_modules/postman-collection-transformer'));

const convert = (doc, from, to) => new Promise((resolve, reject) => {
  const options = { inputVersion: from, outputVersion: to, retainIds: true, retainEmptyValues: true };
  transformer.convert(structuredClone(doc), options, (error, result) => (error ? reject(error) : resolve(result)));
});

const list = (values) => Object.entries(values).map(([key, value]) => (
  { key, value, type: value === null || typeof value === 'object' ? 'any' : typeof value }
));
const auth = (type, values) => ({ type, [type]: list(values) });
const events = [
  { listen: 'prerequest', script: { id: 's1', type: 'text/javascript', exec: ['a();', ''] } },
  { listen: 'test', script: { id: 's2', type: 'text/javascript', exec: ['b();'], packages: { x: { id: '1' } } } },
];
const bodies = [
  { mode: 'raw', raw: '{"a": 1E5}', options: { raw: { language: 'json' } } },
  { mode: 'raw', raw: '' },
  { mode: 'urlencoded', urlencoded: [{ key: 'a', value: 'b', description: 'd' }, { key: 'c', value: '', disabled: true }] },
  { mode: 'formdata', formdata: [
    { key: 'a', value: 'b', type: 'text', contentType: 'text/plain' }, { key: 'f', type: 'file', src: ['/x', '/y'] },
  ] },
  { mode: 'file', file: { src: '/x' } },
  { mode: 'graphql', graphql: { query: '{a}', variables: '{"b":1}' } },
  { mode: 'raw', raw: 'x', disabled: true },
];
const auths = [
  auth('basic', { username: 'u', password: 'p' }),
  auth('apikey', { key: 'k', value: 'v', in: 'query' }),
  auth('bearer', { token: '{{t}}' }),
  auth('oauth2', { accessToken: 'a', addTokenTo: 'header', tokenRequestParams: [{ key: 'a', value: 'b' }] }),
  auth('jwt', { secret: 's', payload: { a: [1, null] }, isSecretBase64Encoded: true }),
  { type: 'noauth' },
  undefined,
];
const made = {
  info: {
    _postman_id: '6a3a4b0c-0000-4000-8000-000000000001',
    name: 'made',
    description: { content: '# made', type: 'text/markdown' },
    schema: 'https://schema.getpostman.com/json/collection/v2.1.0/collection.json',
  },
  auth: auth('digest', { username: 'u', password: 'p', disableRetryRequest: true }),
  event: events,
  variable: [
    { id: 'v1', key: 'a', value: 'b', type: 'string' }, { id: 'v2', key: 's', value: 'x', type: 'secret', disabled: true },
  ],
  item: bodies.map((body, n) => ({
    id: `6a3a4b0c-0000-4000-8000-00000000010${n}`,
    name: `folder ${n}`,
    description: 'plain',
    auth: auths[n],
    event: n % 2 ? events : undefined,
    item: [{
      id: `6a3a4b0c-0000-4000-8000-00000000020${n}`,
      name: `request ${n}`,
      event: events,
      protocolProfileBehavior: { disableBodyPruning: true, maxRedirects: 3 },
      request: {
        method: n ? 'POST' : 'GET',
        auth: auths[(n + 1) % auths.length],
        header: [{ key: 'A', value: 'b', description: 'd' }, { key: 'B', value: '', disabled: true }],
        body,
        description: 'text',
        url: {
          raw: 'https://{{h}}:8080/a/:id/?q=1&q=2&e=#frag',
          protocol: 'https', host: ['{{h}}'], port: '8080', path: ['a', ':id', ''], hash: 'frag',
          query: [{ key: 'q', value: '1' }, { key: 'q', value: '2', description: 'd' }, { key: 'e', value: '' }],
          variable: [{ id: 'p1', key: 'id', value: '7', description: 'd' }],
        },
      },
      response: [{
        id: `6a3a4b0c-0000-4000-8000-00000000030${n}`,
        name: 'example',
        originalRequest: { method: 'GET', auth: auths[n], header: [], body, url: { raw: 'https://a.test', protocol: 'https', host: ['a', 'test'] } },
        status: 'OK', code: 200, _postman_previewlanguage: 'json',
        header: [{ key: 'Set-Cookie', value: 'a=b' }],
        cookie: [{ expires: 'Invalid Date', httpOnly: true, domain: 'a.test', path: '/', secure: false, value: 'b', key: 'a' }],
        body: '{"ok": true}',
      }],
    }],
  })),
};

function* files(folder) {
  for (const entry of fs.readdirSync(folder, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : 1))) {
    const at = path.join(folder, entry.name);
    if (entry.isDirectory()) yield* files(at);
    else if (entry.isFile() && entry.name.endsWith('.json') && fs.statSync(at).size < 20e6) yield at;
  }
}

function read(file) {
  try {
    const doc = JSON.parse(fs.readFileSync(file, 'utf8').replace(/^\ufeff/, ''));
    const version = /schema\.(?:get)?postman\.com\/(?:json\/)?(?:draft-07\/)?collection\/v2\.([01])/.exec(doc?.info?.schema ?? '');
    return version && Array.isArray(doc.item) ? [doc, `2.${version[1]}.0`] : undefined;
  } catch {
    return undefined;
  }
}

(async () => {
  const lines = [];
  let refused = 0;
  const add = async (doc, version) => {
    try {
      const old = await convert(doc, version, '1.0.0');
      const [a, b] = [await convert(old, '1.0.0', '2.0.0'), await convert(old, '1.0.0', '2.1.0')];
      lines.push(JSON.stringify({ v2_0: a, v2_1: b }));
    } catch {
      refused += 1;
    }
  };
  await add(made, '2.1.0');
  for (const folder of folders) for (const file of files(folder)) {
    const found = read(file);
    if (found) await add(...found);
  }
  fs.writeFileSync(out, `${lines.join('\n')}\n`);
  console.log(`${lines.length} pairs, ${refused} files that the transformer refuses`);
})();
