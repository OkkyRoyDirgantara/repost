// What postman-collection-transformer makes of the authorizations of format 2.0, for
// crates/formats/tests/fixtures/transfer/v2_auth.json.
//
//   node gen-v2-auth.cjs <folder with node_modules/postman-collection-transformer 4.1.14> \
//        <v2_auth.json> [folder with collections...]
//
// It has no direct way from 2.0 to 2.1, so every file goes over version 1. The ids tell where an
// authorization was. All files of format 2.0 in the folders are used; without a folder only the
// collection below. A pair that was there before is left out.
'use strict';
const fs = require('node:fs');
const path = require('node:path');

const [, , modules, out, ...folders] = process.argv;
const transformer = require(path.resolve(modules, 'node_modules/postman-collection-transformer'));

const convert = (doc, from, to) => new Promise((resolve, reject) => {
  const options = { inputVersion: from, outputVersion: to, retainIds: true };
  transformer.convert(doc, options, (error, result) => (error ? reject(error) : resolve(result)));
});

// Every type with every kind of value, in all four places.
const TYPES = {
  apikey: { key: 'X-Key', value: 'k', in: 'header' },
  asap: { alg: 'RS256', kid: 'k', iss: 'i', aud: 'a', privateKey: 'p', claims: '{}' },
  awsv4: { accessKey: 'a', secretKey: 's', region: 'r', service: 'x', sessionToken: 't', addAuthDataToQuery: false },
  basic: { username: 'u', password: '', showPassword: false },
  bearer: { token: '{{t}}' },
  digest: { username: 'u', password: 'p', algorithm: 'MD5', disableRetryRequest: true },
  edgegrid: { accessToken: 'a', clientToken: 'c', clientSecret: 's', timestamp: 1.5 },
  hawk: { authId: 'i', authKey: 'k', includePayloadHash: true, nonce: null },
  jwt: { secret: 's', payload: { a: [1, 'x'] }, isSecretBase64Encoded: false },
  ntlm: { username: 'u', password: 'p', domain: 'd' },
  oauth1: { consumerKey: 'c', consumerSecret: 's', addParamsToHeader: true, disableHeaderEncoding: false },
  oauth2: { accessToken: 'a', scope: ['x', 'y'], authRequestParams: [{ key: 'a', value: 'b', enabled: true }] },
  unknownauth: { a: 1, b: 'x' },
};
const auths = [
  ...Object.entries(TYPES).map(([type, values]) => ({ type, [type]: values })),
  { type: 'noauth' },
  { type: 'noauth', noauth: {} },
  { type: 'noauth', basic: { username: 'u' } },
  { type: 'basic' },
  { type: 'basic', basic: {} },
  { type: 'basic', basic: null },
  { type: 'basic', basic: { username: 'u', password: 'p' }, digest: { username: 'x' } },
  { basic: { username: 'u' } },
  { type: null },
  {},
  null,
];
const made = {
  info: { name: 'made', schema: 'https://schema.getpostman.com/json/collection/v2.0.0/collection.json' },
  item: auths.map((auth, n) => ({
    name: `folder ${n}`,
    auth,
    item: [{
      name: 'request',
      request: { url: 'https://a.test', method: 'GET', auth },
      response: [{ name: 'example', originalRequest: { url: 'https://a.test', method: 'GET', auth } }],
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
    const known = /schema\.(get)?postman\.com\/json\/(draft-07\/)?collection\/v2(\.0|\/)/.test(doc?.info?.schema ?? '');
    return known && Array.isArray(doc.item) ? doc : undefined;
  } catch {
    return undefined;
  }
}

// Gives every folder, request and example its place as id, and lists the authorizations.
function mark(doc) {
  const found = new Map();
  const note = (place, owner) => {
    if (owner && typeof owner === 'object' && 'auth' in owner) found.set(place, owner.auth);
  };
  doc.info._postman_id = 'root';
  note('root', doc);
  const walk = (items, way) => items.forEach((item, n) => {
    if (!item || typeof item !== 'object') return;
    const at = `${way}/${n}`;
    item.id = at;
    delete item._postman_id;
    if (Array.isArray(item.item)) {
      note(at, item);
      walk(item.item, at);
      return;
    }
    note(`${at}#request`, item.request);
    if (Array.isArray(item.response)) item.response.forEach((example, m) => {
      if (!example || typeof example !== 'object') return;
      example.id = `${at}@${m}`;
      delete example._postman_id;
      note(`${at}@${m}`, example.originalRequest);
    });
  });
  walk(doc.item, '');
  return found;
}

function collect(doc) {
  const found = new Map([['root', doc.auth]]);
  const walk = items => (items ?? []).forEach(item => {
    if (Array.isArray(item.item)) {
      found.set(item.id, item.auth);
      walk(item.item);
      return;
    }
    found.set(`${item.id}#request`, item.request?.auth);
    (item.response ?? []).forEach(example => found.set(example.id, example.originalRequest?.auth));
  });
  walk(doc.item);
  return found;
}

(async () => {
  const pairs = new Map();
  const count = { files: 0, failed: 0, places: 0, missing: 0 };
  const one = async (source, doc) => {
    const before = mark(doc);
    let after;
    try {
      after = collect(await convert(await convert(structuredClone(doc), '2.0.0', '1.0.0'), '1.0.0', '2.1.0'));
    } catch (error) {
      count.failed += 1;
      console.error(source, String(error).slice(0, 200));
      return;
    }
    count.files += 1;
    for (const [place, auth] of before) {
      count.places += 1;
      if (!after.has(place)) {
        count.missing += 1;
        continue;
      }
      const pair = { from: auth, to: after.get(place) ?? null };
      const kind = place === 'root' ? 'collection' : place.includes('#') ? 'request' : place.includes('@') ? 'example' : 'folder';
      const key = JSON.stringify([kind, pair]);
      if (!pairs.has(key)) pairs.set(key, { place: kind, ...pair });
    }
  };
  await one('made', made);
  // The same as authorization of a whole collection.
  for (const auth of auths) await one('made', { ...structuredClone(made), auth, item: [] });
  for (const folder of folders) for (const file of files(folder)) {
    const doc = read(file);
    if (doc) await one(file, doc);
  }
  fs.writeFileSync(out, '[\n' + [...pairs.values()].map(pair => JSON.stringify(pair)).join(',\n') + '\n]\n');
  console.log(count, pairs.size, 'pairs,', fs.statSync(out).size, 'bytes');
})();
