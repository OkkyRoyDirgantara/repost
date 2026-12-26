// Hand-made cases for the shapes an item of a collection file can have: parts that are missing,
// texts where the application writes lists, and values of a wrong type.
// Usage: node items.mjs > ../../tests/fixtures/postman/items.json
//
// `known` names a deliberate difference. Besides those of cases.mjs:
// - wrong-type: a value has a type that the collection format does not allow. A number or `true`
//   is sent as its text, `null` is an empty text, and an object is left out or sent as JSON.
//   Postman drops some of them and writes "null", "undefined" or "[object Object]" for others.
// - no-value: a query parameter of the API key without a value is `k=`, not `k`.
// - no-method: an item without a method is a GET without a body. Postman sends the body.
// - raw-url: an address object that has only `raw` is used (data model section 4).
// - port-text: a port with a plus sign is refused.
// - typed-twice: two typed `Host` rows are sent as typed (FR-REQ-04). Node can't send them.
// - auth-unknown: an authorization type that is not supported stops the send (section 9).
// - disabled-headers: names in `disabledSystemHeaders` are compared without case. Postman ends
//   up with a broken request.
const cases = [];
const KNOWN = {
    'path with objects': 'wrong-type',
    'query number': 'wrong-type',
    'query map': 'wrong-type',
    'raw only': 'raw-url',
    'text url plus port': 'port-text',
    'header map form': 'wrong-type',
    'header number value': 'wrong-type',
    'header object value': 'wrong-type',
    'header disabled text': 'wrong-type',
    'header content length two, with body': 'header-case',
    'header host two': 'typed-twice',
    'header same name three': 'header-order',
    'body graphql null query': 'wrong-type',
    'body raw number': 'wrong-type',
    'body urlencoded numbers': 'wrong-type',
    'body urlencoded no key': 'wrong-type',
    'auth unknown': 'auth-unknown',
    'auth apikey no value query': 'no-value',
    'behavior disabled upper': 'disabled-headers',
    'behavior text true': 'wrong-type',
    'method "" with body': 'no-method',
    'method "" with form': 'no-method',
    'redirect apikey query other origin': 'referer-secrets',
    'redirect to "/\u00e9"': 'location-utf8',
};
const add = (name, test) => cases.push({
    name, url: '{A}/x', ...test, known: KNOWN[name] ?? KNOWN[name.replace(/, with body$/, '')],
});
const urlObject = (more) => ({ raw: 'ignored', protocol: 'http', host: ['127', '0', '0', '1'], port: '{PORT_A}', ...more });
const v = (key, value, more) => ({ key, value, ...more });

add('suffix after path variable', { url: urlObject({ path: ['u', ':id.json'], variable: [v('id', '7')] }) });
add('suffix after path variable, no value', { url: urlObject({ path: ['u', ':id.json'], variable: [v('id', '')] }) });
add('two suffixes', { url: urlObject({ path: ['u', ':id.tar.gz'], variable: [v('id', 'a')] }) });
add('path variable with id', { url: urlObject({ path: ['u', ':id'], variable: [{ id: 'id', value: '7' }] }) });
add('path variable upper case', { url: urlObject({ path: ['u', ':ID'], variable: [v('id', '7')] }) });
add('path variable twice in path', { url: urlObject({ path: [':id', ':id'], variable: [v('id', '7')] }) });
add('path as text', { url: urlObject({ path: 'a/b', variable: [v('id', '7')] }) });
add('path as text with slash', { url: urlObject({ path: '/a/b' }) });
add('path as text with variable', { url: urlObject({ path: '/a/:id', variable: [v('id', '7')] }) });
add('path with objects', { url: urlObject({ path: [{ type: 'string', value: 'a' }, 'b'] }) });
add('path empty list', { url: urlObject({ path: [] }) });
add('path with empty', { url: urlObject({ path: [''] }) });
add('path with two empty', { url: urlObject({ path: ['', ''] }) });
add('host as text', { url: { raw: 'x', protocol: 'http', host: '127.0.0.1', port: '{PORT_A}', path: ['a'] } });
add('host has port', { url: { raw: 'x', protocol: 'http', host: ['127.0.0.1:{PORT_A}'], path: ['a'] } });
add('protocol with slashes', { url: urlObject({ protocol: 'http://', path: ['a'] }) });
add('protocol upper', { url: urlObject({ protocol: 'HTTP', path: ['a'] }) });
add('no protocol', { url: { raw: 'x', host: ['127', '0', '0', '1'], port: '{PORT_A}', path: ['a'] } });
add('query disabled', { url: urlObject({ path: ['a'], query: [v('a', '1', { disabled: true })] }) });
add('query one disabled', { url: urlObject({ path: ['a'], query: [v('a', '1', { disabled: true }), v('b', '2')] }) });
add('query null value', { url: urlObject({ path: ['a'], query: [v('a', null), v('b', '')] }) });
add('query null key', { url: urlObject({ path: ['a'], query: [v(null, 'x'), v('', 'y'), v('', '')] }) });
add('query empty row', { url: urlObject({ path: ['a'], query: [v('', '')] }) });
add('query no value member', { url: urlObject({ path: ['a'], query: [{ key: 'a' }] }) });
add('query number', { url: urlObject({ path: ['a'], query: [v('a', 1), v('b', true), v('c', false), v('d', 0)] }) });
add('query object', { url: urlObject({ path: ['a'], query: [v('a', { x: 1 }), v('b', [1, 2])] }) });
add('query special', { url: urlObject({ path: ['a'], query: [v('a&b', 'c&d=e#f'), v('g=h', '?/i')] }) });
add('query text', { url: urlObject({ path: ['a'], query: 'a=1&b=2' }) });
add('query map', { url: urlObject({ path: ['a'], query: { a: '1', b: '2' } }) });
add('hash', { url: urlObject({ path: ['a'], hash: 'frag' }) });
add('hash empty', { url: urlObject({ path: ['a'], hash: '' }) });
add('auth user', { url: urlObject({ auth: { user: 'u', password: 'p' }, path: ['a'] }) });
add('auth user only', { url: urlObject({ auth: { user: 'u' }, path: ['a'] }) });
add('port number', { url: urlObject({ port: 'x', path: ['a'] }) });
add('raw only', { url: { raw: '{A}/raw/only?x=1' } });
add('text url login', { url: 'http://us%40r:p%3Aw@{HOST_A}/a' });
add('text url login raw', { url: 'http://u ser:p@ss@{HOST_A}/a' });
add('text url colon only', { url: 'http://:@{HOST_A}/a' });
add('text url at only', { url: 'http://@{HOST_A}/a' });
add('text url no scheme', { url: '{HOST_A}/a' });
add('text url slashes', { url: '//{HOST_A}/a' });
add('text url upper scheme', { url: 'HTTP://{HOST_A}/a' });
add('text url space around', { url: '  {A}/a  ' });
add('text url newline', { url: '{A}/a\nb' });
add('text url tab', { url: '{A}/a\tb' });
add('text url backslash', { url: 'http:\\\\{HOST_A}\\a\\b' });
add('text url backslash path', { url: '{A}\\a\\b' });
add('text url empty port', { url: 'http://127.0.0.1:/a' });
add('text url plus port', { url: 'http://127.0.0.1:+{PORT_A}/a' });
add('text url zero port', { url: 'http://127.0.0.1:0{PORT_A}/a' });
add('text url big port', { url: 'http://127.0.0.1:99999/a' });
add('text url number host', { url: 'http://2130706433:{PORT_A}/a' });
add('text url hex host', { url: 'http://0x7f.1:{PORT_A}/a' });
add('text url short host', { url: 'http://127.1:{PORT_A}/a' });
add('text url dot host', { url: 'http://127.0.0.1.:{PORT_A}/a' });
add('text url full width', { url: 'http://\uff11\uff12\uff17.0.0.1:{PORT_A}/a' });
add('text url scheme in path', { url: '{A}/go/http://other.test/x' });
add('text url scheme in query', { url: '{A}/go?to=http://other.test/x' });
add('text url query only', { url: '{A}?a=1' });
add('text url fragment only', { url: '{A}#a' });
add('text url question in fragment', { url: '{A}/#a?b' });
add('text url dot segments', { url: '{A}/a/./b/../c/%2e%2e/d/%2E/e' });
add('text url semicolon', { url: '{A}/a;b=1/c;d?e;f' });

for (const [name, header] of Object.entries({
    'text form': 'X-A: 1\r\nX-B: 2',
    'text form newline': 'X-A: 1\nX-B: 2\n\n',
    'text form comment': 'X-A: 1\n// X-C: 3\nX-B: 2',
    'text form no colon': 'X-A\nX-B: 2',
    'text form folded': 'X-A: 1\n  more\nX-B: 2',
    'map form': { 'X-A': '1', 'X-B': '2' },
    'number value': [v('X-A', 1), v('X-B', true), v('X-C', null), { key: 'X-D' }],
    'object value': [v('X-A', { a: 1 }), v('X-B', [1, 2])],
    'no name': [v('', 'x'), v(null, 'y'), { value: 'z' }],
    'space name': [v(' ', 'x')],
    'name with space around': [v(' X-A ', 'x')],
    'name with colon': [v('X-A:', 'x')],
    'name with inner space': [v('X A', 'x')],
    'disabled text': [v('X-A', '1', { disabled: 'true' }), v('X-B', '1', { disabled: 0 }), v('X-C', '1', { disabled: 1 })],
    'content length': [v('Content-Length', '3')],
    'content length two': [v('Content-Length', '3'), v('content-length', '4')],
    'host': [v('Host', 'other.test')],
    'host empty': [v('Host', '')],
    'host two': [v('Host', 'a.test'), v('Host', 'b.test')],
    'connection close': [v('Connection', 'close')],
    'connection upgrade': [v('Connection', 'Upgrade'), v('Upgrade', 'websocket')],
    'expect': [v('Expect', '100-continue')],
    'te': [v('TE', 'trailers')],
    'accept encoding': [v('Accept-Encoding', 'identity')],
    'accept encoding empty': [v('Accept-Encoding', '')],
    'user agent empty': [v('User-Agent', '')],
    'cookie twice': [v('Cookie', 'a=1'), v('Cookie', 'b=2')],
    'cookie semicolon': [v('Cookie', 'a=1; b=2')],
    'value with spaces': [v('X-A', '  a  b  ')],
    'value tab': [v('X-A', 'a\tb')],
    'same name three': [v('X-A', '1'), v('X-B', '2'), v('X-A', '3'), v('X-A', '')],
    'system twice': [v('Accept', 'a/b'), v('Accept', 'c/d')],
})) {
    add(`header ${name}`, { headers: header });
    add(`header ${name}, with body`, { headers: header, method: 'POST', body: { mode: 'raw', raw: 'abc' } });
}

const post = (name, body, more) => add(`body ${name}`, { method: 'POST', body, ...more });
post('graphql object variables', { mode: 'graphql', graphql: { query: '{ a }', variables: { a: 1, b: [1, 'x'] } } });
post('graphql null variables', { mode: 'graphql', graphql: { query: '{ a }', variables: null } });
post('graphql number variables', { mode: 'graphql', graphql: { query: '{ a }', variables: 5 } });
post('graphql no variables', { mode: 'graphql', graphql: { query: '{ a }' } });
post('graphql blank variables', { mode: 'graphql', graphql: { query: '{ a }', variables: '  ' } });
post('graphql operation', { mode: 'graphql', graphql: { query: 'query Q { a }', operationName: 'Q', variables: '{}' } });
post('graphql operation empty', { mode: 'graphql', graphql: { query: 'query Q { a }', operationName: '', variables: '{}' } });
post('graphql text', { mode: 'graphql', graphql: '{ a }' });
post('graphql empty', { mode: 'graphql', graphql: {} });
post('graphql missing', { mode: 'graphql' });
post('graphql null query', { mode: 'graphql', graphql: { query: null } });
post('graphql typed content type', { mode: 'graphql', graphql: { query: '{ a }' } }, { headers: [v('Content-Type', 'text/x')] });
post('file content', { mode: 'file', file: { content: 'inline text' } });
post('file both', { mode: 'file', file: { src: '{FILES}/a.json', content: 'inline text' } });
post('file text', { mode: 'file', file: '{FILES}/a.json' });
post('file null', { mode: 'file', file: { src: null } });
post('file missing', { mode: 'file', file: { src: '{FILES}/none' } });
post('file folder', { mode: 'file', file: { src: '{FILES}' } });
post('raw number', { mode: 'raw', raw: 5 });
post('raw object', { mode: 'raw', raw: { a: 1 } });
post('raw null', { mode: 'raw', raw: null });
post('raw empty', { mode: 'raw', raw: '' });
post('raw space', { mode: 'raw', raw: ' ' });
post('raw json empty', { mode: 'raw', raw: '', options: { raw: { language: 'json' } } });
post('raw json type typed', { mode: 'raw', raw: '{}', options: { raw: { language: 'json' } } }, { headers: [v('content-type', 'a/b')] });
post('raw json type disabled', { mode: 'raw', raw: '{}', options: { raw: { language: 'json' } } }, { headers: [v('Content-Type', 'a/b', { disabled: true })] });
post('raw other language', { mode: 'raw', raw: '{}', options: { raw: { language: 'yaml' } } });
post('raw upper language', { mode: 'raw', raw: '{}', options: { raw: { language: 'JSON' } } });
post('no mode', { raw: 'abc' });
post('unknown mode', { mode: 'x', x: 'abc' });
post('disabled', { mode: 'raw', raw: 'abc', disabled: true });
post('urlencoded text', { mode: 'urlencoded', urlencoded: 'a=1&b=2' });
post('urlencoded empty', { mode: 'urlencoded', urlencoded: [] });
post('urlencoded all disabled', { mode: 'urlencoded', urlencoded: [v('a', '1', { disabled: true })] });
post('urlencoded numbers', { mode: 'urlencoded', urlencoded: [v('a', 1), v('b', true), v('c', null), { key: 'd' }, v('e', { x: 1 })] });
post('urlencoded no key', { mode: 'urlencoded', urlencoded: [v('', 'x'), { value: 'y' }, v(null, 'z')] });
post('urlencoded empty row', { mode: 'urlencoded', urlencoded: [v('', '')] });
post('urlencoded new line', { mode: 'urlencoded', urlencoded: [v('a', 'x\ny\r\nz')] });
post('formdata empty', { mode: 'formdata', formdata: [] });
post('formdata all disabled', { mode: 'formdata', formdata: [v('a', '1', { disabled: true })] });
post('formdata numbers', { mode: 'formdata', formdata: [v('a', 1), v('b', true), v('c', null), { key: 'd' }] });
post('formdata object', { mode: 'formdata', formdata: [v('e', { x: 1 })] });
post('formdata no key', { mode: 'formdata', formdata: [v('', 'x'), { value: 'y' }] });
post('formdata file no src', { mode: 'formdata', formdata: [{ key: 'f', type: 'file' }, v('a', '1')] });
post('formdata file null src', { mode: 'formdata', formdata: [{ key: 'f', type: 'file', src: null }, v('a', '1')] });
post('formdata file empty list', { mode: 'formdata', formdata: [{ key: 'f', type: 'file', src: [] }, v('a', '1')] });
post('formdata file empty text', { mode: 'formdata', formdata: [{ key: 'f', type: 'file', src: '' }, v('a', '1')] });
post('formdata two files', { mode: 'formdata', formdata: [{ key: 'f', type: 'file', src: ['{FILES}/a.json', '{FILES}/noext'] }, v('a', '1')] });
post('formdata file one missing', { mode: 'formdata', formdata: [{ key: 'f', type: 'file', src: ['{FILES}/a.json', '{FILES}/none'] }, v('a', '1')] });
post('formdata file name', { mode: 'formdata', formdata: [{ key: 'f', type: 'file', src: '{FILES}/a.json', fileName: 'other.txt' }] });
post('formdata file type', { mode: 'formdata', formdata: [{ key: 'f', type: 'file', src: '{FILES}/a.json', contentType: 'x/y' }] });
post('formdata file value', { mode: 'formdata', formdata: [{ key: 'f', type: 'file', value: 'inline' }] });
post('formdata text name', { mode: 'formdata', formdata: [{ key: 'f', type: 'text', value: '1', fileName: 'other.txt' }] });
post('formdata no type src', { mode: 'formdata', formdata: [{ key: 'f', src: '{FILES}/a.json' }] });
post('formdata type default', { mode: 'formdata', formdata: [{ key: 'f', type: 'default', value: '1' }] });
post('formdata typed type', { mode: 'formdata', formdata: [v('a', '1')] }, { headers: [v('Content-Type', 'multipart/form-data')] });
post('formdata typed other', { mode: 'formdata', formdata: [v('a', '1')] }, { headers: [v('Content-Type', 'text/plain')] });
post('urlencoded typed other', { mode: 'urlencoded', urlencoded: [v('a', '1')] }, { headers: [v('Content-Type', 'text/plain')] });
post('formdata multi line', { mode: 'formdata', formdata: [v('a', 'x\ny\r\nz')] });

const auth = (name, block, more) => add(`auth ${name}`, { auth: block, ...more });
auth('no type', { basic: [v('username', 'u'), v('password', 'p')] });
auth('type null', { type: null });
auth('unknown', { type: 'x', x: [] });
auth('basic empty', { type: 'basic', basic: [] });
auth('basic missing', { type: 'basic' });
auth('basic user only', { type: 'basic', basic: [v('username', 'u')] });
auth('basic password only', { type: 'basic', basic: [v('password', 'p')] });
auth('basic numbers', { type: 'basic', basic: [v('username', 1), v('password', 2)] });
auth('basic unicode', { type: 'basic', basic: [v('username', '\u00e9'), v('password', '\u65e5')] });
auth('basic object', { type: 'basic', basic: { username: 'u', password: 'p' } });
auth('basic disabled', { type: 'basic', basic: [v('username', 'u', { disabled: true }), v('password', 'p')] });
auth('basic twice', { type: 'basic', basic: [v('username', 'a'), v('username', 'b'), v('password', 'p')] });
auth('basic typed', { type: 'basic', basic: [v('username', 'a'), v('password', 'p')] }, { headers: [v('Authorization', 'mine')] });
auth('basic typed lower', { type: 'basic', basic: [v('username', 'a'), v('password', 'p')] }, { headers: [v('authorization', 'mine')] });
auth('bearer empty', { type: 'bearer', bearer: [v('token', '')] });
auth('bearer missing', { type: 'bearer', bearer: [] });
auth('bearer spaces', { type: 'bearer', bearer: [v('token', ' a b ')] });
auth('bearer prefix', { type: 'bearer', bearer: [v('token', 'Bearer abc')] });
auth('bearer typed', { type: 'bearer', bearer: [v('token', 'abc')] }, { headers: [v('Authorization', 'mine')] });
auth('apikey no in', { type: 'apikey', apikey: [v('key', 'k'), v('value', 'v')] });
auth('apikey bad in', { type: 'apikey', apikey: [v('key', 'k'), v('value', 'v'), v('in', 'x')] });
auth('apikey no value', { type: 'apikey', apikey: [v('key', 'k'), v('in', 'header')] });
auth('apikey no value query', { type: 'apikey', apikey: [v('key', 'k'), v('in', 'query')] });
auth('apikey no key', { type: 'apikey', apikey: [v('value', 'v'), v('in', 'header')] });
auth('apikey no key query', { type: 'apikey', apikey: [v('value', 'v'), v('in', 'query')] });
auth('apikey special query', { type: 'apikey', apikey: [v('key', 'a&b'), v('value', 'c&d=e#f'), v('in', 'query')] });
auth('apikey query exists', { type: 'apikey', apikey: [v('key', 'k'), v('value', 'v'), v('in', 'query')] }, { url: '{A}/a?k=1&z=2#f' });
auth('apikey header exists', { type: 'apikey', apikey: [v('key', 'X-K'), v('value', 'v'), v('in', 'header')] }, { headers: [v('x-k', '1'), v('X-Z', '2')] });
auth('apikey body', { type: 'apikey', apikey: [v('key', 'k'), v('value', 'v'), v('in', 'body')] }, { method: 'POST', body: { mode: 'urlencoded', urlencoded: [v('a', '1')] } });
auth('digest', { type: 'digest', digest: [v('username', 'u'), v('password', 'p')] });

const behavior = (name, value, more) => add(`behavior ${name}`, { behavior: value, ...more });
behavior('disabled all', { disabledSystemHeaders: { 'user-agent': true, accept: true, 'cache-control': true, 'postman-token': true, host: true, 'accept-encoding': true, connection: true, 'content-type': true, 'content-length': true } }, { method: 'POST', body: { mode: 'raw', raw: 'abc' } });
behavior('disabled upper', { disabledSystemHeaders: { 'User-Agent': true, Accept: true } });
behavior('disabled false', { disabledSystemHeaders: { accept: false } });
behavior('disabled list', { disabledSystemHeaders: ['accept'] });
behavior('disabled cookie', { disabledSystemHeaders: { cookie: true } }, { jar: [{ url: '{A}/', cookie: 'a=1' }] });
behavior('null', null);
behavior('text true', { disableUrlEncoding: 'true' }, { url: '{A}/a b' });
behavior('pruning get', { disableBodyPruning: true }, { method: 'GET', body: { mode: 'raw', raw: 'abc' } });
behavior('no pruning get', {}, { method: 'GET', body: { mode: 'raw', raw: 'abc' } });
behavior('max redirects 0', { maxRedirects: 0 }, { replies: [{ status: 302, headers: [['Location', '/n']], body: 'x' }, { status: 200, headers: [], body: 'end' }] });
behavior('max redirects 1', { maxRedirects: 1 }, { replies: [{ status: 302, headers: [['Location', '/n']], body: 'x' }, { status: 200, headers: [], body: 'end' }] });
behavior('follow auth', { followAuthorizationHeader: true }, { headers: [v('Authorization', 'mine')], replies: [{ status: 302, headers: [['Location', '{B}/n']], body: '' }, { status: 200, headers: [], body: 'end' }] });
behavior('remove referer', { removeRefererHeaderOnRedirect: true }, { replies: [{ status: 302, headers: [['Location', '/n']], body: '' }, { status: 200, headers: [], body: 'end' }] });
behavior('no follow', { followRedirects: false }, { replies: [{ status: 302, headers: [['Location', '/n']], body: 'x' }] });

for (const method of ['GET', 'HEAD', 'POST', 'PUT', 'PATCH', 'DELETE', 'OPTIONS', 'PROPFIND', 'COPY', 'LINK', 'PURGE', 'LOCK', 'VIEW', 'custom', 'M-SEARCH', '', ' get ', 'TRACE']) {
    add(`method ${JSON.stringify(method)}`, { method });
    add(`method ${JSON.stringify(method)} with body`, { method, body: { mode: 'raw', raw: 'abc' } });
    add(`method ${JSON.stringify(method)} with form`, { method, body: { mode: 'urlencoded', urlencoded: [v('a', '1')] } });
}
const redirect = (name, reply, more) => add(`redirect ${name}`, { replies: [reply, { status: 200, headers: [], body: 'end' }], ...more });
for (const target of ['', ' ', '/n', 'n', '?a=1', '#f', '//{HOST_B}/x', 'ftp://127.0.0.1/x', 'mailto:a@b', 'http:/n', 'http:n', 'http://', '///x', '/a b', '/a\tb', '/%zz', '/\u00e9', 'http://us:pw@{HOST_A}/n', 'HTTP://{HOST_A}/N', '..', '/../../a', 'http://{HOST_A}', 'http://{HOST_A}?q', ' /n ', '/n#new', '{B}/n#new']) {
    const name = JSON.stringify(target).replace(/[{}]/g, '');
    redirect(`to ${name}`, { status: 302, headers: [['Location', target]], body: '' }, { url: '{A}/dir/page?old=1' });
}
for (const status of [300, 301, 302, 303, 304, 305, 306, 307, 308, 309]) {
    redirect(`status ${status}`, { status, headers: [['Location', '/n']], body: '' }, { method: 'POST', body: { mode: 'raw', raw: 'abc' }, headers: [v('Content-Type', 'a/b'), v('X-A', '1')] });
}
redirect('no location', { status: 302, headers: [], body: 'x' });
redirect('two locations', { status: 302, headers: [['Location', '/one'], ['Location', '/two']], body: '' });
redirect('other origin headers', { status: 302, headers: [['Location', '{B}/n']], body: '' }, { headers: [v('Authorization', 'mine'), v('Cookie', 'a=1'), v('X-A', '1'), v('Host', 'typed.test')] });
redirect('same origin headers', { status: 302, headers: [['Location', '/n']], body: '' }, { headers: [v('Authorization', 'mine'), v('Cookie', 'a=1'), v('X-A', '1'), v('Host', 'typed.test')] });
redirect('apikey query other origin', { status: 302, headers: [['Location', '{B}/n']], body: '' }, { auth: { type: 'apikey', apikey: [v('key', 'k'), v('value', 'v'), v('in', 'query')] } });
redirect('typed content length', { status: 307, headers: [['Location', '/n']], body: '' }, { method: 'POST', body: { mode: 'raw', raw: 'abc' }, headers: [v('Content-Length', '3')] });

for (const status of [100, 101, 199, 200, 204, 205, 206, 304, 400, 401, 404, 418, 500, 599, 600, 999]) {
    if (status >= 200) { add(`status ${status}`, { replies: [{ status, headers: [], body: status === 204 || status === 304 ? '' : 'text' }] }); }
}
process.stdout.write(JSON.stringify(cases, null, 1));
