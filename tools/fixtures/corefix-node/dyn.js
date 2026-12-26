// TZ=... node dyn.js <seeds> <first seed> <out>
const P = process.env.NODE_PATH;
let NOW = 0, next = null; const RealDate = Date;
global.Date = class extends RealDate { constructor(...a) { a.length ? super(...a) : super(NOW) } static now() { return NOW } };
const mul = a => () => { a |= 0; a = a + 0x6D2B79F5 | 0; let t = Math.imul(a ^ a >>> 15, 1 | a); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return (t ^ t >>> 14) >>> 0 };
const rng = require(P + '/uuid/dist/rng.js'); rng.default = () => { const b = Buffer.alloc(16); for (let i = 0; i < 4; i++) b.writeUInt32LE(next(), i * 4); return b };
Math.random = () => next() / 4294967296;
const faker = require('@faker-js/faker/locale/en');
// Not replaced: the real rand of faker, on top of a replaced twister.
const src = faker.mersenne.rand.toString(); faker.mersenne.rand = (max, min) => { if (max === undefined) { min = 0; max = 32768 } return Math.floor(next() * (1.0 / 4294967296.0) * (max - min) + min) };
const { Property } = require('postman-collection');
const names = Object.keys(require(P + '/postman-collection/lib/superstring/dynamic-variables.js'));
const out = [];
for (let i = 0; i < +process.argv[2]; i++) { const seed = (+process.argv[3] + i) >>> 0; NOW = 946684800000 + (seed * 7919 % 1200000000) * 1000 + seed % 1000;
  for (const n of names) { next = mul(seed); out.push(JSON.stringify([n, seed, NOW, Property.replaceSubstitutions('{{' + n + '}}', []).replace(/ \([^)]*\)$/, m => /^\$randomDate/.test(n) ? '' : m)])) } }
require('fs').writeFileSync(process.argv[4], out.join('\n')); console.error(names.length, src.slice(0, 200));
