// Answers of the original generators in Node, for the tests of script-host.
//
//   npm run reference -- [--show <count>] [--corpus <folder with collections>]
//
// One line for each generator and request, one hash for each set of options. `a/b` stands for a
// snippet that a patch changes on purpose: `a` is the original and `b` the patched one. Both run
// in Node here, so script-host is always compared with another JavaScript engine.
import { createHash } from 'node:crypto';
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import vm from 'node:vm';
import { parseArgs } from 'node:util';
import { bundle } from './codegen/bundle.mjs';

const require = createRequire(import.meta.url);
const { Request } = require('postman-collection');
const { values: args } = parseArgs({ options: { show: { type: 'string' }, corpus: { type: 'string' } } });
const data = process.env.DATA ?? path.join(import.meta.dirname, '../../bins/script-host/tests/snippets_data');
console.warn = () => {};
const folders = {
  'curl/cURL': 'curl',
  'javascript/Fetch': 'js-fetch',
  'nodejs/Axios': 'nodejs-axios',
  'python/Requests': 'python-requests',
  'go/Native': 'golang',
  'java/OkHttp': 'java-okhttp',
  'java/Unirest': 'java-unirest',
  'php/cURL': 'php-curl',
  'php/Guzzle': 'php-guzzle',
  'csharp/HttpClient': 'csharp-httpclient',
  'csharp/RestSharp': 'csharp-restsharp'
};

const world = vm.createContext({ URL, URLSearchParams, TextEncoder, TextDecoder, console, crypto });
vm.runInContext((await bundle()).code.toString(), world);

const hash = (text) => createHash('sha256').update(text).digest('hex').slice(0, 12);
const count = { snippets: 0, patched: 0, errors: 0 };
let show = Number(args.show ?? 0);
const shown = new Set();

/** An answer, or `!` and the text of the error. */
function attempt (work) {
  try { return work(); }
  catch (error) { return `!${error.message ?? error}`; }
}

function original (id, request, options) {
  const generator = require(`postman-code-generators/codegens/${folders[id]}`);
  let answer;
  generator.convert(new Request(structuredClone(request)), options ?? {}, (error, snippet) => {
    if (error) throw error;
    answer = snippet;
  });
  return answer;
}

function compare (id, name, request, options) {
  const a = attempt(() => original(id, request, options));
  const b = attempt(() => world.codegen.convert(id, request, options));
  const write = (text) => (text.startsWith('!') ? `!${hash(text.slice(1))}` : hash(text));
  count.snippets++;
  if (a.startsWith('!')) count.errors++;
  if (a === b) return write(a);
  count.patched++;
  // The first change of a request in each language.
  if (!shown.has(id + name) && show-- > 0) {
    shown.add(id + name);
    let i = 0;
    while (a[i] === b[i]) i++;
    console.log(`${id} ${name} ${JSON.stringify(options)}`);
    for (const text of [a, b]) console.log(`   ${JSON.stringify(text.slice(Math.max(0, i - 40), i + 90))}`);
  }
  return `${write(a)}/${write(b)}`;
}

function variants (options) {
  const base = Object.fromEntries(options.map((o) => [o.id, o.default]));
  const other = (o) => (o.type === 'boolean' ? [!o.default] : o.availableOptions ?? [7]);
  return [undefined, base, ...options.flatMap((o) => other(o).map((v) => ({ ...base, [o.id]: v })))];
}

const lines = [];
const examples = JSON.parse(readFileSync(path.join(data, 'examples.json')));
for (const id of Object.keys(folders)) {
  const options = require(`postman-code-generators/codegens/${folders[id]}`).getOptions();
  lines.push(`${id} #options: ${hash(JSON.stringify(options))}`);
  for (const [name, request] of Object.entries(examples)) {
    const answers = variants(options).map((v) => compare(id, name, request, v));
    lines.push(`${id} ${name}: ${answers.join(' ')}`);
  }
}
writeFileSync(path.join(data, 'answers.txt'), lines.join('\n') + '\n');
console.log(`${Object.keys(examples).length} examples`, count);

if (args.corpus) {
  Object.assign(count, { snippets: 0, patched: 0, errors: 0 });
  const rows = [];
  for (const file of readdirSync(args.corpus).filter((f) => f.endsWith('.json')).sort()) {
    const document = attempt(() => JSON.parse(readFileSync(path.join(args.corpus, file))));
    if (typeof document !== 'object' || document === null) continue;
    const found = [];
    const walk = (node) => {
      for (const item of (node.item ?? []).filter(Boolean)) {
        if (item.item) walk(item);
        else if (item.request) found.push(item.request);
      }
    };
    walk(document.collection ?? document);
    // Six requests of each file, spread over it.
    const take = Math.min(6, found.length);
    for (let k = 0; k < take; k++) {
      const request = found[Math.floor(k * found.length / take)];
      rows.push(Object.keys(folders).map((id) => {
        const options = require(`postman-code-generators/codegens/${folders[id]}`).getOptions();
        const base = Object.fromEntries(options.map((o) => [o.id, o.default]));
        return compare(id, `corpus ${rows.length}`, request, base);
      }).join(' '));
    }
  }
  writeFileSync(path.join(data, 'corpus.txt'), rows.join('\n') + '\n');
  console.log(`${rows.length} requests of the corpus`, count);
}
