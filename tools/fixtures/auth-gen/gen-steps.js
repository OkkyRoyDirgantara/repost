// Digest and NTLM: what the reference does with a sequence of responses.
const fs = require('fs');
const C = require('./common');
const { mock, sdk } = C;
const cases = [];
async function flow (name, kind, params, responses) {
    let state = 0;
    const auth = new sdk.RequestAuth({ type: kind, [kind]: Object.entries(params).map(([key, value]) => ({ key, value })) });
    const iface = C.createAuthInterface(auth, {});
    const handler = C.handlers[kind];
    const sign = async () => {
        const request = new sdk.Request({ url: 'https://example.com/dir/index.html', method: 'GET', header: [{ key: 'Authorization', value: 'mine' }] });
        const ok = await new Promise((res) => handler.pre(iface, (e, go) => res(go)));
        if (ok) { await new Promise((res) => handler.sign(iface, request, res)); }
        return C.headerList(request).filter(([k]) => k === 'Authorization').map(([, v]) => v);
    };
    const steps = [{ sent: await sign() }];
    for (const [status, headers] of responses) {
        const response = new sdk.Response({ code: status, header: headers.map(([key, value]) => ({ key, value })) });
        mock.state = state; // ids of SDK objects also take random values: do not count those
        const [err, done] = await new Promise((res) => handler.post(iface, response, (e, d) => res([e, d])));
        state = mock.state;
        steps.push({ status, headers, error: err ? String(err.message || err) : null, retry: !done, sent: await sign() });
    }
    cases.push({ name, kind, params: Object.entries(params).map(([n, value]) => ({ name: n, value })), steps });
}
const W = 'WWW-Authenticate';
const rfc = 'Digest realm="testrealm@host.com", qop="auth", nonce="dcd98b7102dd2f0e8b11d0f600bfb0c093", opaque="5ccc069c403ebaf9f0171e9517f40e41"';
const user = { username: 'Mufasa', password: 'Circle Of Life', algorithm: 'MD5' };
// A type 2 message: signature, type, target name field, flags, challenge, context, target info field, version, data.
function type2 (flags, info, tail = '') {
    const b = Buffer.alloc(56);
    b.write('NTLMSSP\0', 0, 'latin1'); b.writeUInt32LE(2, 8); b.writeUInt32LE(flags >>> 0, 20);
    Buffer.from('0123456789abcdef', 'hex').copy(b, 24);
    if (info) { b.writeUInt16LE(info.length, 40); b.writeUInt16LE(info.length, 42); b.writeUInt32LE(56, 44); }
    return 'NTLM ' + Buffer.concat([b, info || Buffer.alloc(0), Buffer.from(tail)]).toString('base64');
}
const info = Buffer.concat([Buffer.from([2, 0, 12, 0]), Buffer.from('DOMAIN', 'utf16le'), Buffer.from([1, 0, 12, 0]), Buffer.from('SERVER', 'utf16le'), Buffer.from([0, 0, 0, 0])]);
const U = 1, OEM = 2, ESS = 0x80000, TI = 0x800000;
(async () => {
    await flow('digest auth', 'digest', user, [[401, [[W, rfc]]], [200, []], [200, []]]);
    await flow('digest wrong password', 'digest', user, [[401, [[W, rfc]]], [401, [[W, rfc]]]]);
    await flow('digest 403', 'digest', user, [[403, [['www-authenticate', rfc]]]]);
    await flow('digest legacy', 'digest', user, [[401, [[W, 'Digest realm="a", nonce="b"']]], [200, []]]);
    await flow('digest qop list', 'digest', user, [[401, [[W, 'Digest realm="a", nonce="b", qop="auth,auth-int"']]]]);
    await flow('digest user qop', 'digest', { ...user, qop: 'auth' }, [[401, [[W, 'Digest realm="a", nonce="b"']]]]);
    await flow('digest no retry', 'digest', { ...user, disableRetryRequest: true }, [[401, [[W, rfc]]]]);
    await flow('digest 401 without challenge', 'digest', user, [[401, []], [401, [[W, 'Basic realm="x"']]]]);
    await flow('digest user realm and nonce', 'digest', { ...user, realm: 'mine', nonce: 'mine' }, [[401, [[W, rfc]]]]);
    await flow('digest empty values', 'digest', { ...user, realm: '', nonce: '', qop: '', opaque: '', clientNonce: '', nonceCount: '' }, [[401, [[W, rfc]]], [200, []]]);
    await flow('digest several headers', 'digest', { ...user, algorithm: 'SHA-256' }, [[401, [[W, 'Basic realm="x"'], [W, 'Digest realm="m", nonce="1", algorithm=MD5'], [W, 'Digest realm="s", nonce="2", algorithm=SHA-256, qop="auth"']]]]);
    await flow('digest no algorithm offered', 'digest', user, [[401, [[W, 'Digest realm="s", nonce="2", algorithm=SHA-256'], [W, 'Digest realm="m", nonce="1"']]]]);
    await flow('digest other algorithm', 'digest', user, [[401, [[W, 'Digest realm="s", nonce="2", algorithm=SHA-256']]]]);
    await flow('digest new nonce', 'digest', user, [[401, [[W, 'Digest realm="a", nonce="b"']]], [401, [[W, 'Digest realm="a", nonce="c", stale=true, opaque="o"']]]]);
    await flow('digest user count', 'digest', { ...user, realm: 'r', nonce: 'n', qop: 'auth', nonceCount: '00000007', clientNonce: 'c' }, [[200, []]]);

    const who = { username: 'User', password: 'Password', domain: 'Domain', workstation: 'work station' };
    const offer = [401, [[W, 'NTLM']]];
    const sets = { 'v2': [U | ESS | TI, info], 'v2 oem': [OEM | ESS | TI, info], 'session': [U | ESS, null], 'v1': [U, null], 'v1 oem': [OEM, null] };
    for (const [n, [flags, i]] of Object.entries(sets)) {
        await flow('ntlm ' + n, 'ntlm', who, [offer, [401, [[W, type2(flags, i, 'tail')]]], [200, []]]);
        await flow('ntlm unicode ' + n, 'ntlm', { username: 'j\u00f6rg\u20ac', password: 'p\u00e4\u20ac\u{1f600}ss a long one', domain: 'd\u00f6m', workstation: '' }, [offer, [401, [[W, type2(flags, i)]]]]);
    }
    const t2 = [401, [[W, type2(U | ESS | TI, info)]]];
    for (const username of ['DOM\\user', 'user@dom.com', 'user', 'a\\b\\c', 'a@b@c', 'a\\b@c', '\\x', 'x@', '']) {
        await flow('ntlm name ' + username, 'ntlm', { username, password: 'p' }, [offer, t2]);
    }
    await flow('ntlm name with domain', 'ntlm', { username: 'a\\b', password: 'p', domain: 'D' }, [offer, t2]);
    await flow('ntlm wrong password', 'ntlm', who, [offer, t2, offer]);
    await flow('ntlm not offered', 'ntlm', who, [[401, [[W, 'Basic realm="x"']]], [401, []]]);
    await flow('ntlm negotiate', 'ntlm', who, [[401, [[W, 'negotiate']]]]);
    await flow('ntlm Negotiate', 'ntlm', who, [[401, [[W, 'Negotiate']]]]);
    await flow('ntlm one header', 'ntlm', who, [[401, [[W, 'Negotiate, NTLM']]]]);
    await flow('ntlm two headers', 'ntlm', who, [[403, [[W, 'Negotiate'], [W, 'NTLM']]], [401, [[W, 'Negotiate'], t2[1][0]]]]);
    await flow('ntlm no type 2', 'ntlm', who, [offer, offer]);
    await flow('ntlm bad type 2', 'ntlm', who, [offer, [401, [[W, 'NTLM AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA']]]]);
    await flow('ntlm success at once', 'ntlm', who, [[200, []]]);
    await flow('ntlm no retry', 'ntlm', { ...who, disableRetryRequest: true }, [offer]);
    fs.writeFileSync(process.argv[2], '[\n' + cases.map((c) => JSON.stringify(c)).join(',\n') + '\n]\n');
    console.log(cases.length);
})();
