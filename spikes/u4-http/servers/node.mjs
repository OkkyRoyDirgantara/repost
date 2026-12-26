// Default settings of Node: node node.mjs <port> <size in MB> [socket time-out in ms]
import http from 'node:http';
const [port, size, timeout] = process.argv.slice(2).map(Number);
const piece = Buffer.alloc(1 << 20, 'x');
const server = http.createServer((req, res) => {
    let left = size;
    res.setHeader('Content-Length', size * piece.length);
    const more = () => {
        while (left > 0) {
            left -= 1;
            if (!res.write(piece)) { return res.once('drain', more); }
        }
        res.end();
    };
    more();
});
if (timeout) { server.setTimeout(timeout); }
server.listen(port, '127.0.0.1');
