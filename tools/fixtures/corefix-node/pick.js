const fs = require('fs'), [,, u, v, dir] = process.argv;
const read = f => fs.readFileSync(f, 'utf8').split('\n').map(JSON.parse), lines = l => '[\n' + l.map(x => '  ' + JSON.stringify(x)).join(',\n') + '\n]\n';
const urls = [], pieces = [], texts = new Set(), keys = new Set();
for (const { skip_vars, piece, ...c } of read(u)) {
  if (urls.length < 350 && !skip_vars && c.url.length > 12 && c.url.length < 160 && !texts.has(c.url)) { texts.add(c.url); urls.push(c); }
  const k = piece.k ?? '', x = piece.v ?? '', id = JSON.stringify([piece.k, piece.v]);
  // A variable that opens in the key and closes in the value is a known difference.
  if (pieces.length < 300 && /[&#=]/.test(k + x) && !(/{{[^{}]*$/.test(k) && /^[^{}]*}}/.test(x)) && !keys.has(id)) { keys.add(id); pieces.push({ key: piece.k, value: piece.v, text: piece.t }); }
}
const several = c => ['local', 'data', 'environment', 'collection', 'globals'].some(s => (c[s] || []).some(r => (r[1].match(/{{/g) || []).length > 1));
const vars = read(v).filter(c => c.result !== c.text && several(c) && JSON.stringify(c).length < 700).slice(0, 350);
fs.writeFileSync(dir + '/url_parse_generated.json', lines(urls)); fs.writeFileSync(dir + '/query_unparse_generated.json', lines(pieces));
fs.writeFileSync(dir + '/vars_generated.json', '{"source":"postman-collection 5.3.1","cases":[\n' + vars.map(c => JSON.stringify(c)).join(',\n') + '\n]}\n');
console.log(urls.length, pieces.length, vars.length);
