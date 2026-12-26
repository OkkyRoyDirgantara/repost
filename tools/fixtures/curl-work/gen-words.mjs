import fs from 'node:fs'; import { shellWords } from './lib.mjs';
let seed = 11; const next = n => (seed = (seed * 1103515245 + 12345) % 2147483648) % n;
const quoted = [`'a b'`, `'\\n "x" $y'`, `''`, `""`, `"x\\"y"`, `"a\\\\b"`, `"\\a\\n"`, `"it's"`, `"a\nb"`, `'a\nb'`, `"a\\\nb"`, `"\\$q \\\`"`, `"$'z'"`, `$'\\x41\\t\\''`, `$'\\101\\1018'`, `$'\\x414\\xg'`, `$'\\e\\a\\b\\f\\v\\r\\n'`, `$'\\q\\"\\\\'`, `$'a\nb'`, `$'"'`, `$"loc"`, `"#"`, `'^'`, `"%"`, `"!"`];
const plain = ['a', 'B', '-x', '--data', '=', 'a=b', '{a,b}', '*', '[1]', 'a#b', '%20', '^', '@f', ',', ':', 'a~', 'é', '日', '!', '\\ ', '\\"', "\\'", '\\\\', '\\n', '\\#', '\\$', '\\\n', '\\&', '\\|', '$', '$.', '$%'];
const blank = [' ', '  ', '\t', ' \\\n ', ' \\\n'];
const cases = [];
const add = async text => { const r = await shellWords(`curl ${text}`); cases.push(r.error ? { text, error: true } : { text, words: r.words.map(w => w.toString()) }); };
for (const q of [...quoted, ...plain]) await add(`x ${q} y`);
for (let i = 0; i < 260; i++) {
  let text = '';
  for (let k = 0, n = 2 + next(9); k < n; k++) { const set = [quoted, plain, blank][next(3)]; text += set[next(set.length)]; }
  await add(`x${blank[next(5)]}${text}`);
}
for (const t of [`'a`, `"a`, `$'a`, `"a\\"`, `$'a\\'`, `a "b" 'c`, `"a 'b'`, `'a\\'b'`]) await add(t);
for (const t of [`$'\\u00e9\\u65e5'`, `$'\\u41x'`, `$'\\U0001F600!'`, `$'\\u0021a'`]) await add(t);
const seen = new Set(); const unique = cases.filter(c => !seen.has(c.text) && seen.add(c.text));
fs.writeFileSync(process.argv[3], '[\n' + unique.map(c => JSON.stringify(c)).join(',\n') + '\n]\n');
console.log(unique.length, unique.filter(c => c.error).length);
