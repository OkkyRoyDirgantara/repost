// Runs cases.js in Node with the same defaults as intl-check.
const fs = require('node:fs');
fs.writeFileSync(process.argv[2], (0, eval)(fs.readFileSync(__dirname + '/cases.js', 'utf8')));
console.log('ICU', process.versions.icu, 'CLDR', process.versions.cldr, 'tz', process.versions.tz);
