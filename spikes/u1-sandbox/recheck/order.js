// order.js <node.json> <host.json>: only the event order and sent requests, against a second file.
const fs = require('fs');
const L = (f) => JSON.parse(fs.readFileSync(f)).events.filter((e) => e.t !== 'notice').map((e) => [e.t, e.script ?? e.item, e.t === 'console' ? e.text.slice(0, 90) : ''].join(' '));
const [a, b] = process.argv.slice(2).map(L);
let n = 0; for (let i = 0; i < Math.max(a.length, b.length); i++) if (a[i]?.split(' ').slice(0, 2).join() !== b[i]?.split(' ').slice(0, 2).join()) { n++; console.log(i, '\n  A', a[i], '\n  B', b[i]); }
console.log(n, 'order differences of', a.length);
