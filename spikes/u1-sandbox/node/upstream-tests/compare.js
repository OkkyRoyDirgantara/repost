// Compares unit results: host against headless Chrome (and Node).
const fs = require('node:fs'), path = require('node:path');
const load = (n) => { try { return new Map(JSON.parse(fs.readFileSync(path.join(__dirname, `../../results/unit-${n}.json`))).map((r) => [r.title, r])); } catch { return new Map(); } };
const host = load('host'), chrome = load('chrome'), node = load('node');
const count = (m) => { const c = {}; for (const r of m.values()) c[r.state] = (c[r.state] || 0) + 1; return c; };
console.log('host', count(host), 'chrome', count(chrome), 'node', count(node));
for (const [t, r] of host) {
  const c = chrome.get(t)?.state ?? 'absent', n = node.get(t)?.state ?? 'absent';
  if (r.state !== c) console.log(`- ${t}\n    host=${r.state} chrome=${c} node=${n}${r.error ? '\n    ' + r.error.split('\n')[0] : ''}`);
}
for (const t of chrome.keys()) if (!host.has(t)) console.log('- missing in host run:', t, chrome.get(t).state);
