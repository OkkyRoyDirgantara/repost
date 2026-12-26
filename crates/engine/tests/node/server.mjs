// Servers of another TLS and HTTP/2 implementation: node server.mjs <mode> <certificate folder>
// Prints the port. Ends when stdin closes.
import fs from 'node:fs';
import https from 'node:https';
import http2 from 'node:http2';
import tls from 'node:tls';
import { constants } from 'node:crypto';

const [mode, folder] = process.argv.slice(2);
const read = (name) => fs.readFileSync(`${folder}/${name}`);
const base = { key: read('server.key'), cert: read('server.pem') };
const text = (data) => `HTTP/1.1 200 OK\r\nContent-Length: ${Buffer.byteLength(data)}\r\n\r\n${data}`;

const plain = (req, res) => res.end(`${req.socket.getProtocol?.()} ${req.url}`);
const modes = {
    tls10: () => https.createServer({
        ...base, minVersion: 'TLSv1', maxVersion: 'TLSv1', ciphers: 'DEFAULT@SECLEVEL=0',
    }, plain),
    http1: () => https.createServer(base, plain),
    // Asks for the client certificate only after it has read the request, like IIS does for a
    // protected folder.
    renegotiate: () => tls.createServer({
        ...base, maxVersion: 'TLSv1.2', ca: read('ca.pem'),
        // Without this, OpenSSL resumes the session and never asks for a certificate.
        secureOptions: constants.SSL_OP_NO_SESSION_RESUMPTION_ON_RENEGOTIATION,
    }, (socket) => {
        socket.on('error', () => {});
        socket.once('data', (request) => {
            socket.renegotiate({ requestCert: true, rejectUnauthorized: false }, (err) => {
                if (err) { return socket.destroy(); }
                const name = socket.getPeerCertificate()?.subject?.CN ?? 'nobody';
                socket.write(text(`${name} ${request.toString().split(' ')[1]}`));
            });
        });
    }),
    http2: () => {
        const server = http2.createSecureServer({ ...base, allowHTTP1: true });
        server.on('request', (req, res) => {
            if (req.httpVersion !== '2.0') { return res.end(`HTTP/${req.httpVersion}`); }
            const path = req.url;
            if (path === '/reset') { return req.stream.close(http2.constants.NGHTTP2_INTERNAL_ERROR); }
            if (path === '/goaway') {
                res.end('bye');
                return req.stream.session.goaway();
            }
            if (path === '/big?kill') { setTimeout(() => process.exit(0), 500); }
            if (path.startsWith('/big')) {
                const piece = Buffer.alloc(1 << 20, 'x');
                let left = 30;
                const more = () => {
                    while (left > 0) {
                        left -= 1;
                        if (!res.write(piece)) { return res.once('drain', more); }
                    }
                    res.end();
                };
                return more();
            }
            if (path === '/trailers') {
                res.setHeader('x-a', '1');
                res.addTrailers({ 'x-sum': '9' });
                return res.end('body');
            }
            let size = 0;
            req.on('data', (d) => { size += d.length; });
            req.on('end', () => res.end(JSON.stringify({ raw: req.rawHeaders, size, session: req.stream.session.id ??= Math.random() })));
        });
        return server;
    },
};
const server = modes[mode]();
server.listen(0, '127.0.0.1', () => console.log(server.address().port));
process.stdin.on('end', () => process.exit(0)).resume();
