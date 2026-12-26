// Compares the two records. Ids, ports, tokens and boundaries are replaced.
const fs = require('node:fs'), path = require('node:path');
const [a, b] = [process.argv[2] || 'golden-node.json', process.argv[3] || 'golden-host.json'];
const load = (n) => {
  let t = fs.readFileSync(path.join(__dirname, '../results', n), 'utf8');
  const doc = JSON.parse(t);
  const port = (doc.collectionVariables.find((g) => g.key === 'p') || doc.globals.find((g) => g.key === 'port')).value;
  t = t.replaceAll(port, 'PORT').replace(/[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}/g, 'UUID').replace(/-{26}\d{24}/g, 'BOUNDARY');
  const r = JSON.parse(t);
  for (const e of r.events) { delete e.shown; if (e.t === 'item' && e.visualizer) e.visualizer = 'set'; if (e.t === 'assertion') e.list.forEach((x) => { x.async ??= undefined; }); }
  for (const k of ['environment', 'globals', 'collectionVariables']) r[k] = r[k].map(({ key, value, disabled }) => ({ key, value, disabled }));
  return r;
};
const x = load(a), y = load(b);
const canon = (v) => JSON.stringify(v, (k, v) => (v && typeof v === 'object' && !Array.isArray(v) ? Object.fromEntries(Object.entries(v).sort(([p], [q]) => (p < q ? -1 : 1))) : v));
let bad = 0;
const compare = (what, p, q) => {
  const n = Math.max(p.length, q.length);
  let same = 0;
  for (let i = 0; i < n; i++) {
    if (canon(p[i]) === canon(q[i])) { same++; continue; }
    if (bad++ < 40) console.log(`${what}[${i}]\n  runtime: ${canon(p[i])}\n  ours   : ${canon(q[i])}`);
  }
  console.log(`${what}: ${same}/${n} equal`);
};
for (const t of ['beforeItem', 'beforeScript', 'script', 'console', 'assertion', 'exception', 'request', 'item']) compare('events ' + t, x.events.filter((e) => e.t === t), y.events.filter((e) => e.t === t));
compare('all events in order', x.events.map((e) => [e.t, e.script ?? e.item]), y.events.filter((e) => e.t !== 'notice').map((e) => [e.t, e.script ?? e.item]));
for (const k of ['environment', 'globals', 'collectionVariables', 'sent']) compare(k, x[k], y[k]);
console.log(bad ? `${bad} differences` : 'no differences');
