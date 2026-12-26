const fs = require('fs');
const path = require('path');
const NM = path.resolve(__dirname, '../ref/auth/node_modules');
const tough = require(path.join(NM, '@postman/tough-cookie'));
const { Cookie, CookieJar } = tough;
const NOW = 1700000000123;
const date = (d) => d instanceof Date ? d.getTime() : null;

const lines = ['a=b', ' a = b ; Path=/x', 'a', '=a', '=a=b', '==a', 'a==b', 'a=', '=', '', ' ', ';', '; Path=/', 'a="b c"', 'a=b\nc=d', 'a=b\u0000c', 'a=b\tc', 'a\u0001=b', 'a=\u00e9\u4e2d', '\u00a0a=b\ufeff',
    'a=b;', 'a=b;;; Secure', 'a=b; secure; HTTPONLY', 'a=b; secure=no; httponly=0', 'a=b; Path', 'a=b; Path=', 'a=b; Path=x', 'a=b; Path=/a; Path=/b', 'a=b; Path=/a; Path=x', 'a=b; Path="/a"', 'a=b; Path= /a b ',
    'a=b; Domain=Example.COM', 'a=b; Domain=.example.com', 'a=b; Domain=..example.com', 'a=b; Domain=', 'a=b; Domain', 'a=b; Domain=.', 'a=b; Domain=x.com; Domain=', 'a=b; Domain=x.com; Domain=y.com',
    'a=b; Max-Age=10', 'a=b; Max-Age=0', 'a=b; Max-Age=-5', 'a=b; Max-Age=+5', 'a=b; Max-Age=1.5', 'a=b; Max-Age=x', 'a=b; Max-Age=', 'a=b; Max-Age=5; Max-Age=x', 'a=b; Max-Age=99999999999999999999', 'a=b; Max-Age=-',
    'a=b; Expires=Wed, 21 Oct 2015 07:28:00 GMT', 'a=b; Expires=nonsense', 'a=b; Expires=Wed, 21 Oct 2015 07:28:00 GMT; Expires=nonsense',
    'a=b; SameSite=Strict', 'a=b; samesite=LAX', 'a=b; SameSite=None', 'a=b; SameSite=x', 'a=b; SameSite', 'a=b; SameSite=Lax; SameSite=x',
    'a=b; Priority=High; Partitioned; Path=/', 'a=b; x = y ', 'a=b; =c', 'a=b ;c', 'a=b, c=d; Path=/', '__Host-a=b; Secure; Path=/'];
const parsed = lines.map((line) => {
    const c = Cookie.parse(line, { loose: true });
    return { line, cookie: c ? { name: c.key, value: c.value, domain: c.domain, path: c.path, secure: c.secure, httpOnly: c.httpOnly, sameSite: c.sameSite || null, expires: date(c.expires), maxAge: c.maxAge, extensions: c.extensions || [] } : null };
});

const dates = ['Wed, 09 Jun 2021 10:18:14 GMT', 'Wednesday, 09-Jun-21 10:18:14 GMT', 'Wed Jun  9 10:18:14 2021', '09 Jun 2021 10:18:14', '2021-06-09 10:18:14', '9 jun 21 1:2:3', '1 Jan 69 00:00:00', '1 Jan 70 00:00:00', '1 Jan 99 00:00:00', '1 Jan 100 00:00:00',
    '1 Jan 1600 00:00:00', '1 Jan 1601 00:00:00', '31 Feb 2021 00:00:00', '30 Feb 2020 23:59:59', '31 Apr 2021 00:00:00', '0 Jan 2021 00:00:00', '32 Jan 2021 00:00:00', '1 Jan 2021 24:00:00', '1 Jan 2021 23:60:00', '1 Jan 2021 23:59:60', '1 Jan 2021 23:59', '1 Jan 2021',
    '1 Foo 2021 00:00:00', 'January 1 2021 00:00:00', '1 Janvier 2021 00:00:00', '1 Jan 20211 00:00:00', '1 Jan 2021 00:00:00.123', '1 Jan 2021 00:00:0x', '1 Jan 2021 000:00:00', '01x Jan 2021x 00:00:00', 'Thu, 01 Jan 1970 00:00:00 GMT', 'Fri, 31 Dec 9999 23:59:59 GMT', '1 Jan 2021 1:2:3:4 5:6:7',
    '10:18:14 Jun 9 2021 11:11:11 8 Jul 2022', '12 13 Jan 14 00:00:00', 'Jan 1 21 00:00:00 +0200', '1/Jan/2021;00:00:00', '1:Jan:2021 00:00:00', '\u00a01 Jan 2021 00:00:00', '1 anf 2021 00:00:00', 'Sat, 01-Jan-00 00:00:00 GMT', '1 Jan 2021 0x:00:00'];
const dateRows = dates.map((text) => ({ text, ms: date(tough.parseDate(text)) }));

const jars = [];
function run (name, steps) {
    const jar = new CookieJar(null, { looseMode: true, rejectPublicSuffixes: true });
    const out = [];
    for (const [url, arg, after = 0] of steps) {
        const u = new URL(url);
        const at = { scheme: u.protocol.slice(0, -1), host: u.hostname, target: u.pathname + u.search };
        const now = new Date(NOW + after);
        if (arg !== undefined && arg !== null) {
            let result;
            try { result = jar.setCookieSync(arg, url, { now }) ? 'stored' : 'refused'; } catch (e) { result = 'refused'; }
            out.push({ ...at, now: now.getTime(), set: arg, result });
        }
        else { out.push({ ...at, now: now.getTime(), get: jar.getCookieStringSync(url, { now }) }); }
    }
    jars.push({ name, steps: out });
}
const E = 'http://example.com/';
run('basic', [[E, 'a=1'], [E, 'b=2'], [E], [E, 'a=3'], [E], ['http://www.example.com/'], ['http://example.org/']]);
run('domain cookie', [['http://a.b.example.com/', 'a=1; Domain=example.com'], ['http://a.b.example.com/', 'b=2; Domain=.b.example.com'], [E], ['http://b.example.com/'], ['http://x.a.b.example.com/'], ['http://badexample.com/']]);
run('foreign domain', [[E, 'a=1; Domain=other.com'], [E, 'a=1; Domain=www.example.com'], [E, 'a=1; Domain=ample.com'], [E], ['http://www.example.com/']]);
for (const [host, domain] of [['example.com', 'com'], ['a.co.uk', 'co.uk'], ['co.uk', 'co.uk'], ['user.github.io', 'github.io'], ['github.io', 'github.io'], ['x.s3.amazonaws.com', 's3.amazonaws.com'], ['a.b.kobe.jp', 'b.kobe.jp'], ['city.kobe.jp', 'city.kobe.jp'], ['foo.unknowntld', 'unknowntld'], ['a.foo.unknowntld', 'foo.unknowntld'],
    ['localhost', 'localhost'], ['a.localhost', 'localhost'], ['a.b.localhost', 'b.localhost'], ['myapp.local', 'myapp.local'], ['myapp.local', 'local'], ['a.test', 'test'], ['a.b.test', 'b.test'], ['x.invalid', 'invalid'], ['a.example', 'example'], ['example', 'example'],
    ['127.0.0.1', '127.0.0.1'], ['127.0.0.1', '0.0.1'], ['127.0.0.1', '1'], ['10.0.0.1', '0.0.1'], ['[::1]', '[::1]'], ['[::1]', '::1'], ['[2001:db8::1]', '[2001:db8::1]'], ['intranet', 'intranet'], ['b\u00fccher.de', 'b\u00fccher.de'], ['www.b\u00fccher.de', 'xn--bcher-kva.de'], ['\u98df\u72ee.\u516c\u53f8.cn', '\u516c\u53f8.cn']]) {
    run(`suffix ${host} ${domain}`, [[`http://${host}/`, `a=1; Domain=${domain}`], [`http://${host}/`], ...(/^[\[\d]/.test(host) ? [] : [[`http://sub.${host}/`]])]);
    run(`host only ${host}`, [[`http://${host}/`, 'a=1'], [`http://${host}/`]]);
}
run('paths', [['http://example.com/a/b/c?x=/y/z', 'd=1'], ['http://example.com/a/b/c', 'e=2; Path=/a'], ['http://example.com/a/b/c', 'f=3; Path=/a/'], ['http://example.com/a/b/c', 'g=4; Path=/'], ['http://example.com/a/b/c', 'h=5; Path=/other'],
    ['http://example.com/a/b'], ['http://example.com/a/b/'], ['http://example.com/a/bc'], ['http://example.com/a'], ['http://example.com/a/'], ['http://example.com/ab'], ['http://example.com/'], ['http://example.com/other/x'], ['http://example.com/a?/b/c'], ['http://example.com/A/b']]);
run('default paths', [['http://example.com/one', 'a=1'], ['http://example.com/dir/', 'b=2'], ['http://example.com', 'c=3'], ['http://example.com/dir/x/', 'd=4'], ['http://example.com/dir/x'], ['http://example.com/dir'], ['http://example.com/dir/x/y'], ['http://example.com/']]);
run('order', [[E, 'z=1', 0], [E, 'y=2', 5], [E, 'x=3', 5], [E, 'w=4; Path=/a', 9], [E, 'v=5; Path=/a/b', 9], [E, 'z=6', 20], ['http://example.com/a/b/c', null, 30], [E, 'u=7; Domain=example.com', 1], ['http://example.com/a/b/c', null, 30]]);
run('same name', [[E, 'a=1'], [E, 'a=2; Domain=example.com'], [E, 'a=3; Path=/x'], ['http://example.com/x']]);
run('secure', [['https://example.com/', 's=1; Secure'], [E], ['https://example.com/'], ['wss://example.com/'], ['ws://example.com/'], [E, 't=2; Secure'], ['https://example.com/'], ['http://localhost/', 'l=1; Secure'], ['http://localhost/'], ['http://a.localhost/', 'l=1; Secure'], ['http://a.localhost/'], ['http://127.0.0.5/', 'l=1; Secure'], ['http://127.0.0.5/'], ['http://10.0.0.5/', 'l=1; Secure'], ['http://10.0.0.5/'], ['http://[::1]/', 'l=1; Secure'], ['http://[::1]/']]);
run('expiry', [[E, 'a=1; Max-Age=10'], [E, 'b=2; Expires=Tue, 14 Nov 2023 22:13:30 GMT'], [E, 'c=3; Max-Age=10; Expires=Thu, 01 Jan 1970 00:00:00 GMT'], [E, 'd=4; Expires=bad'], [E, null, 9876], [E, null, 9877], [E, null, 9999], [E, null, 10000]]);
run('delete', [[E, 'a=1'], [E, 'b=1'], [E, 'a=; Max-Age=0'], [E], [E, 'b=; Expires=Thu, 01 Jan 1970 00:00:00 GMT'], [E], [E, 'c=1; Max-Age=-1'], [E]]);
run('delete other path', [['http://example.com/x', 'a=1; Path=/x'], ['http://example.com/x', 'a=; Max-Age=0'], ['http://example.com/x']]);
run('prefixes', [['https://example.com/', '__Secure-a=1'], ['https://example.com/', '__Secure-b=1; Secure'], ['https://example.com/', '__Host-a=1; Secure'], ['https://example.com/', '__Host-b=1; Secure; Path=/x'], ['https://example.com/', '__Host-c=1; Secure; Domain=example.com'], ['https://example.com/', '__Host-d=1; Path=/'], ['https://example.com/', '__secure-e=1'], ['https://example.com/x']]);
run('no names', [[E, 'justvalue'], [E], [E, '=other'], [E], [E, 'n='], [E]]);
run('case', [['http://EXAMPLE.com/', 'A=1; Domain=EXAMPLE.COM'], ['http://example.com/', 'a=2'], ['http://Example.Com/']]);
run('unread', [[E, 'a=b\tc'], [E, 'a=b\u0001'], [E]]);
run('port', [['http://example.com:8080/', 'a=1'], ['http://example.com:9090/']]);
fs.writeFileSync(process.argv[2], `{"lines":[\n${parsed.map((x) => JSON.stringify(x)).join(',\n')}\n],"dates":[\n${dateRows.map((x) => JSON.stringify(x)).join(',\n')}\n],"jars":[\n${jars.map((x) => JSON.stringify(x)).join(',\n')}\n]}\n`);
console.log(parsed.length, dateRows.length, jars.length);
