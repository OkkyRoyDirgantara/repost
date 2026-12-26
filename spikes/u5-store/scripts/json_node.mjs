// The reference: JSON.parse after the BOM handling of liquid-json 0.3.1, which newman uses.
// Usage: node json_node.mjs cases | layout    (paths are fixed inside the spike folder)
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
const root = path.resolve(import.meta.dirname, '..');
const bomb = createRequire(import.meta.url)(path.join(root, 'corpus/node/liquid-json/lib/bomb.js'));
const read = (buffer) => JSON.parse(bomb.trim(buffer.toString('utf8')));

const f64 = new DataView(new ArrayBuffer(8));
const hex = (s) => { let o = ''; for (let i = 0; i < s.length; i++) o += s.charCodeAt(i).toString(16).padStart(4, '0'); return o; };
const canonical = (v) => {
  if (v === null) return 'n';
  if (v === true) return 't';
  if (v === false) return 'f';
  if (typeof v === 'number') { f64.setFloat64(0, v); return 'd' + f64.getBigUint64(0).toString(16).padStart(16, '0'); }
  if (typeof v === 'string') return `s${hex(v)};`;
  if (Array.isArray(v)) return '[' + v.map(canonical).join('') + ']';
  return '{' + Object.keys(v).map((k) => [hex(k), k]).sort((a, b) => (a[0] < b[0] ? -1 : 1)).map(([h, k]) => h + ':' + canonical(v[k])).join('') + '}';
};

if (process.argv[2] === 'cases') {
  const file = fs.readFileSync(path.join(root, 'out/cases.bin'));
  const answers = [];
  for (let at = 0; at < file.length;) {
    const len = file.readUInt32LE(at);
    const part = file.subarray(at + 4, at + 4 + len);
    at += 4 + len;
    let answer;
    try { answer = canonical(read(part)); } catch { answer = 'refused'; }
    answers.push(answer);
  }
  fs.writeFileSync(path.join(root, 'out/answers.txt'), answers.join('\n') + '\n');
  console.log(answers.length, 'answers from Node', process.version);
} else {
  // Our tab layout must be byte-equal to JSON.stringify(value, null, '\t'), except where we keep more.
  let same = 0; const other = [];
  for (const line of fs.readFileSync(path.join(root, 'out/tab/index.tsv'), 'utf8').trim().split('\n')) {
    const [n, source] = line.split('\t');
    const buffer = fs.readFileSync(source);
    let value; try { value = read(buffer); } catch { other.push(`${path.basename(source)}: Node refuses (UTF-16)`); continue; }
    const ours = fs.readFileSync(path.join(root, `out/tab/${n}.json`), 'utf8');
    if (ours === JSON.stringify(value, null, '\t')) same++;
    else {
      const a = ours.split('\n'), b = JSON.stringify(value, null, '\t').split('\n');
      const i = a.findIndex((l, i) => l !== b[i]);
      other.push(`${path.relative(root, source)}: ours ${JSON.stringify(a[i]?.trim().slice(0, 80))} node ${JSON.stringify(b[i]?.trim().slice(0, 80))}`);
    }
  }
  console.log('byte-equal to JSON.stringify:', same); other.forEach((o) => console.log('  ', o));
}
