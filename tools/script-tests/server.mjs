// The server that answers while a recording is made. `EchoServer` in
// bins/script-host/tests/script_common/server.rs gives the same answers with the same headers.
import http from 'node:http';

export function startServer() {
  let log = [];
  const server = http.createServer((request, response) => {
    const chunks = [];
    request.on('data', (chunk) => chunks.push(chunk));
    request.on('end', () => {
      const { method, url, rawHeaders } = request;
      const body = Buffer.concat(chunks).toString(), headers = [];
      for (let i = 0; i < rawHeaders.length; i += 2) headers.push([rawHeaders[i], rawHeaders[i + 1]]);
      log.push({ method, url, headers, body });
      const number = (name, otherwise) => Number(new RegExp(`${name}=(\\d+)`).exec(url)?.[1] ?? otherwise);
      const answer = { 'Content-Type': 'application/json; charset=utf-8', Date: 'Thu, 24 Dec 2026 00:00:00 GMT' };
      if (url.startsWith('/cookie')) answer['Set-Cookie'] = ['session=abc123; Path=/', 'theme=dark; Path=/; HttpOnly'];
      const to = /to=(.*)/.exec(url);
      if (to) answer.Location = to[1];
      setTimeout(() => {
        const status = number('status', 200);
        response.writeHead(status, answer);
        response.end(status === 204 || method === 'HEAD' ? '' : JSON.stringify({ method, url, body, text: 'héllo 日本 ✓', n: 12.5 }));
      }, number('delay', 0));
    });
  });
  return new Promise((ready) => server.listen(0, '127.0.0.1', () => ready({
    port: server.address().port,
    /** What arrived since the last call. */
    takeLog: () => { const taken = log; log = []; return taken; },
    stop: () => server.close(),
  })));
}
