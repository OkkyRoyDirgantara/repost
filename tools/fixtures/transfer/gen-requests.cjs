// Request documents as the SDK of Postman writes them, for
// crates/formats/tests/fixtures/transfer/requests.json.
//
//   node gen-requests.cjs <folder with node_modules/postman-collection 5.3.1> <requests.json>
//
// Each case has a cURL command and the item that it has to become. The item comes from the SDK.
// What the SDK leaves to the application is added here: `raw`, the order inside `url`, and the
// order of an attribute of `auth`, all as in the files that Postman exports.
'use strict';
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');

const [, , modules, out] = process.argv;
const sdk = require(path.resolve(modules, 'node_modules/postman-collection'));

const auth = (type, values) => ({
  type, [type]: Object.entries(values).map(([key, value]) => ({ key, value, type: 'string' })),
});
const header = (...rows) => rows.map(([key, value]) => ({ key, value }));
const cases = [
  ["curl 'https://a.test/users/:id?page=1&q#top' -H 'Accept: */*' -H 'X-Empty;' -b 'a=1; b=2'", 'https://a.test/users/:id?page=1&q#top',
    { method: 'GET', header: header(['Accept', '*/*'], ['X-Empty', ''], ['Cookie', 'a=1; b=2']) }],
  ['curl {{baseUrl}}/users', '{{baseUrl}}/users', { method: 'GET' }],
  ["curl https://a.test/x -H 'Content-Type: application/json' -d '{\"a\":1}'", 'https://a.test/x',
    { method: 'POST', header: header(['Content-Type', 'application/json']), body: { mode: 'raw', raw: '{"a":1}', options: { raw: { language: 'json' } } } }],
  ['curl -X PUT https://a.test/x -H "Content-Type: text/plain" --data-raw hello', 'https://a.test/x',
    { method: 'PUT', header: header(['Content-Type', 'text/plain']), body: { mode: 'raw', raw: 'hello', options: { raw: { language: 'text' } } } }],
  ["curl https://a.test/login -d user=a%40b -d 'pass=x y'", 'https://a.test/login',
    { method: 'POST', body: { mode: 'urlencoded', urlencoded: [{ key: 'user', value: 'a@b', type: 'text' }, { key: 'pass', value: 'x y', type: 'text' }] } }],
  ["curl https://a.test/up -F title=Hi -F 'photo=@/tmp/a b.png;type=image/png;filename=c.png' -F 'doc=@notes.txt'", 'https://a.test/up',
    { method: 'POST', body: { mode: 'formdata', formdata: [
      { key: 'title', value: 'Hi', type: 'text' },
      { key: 'photo', type: 'file', src: '/tmp/a b.png', contentType: 'image/png', fileName: 'c.png' },
      { key: 'doc', type: 'file', src: 'notes.txt' }] } }],
  ['curl https://a.test/raw -H "Content-Type: image/png" --data-binary @/tmp/p.png', 'https://a.test/raw',
    { method: 'POST', header: header(['Content-Type', 'image/png']), body: { mode: 'file', file: { src: '/tmp/p.png' } } }],
  ['curl https://a.test -u alice:pw', 'https://a.test', { method: 'GET', auth: auth('basic', { username: 'alice', password: 'pw' }) }],
  ['curl https://a.test --digest -u alice:pw', 'https://a.test', { method: 'GET', auth: auth('digest', { username: 'alice', password: 'pw' }) }],
  ['curl https://a.test --ntlm -u alice:pw', 'https://a.test', { method: 'GET', auth: auth('ntlm', { username: 'alice', password: 'pw' }) }],
  ['curl https://a.test --oauth2-bearer abc', 'https://a.test', { method: 'GET', auth: auth('bearer', { token: 'abc' }) }],
  ["curl https://a.test --aws-sigv4 'aws:amz:eu-west-1:s3' -u AK:SK", 'https://a.test',
    { method: 'GET', auth: auth('awsv4', { accessKey: 'AK', secretKey: 'SK', region: 'eu-west-1', service: 's3' }) }],
  ['curl -k -L --max-redirs 3 --http1.1 https://a.test', 'https://a.test', { method: 'GET' },
    { strictSSL: false, followRedirects: true, maxRedirects: 3, protocolVersion: 'http1' }],
  ["curl -X GET https://a.test/search -H 'Content-Type: application/json' -d '{}'", 'https://a.test/search',
    { method: 'GET', header: header(['Content-Type', 'application/json']), body: { mode: 'raw', raw: '{}', options: { raw: { language: 'json' } } } },
    { disableBodyPruning: true }],
];

const URL_ORDER = ['raw', 'protocol', 'auth', 'host', 'port', 'path', 'query', 'hash', 'variable'];
const result = cases.map(([command, url, request, behavior]) => {
  const definition = { id: 'id', name: url.replace(/[?#].*/, ''), request: { url, ...request } };
  if (behavior) definition.protocolProfileBehavior = behavior;
  const item = new sdk.Item(definition).toJSON();
  const parts = { raw: url, ...item.request.url };
  item.request.url = Object.fromEntries(URL_ORDER.filter(key => key in parts).map(key => [key, parts[key]]));
  if (item.request.auth) item.request.auth = request.auth;
  // The SDK leaves out the type of a text row in a urlencoded body. Postman writes it.
  if (request.body?.urlencoded) item.request.body = request.body;
  // The SDK reads the document that we write, and it means the same.
  assert.deepStrictEqual(new sdk.Item(JSON.parse(JSON.stringify(item))).toJSON(), new sdk.Item(definition).toJSON());
  return { command, item };
});
fs.writeFileSync(out, '[\n' + result.map(c => JSON.stringify(c)).join(',\n') + '\n]\n');
console.log(result.length, 'requests,', fs.statSync(out).size, 'bytes');
