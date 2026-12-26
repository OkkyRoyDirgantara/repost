// Random cases for the comparison: node fuzz.mjs <count> <seed> > fuzz.json
// It leaves out what is already on the list of known differences.
const [count, seed] = process.argv.slice(2).map(Number);
let state = seed >>> 0;
const random = (n) => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) % n;
};
const pick = (list) => list[random(list.length)];
const many = (max, make) => Array.from({ length: random(max + 1) }, make);
const ascii = [...'aZ09-_.~!$&\'()*+,;=:@/?#[]{}|\\^`"<>% '];
const wide = ['\u00e9', '\u65e5', '\ud83d\ude00', '\u007f', '\u0001', '\t'];
const pieces = ['..', '.', '//', '%2F', '%2f', '%', '%4', '%20', '%C3%A9', '&&', '==', '?', '#'];
const part = (extra = []) => many(8, () => pick([...ascii, ...ascii, ...pieces, ...extra])).join('');
const word = () => many(6, () => pick([...'abcXYZ019-_'])).join('') || 'w';
const url = () => {
    const path = random(8) ? '/' + part(wide) : '';
    return `{A}${path}${random(2) ? '?' + part(wide) : ''}${random(5) ? '' : '#' + part(wide)}`;
};
const row = (key, value, more) => ({ key, value, ...more });
// One spelling for each name, and a name only once.
const headers = () => {
    const names = ['X-One', 'x-two', 'X_Three', 'accept', 'User-Agent', 'cache-control', 'Host',
        'Content-Type', 'authorization', 'cookie', 'accept-Encoding', 'Referer', 'Origin'];
    const values = ['1', '', 'a b', ' pad ', 'a, b;c="d"', 'x'.repeat(300), 'text/plain',
        'application/json', 'multipart/form-data', 'application/x-www-form-urlencoded; x=y'];
    return many(5, () => names.splice(random(names.length), 1)[0])
        .map((name) => row(name, name === 'Host' ? pick(['h.test', 'h.test:81']) : pick(values),
            random(6) ? {} : { disabled: true }));
};
const json = ['{"a": 1}', '{"a":"\\"//x"}', '{/**/}', '// only', '["/*", "*/"]', '{"a": 1} // end',
    '{"a": "\\\\"} /* x */', '/* open', '"unclosed // x', "{'a': '//b'}", '{"a":1,\r\n// c\r\n"b":2}'];
const body = () => pick([
    () => ({ mode: 'raw', raw: random(2) ? pick(json) : part(wide),
        ...(random(3) && { options: { raw: { language: pick(['json', 'text', 'xml', 'html', 'javascript']) } } }) }),
    () => ({ mode: 'urlencoded', urlencoded: many(6, () => pick([
        () => word() + part(wide),
        () => word(),
        // Repeated names, and names that JavaScript objects sort by number.
        () => pick(['a', 'b', 'A', '0', '2', '10', '07', '4294967294', '4294967295', '-1', '1.5', '']),
        () => pick(['a', 'b', '2', '10']),
    ])())
        .map((k) => row(k, part(wide), random(5) ? {} : { disabled: true })) }),
    () => ({ mode: 'formdata', formdata: many(4, () => {
        const key = part([]).replaceAll('"', '');
        return pick([
            { key, value: part(wide), type: 'text' },
            { key, value: part(wide), type: 'text', contentType: 'a/b' },
            { key, src: pick(['{FILES}/a.json', '{FILES}/noext', '{FILES}/none']), type: 'file' },
        ]);
    }) }),
    () => ({ mode: 'file', file: { src: pick(['{FILES}/a.json', '{FILES}/noext', '{FILES}/empty.bin']) } }),
    () => ({ mode: 'graphql', graphql: { query: part(wide), variables: pick(['', '{"a": 1}', '{', '[1, 2]', '"s"', '{"b":1.0,"a":1e3}']) } }),
    () => undefined,
])();
const auth = () => {
    const list = (type, values) => ({ type, [type]: Object.entries(values).map(([k, v]) => row(k, v)) });
    const key = word() + part([]);
    return pick([
        () => list('basic', { username: part(wide), password: part(wide) }),
        () => list('bearer', { token: word() + '.' + word() }),
        () => list('apikey', { key, value: part(wide), in: 'query' }),
        () => list('apikey', { key: 'k' + word(), value: word(), in: 'header' }),
        () => undefined, () => undefined, () => undefined, () => undefined,
    ])();
};
const cookie = () => `${pick(['', 'a', 'b', 'c d', '__Host-x', '__Secure-y'])}${pick(['=', '=', '=', ''])}${pick(['1', '', '"q"', 'x=y', 'a b', ' s '])}`
    + many(3, () => pick(['; Path=/', '; path=/dir', '; Path=x', '; Domain=127.0.0.1', '; Domain=.test',
        '; Secure', '; HttpOnly', '; Max-Age=60', '; Max-Age=0', '; Max-Age=x', '; SameSite=Lax', ';;', '; Path',
        '; Expires=Wed, 21 Oct 2037 07:28:00 GMT', '; Expires=Wed, 21 Oct 2015 07:28:00 GMT', '; expires=soon'])).join('');
const cases = [];
for (let i = 0; i < count; i += 1) {
    const test = { name: `random ${seed}/${i}`, url: url() };
    test.method = pick(['GET', 'GET', 'POST', 'POST', 'PUT', 'DELETE', 'PATCH', 'OPTIONS', 'HEAD', 'PROPFIND']);
    if (random(2)) { test.headers = headers(); }
    if (random(2)) { test.body = body(); }
    if (random(2)) { test.auth = auth(); }
    const behavior = {};
    if (!random(6)) {
        behavior.disableUrlEncoding = true;
        // Known: raw characters beyond ASCII.
        test.url = test.url.replace(/[^\x01-\x7f]/gu, '').replace(/#.*/s, '');
        if (/[^\x01-\x7f]/u.test(JSON.stringify(test.auth ?? ''))) { delete test.auth; }
    }
    if (!random(6)) { behavior.disableBodyPruning = true; }
    if (!random(4)) { behavior.followOriginalHttpMethod = true; }
    if (Object.keys(behavior).length) { test.behavior = behavior; }
    if (!random(3)) { test.jar = many(3, () => ({ url: '{A}/', cookie: cookie() })); }
    if (!random(3)) {
        const file = test.body?.mode === 'file';
        const hops = many(3, () => ({
            status: pick(file ? [301, 302] : [301, 302, 303, 307, 308]),
            headers: [['Location', pick(['/n', '', '?x', '../y', '{B}/z', '//{HOST_A}/']) + part([])],
                // Known: Postman keeps sending a cookie that a redirect has deleted.
                ...many(1, () => ['Set-Cookie', `${pick(['a', 'b'])}=${word()}; Path=/`])],
            body: '',
        }));
        if (file) { delete behavior.followOriginalHttpMethod; }
        test.replies = [...hops, { status: 200, headers: many(2, () => ['Set-Cookie', cookie()]), body: 'end' }];
    }
    // Known: a header of the Authorization tab does not follow to another origin.
    if (test.auth?.type === 'apikey' && JSON.stringify(test.replies ?? '').includes('{B}')) {
        delete test.auth;
    }
    cases.push(test);
}
process.stdout.write(JSON.stringify(cases) + '\n');
