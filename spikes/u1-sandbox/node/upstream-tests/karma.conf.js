// Runs upstream's browser suite unchanged in headless Chrome and saves the
// result as JSON. The Chrome instance has its own temporary profile.
const path = require('node:path'), fs = require('node:fs');
const PS = path.join(__dirname, '../../upstream/ps');
function JsonReporter () {
  const rows = [];
  this.onSpecComplete = (_b, r) => rows.push({ title: [...r.suite, r.description].join(' > '), state: r.skipped ? 'pending' : r.success ? 'passed' : 'failed', error: (r.log || []).join('\n').slice(0, 600) });
  this.onRunComplete = () => fs.writeFileSync(path.join(__dirname, '../../results/unit-chrome.json'), JSON.stringify(rows, null, 1));
}
module.exports = (config) => {
  require(path.join(PS, 'test/karma.conf.js'))(config);
  config.set({
    basePath: path.join(PS, 'test'),
    hostname: '127.0.0.1',
    listenAddress: '127.0.0.1',
    colors: false,
    reporters: ['mocha', 'json'],
    plugins: ['karma-mocha', 'karma-chrome-launcher', 'karma-browserify', 'karma-mocha-reporter'].map((n) => require(path.join(PS, 'node_modules', n))).concat({ 'reporter:json': ['type', JsonReporter] }),
    browsers: ['Quiet'],
    customLaunchers: { Quiet: { base: 'ChromeHeadless', flags: ['--use-mock-keychain', '--password-store=basic', '--disable-extensions', '--disable-sync', '--disable-component-update', '--disable-background-networking', '--no-proxy-server', '--mute-audio'] } }
  });
};
