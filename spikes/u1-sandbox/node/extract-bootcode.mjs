// Extracts the browser bootcode from the npm package without running it.
// The file is `module.exports=c=>c(null,"<JSON string>")`.
import { readFileSync, writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
const src = readFileSync(new URL('./node_modules/postman-sandbox/.cache/bootcode.browser.js', import.meta.url), 'utf8');
const m = /^module\.exports=c=>c\(null,/.exec(src);
if (!m) throw new Error('unexpected prefix: ' + src.slice(0, 60));
const end = src.lastIndexOf(')');
const code = JSON.parse(src.slice(m[0].length, end));
writeFileSync(new URL('../assets/bootcode.browser.js', import.meta.url), code);
console.log('chars', code.length, 'utf8 bytes', Buffer.byteLength(code), 'sha256', createHash('sha256').update(code).digest('hex'));
console.log('package file sha256', createHash('sha256').update(src).digest('hex'));
