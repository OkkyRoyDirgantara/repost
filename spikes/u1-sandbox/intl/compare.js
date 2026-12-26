const fs = require('node:fs'), path = require('node:path');
const load = (n) => JSON.parse(fs.readFileSync(path.join(__dirname, '../results', n)));
const a = load('intl-node.json'), b = load('intl-ferrijs.json');
// Narrow no-break spaces and other space characters look alike; count them apart.
const plain = (s) => s.replace(/[\u00a0\u202f\u2009]/g, ' ');
const sum = {}, diffs = [];
a.forEach(([kind, code, value], i) => {
  const s = (sum[kind] ??= { total: 0, equal: 0, spaces: 0, different: 0 });
  s.total++;
  if (value === b[i][2]) s.equal++;
  else if (plain(value) === plain(b[i][2])) s.spaces++;
  else { s.different++; diffs.push([code, value, b[i][2]]); }
});
console.table(sum);
const max = Number(process.argv[2] ?? 60);
for (const [c, x, y] of diffs.slice(0, max)) console.log(`${c}\n   node    ${x}\n   ferrijs ${y}`);
console.log(diffs.length, 'differences');
