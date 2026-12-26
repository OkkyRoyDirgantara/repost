const list = [];
const add = (name, kind, params, r) => list.push([name, kind, params, r]);
module.exports = (run, K) => {
    // --- apikey, basic, bearer
    add('apikey header', 'apikey', { key: 'X-Key', value: 'abc def', in: 'header' });
    add('apikey default place', 'apikey', { key: 'X-Key', value: 'abc' });
    add('apikey replaces header', 'apikey', { key: 'x-key', value: 'new' }, { headers: [['X-Key', 'old'], ['Other', '1']] });
    add('apikey query', 'apikey', { key: 'api key', value: 'a&b=c#d e+%20\u00e9\'"<>', in: 'query' });
    add('apikey query replaces', 'apikey', { key: 'a', value: 'z', in: 'query' });
    add('apikey query no query', 'apikey', { key: 'k=1&', value: '', in: 'query' }, { url: 'http://example.com:8080/x' });
    add('apikey query raw url', 'apikey', { key: 'k y', value: 'a b"\u00e9', in: 'query' }, { rawUrl: true });
    add('apikey empty', 'apikey', { key: '', value: '' });
    add('basic', 'basic', { username: 'user', password: 'pass:word' });
    add('basic utf8', 'basic', { username: 'j\u00f6rg', password: '\u5bc6\u{1f511}' });
    add('basic empty', 'basic', {});
    add('basic replaces', 'basic', { username: 'u' }, { headers: [['authorization', 'x']] });
    add('basic number', 'basic', { username: 12, password: 1e21 });
    add('bearer', 'bearer', { token: 'tok en' });
    add('bearer empty', 'bearer', { token: '' });
    add('bearer missing', 'bearer', {});
    // --- jwt
    const jwt = { algorithm: 'HS256', secret: 'top-secret', payload: '{"sub":"1","n":1.0}', header: '{}' };
    for (const alg of ['HS256', 'HS384', 'HS512']) { add('jwt ' + alg, 'jwt', { ...jwt, algorithm: alg }); }
    add('jwt base64 secret', 'jwt', { ...jwt, secret: 'c2VjcmV0LXNlY3JldC1zZWNyZXQ=', isSecretBase64Encoded: true });
    add('jwt base64url secret', 'jwt', { ...jwt, secret: '_-8 A\n__8', isSecretBase64Encoded: true });
    add('jwt prefix', 'jwt', { ...jwt, headerPrefix: 'JWT' });
    add('jwt no prefix', 'jwt', { ...jwt, headerPrefix: '' });
    add('jwt query', 'jwt', { ...jwt, addTokenTo: 'queryParam' });
    add('jwt query key', 'jwt', { ...jwt, addTokenTo: 'queryParam', queryParamKey: 'a' });
    add('jwt header place', 'jwt', { ...jwt, addTokenTo: 'header' });
    add('jwt other place', 'jwt', { ...jwt, addTokenTo: 'body' });
    add('jwt header fields', 'jwt', { ...jwt, header: '{"kid":"1","alg":"none","typ":"JWT","2":1,"1":2}' });
    add('jwt object params', 'jwt', { ...jwt, header: { typ: 'JWT' }, payload: { a: [1, null, { b: 'c"d' }] } });
    add('jwt empty payload', 'jwt', { ...jwt, payload: '' });
    add('jwt odd json', 'jwt', { ...jwt, payload: ' {"a":1e2,"b":1.50,"a":"\\u00e9\\/","10":0,"9":-0,"big":12345678901234567890} ' });
    add('jwt array payload', 'jwt', { ...jwt, payload: '[1]' });
    add('jwt bad payload', 'jwt', { ...jwt, payload: '{a' });
    add('jwt text payload', 'jwt', { ...jwt, payload: '"x"' });
    add('jwt bad alg', 'jwt', { ...jwt, algorithm: 'none' });
    add('jwt no secret', 'jwt', { ...jwt, secret: '' });
    add('jwt crit b64', 'jwt', { ...jwt, header: '{"b64":true,"crit":["b64"]}' });
    add('jwt crit other', 'jwt', { ...jwt, header: '{"crit":["exp"]}' });
    add('jwt b64 false', 'jwt', { ...jwt, header: '{"b64":false,"crit":["b64"]}' });
    for (const bits of [256, 384, 512]) {
        const asym = { header: '{"typ":"JWT"}', payload: '{"iss":"me"}' };
        add('jwt RS' + bits, 'jwt', { ...asym, algorithm: 'RS' + bits, privateKey: K['rsa.pkcs8'] });
        add('jwt PS' + bits, 'jwt', { ...asym, algorithm: 'PS' + bits, privateKey: K['rsa.pkcs8'] });
        add('jwt ES' + bits, 'jwt', { ...asym, algorithm: 'ES' + bits, privateKey: K[`ec${bits}.pkcs8`] });
    }
    add('jwt RS256 one line key', 'jwt', { algorithm: 'RS256', payload: '{}', privateKey: K['rsa.pkcs8'].replace(/\n/g, '') });
    add('jwt RS256 small key', 'jwt', { algorithm: 'RS256', payload: '{}', privateKey: K['rsa1024.pkcs8'] });
    add('jwt ES256 wrong curve', 'jwt', { algorithm: 'ES256', payload: '{}', privateKey: K['ec384.pkcs8'] });
    add('jwt RS256 with ec key', 'jwt', { algorithm: 'RS256', payload: '{}', privateKey: K['ec256.pkcs8'] });
    add('jwt RS256 bad key', 'jwt', { algorithm: 'RS256', payload: '{}', privateKey: 'nope' });

    // --- digest
    const digest = { username: 'user', password: 'p\u00e4ss', realm: 'my realm', nonce: 'abc123', algorithm: 'MD5' };
    const algs = ['MD5', 'MD5-sess', 'SHA-256', 'SHA-256-sess', 'SHA-512-256', 'SHA-512-256-sess'];
    for (const algorithm of algs) {
        for (const qop of ['', 'auth', 'auth-int']) {
            add(`digest ${algorithm} ${qop}`, 'digest', { ...digest, algorithm, qop, nonceCount: '00000001', clientNonce: 'cnonce12', opaque: 'op' }, { method: 'POST', raw: '{"a":"\u00e9"}' });
        }
    }
    add('digest auth-int form', 'digest', { ...digest, qop: 'auth-int', nonceCount: '00000002', clientNonce: 'x' }, { method: 'POST', form: [['a', 'b c'], ['d', '&\u00e9']] });
    add('digest auth-int no body', 'digest', { ...digest, qop: 'auth-int', nonceCount: '00000002', clientNonce: 'x' });
    add('digest default algorithm', 'digest', { username: 'u', password: '', realm: 'r', nonce: 'n' });
    add('digest qop list', 'digest', { ...digest, qop: 'auth,auth-int', nonceCount: '00000001', clientNonce: 'x' });
    add('digest url escapes', 'digest', digest, { url: 'https://example.com/a b/%41?q=x y&z' });
    add('digest no path', 'digest', digest, { url: 'https://example.com' });
    add('digest no realm', 'digest', { username: 'u', nonce: 'n' });
    add('digest no username', 'digest', { realm: 'r', nonce: 'n', username: '' });
    add('digest bad algorithm', 'digest', { ...digest, algorithm: 'SHA-1' });

    // --- awsv4
    const aws = { accessKey: 'AKIDEXAMPLE', secretKey: 'wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY', region: 'eu-west-1', service: 's3', sessionToken: '' };
    const paths = ['https://example.com', 'https://example.com/', 'https://example.com/a//b/../c/./d/', 'https://example.com/a%20b/c+d/%2Fe?x=1',
        'https://example.com/caf\u00e9/{x}|y?q={z}&a=b c', 'https://example.com/a?b=2&a=1&b=1&c&=x&d=%26%3D', "https://example.com/(a)'*!~?x=(a)'*!~", 'http://localhost:4566/bucket/key?list-type=2&prefix=a/b',
        'https://example.com/%2e%2e/a/..//..//b', 'https://example.com:8443/x?y=a+b'];
    for (const service of ['s3', 'execute-api', 'iam']) {
        for (const [i, url] of paths.entries()) {
            add(`awsv4 ${service} path ${i}`, 'awsv4', { ...aws, service }, { url });
            add(`awsv4 ${service} path ${i} query`, 'awsv4', { ...aws, service, addAuthDataToQuery: true }, { url });
        }
        add(`awsv4 ${service} body`, 'awsv4', { ...aws, service }, { method: 'POST', raw: 'hello \u00e9' });
        add(`awsv4 ${service} body query`, 'awsv4', { ...aws, service, addAuthDataToQuery: true }, { method: 'POST', raw: 'hello \u00e9' });
        add(`awsv4 ${service} form`, 'awsv4', { ...aws, service }, { method: 'POST', form: [['Action', 'List Users'], ['V', '1&2']] });
        add(`awsv4 ${service} token`, 'awsv4', { ...aws, service, sessionToken: 'tok/en+=' }, { method: 'PUT', raw: 'x' });
        add(`awsv4 ${service} token query`, 'awsv4', { ...aws, service, sessionToken: 'tok/en+=', addAuthDataToQuery: true });
        add(`awsv4 ${service} raw url`, 'awsv4', { ...aws, service }, { url: 'https://example.com/a?x="1"&y=\u00e9', rawUrl: true });
    }
    add('awsv4 defaults', 'awsv4', { accessKey: 'a', secretKey: 'b' });
    add('awsv4 email', 'awsv4', { ...aws, service: 'email' });
    add('awsv4 expires', 'awsv4', { ...aws, addAuthDataToQuery: true }, { url: 'https://example.com/a?X-Amz-Expires=60' });
    add('awsv4 old query', 'awsv4', { ...aws, addAuthDataToQuery: true }, { url: 'https://example.com/a?X-Amz-Signature=1&b=2&X-Amz-Date=20200101T000000Z&X-Amz-Algorithm=x&X-Amz-Credential=c&X-Amz-SignedHeaders=h&X-Amz-Security-Token=t' });
    add('awsv4 old query only', 'awsv4', { ...aws }, { url: 'https://example.com/a?X-Amz-Signature=1' });
    add('awsv4 old headers', 'awsv4', aws, { headers: [['x-amz-date', '20200101T000000Z'], ['AUTHORIZATION', 'z'], ['X-Amz-Security-Token', 't'], ['x-amz-content-sha256', 'h'], ['X-Amz-Meta', ' a   b ']] });
    add('awsv4 headers', 'awsv4', aws, { headers: [['B', '2'], ['a', '  1  2 '], ['User-Agent', 'x'], ['Connection', 'close'], ['Range', 'bytes=0-1'], ['Expect', '1'], ['X-Amzn-Trace-Id', 't'], ['content-type', 'text/plain']] });
    add('awsv4 repeated headers', 'awsv4', aws, { headers: [['X-A', '1'], ['X-A', '2'], ['x-b', '3']] });
    add('awsv4 date header', 'awsv4', aws, { headers: [['Date', 'Tue, 15 Nov 1994 08:12:31 GMT']] });
    add('awsv4 host header', 'awsv4', aws, { headers: [['Host', 'other.example.com']] });
    add('awsv4 host header lower', 'awsv4', aws, { headers: [['host', 'other.example.com']] });

    // --- oauth1
    const oauth = { consumerKey: 'ck', consumerSecret: 'c&s \u00e9', token: 'tk', tokenSecret: 't=s', signatureMethod: 'HMAC-SHA1', version: '1.0' };
    const methods = ['HMAC-SHA1', 'HMAC-SHA256', 'HMAC-SHA512', 'PLAINTEXT'];
    for (const signatureMethod of methods) {
        for (const [n, extra] of [['header', { addParamsToHeader: true }], ['query', {}], ['fixed', { nonce: 'n0', timestamp: '1234567890', addParamsToHeader: true, realm: 'a realm' }]]) {
            add(`oauth1 ${signatureMethod} ${n}`, 'oauth1', { ...oauth, signatureMethod, ...extra });
        }
    }
    for (const signatureMethod of ['RSA-SHA1', 'RSA-SHA256', 'RSA-SHA512']) {
        add(`oauth1 ${signatureMethod}`, 'oauth1', { ...oauth, signatureMethod, privateKey: K['rsa.pkcs1'], addParamsToHeader: true, includeBodyHash: true }, { method: 'POST', raw: 'body' });
        add(`oauth1 ${signatureMethod} pkcs8`, 'oauth1', { ...oauth, signatureMethod, privateKey: K['rsa.pkcs8'] });
    }
    add('oauth1 RSA small key', 'oauth1', { ...oauth, signatureMethod: 'RSA-SHA1', privateKey: K['rsa1024.pkcs1'] });
    add('oauth1 RSA no key', 'oauth1', { ...oauth, signatureMethod: 'RSA-SHA1' });
    add('oauth1 RSA bad key', 'oauth1', { ...oauth, signatureMethod: 'RSA-SHA1', privateKey: 'x' });
    add('oauth1 bad method', 'oauth1', { ...oauth, signatureMethod: 'HMAC-MD5' });
    add('oauth1 no method', 'oauth1', { ...oauth, signatureMethod: '' });
    add('oauth1 no key', 'oauth1', { ...oauth, consumerKey: '' });
    add('oauth1 no secret', 'oauth1', { ...oauth, consumerSecret: '' });
    add('oauth1 no token', 'oauth1', { ...oauth, token: '', tokenSecret: '' });
    add('oauth1 no token empty signed', 'oauth1', { ...oauth, token: '', tokenSecret: '', addEmptyParamsToSign: true, addParamsToHeader: true });
    add('oauth1 blank token', 'oauth1', { ...oauth, token: '  ', addParamsToHeader: true });
    add('oauth1 callback', 'oauth1', { ...oauth, callback: 'https://cb.example/x?y=z', verifier: 'v v', addParamsToHeader: true });
    add('oauth1 callback query', 'oauth1', { ...oauth, callback: 'https://cb.example/x?y=z', verifier: 'v v' });
    add('oauth1 blank callback', 'oauth1', { ...oauth, callback: ' ', verifier: ' ', addEmptyParamsToSign: true });
    add('oauth1 raw header', 'oauth1', { ...oauth, consumerKey: ' c k=', addParamsToHeader: true, disableHeaderEncoding: true, realm: 'r/s' });
    add('oauth1 trimmed header', 'oauth1', { ...oauth, consumerKey: ' c k=', addParamsToHeader: true });
    for (const method of ['POST', 'PUT', 'PATCH', 'GET', 'post']) {
        add(`oauth1 form ${method}`, 'oauth1', oauth, { method, form: [['z', '1 +&'], ['a', '\u00e9'], ['oauth_token', 'old'], ['a', '0']] });
    }
    add('oauth1 form header', 'oauth1', { ...oauth, addParamsToHeader: true, includeBodyHash: true }, { method: 'POST', form: [['z', '1']] });
    for (const signatureMethod of methods) {
        add(`oauth1 body hash ${signatureMethod}`, 'oauth1', { ...oauth, signatureMethod, includeBodyHash: true, addParamsToHeader: true }, { method: 'POST', raw: 'hello \u00e9' });
    }
    add('oauth1 body hash empty', 'oauth1', { ...oauth, includeBodyHash: true, addParamsToHeader: true });
    add('oauth1 query kinds', 'oauth1', oauth, { url: "http://EXAMPLE.com:80/a b?c&d=&e=1+2&f=%2B&g='(x)*!&e=0&oauth_nonce=old&h=\u00e9" });
    add('oauth1 query kinds header', 'oauth1', { ...oauth, addParamsToHeader: true }, { url: "http://EXAMPLE.com:8080/a?c&d=&e=1+2&f=%2B&g='(x)*!" });
    add('oauth1 raw url', 'oauth1', oauth, { url: "https://example.com/a?b='x'&c=1 2", rawUrl: true });
    add('oauth1 no path', 'oauth1', oauth, { url: 'https://example.com?x=1' });
    add('oauth1 cross port', 'oauth1', oauth, { url: 'http://example.com:443/x' });
    add('oauth1 bad escape', 'oauth1', oauth, { url: 'https://example.com/a?b=%zz' });
    add('oauth1 replaces', 'oauth1', { ...oauth, addParamsToHeader: true }, { headers: [['Authorization', 'old']] });
    add('oauth1 accessor', 'oauth1', { ...oauth, signatureMethod: 'HMAC-SHA1-Accessor' });

    // --- hawk
    const hawk = { authId: 'dh37', authKey: 'werxhqb98rpaxn39848xrunpaw3489ruxnpa98w4rxn', algorithm: 'sha256' };
    for (const algorithm of ['sha1', 'sha256']) {
        add(`hawk ${algorithm}`, 'hawk', { ...hawk, algorithm });
        add(`hawk ${algorithm} payload`, 'hawk', { ...hawk, algorithm, includePayloadHash: true }, { method: 'POST', raw: 'some \u00e9', headers: [['Content-Type', 'Text/Plain; charset=utf-8']] });
        add(`hawk ${algorithm} full`, 'hawk', { ...hawk, algorithm, nonce: 'j4h3g2', timestamp: '1353832234', extraData: 'some-app "ext" \\ a\\b data', app: 'app', delegation: 'dlg' });
    }
    add('hawk ext newline', 'hawk', { ...hawk, extraData: 'a\nb\nc' });
    add('hawk app only', 'hawk', { ...hawk, app: 'app' });
    add('hawk dlg only', 'hawk', { ...hawk, delegation: 'd' });
    add('hawk payload empty', 'hawk', { ...hawk, includePayloadHash: true });
    add('hawk payload no type', 'hawk', { ...hawk, includePayloadHash: true }, { method: 'POST', raw: 'x' });
    add('hawk payload form', 'hawk', { ...hawk, includePayloadHash: true }, { method: 'POST', form: [['a', 'b c']], headers: [['content-type', 'application/x-www-form-urlencoded']] });
    add('hawk port', 'hawk', hawk, { url: 'http://EXAMPLE.com:8000/resource/1?b=1&a=2' });
    add('hawk http', 'hawk', hawk, { url: 'http://example.com/x', method: 'patch' });
    add('hawk no path', 'hawk', hawk, { url: 'https://example.com' });
    add('hawk encoded', 'hawk', hawk, { url: 'https://example.com/a b?c=\u00e9 "x"' });
    add('hawk bad algorithm', 'hawk', { ...hawk, algorithm: 'md5' });
    add('hawk no key', 'hawk', { authId: 'x', algorithm: 'sha256' });
    add('hawk text timestamp', 'hawk', { ...hawk, timestamp: 'abc' });

    // --- asap
    const asap = { alg: 'RS256', kid: 'my/key', iss: 'issuer', aud: 'aud', privateKey: K['rsa.pkcs8'] };
    add('asap', 'asap', asap);
    add('asap default alg', 'asap', { ...asap, alg: '' });
    add('asap sub exp', 'asap', { ...asap, sub: 's', exp: '60s' });
    add('asap exp number', 'asap', { ...asap, exp: 120 });
    add('asap exp zero', 'asap', { ...asap, exp: '0' });
    add('asap claims', 'asap', { ...asap, claims: '{"x":1,"iss":"other","aud":["a","b"],"jti":"id","exp":2000000000,"iat":1600000000}' });
    add('asap claims object', 'asap', { ...asap, claims: { kid: 'k2', sub: 'z' } });
    add('asap claims only', 'asap', { privateKey: K['rsa.pkcs8'], claims: '{"kid":"k","iss":"i","aud":"a","exp":"1700000100"}' });
    add('asap bad claims', 'asap', { ...asap, claims: '{x' });
    add('asap missing', 'asap', { ...asap, aud: '' });
    add('asap one line', 'asap', { ...asap, privateKey: K['rsa.pkcs8'].replace(/\n/g, '') });
    add('asap quoted', 'asap', { ...asap, privateKey: `"${encodeURIComponent(K['rsa.pkcs8'])}"` });
    const dataUri = `data:application/pkcs8;kid=${encodeURIComponent('my/key')};base64,${K['rsa.pkcs8.der']}`;
    add('asap data uri', 'asap', { ...asap, privateKey: dataUri });
    add('asap data uri kid', 'asap', { ...asap, kid: 'other', privateKey: dataUri });
    add('asap data uri encoded', 'asap', { ...asap, privateKey: encodeURIComponent(`data:application/pkcs8;kid=my/key;base64,${K['rsa.pkcs8.der']}`) });
    add('asap ES256', 'asap', { ...asap, alg: 'ES256', privateKey: K['ec256.pkcs8'] });
    add('asap PS384', 'asap', { ...asap, alg: 'PS384' });
    add('asap bad alg', 'asap', { ...asap, alg: 'XX' });
    add('asap HS256', 'asap', { ...asap, alg: 'HS256' });
    add('asap bad key', 'asap', { ...asap, privateKey: 'nope' });
    add('asap iat text', 'asap', { ...asap, claims: '{"iat":"5"}' });

    // --- edgegrid
    const edge = { accessToken: 'at', clientToken: 'ct', clientSecret: 'cs' };
    add('edgegrid', 'edgegrid', edge);
    add('edgegrid fixed', 'edgegrid', { ...edge, nonce: 'n', timestamp: '20140321T19:34:21+0000' });
    add('edgegrid headers', 'edgegrid', { ...edge, headersToSign: 'X-A, x-b ,missing,X-D,x-e' }, { headers: [['x-a', ' 1   2 '], ['X-B', 'b\tc'], ['x-c', 'c'], ['X-D', '1'], ['x-d', '2'], ['x-e', '']] });
    add('edgegrid headers list', 'edgegrid', { ...edge, headersToSign: ['x-b', 'X-A'] }, { headers: [['x-a', '1'], ['X-B', '2']] });
    add('edgegrid post', 'edgegrid', edge, { method: 'POST', raw: 'x\u00e9'.repeat(10) });
    add('edgegrid put', 'edgegrid', edge, { method: 'PUT', raw: 'x' });
    add('edgegrid post empty', 'edgegrid', edge, { method: 'POST' });
    add('edgegrid post form', 'edgegrid', edge, { method: 'POST', form: [['a', 'b c']] });
    add('edgegrid max body', 'edgegrid', { ...edge, maxBodySize: 5 }, { method: 'POST', raw: '0123456789' });
    add('edgegrid max body text', 'edgegrid', { ...edge, maxBodySize: '5' }, { method: 'POST', raw: '0123456789' });
    add('edgegrid max body zero', 'edgegrid', { ...edge, maxBodySize: 0 }, { method: 'POST', raw: '0123456789' });
    add('edgegrid large body', 'edgegrid', edge, { method: 'POST', raw: 'abc'.repeat(50000), repeat: 50000 });
    add('edgegrid base url', 'edgegrid', { ...edge, baseURL: 'https://AKAB-host.luna.akamaiapis.net/' });
    add('edgegrid base url bare', 'edgegrid', { ...edge, baseURL: 'akab.net:8080/x' });
    add('edgegrid port', 'edgegrid', edge, { url: 'http://example.com:8080/a b?c=d' });
    add('edgegrid no path', 'edgegrid', edge, { url: 'https://example.com' });
    add('edgegrid missing', 'edgegrid', { ...edge, clientSecret: '' });
};
module.exports.list = list;
