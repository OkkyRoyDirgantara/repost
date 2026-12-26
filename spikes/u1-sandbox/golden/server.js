// Echo server for the ordering comparison. Prints its port, records requests.
// GET /__log returns what arrived and clears the record.
const http = require('node:http');
let log = [];
const server = http.createServer((req, res) => {
  const chunks = [];
  req.on('data', (c) => chunks.push(c));
  req.on('end', () => {
    const body = Buffer.concat(chunks).toString();
    if (req.url === '/__log') { res.end(JSON.stringify(log)); log = []; return; }
    const headers = [];
    for (let i = 0; i < req.rawHeaders.length; i += 2) headers.push([req.rawHeaders[i], req.rawHeaders[i + 1]]);
    log.push({ method: req.method, url: req.url, headers, body });
    const out = { 'Content-Type': 'application/json; charset=utf-8', Date: 'Thu, 24 Dec 2026 00:00:00 GMT' };
    if (req.url.startsWith('/cookie')) out['Set-Cookie'] = ['session=abc123; Path=/', 'theme=dark; Path=/; HttpOnly'];
    const status = Number(/status=(\d+)/.exec(req.url)?.[1] || 200);
    res.writeHead(status, out);
    res.end(JSON.stringify({ method: req.method, url: req.url, body, text: 'héllo 日本 ✓', n: 12.5 }));
  });
});
server.listen(Number(process.argv[2] || 0), '127.0.0.1', () => console.log(server.address().port));
