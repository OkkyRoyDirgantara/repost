// The cases of the comparison: node cases.mjs > ../../tests/fixtures/postman/cases.json
// `{A}` and `{B}` become http://127.0.0.1:port
// of the two recording servers, `{FILES}` becomes the folder with attachments.
// `known` names the deliberate difference from architecture 6.3, or a new one for the document.
const cases = [];
const add = (name, test) => cases.push({ name, url: '{A}/', ...test });
const h = (key, value, more) => ({ key, value, ...more });
const raw = (text, language) => ({
    mode: 'raw', raw: text, ...(language && { options: { raw: { language } } }),
});
const auth = (type, values) => ({
    type, [type]: Object.entries(values).map(([key, value]) => ({ key, value })),
});
const reply = (status, headers = [], body = '', to = 'A') => ({ status, headers, body, to });
const go = (status, location, more = []) => reply(status, [['Location', location], ...more]);

// Methods
for (const method of ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS', 'TRACE', 'LINK',
    'PURGE', 'FooBar', 'get']) {
    add(`method ${method} without body`, { method });
}
for (const method of ['GET', 'HEAD', 'DELETE', 'OPTIONS', 'COPY', 'PURGE', 'UNLOCK', 'PROPFIND']) {
    add(`method ${method} with body`, { method, body: raw('hello') });
}
add('GET with body, pruning off', {
    body: raw('{"a":1}', 'json'), behavior: { disableBodyPruning: true },
});
add('HEAD with form, pruning off', {
    method: 'HEAD', body: { mode: 'urlencoded', urlencoded: [h('a', '1')] },
    behavior: { disableBodyPruning: true },
});

// URLs
const urls = {
    'dot segments': '/a/../b/./c/..', 'encoded slash': '/a%2Fb%2f..%2F', 'space': '/a b?c d=e f',
    'unicode path': '/caf\u00e9/\u65e5\u672c', 'unicode query': '/?q=\u65e5\u672c&\u00fc=\u00e4',
    'plus': '/a+b?q=a+b', 'special path': '/a"b<c>d`e{f}g|h^i[j]k\\l',
    'special query': '/?a="b<c>d`e{f}g|h^i[j]k\\l\'m', 'sub delims': "/!$&'()*,;=:@?!$'()*,;:@/?",
    'empty query': '/a?', 'odd query': '/?a&b=&=c&&d==e', 'fragment': '/a?b=1#c?d=2',
    'fragment only': '#x', 'double slash': '//a//b//', 'broken percent': '/%zz%4/%?q=%&r=%2',
    'encoded query': '/?a=%26%3D%20%2B&b=%C3%A9', 'trailing dots': '/a/...', 'colon path': '/a:b/c:80',
    'at in path': '/@user/x@y', 'question in query': '/?a=?b=/c', 'emoji': '/\ud83d\ude00?x=\ud83d\ude00',
    'control char': '/a\tb', 'del char': '/a\u007fb', 'no path': '', 'query without path': '?a=1',
};
for (const [name, tail] of Object.entries(urls)) {
    add(`url ${name}`, { url: `{A}${tail}` });
}
add('url without scheme', { url: '{HOST_A}/x' });
add('url upper scheme and host', { url: 'HTTP://LocalHost:{PORT_A}/X' });
for (const [name, tail] of Object.entries({ 'plain': '/a%20b?q=1+1', 'special': '/a"b{c}|^?d="e{f}|^`' })) {
    add(`url encoding off, ${name}`, { url: `{A}${tail}`, behavior: { disableUrlEncoding: true } });
}
for (const [name, tail] of Object.entries({ 'latin1': '/\u00e9', 'unicode': '/?a=\u65e5' })) {
    add(`url encoding off, ${name}`, {
        url: `{A}${tail}`, behavior: { disableUrlEncoding: true }, known: 'raw-unicode-url',
    });
}
for (const [name, tail] of Object.entries({ 'space': '/a b', 'tab': '/a\tb', 'del': '/a\u007fb' })) {
    add(`url encoding off, ${name}`, { url: `{A}${tail}`, behavior: { disableUrlEncoding: true } });
}
for (const [name, info] of Object.entries({
    'both': 'user:pass', 'user only': 'user', 'empty password': 'user:', 'escaped': 'us%40er:p%3Ass',
    'special': 'u!ser:p$a&s', 'unicode': 'us\u00e9r:p\u00e4ss',
})) {
    add(`url login ${name}`, { url: `http://${info}@{HOST_A}/x` });
}
// These hosts do not exist. The recorder is used as an HTTP proxy, so its first line shows them.
for (const url of ['http://b\u00fccher.example/x', 'http://EXAMPLE.com:80/x', 'http://example.com:8080/x',
    'http://example.com', 'http://\u65e5\u672c.example/', 'http://xn--bcher-kva.example/', 'http://[::1]:81/x',
    'http://under_score.example/', 'http://example.com./x', 'http://user:pw@example.com/x#h']) {
    add(`proxy ${url}`, { url, proxy: {} });
}
add('proxy with login', { url: 'http://example.com/x', proxy: { username: 'u', password: 'p:w' } });
add('proxy with login and body', {
    url: 'http://example.com/x', proxy: { username: 'u', password: 'p' }, method: 'POST', body: raw('x'),
});

// Headers
add('headers order and case', {
    headers: [h('X-b', '1'), h('x-A', '2'), h('aCCept', 'a/b'), h('User-agent', 'me'), h('X-c', '')],
});
add('headers disabled row', { headers: [h('X-a', '1', { disabled: true }), h('X-b', '2')] });
add('headers same name', { headers: [h('X-D', '1'), h('X-D', '2')] });
add('headers same name, apart', {
    headers: [h('X-D', '1'), h('X-E', '2'), h('X-D', '3')], known: 'header-order',
});
add('headers same name, other case', { headers: [h('X-D', '1'), h('x-d', '2')], known: 'header-case' });
add('headers values', { headers: [h('X-a', '  pad  '), h('X-b', 'a:b, c;d="e"')] });
add('headers latin1 with text body', { method: 'POST', body: raw('x'), headers: [h('X-c', 'caf\u00e9')] });
add('headers latin1 without body', { headers: [h('X-c', 'caf\u00e9')], known: 'header-utf8' });
add('headers beyond latin1', { headers: [h('X-a', '\u65e5')], known: 'header-utf8' });
add('headers bad name', { headers: [h('X a', '1')] });
add('headers control char', { headers: [h('X-a', 'a\u0001b')] });
add('headers tab', { headers: [h('X-a', 'a\tb')] });
add('headers injection', { headers: [h('X-a', '1\r\nX-b: 2')] });
add('headers empty name', { headers: [h('', '1'), h('X-b', '2')] });
add('headers all own', {
    method: 'POST', body: raw('hello', 'json'),
    headers: [h('connection', 'close'), h('host', 'other.test'), h('accept-encoding', 'br'),
        h('cache-control', 'max-age=0'), h('content-type', 'x/y'), h('ACCEPT', 'z/z')],
});
add('headers own length', { method: 'POST', body: raw('hello'), headers: [h('content-length', '5')] });
add('headers chunked', {
    method: 'POST', body: raw('hello'), headers: [h('Transfer-Encoding', 'chunked')], known: 'chunked-and-length',
});
add('headers expect', { method: 'POST', body: raw('hello'), headers: [h('Expect', '100-continue')] });
add('headers cookie twice', { headers: [h('Cookie', 'a=1'), h('Cookie', 'b=2')] });
const system = ['content-type', 'content-length', 'accept-encoding', 'connection', 'host', 'user-agent',
    'accept', 'cache-control'];
for (const name of system) {
    add(`system header off: ${name}`, {
        method: 'POST', body: raw('{}', 'json'),
        behavior: { disabledSystemHeaders: { [name]: true } },
        // Without a length the next request on this connection would be read as body.
        ...(name === 'content-length' && { replies: [{ ...reply(200), close: true }] }),
    });
}
add('system header off: content-type of form', {
    method: 'POST', body: { mode: 'urlencoded', urlencoded: [h('a', '1')] },
    headers: [h('Content-Type', 'text/x')], behavior: { disabledSystemHeaders: { 'content-type': true } },
});

// Bodies
for (const language of ['json', 'xml', 'html', 'javascript', 'text', 'other']) {
    add(`body raw ${language}`, { method: 'POST', body: raw('<a/>', language) });
}
add('body raw no language', { method: 'POST', body: raw('x') });
add('body raw empty', { method: 'POST', body: raw('') });
for (const language of ['json', 'text']) {
    add(`body raw empty ${language}`, { method: 'POST', body: raw('', language) });
    add(`body raw empty ${language} with auth`, {
        method: 'POST', body: raw('', language), auth: auth('bearer', { token: 't' }),
    });
}
add('body raw empty json with get', { body: raw('', 'json') });
add('body json only comments', { method: 'POST', body: raw('// only', 'json') });
add('body raw spaces', { method: 'POST', body: raw('  \n ') });
add('body raw unicode', { method: 'POST', body: raw('\u00e9\u65e5\ud83d\ude00', 'text') });
const comments = '{ // one\n "a": "// no", /* two */ "b": 1 }\n';
add('body json comments', { method: 'POST', body: raw(comments, 'json') });
add('body json comments by header', {
    method: 'POST', body: raw(comments), headers: [h('Content-Type', 'application/json')],
});
add('body json comments, text', { method: 'POST', body: raw(comments, 'text') });
add('body raw own type', {
    method: 'POST', body: raw('x', 'json'), headers: [h('content-type', 'application/x-own')],
});
add('body raw type row off', {
    method: 'POST', body: raw('x', 'json'), headers: [h('content-type', 'a/b', { disabled: true })],
});
add('body disabled', { method: 'POST', body: { ...raw('x'), disabled: true } });
add('body empty mode', { method: 'POST', body: {} });
const form = (list) => ({ mode: 'urlencoded', urlencoded: list });
add('form special', {
    method: 'POST',
    body: form([h('a b', 'c d'), h('&=', '%+/?'), h("!'()*", "-_.~!'()*"), h('\u00e9', '\u65e5'), h('n', 'l\r\nl')]),
});
add('form same key', { method: 'POST', body: form([h('a', '1'), h('a', '2'), h('b', '3')]) });
add('form same key, apart', {
    method: 'POST', body: form([h('a', '1'), h('b', '2'), h('a', '3')]),
});
add('form empty rows', { method: 'POST', body: form([h('', ''), h('', 'v'), h('a', ''), h('c', null)]) });
add('form disabled row', { method: 'POST', body: form([h('a', '1', { disabled: true }), h('b', '2')]) });
add('form all disabled', { method: 'POST', body: form([h('a', '1', { disabled: true })]) });
add('form no rows', { method: 'POST', body: form([]) });
add('form number keys, edge', {
    method: 'POST',
    body: form(['x', '4294967295', '07', '4294967294', 'x', '0', '-1', '1.5', '0', '', '00', ''].map((k, i) => h(k, `${i}`))),
});
add('form number keys', {
    method: 'POST', body: form([h('b', '1'), h('10', '2'), h('2', '3')]),
});
add('form encoded', { method: 'POST', body: form([h('a%20b', '%26')]) });
add('form own type', {
    method: 'POST', body: form([h('a', '1')]), headers: [h('Content-Type', 'text/plain')],
});
add('form own charset', {
    method: 'POST', body: form([h('a', '1')]),
    headers: [h('X-1', '1'), h('Content-Type', 'application/x-www-form-urlencoded; charset=utf-8'), h('X-2', '2')],
});
const data = (list) => ({ mode: 'formdata', formdata: list });
const text = (key, value, more) => ({ key, value, type: 'text', ...more });
const file = (key, src, more) => ({ key, src, type: 'file', ...more });
add('data text', { method: 'POST', body: data([text('a', '1'), text('b', ''), text('a', '\u65e5')]) });
add('data text type', { method: 'POST', body: data([text('a', '{}', { contentType: 'application/json' })]) });
add('data text file name', { method: 'POST', body: data([text('a', 'x', { fileName: 'n.xml' })]) });
add('data file', { method: 'POST', body: data([file('f', '{FILES}/a.json')]) });
add('data file type', { method: 'POST', body: data([file('f', '{FILES}/a.json', { contentType: 'x/y' })]) });
add('data file name', { method: 'POST', body: data([file('f', '{FILES}/a.json', { fileName: 'other.png' })]) });
add('data file array', { method: 'POST', body: data([file('f', ['{FILES}/a.json', '{FILES}/noext'])]) });
add('data file space', { method: 'POST', body: data([file('f', '{FILES}/sp ace.txt')]) });
add('data file unicode', { method: 'POST', body: data([file('f', '{FILES}/bild-\u00fc-\u65e5.png')]) });
add('data file empty', { method: 'POST', body: data([file('f', '{FILES}/empty.bin')]) });
add('data file missing', { method: 'POST', body: data([file('f', '{FILES}/none'), text('a', '1')]) });
add('data file no src', { method: 'POST', body: data([file('f', null), text('a', '1')]) });
add('data file quote', {
    method: 'POST', body: data([file('f', '{FILES}/quote"d.txt')]), known: 'form-data-escape',
});
add('data name quote', {
    method: 'POST', body: data([text('a"b', '1'), text('c\r\nd', '2')]), known: 'form-data-escape',
});
add('data unicode name', { method: 'POST', body: data([text('\u00fc\u65e5', '1')]) });
add('data disabled row', { method: 'POST', body: data([text('a', '1', { disabled: true }), text('b', '2')]) });
add('data no rows', { method: 'POST', body: data([]) });
add('data own boundary', {
    method: 'POST', body: data([text('a', '1')]),
    headers: [h('Content-Type', 'multipart/form-data; boundary=own')],
});
add('data own type no boundary', {
    method: 'POST', body: data([text('a', '1')]), headers: [h('content-type', 'multipart/form-data')],
});
add('data other type', {
    method: 'POST', body: data([text('a', '1')]), headers: [h('Content-Type', 'text/plain')],
});
add('file json', { method: 'POST', body: { mode: 'file', file: { src: '{FILES}/a.json' } } });
add('file own type', {
    method: 'PUT', body: { mode: 'file', file: { src: '{FILES}/noext' } }, headers: [h('Content-Type', 'x/y')],
});
add('file no extension', { method: 'POST', body: { mode: 'file', file: { src: '{FILES}/noext' } } });
add('file type off', {
    method: 'POST', body: { mode: 'file', file: { src: '{FILES}/a.json' } },
    behavior: { disabledSystemHeaders: { 'content-type': true } },
});
add('file empty', { method: 'POST', body: { mode: 'file', file: { src: '{FILES}/empty.bin' } } });
add('file missing', { method: 'POST', body: { mode: 'file', file: { src: '{FILES}/none' } } });
add('file no src', { method: 'POST', body: { mode: 'file', file: {} } });
const graph = (graphql) => ({ mode: 'graphql', graphql });
add('graphql query', { method: 'POST', body: graph({ query: '{ a }' }) });
add('graphql variables', {
    method: 'POST', body: graph({ query: 'query Q { a }', operationName: 'Q', variables: '{"b": [1, 2.0], "a": "x"}' }),
});
add('graphql bad variables', { method: 'POST', body: graph({ query: '{ a }', variables: '{oops' }) });
add('graphql empty variables', { method: 'POST', body: graph({ query: '{ a }', variables: '' }) });
add('graphql get', { method: 'GET', body: graph({ query: '{ a }' }) });

// Authorization
add('auth basic', { auth: auth('basic', { username: 'u', password: 'p:w' }), headers: [h('X-a', '1')] });
add('auth basic unicode', { auth: auth('basic', { username: '\u00fc', password: '\u65e5' }) });
add('auth basic empty', { auth: auth('basic', { username: '', password: '' }) });
add('auth basic over header', {
    auth: auth('basic', { username: 'u', password: 'p' }), headers: [h('authorization', 'own'), h('X-a', '1')],
});
add('auth basic over url', { url: 'http://x:y@{HOST_A}/', auth: auth('basic', { username: 'u', password: 'p' }) });
add('auth bearer', { auth: auth('bearer', { token: 't.o.k' }), method: 'POST', body: raw('x') });
for (const language of ['json', 'text']) {
    add(`auth bearer with ${language}`, { auth: auth('bearer', { token: 't' }), method: 'POST', body: raw('{}', language) });
}
add('auth key like a number', {
    auth: auth('apikey', { key: '9', value: 'v', in: 'header' }), headers: [h('X-a', '1')], known: 'auth-number-name',
});
add('auth bearer empty', { auth: auth('bearer', { token: '' }) });
add('auth key header', { auth: auth('apikey', { key: 'X-Key', value: 'v v', in: 'header' }) });
add('auth key header twice', {
    auth: auth('apikey', { key: 'X-Key', value: 'new', in: 'header' }), headers: [h('x-key', 'old'), h('X-a', '1')],
});
add('auth key query', {
    url: '{A}/?a=1&k=old&b=2', auth: auth('apikey', { key: 'k', value: 'n&e=w#+ \u00e9', in: 'query' }),
});
add('auth key query, no query', { url: '{A}/x', auth: auth('apikey', { key: 'k', value: 'v', in: 'query' }) });

// Cookies
const jar = (...list) => list.map((cookie) => ({ url: '{A}/', cookie }));
add('cookie jar', { jar: jar('a=1; Path=/', 'b=2; Path=/x', 'c=3; Path=/'), url: '{A}/x/y' });
add('cookie jar and header', { jar: jar('a=1; Path=/'), headers: [h('cookie', 'h=1'), h('X-a', '1')] });
add('cookie header only', { headers: [h('Cookie', 'h=1; i')], method: 'POST', body: raw('x') });
add('cookie jar with body', { jar: jar('a=1'), method: 'POST', body: raw('x') });
add('cookie jar with form', { jar: jar('a=1'), method: 'POST', body: form([h('a', '1')]) });
add('cookie jar with data', { jar: jar('a=1'), method: 'POST', body: data([text('a', '1')]) });
add('cookie jar with file', {
    jar: jar('a=1'), method: 'POST', body: { mode: 'file', file: { src: '{FILES}/a.json' } },
});
add('cookie secure and expired', {
    jar: jar('s=1; Secure', 'e=1; Max-Age=0', 'f=1; Expires=Thu, 01 Jan 1970 00:00:00 GMT', 'k=1; Max-Age=100'),
});
add('cookie odd values', { jar: jar('a="q u"', 'b', '=c', 'd=x=y') });
add('cookie empty row', { headers: [h('Cookie', '')] });
add('cookie empty row and jar', { headers: [h('Cookie', '')], jar: jar('a=1') });
add('cookie empty row, redirect', { headers: [h('Cookie', '')], replies: [go(302, '/n')] });
add('cookie set', {
    replies: [reply(200, [['Set-Cookie', 'a=1; Path=/; HttpOnly'], ['Set-Cookie', 'b=2; Domain=127.0.0.1'],
        ['Set-Cookie', 'c=3; Domain=other.test'], ['Set-Cookie', 'd=4; Path=/deep/er'], ['set-cookie', 'e']])],
    url: '{A}/dir/page',
});

// Redirects
add('redirect 301 post', { method: 'POST', body: raw('x', 'json'), replies: [go(301, '/n')] });
add('redirect 302 delete', { method: 'DELETE', replies: [go(302, '/n')] });
add('redirect 303 put', { method: 'PUT', body: form([h('a', '1')]), replies: [go(303, 'n?q=1')] });
add('redirect 302 head', { method: 'HEAD', replies: [go(302, '/n')] });
add('redirect 307 raw', { method: 'POST', body: raw('x', 'json'), replies: [go(307, '/n')] });
add('redirect 308 form', { method: 'POST', body: form([h('a', '1')]), replies: [go(308, '/n')] });
add('redirect 307 data', { method: 'POST', body: data([text('a', '1')]), replies: [go(307, '/n')] });
add('redirect 307 data file', { method: 'POST', body: data([file('f', '{FILES}/a.json')]), replies: [go(307, '/n')] });
add('redirect 307 file', {
    method: 'POST', body: { mode: 'file', file: { src: '{FILES}/a.json' } }, replies: [go(307, '/n')],
    known: 'file-redirect',
});
add('redirect original method', {
    method: 'POST', body: raw('x'), behavior: { followOriginalHttpMethod: true }, replies: [go(302, '/n')],
});
add('redirect 307 other origin', {
    method: 'POST', body: raw('x'), headers: [h('X-a', '1'), h('Authorization', 'typed')], replies: [go(307, '{B}/n')],
});
add('redirect 307 data own boundary', {
    method: 'POST', body: data([text('a', '1')]), replies: [go(307, '/n')],
    headers: [h('Content-Type', 'multipart/form-data; boundary=own'), h('X-a', '1')], known: 'typed-boundary',
});
add('redirect other origin', {
    method: 'POST', body: raw('x'), auth: auth('basic', { username: 'u', password: 'p' }),
    headers: [h('X-a', '1'), h('Cookie', 'h=1')], jar: jar('j=1'), replies: [go(302, '{B}/n')],
});
add('redirect other origin, keep auth', {
    auth: auth('bearer', { token: 't' }), behavior: { followAuthorizationHeader: true },
    replies: [go(302, '{B}/n')],
});
add('redirect other origin, key header', {
    auth: auth('apikey', { key: 'X-Key', value: 'v', in: 'header' }), replies: [go(302, '{B}/n')],
    known: 'auth-header-origin',
});
add('redirect same origin, auth', {
    auth: auth('basic', { username: 'u', password: 'p' }), replies: [go(302, '/n')],
});
add('redirect login in url', { url: 'http://u:p@{HOST_A}/x', replies: [go(302, '/n')], known: 'referer-secrets' });
add('redirect fragment', { url: '{A}/x#frag', replies: [go(302, '/n#new')], known: 'referer-secrets' });
add('redirect no referer', { behavior: { removeRefererHeaderOnRedirect: true }, replies: [go(302, '/n')] });
add('redirect own referer', { headers: [h('referer', 'http://own/'), h('X-a', '1')], replies: [go(302, '/n')] });
add('redirect own host', { headers: [h('host', 'own.test'), h('X-a', '1')], replies: [go(302, '/n')] });
add('redirect off', { behavior: { followRedirects: false }, replies: [go(302, '/n')] });
add('redirect limit', { behavior: { maxRedirects: 2 }, replies: [go(302, '/1'), go(302, '/2'), go(302, '/3')] });
add('redirect limit reached', { behavior: { maxRedirects: 2 }, replies: [go(302, '/1'), go(302, '/2')] });
for (const [name, to] of Object.entries({
    'parent': '../up/./x', 'query': '?q=2', 'scheme relative': '//{HOST_B}/s', 'space': '/a b?c d',
    'percent': '/a%2Fb/%zz', 'special': '/a"b{c}|?d="e', 'empty': '', 'upper scheme': 'HTTP://{HOST_B}/x',
})) {
    add(`redirect to ${name}`, { url: '{A}/dir/sub/page?old=1', replies: [go(302, to)] });
}
add('redirect to unicode', { replies: [go(302, '/caf\u00e9')], known: 'location-utf8' });
add('redirect to other scheme', { replies: [go(302, 'ftp://127.0.0.1/x')] });
add('redirect sets cookie', { replies: [go(302, '/n', [['Set-Cookie', 'r=1; Path=/']]), reply(200)] });
add('redirect deletes cookie', {
    jar: jar('j=1'), replies: [go(302, '/n', [['Set-Cookie', 'j=; Path=/; Max-Age=0']])], known: 'cookie-per-hop',
});
add('redirect leaves cookie path', {
    url: '{A}/in/x', jar: jar('j=1; Path=/in'), replies: [go(302, '/out')], known: 'cookie-per-hop',
});
add('redirect cookie and header', {
    headers: [h('Cookie', 'h=1')], jar: jar('j=1'), replies: [go(302, '/n', [['Set-Cookie', 'r=1']])],
});
add('redirect 300 without location', { replies: [reply(300, [], 'x')] });
add('redirect 304', { replies: [reply(304)] });
add('redirect 201 with location', { method: 'POST', replies: [go(201, '/n')] });
add('redirect encoding off', {
    behavior: { disableUrlEncoding: true }, url: '{A}/a?b="c', replies: [go(302, '/n"x?y={z}')],
});

// Responses. `packed` is packed by the harness.
for (const coding of ['gzip', 'deflate', 'deflate-raw', 'br', 'GZIP']) {
    add(`response ${coding}`, { replies: [{ ...reply(200, [], 'hello '.repeat(50)), packed: coding }] });
}
for (const coding of ['zstd', 'x-gzip']) {
    add(`response ${coding}`, {
        replies: [{ ...reply(200, [], 'hello '.repeat(50)), packed: coding }], known: 'more-codings',
    });
}
add('response cut gzip', { replies: [{ ...reply(200, [], 'hello '.repeat(50)), packed: 'gzip', cut: 8 }] });
add('response wrong gzip', {
    replies: [reply(200, [['Content-Encoding', 'gzip']], 'plain')], known: 'broken-coding',
});
add('response unknown coding', { replies: [reply(200, [['Content-Encoding', 'foo']], 'plain')] });
add('response head gzip', { method: 'HEAD', replies: [reply(200, [['Content-Encoding', 'gzip']], '')] });
add('response empty gzip', { replies: [reply(200, [['Content-Encoding', 'gzip']], '')] });
add('response 204', { replies: [{ wire: 'HTTP/1.1 204 No\r\n\r\n' }] });
add('response 404', { replies: [reply(404, [], 'nope')] });
add('response chunked', {
    replies: [{ wire: 'HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3;x=1\r\nabc\r\n0\r\nT: 1\r\n\r\n' }],
});
add('response until close', { replies: [{ wire: 'HTTP/1.1 200 OK\r\n\r\nabc', close: true }] });
add('response interim', {
    replies: [{ wire: 'HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\na' }],
});
add('response cut body', {
    replies: [{ wire: 'HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nabc', close: true }], known: 'cut-body',
});
add('response no http', { replies: [{ wire: 'garbage\r\n\r\n', close: true }] });
add('response closed', { replies: [{ wire: '', close: true }] });

// Control: a cookie that is replaced while it is alive keeps its place in both.
add('cookie replaced', { jar: jar('a=1', 'b=2', 'a=3') });
// RFC 6265 5.3: an expired cookie leaves the store. tough-cookie still knows its age.
add('cookie deleted, then set again', {
    jar: jar('a=1', 'b=2', 'a=; Max-Age=0', 'a=3'), known: 'cookie-again',
});
process.stdout.write(JSON.stringify(cases, null, 1) + '\n');
