// node exec.js '<script>' : runs one script in script-host and prints events.
const { HostClient, KIND } = require('./lib/host-client');
const Flatted = require('flatted'), Teleport = require('teleport-javascript');
const c = new HostClient({ initialize: {}, native: !process.env.NO_NATIVE });
const code = process.argv[2], listen = process.argv[3] || 'test';
let t;
c.on('frame', (k, p) => {
  if (k === KIND.Ready) {
    console.log('ready', p.toString());
    t = performance.now();
    c.send(KIND.Execute, JSON.stringify({ id: 'x1', timeoutMs: 10000, event: { listen, script: { exec: [code] } }, context: { request: { url: 'http://localhost/a?b=c', method: 'POST', header: [] }, response: { code: 200, header: [{ key: 'Content-Type', value: 'application/json' }], stream: { type: 'Base64', data: Buffer.from('{"a":1}').toString('base64') } } }, options: { timeout: 10000, cursor: {} } }));
    return;
  }
  if (k !== KIND.Event && k !== KIND.Console) { console.log(Object.keys(KIND).find((n) => KIND[n] === k), p.toString().slice(0, 1000)); return; }
  const [name, ...args] = Flatted.parse(p.toString());
  if (name === 'execution.console') console.log('console', args[1], ...Teleport.parse(args[2]));
  else if (name.startsWith('execution.result')) { console.log('result', (performance.now() - t).toFixed(1), 'ms', JSON.stringify(args).slice(0, 700)); c.child.stdin.end(); }
  else console.log(name, JSON.stringify(args).slice(0, 700));
});
c.on('close', (code, s) => console.log('exit', code, s));
