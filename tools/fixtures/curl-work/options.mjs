// Prints the option table: from curl's own manual pages, checked against its source table.
import fs from 'node:fs'; import path from 'node:path';
const src = process.argv[2], out = [];
for (const f of fs.readdirSync(path.join(src, 'docs/cmdline-opts'))) {
  if (!f.endsWith('.md') || f.startsWith('_')) continue;
  const head = fs.readFileSync(path.join(src, 'docs/cmdline-opts', f), 'utf8').split('\n---')[0];
  const get = k => (head.match(new RegExp(`^${k}: *(.*)$`, 'm')) || [])[1]?.trim();
  if (!get('Long')) continue;
  out.push({ long: get('Long'), short: get('Short') || null, arg: Boolean(get('Arg')) });
}
out.sort((a, b) => (a.long < b.long ? -1 : 1));
const table = new Map();
const c = fs.readFileSync(path.join(src, 'src/tool_getparam.c'), 'utf8').split('aliases[] = {')[1].split('\n};')[0];
for (const m of c.matchAll(/\{"([^"]+)",\s*([A-Z_|]+),\s*'(.)'/g)) table.set(m[1], { flags: m[2].split('|'), short: m[3] === ' ' ? null : m[3] });
for (const o of out) {
  const n = o.long.replace(/^no-/, ''); const t = table.get(o.long) || table.get(n);
  if (!t) { console.error('not in table', o); continue; }
  const arg = /ARG_(STRG|FILE|SECS|UNUM)/.test(t.flags.join('|'));
  if (arg !== o.arg || t.short !== o.short) console.error('differs', o, t);
}
const docs = new Set(out.map(o => o.long.replace(/^no-/, '')));
for (const [n, t] of table) if (!docs.has(n)) console.error('only in table', n, t.flags.join('|'), t.short);
if (process.argv[3] === 'rust') {
  for (const [n, t] of table) {
    const f = t.flags;
    const kind = /ARG_(STRG|FILE|SECS|UNUM)/.test(f.join('|')) ? 'Value' : f.includes('ARG_BOOL') ? (f.includes('ARG_NO') ? 'Off' : 'Bool') : 'Flag';
    console.log(`${n} ${t.short ?? '-'} ${kind}`);
  }
} else console.log(JSON.stringify(out));
