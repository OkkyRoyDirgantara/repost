// Runs upstream's unit suite against script-host and saves the result as JSON.
const path = require('node:path'), fs = require('node:fs');
const PS = path.join(__dirname, '../../upstream/ps');
process.chdir(PS);
const target = process.argv[2] || 'host';
if (target === 'host') {
  const file = require.resolve(path.join(PS, 'node_modules/uvm/lib/worker.js'));
  const HostWorker = require('./host-worker');
  // Static texts read by uvm/lib/bridge.js while it builds the firmware.
  Object.assign(HostWorker, { __self: '', __exceptionHandler: '', __bootCodeExecutor: () => '' });
  require.cache[file] = { id: file, filename: file, loaded: true, exports: HostWorker };
}
// Our host runs the browser build, so the specs must expect browser results
// (they decide with `typeof window`).
if (target !== 'node') global.window = {};
const Mocha = require(path.join(PS, 'node_modules/mocha'));
const files = fs.readdirSync('test/unit', { recursive: true }).filter((f) => f.endsWith('.test.js')).map((f) => path.join('test/unit', f)).sort();
const only = process.argv[3];
const mocha = new Mocha({ timeout: 20000, color: false, reporter: only ? 'spec' : 'dot', grep: only });
['test/unit/_bootstrap.js', ...files].forEach((f) => mocha.addFile(path.resolve(f)));
const rows = [];
const runner = mocha.run((n) => {
  if (!only) fs.writeFileSync(path.join(__dirname, `../../results/unit-${target}.json`), JSON.stringify(rows, null, 1));
  console.log('failures', n);
  process.exit(n ? 1 : 0);
});
const add = (state) => (t, e) => rows.push({ title: t.titlePath().join(' > '), state, ms: t.duration, error: e && String(e.message).slice(0, 600) });
runner.on('pass', add('passed')); runner.on('fail', add('failed')); runner.on('pending', add('pending'));
