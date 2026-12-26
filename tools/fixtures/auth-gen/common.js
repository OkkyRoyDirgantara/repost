const path = require('path');
const NM = path.resolve(__dirname, '../ref/auth/node_modules');
const mock = require('./mock');
const req = (n) => require(path.join(NM, n));
// uuid keeps a pool, so its bytes would depend on earlier cases. Give it 16 bytes per call.
const rngPath = path.join(NM, 'uuid/dist/rng.js');
require.cache[rngPath] = { id: rngPath, filename: rngPath, loaded: true, exports: { __esModule: true, default: () => mock.fill(new Uint8Array(16)) } };
const sdk = req('postman-collection');
const urlEncoder = req('postman-url-encoder');
const createAuthInterface = req('postman-runtime/lib/authorizer/auth-interface');
const bodyBuilder = req('postman-runtime/lib/requester/core-body-builder');
const handlers = {};
for (const n of ['noauth', 'apikey', 'basic', 'bearer', 'jwt', 'digest', 'aws4', 'oauth1', 'hawk', 'asap', 'edgegrid', 'ntlm']) {
    handlers[n === 'aws4' ? 'awsv4' : n] = req('postman-runtime/lib/authorizer/' + n);
}
const DEFAULT_PORT = { http: '80', https: '443' };
function wire (request, rawUrl) {
    const node = urlEncoder.toNodeUrl(request.url, rawUrl);
    const scheme = node.protocol.replace(':', '');
    const port = node.port && node.port !== DEFAULT_PORT[scheme] ? ':' + node.port : '';
    return { scheme, authority: node.hostname + port, target: node.path };
}
function bodyBytes (body) {
    if (!body || body.isEmpty()) { return ''; }
    if (body.mode === 'raw') { return bodyBuilder.raw(body.raw).body; }
    if (body.mode === 'urlencoded') { return urlEncoder.encodeQueryString(bodyBuilder.urlencoded(body.urlencoded).form); }
    throw new Error('mode');
}
const headerList = (request) => request.headers.map((h) => [h.key, String(h.value)]);
const formList = (body) => body && body.mode === 'urlencoded' ? body.urlencoded.filter((p) => !p.disabled).map((p) => [p.key, p.value == null ? '' : p.value]) : [];
module.exports = { mock, req, sdk, urlEncoder, createAuthInterface, handlers, wire, bodyBytes, headerList, formList, NM };
