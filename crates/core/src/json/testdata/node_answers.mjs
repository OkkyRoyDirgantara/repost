// The reference for json/tests/suite.rs: JSON.parse after the BOM handling of liquid-json 0.3.1,
// which is what Newman and the Postman app use to read a collection file.
// Usage: node node_answers.mjs CASES.bin PATH/TO/liquid-json/lib/bomb.js > node_answers.txt
import fs from 'node:fs';
import { createRequire } from 'node:module';

const [casesPath, bombPath] = process.argv.slice(2);
const bomb = createRequire(import.meta.url)(bombPath);
const read = (buffer) => JSON.parse(bomb.trim(buffer.toString('utf8')));

const f64 = new DataView(new ArrayBuffer(8));
const hex = (s) => {
  let out = '';
  for (let i = 0; i < s.length; i++) out += s.charCodeAt(i).toString(16).padStart(4, '0');
  return out;
};
// What a program sees of the value: number as bits, text as UTF-16 units, keys sorted.
const canonical = (v) => {
  if (v === null) return 'n';
  if (v === true) return 't';
  if (v === false) return 'f';
  if (typeof v === 'number') {
    f64.setFloat64(0, v);
    return 'd' + f64.getBigUint64(0).toString(16).padStart(16, '0');
  }
  if (typeof v === 'string') return `s${hex(v)};`;
  if (Array.isArray(v)) return '[' + v.map(canonical).join('') + ']';
  return '{' + Object.keys(v).map((k) => [hex(k), k]).sort((a, b) => (a[0] < b[0] ? -1 : 1))
    .map(([h, k]) => h + ':' + canonical(v[k])).join('') + '}';
};
const fnv = (text) => {
  let hash = 0xcbf29ce484222325n;
  for (let i = 0; i < text.length; i++) {
    hash = ((hash ^ BigInt(text.charCodeAt(i))) * 0x100000001b3n) & 0xffffffffffffffffn;
  }
  return hash.toString(16).padStart(16, '0');
};

const file = fs.readFileSync(casesPath);
const answers = [];
for (let at = 0; at < file.length;) {
  const length = file.readUInt32LE(at);
  const part = file.subarray(at + 4, at + 4 + length);
  at += 4 + length;
  let answer;
  try { answer = fnv(canonical(read(part))); } catch { answer = 'refused'; }
  answers.push(answer);
}
process.stdout.write(answers.join('\n') + '\n');
