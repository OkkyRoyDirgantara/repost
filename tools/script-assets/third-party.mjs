// Writes bins/script-host/THIRD-PARTY.md: what is inside of the program, with licences.
//
//   node third-party.mjs <folder of postman-sandbox 6.9.0 with all of its packages>
//
// The sandbox comes as one minified file that names no packages. So this makes that file again
// from its source and stops if the result is another one than the one in script-host.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import { bundle } from './codegen/bundle.mjs';

const here = import.meta.dirname;
const host = process.env.HOST ?? path.join(here, '../../bins/script-host');
const sandbox = path.resolve(process.argv[2]);
const json = (file) => JSON.parse(readFileSync(file, 'utf8'));

/** The nearest package above a file. Some have inner package.json files without a name. */
function packageOf (file) {
  for (let dir = path.dirname(file); dir !== path.dirname(dir); dir = path.dirname(dir)) {
    const manifest = path.join(dir, 'package.json');
    if (existsSync(manifest) && json(manifest).version) return dir;
  }
  throw new Error(`no package for ${file}`);
}

async function sandboxPackages () {
  const require = createRequire(path.join(sandbox, 'index.js'));
  const made = require('./lib/bundle').load({
    compress: true,
    preferBrowserResolver: true,
    ...require('./lib/environment'),
    bundler: { ...require('./lib/environment').bundler, browserField: true }
  });
  const files = new Set();
  made.bundler.on('dep', ({ file }) => files.add(file));
  const code = await new Promise((resolve, reject) => {
    made.compile((error, code) => error ? reject(error) : resolve(code));
  });
  if (code !== readFileSync(path.join(host, 'assets/bootcode.browser.js'), 'utf8')) {
    throw new Error('this source makes another sandbox than the one in script-host');
  }
  return [...new Set([...files].map(packageOf))];
}

// Where the manifest says nothing or something unusual. The files with the licences are clear.
const LICENCES = { 'domutils': 'BSD-2-Clause', 'css-select': 'BSD-2-Clause', 'tv4': 'Public Domain' };

/** Old manifests have a list of `{ type, url }` in place of a name. */
const names = (given) => [given].flat().map((one) => one.type ?? one).join(' or ');

function describe (dir) {
  const { name, version, license, licenses, repository, author } = json(path.join(dir, 'package.json'));
  const source = (repository?.url ?? repository ?? '')
    .replace(/^git\+/, '').replace(/^(git|http|ssh|git\+ssh):\/\/(git@)?/, 'https://')
    .replace(/^git@github.com:/, 'https://github.com/').replace(/\.git$/, '')
    .replace(/^([\w-]+\/[\w.-]+)$/, 'https://github.com/$1');
  const file = readdirSync(dir).find((f) => /^(licen[cs]e|copying)/i.test(f));
  const readme = readdirSync(dir).find((f) => /^readme/i.test(f));
  let text = file && readFileSync(path.join(dir, file), 'utf8');
  if (!text && readme) {
    // Some have the licence only there.
    const found = /\n#*\s*(?:the )?(?:mit )?licen[cs]e[\s\S]*/i.exec(readFileSync(path.join(dir, readme), 'utf8'));
    if (/permission is hereby granted/i.test(found?.[0] ?? '')) text = found[0].replace(/^\n.*\n[=-]*/, '');
  }
  return {
    name,
    version,
    licence: LICENCES[name] ?? names(license ?? licenses),
    source,
    author: author?.name ?? author ?? '',
    text
  };
}

const list = (dirs) => {
  const all = dirs.map(describe).sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version));
  return all.filter((p, i) => !i || all[i - 1].name !== p.name || all[i - 1].version !== p.version);
};

const sandboxList = list(await sandboxPackages());
const sugar = readFileSync(path.join(sandbox, 'lib/vendor/sugar.js'), 'utf8');
if (!sugar.includes('Copyright (c) 2013 Andrew Plummer')) throw new Error('another sugar.js');
sandboxList.push({
  name: 'sugar',
  version: '("vedge", 2013)',
  licence: 'MIT',
  source: 'https://github.com/andrewplummer/Sugar',
  author: 'Copyright (c) 2013 Andrew Plummer'
});

const bridgeList = list([path.join(here, 'node_modules/uvm'), path.join(here, 'node_modules/flatted')]);
const handlebarsFile = 'dist/handlebars.js';
const handlebars = readFileSync(path.join(host, 'src/js/handlebars.js'));
if (!handlebars.equals(readFileSync(path.join(here, 'node_modules/handlebars', handlebarsFile)))) {
  throw new Error('src/js/handlebars.js is not the file of the npm package');
}
const handlebarsList = list([path.join(here, 'node_modules/handlebars')]);
const codegenList = list((await bundle()).packages.map((name) => path.join(here, 'node_modules', name)));
codegenList.push({
  name: 'Node.js',
  version: '(rules of `url.parse`)',
  licence: 'MIT',
  source: 'https://github.com/nodejs/node',
  author: 'Copyright Joyent, Inc. and other Node contributors',
  note: 'written again in `codegen/url.js`'
});

// The C code comes with a crate.
const manifest = process.env.MANIFEST ?? path.join(here, '../../Cargo.toml');
const crates = JSON.parse(execFileSync('cargo',
  ['metadata', '--offline', '--format-version', '1', '--filter-platform', 'aarch64-apple-darwin', '--manifest-path', manifest],
  { maxBuffer: 1 << 28 })).packages;
const crate = (name) => crates.find((c) => c.name === name);
const crateDir = (name) => path.dirname(crate(name).manifest_path);
const quickjs = path.join(crateDir('rquickjs-sys'), 'quickjs');
const header = readFileSync(path.join(quickjs, 'quickjs.h'), 'utf8');
const part = (name) => new RegExp(`QJS_VERSION_${name} (\\d+)`).exec(header)[1];
const cList = [{
  name: 'QuickJS-ng',
  version: ['MAJOR', 'MINOR', 'PATCH'].map(part).join('.'),
  licence: 'MIT',
  source: 'https://github.com/quickjs-ng/quickjs',
  text: readFileSync(path.join(quickjs, 'LICENSE'), 'utf8')
}, {
  name: 'Unicode Character Database',
  version: '(tables in `libunicode-table.h` of QuickJS-ng)',
  licence: 'Unicode-3.0',
  source: 'https://www.unicode.org/ucd/',
  text: readFileSync(path.join(crateDir('unicode-ident'), 'LICENSE-UNICODE'), 'utf8')
}];

const table = (rows) => ['| Name | Version | Licence | Source |', '|---|---|---|---|',
  ...rows.map((p) => `| ${p.name} | ${p.version} | ${p.licence} | ${p.source} |`)].join('\n');

// Packages with the same text share it. Only the lines with the names differ.
const isCopyright = (line) => /^\W*(copyright\b(?! (notice|holder|owner|and |law|license))|\(c\) )/i.test(line);
const groups = new Map();
const everything = [...sandboxList, ...bridgeList, ...handlebarsList, ...codegenList, ...cList];
const plain = (text) => text.toLowerCase().replace(/[^a-z0-9]+/g, ' ')
  .replace(/^( ?the)?( ?(mit|isc|bsd) (style )?licen[cs]e( mit)?)+/, '').trim();
const missing = [];
for (const p of everything) {
  if (!p.text) { missing.push(p); continue; }
  const lines = p.text.replaceAll('\r', '').split('\n');
  const isApache = p.licence === 'Apache-2.0' && lines.length > 100;
  const names = isApache ? [] : lines.filter(isCopyright).map((l) => l.replace(/^[\s*#>-]+/, '').trim());
  const body = isApache ? lines : lines.filter((l) => !isCopyright(l));
  const key = isApache ? 'apache' : plain(body.join('\n'));
  if (!groups.has(key)) groups.set(key, { body: body.join('\n').trim(), users: new Map() });
  groups.get(key).users.set(`${p.name} ${p.version}`, names);
}
const biggest = (licence) => [...groups.values()]
  .filter((g) => everything.some((p) => p.licence === licence && g.users.has(`${p.name} ${p.version}`)))
  .sort((a, b) => b.users.size - a.users.size)[0];
for (const p of missing) {
  const licence = p.licence.includes('MIT') ? 'MIT' : p.licence;
  const group = biggest(licence);
  if (!group) throw new Error(`no text of ${p.licence} for ${p.name}`);
  const who = p.author.replace(/\s*<[^>]*>/, '').replace(/\s*\(http[^)]*\)/, '');
  group.users.set(`${p.name} ${p.version}`, [`${who || 'its authors'} (${p.note ?? 'the package has no licence file'})`]);
}
const notices = [...groups.values()].sort((a, b) => b.users.size - a.users.size).map(({ body, users }) =>
  [...users].map(([name, names]) => `- ${name}${names.length ? ': ' : ''}${names.join('; ')}`).join('\n') +
  '\n\n```text\n' + body.replaceAll('```', "'''") + '\n```').join('\n\n');

const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex');
const sums = readFileSync(path.join(host, 'assets/SHA256SUMS'), 'utf8').trim();
for (const line of sums.split('\n')) {
  const [sum, name] = line.split('  ');
  const real = sha256(readFileSync(path.join(host, 'assets', name)));
  if (real !== sum) throw new Error(`${name} is not the file in SHA256SUMS`);
}

writeFileSync(path.join(host, 'THIRD-PARTY.md'), `# Third-party software in script-host

Made by \`tools/script-assets/third-party.mjs\`. Do not edit: make it again after a change of the
embedded files or of QuickJS. A test compares the hashes and the versions.

The JavaScript is embedded in the program as bytecode, made from these files:

\`\`\`text
${sums}
${sha256(handlebars)}  handlebars.js
\`\`\`

The Rust crates are not in this list. \`cargo tree -p script-host -e normal -f "{p} {l} {r}"\`
prints them. The program uses three libraries of macOS that are not part of it: libSystem,
libsandbox and libiconv.

## C code

Built into the program by the crate rquickjs-sys ${crate('rquickjs-sys').version} (MIT).

${table(cList)}

## JavaScript: the sandbox for scripts (bootcode.browser.js)

Unchanged from the npm package postman-sandbox. The file holds the ${sandboxList.length} packages below.

${table(sandboxList)}

\`psl\` holds a copy of the Public Suffix List, which has a licence of its own: Mozilla Public
License 2.0 (https://mozilla.org/MPL/2.0/). Its source is at https://publicsuffix.org/list/ and
https://github.com/publicsuffix/list.

## JavaScript: messages between the program and the sandbox (uvm-bridge-client.js)

Unchanged from the npm package uvm.

${table(bridgeList)}

## JavaScript: templates of the visualizer (handlebars.js)

\`${handlebarsFile}\` of the npm package, unchanged.

${table(handlebarsList)}

## JavaScript: code snippets (codegen.js)

**postman-code-generators is changed.** The changes are in
\`tools/script-assets/codegen/patches.mjs\`, each with its reason. The other packages are unchanged.

${table(codegenList)}

## Licence texts

${notices}
`);
console.log(sandboxList.length, bridgeList.length, codegenList.length, 'packages,', groups.size, 'texts; without a file:',
  missing.map((p) => `${p.name} (${p.licence})`).join(', '));
