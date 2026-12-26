const path = require('node:path');
const PS = path.join(__dirname, '../../upstream/ps');
process.chdir(PS);
const karma = require(path.join(PS, 'node_modules/karma'));
const cfg = karma.config.parseConfig(path.join(__dirname, 'karma.conf.js'), {}, { promiseConfig: false, throwErrors: true });
new karma.Server(cfg, (code) => process.exit(code)).start();
