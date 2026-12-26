// Runs the window process with the layers that are asked for and tells what got out.
import http from 'node:http'; import net from 'node:net'; import dgram from 'node:dgram';
import { spawn, execFileSync } from 'node:child_process'; import { mkdtempSync, writeFileSync, existsSync, mkdirSync } from 'node:fs';
import { createHash, randomBytes } from 'node:crypto'; import path from 'node:path';
import { page } from './page.mjs';
const [, , binary, work] = process.argv;
mkdirSync(work, { recursive: true });
const LAYERS = ['--csp', '--rules', '--refuse', '--no-rtc'];
const RUNS = {
  'control, script off': { js: false, args: [] },
  'control, script on': { js: true, args: ['--js'] },
  'only csp': { js: true, args: ['--js', '--csp'] },
  'only rules': { js: true, args: ['--js', '--rules'] },
  'only refusing': { js: true, args: ['--js', '--refuse'] },
  'only the lock': { js: true, args: ['--js', '--lock'] },
  'csp off, script off': { js: true, args: ['--rules', '--refuse', '--lock'] },
  'only lockdown': { js: true, args: ['--js', '--lockdown'] },
  'lock and lockdown': { js: true, args: ['--js', '--lock', '--lockdown'] },
  'lock and no rtc': { js: true, args: ['--js', '--lock', '--no-rtc'] },
  'lockdown and rules': { js: true, args: ['--js', '--lockdown', '--rules'] },
  'lockdown and csp': { js: true, args: ['--js', '--lockdown', '--csp'] },
  'final without the lock': { js: true, args: ['--js', '--lockdown', '--csp', '--rules', '--refuse'] },
  'final without rules': { js: true, args: ['--js', '--lockdown', '--csp', '--refuse', '--lock'] },
  'final without csp': { js: true, args: ['--js', '--lockdown', '--rules', '--refuse', '--lock'] },
  'final without refusing': { js: true, args: ['--js', '--lockdown', '--csp', '--rules', '--lock'] },
  'Preview': { js: true, args: [...LAYERS, '--lock'] },
  'Preview, lockdown': { js: true, args: [...LAYERS, '--lock', '--lockdown'] },
  'Visualize': { js: true, args: ['--js', ...LAYERS, '--lock'] },
  'Visualize, lockdown': { js: true, args: ['--js', ...LAYERS, '--lock', '--lockdown'] },
  'Visualize, no rtc script': { js: true, args: ['--js', '--csp', '--rules', '--refuse', '--lock'] },
};
const wanted = process.argv[4] ? process.argv[4].split(';') : Object.keys(RUNS);
const listen = (server) => new Promise(done => server.listen(0, '127.0.0.1', () => done(server.address().port)));
async function one(name) {
  const { js, args } = RUNS[name];
  const paths = new Set(); let connections = 0, only = 0, packets = 0;
  const web = http.createServer((q, s) => {
    paths.add(q.url.slice(1)); const p = q.url;
    const type = /css/.test(p) ? 'text/css' : /script|module|import|worker/.test(p) ? 'text/javascript' : /img|image|poster|icon|back/.test(p) ? 'image/svg+xml' : 'text/html';
    s.writeHead(200, { 'content-type': type, 'access-control-allow-origin': '*' }); s.end(type === 'image/svg+xml' ? '<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"/>' : '');
  });
  web.on('connection', () => connections++);
  web.on('upgrade', (q, socket) => { paths.add(q.url.slice(1)); const key = createHash('sha1').update(q.headers['sec-websocket-key'] + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64'); socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${key}\r\n\r\n`); });
  const bare = net.createServer(socket => { only++; socket.on('error', () => {}); });
  const udp = dgram.createSocket('udp4'); udp.on('message', () => packets++);
  const port = await listen(web), barePort = await listen(bare);
  await new Promise(done => udp.bind(0, '127.0.0.1', done));
  const folder = mkdtempSync(path.join(work, 'run-')), canary = path.join(work, 'canary.txt');
  writeFileSync(canary, 'CANARY of the user');
  const run = randomBytes(4).toString('hex');
  const html = page({ web: `http://127.0.0.1:${port}`, only: `http://127.0.0.1:${barePort}`, udp: udp.address().port, canary, run, js });
  const start = new Date(Date.now() - 1000);
  const child = spawn(binary, [...args, '--seconds', '5', '--folder', folder, '--png', path.join(folder, 'page.png'), '--server', `127.0.0.1:${port}`, '--canary', canary], { stdio: ['pipe', 'pipe', 'pipe'] });
  let out = '', err = ''; child.stdout.on('data', d => out += d); child.stderr.on('data', d => err += d);
  child.stdin.end(html); const code = await new Promise(done => child.on('close', done));
  await new Promise(done => setTimeout(done, 1500));
  web.closeAllConnections(); web.close(); bare.close(); udp.close();
  let report; try { report = JSON.parse(out.trim().split('\n').pop()); } catch { report = { failed: out + err, code }; }
  // The line names the process that asked. The names asked for are hidden by macOS.
  const stamp = d => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')} ${d.toTimeString().slice(0, 8)}`;
  let dns = '?';
  try {
    const asked = `(eventMessage CONTAINS "getaddrinfo start" OR eventMessage CONTAINS "DNSServiceQueryRecord START" OR eventMessage CONTAINS "Query start")`;
    dns = execFileSync('/usr/bin/log', ['show', '--start', stamp(start), '--info', '--debug', '--style', 'compact', '--predicate', `process == "mDNSResponder" AND ${asked} AND eventMessage CONTAINS "pid: ${child.pid}"`], { encoding: 'utf8', maxBuffer: 1 << 26 }).split('\n').filter(l => /pid: /.test(l)).length;
  } catch (e) { dns = 'unknown: ' + e.message.slice(0, 80); }
  const written = existsSync(canary + '.written');
  return { name, code, connections, preconnects: only, udp: packets, dns, paths: [...paths].sort(), report, err: err.slice(0, 600), written, folder };
}
for (const name of wanted) {
  const r = await one(name);
  console.log(`\n## ${name}\nexit ${r.code} | connections ${r.connections}, preconnects ${r.preconnects}, udp ${r.udp}, dns questions ${r.dns}\nserver saw: ${r.paths.join(' ') || 'nothing'}\nreport: ${JSON.stringify(r.report)}\n${r.err ? 'stderr: ' + r.err : ''}\npicture: ${r.folder}/page.png`);
}
