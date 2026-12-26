// Writes collection-extra.json: features that need services of the application.
const fs = require('node:fs');
const T = (name, body) => `try { console.log(${JSON.stringify(name)}, ${body}); } catch (e) { console.log(${JSON.stringify(name)}, 'threw', e && e.name, e && e.message); }`;
const item = (name, test, extra = {}) => ({ name, id: 'id-' + name, event: [{ listen: 'test', script: { id: name, exec: test.split('\n') } }], request: { method: 'GET', url: 'http://127.0.0.1:{{port}}/x' }, ...extra });
const items = [
  item('vault', T('get', "await pm.vault.get('a')") + '\n' + T('set', "await pm.vault.set('a', 'b')")),
  item('runRequest', T('run', "await pm.execution.runRequest('x')")),
  item('datasets', T('typeof', 'typeof pm.datasets') + '\n' + T('call', "await pm.datasets('x').executeQuery('q')")),
  item('packages', T('npm', "pm.require('npm:lodash@4')") + '\n' + T('own', "pm.require('@team/pkg')") + '\n' + T('import', "await import('lodash')")),
  item('names', T('pm', 'Object.keys(pm).sort()') + '\n' + T('proto', "['mock', 'state', 'message', 'vault', 'visualizer', 'iterationData', 'info', 'execution', 'cookies', 'require', 'datasets'].map((k) => k + ':' + typeof pm[k])") + '\n' + T('execution', 'Object.keys(pm.execution).sort()') + '\n' + T('location', '[Array.from(pm.execution.location), pm.execution.location.current]')),
  item('cookies', `const u = 'http://127.0.0.1:' + pm.globals.get('port');\nconst jar = pm.cookies.jar();\nconst p = (m, ...a) => new Promise((r) => jar[m](...a, (e, v) => r([m, e ? (e.message || e) : null, v && v.value !== undefined ? v.value : v])));\nconsole.log(await p('set', u, 'a', '1')); console.log(await p('get', u, 'a')); console.log(await p('set', u, { name: 'b', value: '2', path: '/' })); console.log((await p('getAll', u))[2].map((c) => c.name + '=' + c.value)); console.log(await p('unset', u, 'a')); console.log(await p('get', u, 'a')); console.log(await p('clear', u)); console.log((await p('getAll', u))[2].length);\nconsole.log(await p('set', 'http://other.example/', 'a', '1')); console.log(await p('get', 'http://other.example/', 'a'));`),
  item('locale', T('date', "new Date(0).toLocaleDateString('id-ID', { timeZone: 'UTC' })") + '\n' + T('number', "(1234567.891).toLocaleString('id-ID')") + '\n' + T('compare', "['b', 'a', 'C'].sort((a, b) => a.localeCompare(b))") + '\n' + T('Intl', "new Intl.NumberFormat('id-ID').format(1234.5)"))
];
fs.writeFileSync(require('node:path').join(__dirname, 'collection-extra.json'), JSON.stringify({ info: { name: 'Extra', schema: 'https://schema.getpostman.com/json/collection/v2.1.0/collection.json' }, item: items }, null, 1));
