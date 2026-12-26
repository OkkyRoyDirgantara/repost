const { HostClient, KIND } = require('./lib/host-client');
const Flatted = require('flatted');
const t0 = performance.now();
const c = new HostClient();
c.on('frame', (k, p) => {
  console.log((performance.now() - t0).toFixed(1), 'ms', Object.keys(KIND).find((n) => KIND[n] === k), p.toString().slice(0, 1500));
  if (k === KIND.Ready) { c.send(KIND.RawEvent, Flatted.stringify(['initialize', {}])); c.send(KIND.RawEvent, Flatted.stringify(['ping', 'packet-1'])); }
  if (p.includes('pong')) c.child.stdin.end();
});
c.on('close', (code, s) => console.log('exit', code, s));
