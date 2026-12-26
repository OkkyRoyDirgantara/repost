// Local recorder: answers 200 to everything and prints each request as one JSON line.
import http from 'node:http';
const server = http.createServer((req, res) => {
  const chunks = [];
  req.on('data', c => chunks.push(c));
  req.on('end', () => {
    const raw = req.rawHeaders, headers = [];
    for (let i = 0; i < raw.length; i += 2) headers.push([raw[i], raw[i + 1]]);
    console.log(JSON.stringify({ method: req.method, target: req.url, version: req.httpVersion, headers, body: Buffer.concat(chunks).toString('latin1') }));
    res.end();
  });
});
server.listen(Number(process.argv[2]), '127.0.0.1');
