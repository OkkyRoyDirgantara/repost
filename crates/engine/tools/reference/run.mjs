// Runs cases with postman-runtime. One JSON case per line on stdin, one JSON result per line on
// stdout. The caller owns the servers and records the bytes.
import { createRequire } from 'node:module';
import { createInterface } from 'node:readline';
import fs from 'node:fs';

const require = createRequire(import.meta.url);
const runtime = require('postman-runtime');
const sdk = require('postman-collection');
const { Cookie, CookieJar, MemoryCookieStore } = require('@postman/tough-cookie');

function run(test) {
    return new Promise((resolve) => {
        const jar = new CookieJar(new MemoryCookieStore(), { looseMode: true });
        for (const { url, cookie } of test.jar ?? []) {
            jar.setCookieSync(cookie, url, { ignoreError: true });
        }
        const options = {
            fileResolver: fs,
            timeout: { request: 5000, global: 20000 },
            requester: {
                useWhatWGUrlParser: true,
                implicitCacheControl: true,
                implicitTraceHeader: true,
                followRedirects: true,
                maxRedirects: 10,
                strictSSL: false,
                cookieJar: jar,
            },
        };
        if (test.proxy) {
            options.proxies = new sdk.ProxyConfigList({}, [{
                match: 'http+https://*:*/*', host: test.proxy.host, port: test.proxy.port,
                authenticate: Boolean(test.proxy.username),
                username: test.proxy.username, password: test.proxy.password, tunnel: false,
            }]);
        }
        const collection = new sdk.Collection({
            item: [{
                name: test.name,
                request: {
                    url: test.url, method: test.method ?? 'GET', header: test.headers ?? [],
                    body: test.body, auth: test.auth,
                },
                protocolProfileBehavior: test.behavior,
            }],
        });
        const result = { status: null, body: null, error: null, warnings: [] };
        new runtime.Runner().run(collection, options, (err, runner) => {
            if (err) { return resolve({ error: String(err) }); }
            runner.start({
                console(cursor, level, ...text) { result.warnings.push(text.join(' ')); },
                exception(cursor, error) { result.error = String(error?.message ?? error); },
                response(error, cursor, response) {
                    if (error) { result.error = String(error.message ?? error); }
                    if (response) {
                        result.status = response.code;
                        result.body = Buffer.from(response.stream ?? []).toString('hex');
                    }
                },
                done(error) {
                    if (error) { result.error = String(error.message ?? error); }
                    const list = jar.toJSON ? jar.serializeSync()?.cookies ?? [] : [];
                    // The jar drops expired cookies only when they are read.
                    result.cookies = list
                        .filter((c) => Cookie.fromJSON(c).expiryTime() > Date.now())
                        .map((c) => `${c.domain}|${c.hostOnly}|${c.path}|${c.key ?? ''}=${c.value ?? ''}`)
                        .sort();
                    resolve(result);
                },
            });
        });
    });
}

process.on('uncaughtException', (e) => { console.error('uncaught', e.message); });
for await (const line of createInterface({ input: process.stdin })) {
    const result = await run(JSON.parse(line));
    process.stdout.write(JSON.stringify(result) + '\n');
}
process.exit(0);
