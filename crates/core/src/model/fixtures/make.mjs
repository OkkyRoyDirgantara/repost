// Writes sdk.json: what postman-collection 5.3.1 produces for new objects and for URLs.
// The tests in model/tests.rs compare our builders and URL code with it.
// Usage: node make.mjs PATH/TO/node_modules > sdk.json   (postman-collection 5.3.1 must be in there)
import path from 'node:path';
import { createRequire } from 'node:module';

const sdk = createRequire(import.meta.url)(path.resolve(process.argv[2], 'postman-collection'));
const { Collection, Item, ItemGroup, Url, VariableList } = sdk;
const version = createRequire(import.meta.url)(path.resolve(process.argv[2], 'postman-collection/package.json')).version;
if (version !== '5.3.1') throw new Error(`postman-collection ${version}, expected 5.3.1`);

// Ids are fixed, so that the output is the same on every run.
const collection = () => new Collection({ id: 'collection-id', name: 'New Collection' });
const folder = () => new ItemGroup({ id: 'folder-id', name: 'New Folder' });
const request = (id = 'request-id') => new Item({ id, name: 'New Request' });

const nested = collection();
nested.items.add(folder());
nested.items.one('folder-id').items.add(request());
nested.items.add(request('request-2-id'));

// The text of a URL as it is written, without path variables filled in.
const written = (url) => {
  url.variables = new VariableList(url, []);
  return url.toString();
};

const urls = [
  '', 'https://example.com', 'example.com', 'http://localhost:3000/', 'https://a.b/c/d?x=1&y=2#top',
  'https://user:pw@a.b:8080/c/:id?x=1&y&z=#h', '{{baseUrl}}/users/:id/posts/:postId', '{{base.url}}/v1',
  'https://{{host}}:{{port}}/{{path}}?{{query}}', 'a.b/c?x=1&x=2&&=v&k=', 'a.b?', 'a.b/?#', '/only/path',
  '?only=query', '#hash', 'file:///tmp/x', 'https://a.b/c d/é?q=a b&é=ü#f g', 'http://[::1]:8080/x',
  'a.b/:a/:b.json/:a', 'user@a.b', ':pw@a.b', 'a.b:', 'ws://a.b/socket', 'a.b/x?a=1=2&b==&=', 'a.b//c///d',
  'HTTP://A.B/C', ' https://a.b/c', 'https://a.b/c\\d', 'a.b/{{x}}?{{y}}={{z}}&k={{a&b}}',
].map((text) => ({ text, json: new Url(text).toJSON() }));

// URL objects as they appear in files. Postman reads the parts and ignores "raw".
const objects = [
  { raw: 'https://a.b/c', protocol: 'https', host: ['a', 'b'], path: ['c'] },
  { raw: 'https://a.b/c' },
  { raw: 'https://old.example/x', host: ['new', 'example'], path: ['y'] },
  { host: 'a.b.{{c.d}}', path: '/x/y', port: 8080, protocol: 'http' },
  { host: ['a'], path: [], query: [], hash: '' },
  { host: ['a'], path: [''], query: [{ key: 'x', value: '1' }, { key: 'y', value: '2', disabled: true }] },
  { host: ['a'], query: [{ key: 'x', value: null }, { key: null, value: null }, { key: 'k', value: '' }, { key: 'a&b', value: 'c#d=e' }] },
  { host: ['a'], query: [{ key: 'only', value: 'off', disabled: true }] },
  { host: ['a'], query: 'x=1&y' },
  { host: ['a'], path: ['users', ':id'], variable: [{ key: 'id', value: '7' }] },
  { auth: { user: 'u', password: 'p' }, host: ['a'], port: '81' },
  { auth: { user: 'u' }, host: ['a'] },
  { auth: { password: 'p' }, host: ['a'] },
  { protocol: 'https://', host: ['a'] },
  { path: '/' },
  { path: '' },
  { query: [], variable: [] },
].map((object) => ({ object, text: written(new Url(JSON.parse(JSON.stringify(object)))) }));

const out = {
  sdk: `postman-collection ${version}`,
  collection: collection().toJSON(),
  folder: folder().toJSON(),
  request: request().toJSON(),
  nested: nested.toJSON(),
  urls,
  objects,
};
process.stdout.write(JSON.stringify(out, null, 2) + '\n');
