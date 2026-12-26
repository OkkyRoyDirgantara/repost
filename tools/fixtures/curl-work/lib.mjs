import net from 'node:net'; import fs from 'node:fs'; import path from 'node:path';
import { spawn } from 'node:child_process';

// ---- raw HTTP recorder on 127.0.0.1 -------------------------------------------------------
let seen = [], digest = false;
function parse(buf) {
  const end = buf.indexOf('\r\n\r\n'); if (end < 0) return null;
  const lines = buf.subarray(0, end).toString('latin1').split('\r\n');
  const [, method, target, version] = lines[0].match(/^(.*?) (.*) HTTP\/(\S+)$/) || [];
  const headers = lines.slice(1).map(l => { const i = l.indexOf(':'); return [Buffer.from(l.slice(0, i), 'latin1').toString(), Buffer.from(l.slice(i + 1).trim(), 'latin1').toString()]; });
  const get = n => headers.find(h => h[0].toLowerCase() === n)?.[1];
  let at = end + 4, body;
  if ((get('transfer-encoding') || '').includes('chunked')) {
    const parts = [];
    for (;;) {
      const e = buf.indexOf('\r\n', at); if (e < 0) return null;
      const n = parseInt(buf.subarray(at, e).toString(), 16);
      if (buf.length < e + 2 + n + 2) return null;
      parts.push(buf.subarray(e + 2, e + 2 + n)); at = e + 2 + n + 2;
      if (n === 0) break;
    }
    body = Buffer.concat(parts);
  } else {
    const n = Number(get('content-length') || 0);
    if (buf.length < at + n) return { wait: get('expect') };
    body = buf.subarray(at, at + n); at += n;
  }
  return { request: { method, target, version, headers, body }, used: at };
}
const server = net.createServer(s => {
  let buf = Buffer.alloc(0), continued = false;
  s.on('error', () => {});
  s.on('data', d => {
    buf = Buffer.concat([buf, d]);
    for (;;) {
      const r = parse(buf); if (!r) return;
      if (r.wait) { if (!continued) { continued = true; s.write('HTTP/1.1 100 Continue\r\n\r\n'); } return; }
      if (!r.request) return;
      buf = buf.subarray(r.used); continued = false; seen.push(r.request);
      const authorized = r.request.headers.some(h => h[0].toLowerCase() === 'authorization');
      if (digest && !authorized)
        s.write('HTTP/1.1 401 No\r\nWWW-Authenticate: Digest realm="r", nonce="n", qop="auth"\r\nContent-Length: 0\r\n\r\n');
      else s.write('HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n');
    }
  });
});
export const listen = () => new Promise(r => server.listen(0, '127.0.0.1', () => r(server.address().port)));
export const close = () => server.close();

// ---- processes in a box: no network but localhost, writes only in the work folder ----------
export const work = fs.realpathSync(process.argv[2]);
const profile = `(version 1)(allow default)(deny network*)(allow network* (remote ip "localhost:*"))
(deny file-write*)(allow file-write* (subpath "${work}"))(allow file-write* (literal "/dev/null"))`;
export function run(cmd, args, { env = {}, input = null, cwd = work } = {}) {
  return new Promise(resolve => {
    const p = spawn('/usr/bin/sandbox-exec', ['-p', profile, cmd, ...args], { env, cwd, stdio: [input === null ? 'ignore' : 'pipe', 'pipe', 'pipe'] });
    const out = [], err = [];
    p.stdout.on('data', d => out.push(d)); p.stderr.on('data', d => err.push(d));
    p.on('close', code => resolve({ code, out: Buffer.concat(out), err: Buffer.concat(err).toString() }));
    if (input !== null) p.stdin.end(input);
  });
}

/// The words after `curl`, split by a real shell. Variables keep their name as value.
export async function shellWords(text) {
  const env = { LC_ALL: 'en_US.UTF-8', PATH: '/nonexistent' };
  for (const m of text.matchAll(/\$\{?([A-Za-z_][A-Za-z0-9_]*)/g)) env[m[1]] = m[0].includes('{') ? `\${${m[1]}}` : `$${m[1]}`;
  const zsh = /\\u|\\U/.test(text);
  const dump = `curl() { printf '%s\\0' "$@" > words.out; if [ ! -t 0 ]; then while IFS= read -r l; do printf '%s\\n' "$l"; done > stdin.out; fi; exit 0; }\n`;
  for (const f of ['words.out', 'stdin.out']) fs.rmSync(path.join(work, f), { force: true });
  const setup = zsh ? 'setopt no_glob no_equals sh_word_split interactive_comments no_bang_hist\n' : 'set -f; set +B; set +H\n';
  const r = await run(zsh ? '/bin/zsh' : '/bin/bash', zsh ? ['-f', '-c', setup + dump + text] : ['--norc', '--noprofile', '-c', setup + dump + text], { env });
  const file = path.join(work, 'words.out');
  if (!fs.existsSync(file)) return { error: r.err.trim() };
  const raw = fs.readFileSync(file);
  const words = raw.length ? raw.subarray(0, raw.length - 1).toString('latin1').split('\0').map(w => Buffer.from(w, 'latin1')) : [];
  const stdin = fs.existsSync(path.join(work, 'stdin.out')) ? fs.readFileSync(path.join(work, 'stdin.out')) : null;
  return { words, stdin: stdin?.length ? stdin : null };
}

/// Sends the request of a command with the curl of this Mac to the recorder.
export async function send(words, port, stdin) {
  const args = words.map(w => w.toString());
  const valueOf = new Set(['-d', '--data', '--data-raw', '--data-binary', '--data-urlencode', '-H', '--header', '-e', '--referer']);
  for (let i = 0; i < args.length; i++) {
    if (!valueOf.has(args[i - 1])) args[i] = args[i].replace(/^(--url=)?https:\/\//, '$1http://');
    // Files that the command names exist here with their own path as content.
    const m = args[i].match(/^(@|[^=@]*=[@<]|[^=@]+@)("[^"]*"|[^;,]+)(.*)$/s);
    const uses = ['-d', '--data', '--data-binary', '--data-urlencode', '--json', '-F', '--form', '--url-query'].includes(args[i - 1]);
    const file = (p) => { const rel = p.replace(/^\/+/, 'abs/'); const f = path.join(work, rel); fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, `FILE:${p}`); return rel; };
    if (uses && m && !m[1].includes(' ') && m[2] !== '-' && !/^["]?-$/.test(m[2])) {
      const q = m[2].match(/^"(.*)"$/s);
      args[i] = m[1] + (q ? `"${file(q[1])}"` : file(m[2])) + m[3].replace(/^,([^;,]+)/, (_, p) => ',' + file(p));
    }
    if (['-T', '--upload-file'].includes(args[i - 1]) && args[i] && !['-', '.'].includes(args[i])) args[i] = file(args[i]);
  }
  seen = []; digest = args.includes('--digest');
  const r = await run('/usr/bin/curl', ['-q', '-sS', '-m', '5', '--noproxy', '*', '--connect-to', `::127.0.0.1:${port}`, ...args], { env: { HOME: work, LC_ALL: 'en_US.UTF-8' }, input: stdin });
  const last = seen.at(-1);
  if (!last) return { error: (r.err.trim().split('\n')[0] || `exit ${r.code}`).replace(work, '') };
  return wire(last, seen.length);
}

function wire(r) {
  const drop = new Set(['content-length', 'expect']);
  const headers = r.headers.filter(([k, v]) => !drop.has(k.toLowerCase()) && !(k === 'User-Agent' && v === 'curl/8.7.1') && !(k === 'Accept' && v === '*/*'));
  const host = r.headers.find(h => h[0].toLowerCase() === 'host')?.[1];
  const type = r.headers.find(h => h[0].toLowerCase() === 'content-type')?.[1] || '';
  const out = { method: r.method, target: r.target, version: r.version, host, headers: headers.filter(h => h[0].toLowerCase() !== 'host') };
  const b = type.match(/; boundary=(-{24}\w{22})$/);
  if (b) {
    out.parts = [];
    for (const p of r.body.toString('utf8').split(`--${b[1]}`).slice(1, -1)) {
      const [head, ...rest] = p.replace(/^\r\n/, '').split('\r\n\r\n');
      const content = rest.join('\r\n\r\n').replace(/\r\n$/, '');
      const get = n => head.match(new RegExp(`[; ]${n}="((?:[^"\\\\]|\\\\.)*)"`))?.[1]?.replace(/\\(.)/g, '$1').replace(/%22/g, '"') ?? null;
      out.parts.push({ name: get('name'), filename: get('filename'), type: head.match(/^Content-Type: (.*)$/m)?.[1]?.trim() ?? null, content });
    }
    out.headers = out.headers.map(h => h[0].toLowerCase() === 'content-type' ? [h[0], h[1].slice(0, -b[0].length)] : h);
  } else out.body = r.body.toString('utf8');
  return out;
}
