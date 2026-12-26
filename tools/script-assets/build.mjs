// Makes the embedded JavaScript again and compares it with the files in script-host.
// `--write` replaces the snippet bundle and the list of hashes that build.rs checks.
import { createHash } from 'node:crypto';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import { bundle } from './codegen/bundle.mjs';

const here = import.meta.dirname;
const require = createRequire(import.meta.url);
const assets = process.env.ASSETS ?? path.join(here, '../../bins/script-host/assets');
const write = process.argv.includes('--write');
const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex');

/** The package holds `module.exports=c=>c(null,"<JSON text>")`. It is read, not run. */
function bootcode () {
  const file = path.join(here, 'node_modules/postman-sandbox/.cache/bootcode.browser.js');
  const source = readFileSync(file, 'utf8');
  const start = 'module.exports=c=>c(null,';
  if (!source.startsWith(start)) throw new Error('the sandbox package has another form');
  return Buffer.from(JSON.parse(source.slice(start.length, source.lastIndexOf(')'))));
}

const codegen = await bundle();
const files = {
  'bootcode.browser.js': bootcode(),
  'codegen.js': codegen.code,
  'uvm-bridge-client.js': Buffer.from(require('uvm/lib/bridge-client')())
};

let sums = '';
let same = true;
for (const [name, made] of Object.entries(files)) {
  const file = path.join(assets, name);
  const equal = existsSync(file) && made.equals(readFileSync(file));
  if (!equal && write && name === 'codegen.js') writeFileSync(file, made);
  else if (!equal) same = false;
  sums += `${sha256(made)}  ${name}\n`;
  console.log(equal ? 'equal    ' : 'DIFFERENT', name, made.length, 'bytes', sha256(made));
}
if (write && same) writeFileSync(path.join(assets, 'SHA256SUMS'), sums);
console.log('Packages in codegen.js:');
for (const name of codegen.packages) {
  const { version, license, licenses } = require(path.join(here, 'node_modules', name, 'package.json'));
  console.log(`  ${name} ${version} ${license ?? JSON.stringify(licenses)}`);
}
if (!same) {
  console.error('The files in script-host are not what this folder makes.');
  process.exitCode = 1;
}
