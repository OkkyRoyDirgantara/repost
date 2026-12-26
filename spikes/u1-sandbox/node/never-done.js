// What upstream does with an async test that never calls `done` (Node worker).
const Sandbox = require('postman-sandbox');
Sandbox.createContext({}, (err, ctx) => {
  const t = Date.now();
  ctx.on('execution.assertion', (c, a) => console.log('assertion', JSON.stringify(a)));
  ctx.on('execution.error', (c, e) => console.log('error', e.message));
  ctx.on('console', (...a) => console.log('console', ...a));
  ctx.execute({ listen: 'test', script: process.argv[2] || "pm.test('x', (done) => {});" }, { timeout: 2000 }, (e) => { console.log(Date.now() - t, 'ms, error', e && e.message); ctx.disconnect(); process.exit(0); });
});
