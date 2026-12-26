const { QueryParam } = require('postman-collection'); const fs = require('fs');
const T = ['a','&','=','#','{','}','{{','}}','{{v}}','{{a&b=c#d}}','é','%26',' ','?'];
let seed = 99; const rand = (n) => { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return Math.floor(seed / 4294967296 * n); };
const s = () => { if (rand(8) === 0) return null; let r = '', n = rand(7); while (n--) r += T[rand(T.length)]; return r; };
const out = [];
for (let i = 0; i < 300000; i++) { const key = s(), value = s(); out.push(JSON.stringify({ key, value, text: QueryParam.unparseSingle({ key, value }) })); }
fs.writeFileSync(process.argv[2], out.join('\n'));
