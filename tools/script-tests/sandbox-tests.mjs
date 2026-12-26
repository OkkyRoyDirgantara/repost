// Runs the unit tests of postman-sandbox against script-host. See README.md.
//   node sandbox-tests.mjs --sandbox <source of postman-sandbox, with node_modules>
//                          --program <script-host> [--only <part of a title>]
import { spawn } from 'node:child_process';
import { createSocket } from 'node:dgram';
import { EventEmitter, once } from 'node:events';
import fs from 'node:fs';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import os from 'node:os';
import path from 'node:path';
import { parseArgs } from 'node:util';

const { values: options } = parseArgs({ options: { sandbox: { type: 'string' }, program: { type: 'string' }, only: { type: 'string' } } });
if (!options.sandbox || !options.program) throw new Error('--sandbox and --program are missing');
const source = path.resolve(options.sandbox), program = path.resolve(options.program);
const require = createRequire(path.join(source, 'package.json'));
const Flatted = require('flatted'), Mocha = require('mocha');
const { version } = require('./package.json');
if (version !== '6.9.0') throw new Error(`script-host has postman-sandbox 6.9.0, not ${version}`);

/** Tests that cannot pass, by their whole title. */
const KNOWN = {
  'sandbox library - pm.require api should not be a function if resolvedPackages is not present':
    'pm.require is a function here, which says that it is not supported',
  'sandbox should not have access to global properties':
    'there is no Intl, because the engine has no locale data',
};

// Things that the program must not be able to reach, or it refuses to work.
const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'script-tests-'));
process.on('exit', () => fs.rmSync(folder, { recursive: true }));
const canary = path.join(folder, 'canary');
fs.writeFileSync(canary, 'x');
const tcp = createServer().listen(0, '127.0.0.1'), udp = createSocket('udp4').bind(0, '127.0.0.1');
await Promise.all([once(tcp, 'listening'), once(udp, 'listening')]);
const hello = JSON.stringify({ canary, tcpPort: tcp.address().port, udpPort: udp.address().port });

// Numbers of `Kind` in crates/script-proto/src/frame.rs.
const INIT = 1, RAW_EVENT = 2, HELLO = 7, READY = 64, EVENT = 65, FAULT = 66, CONSOLE = 69, LOCKED = 70, REFUSED = 71;

/** Takes the place of the worker thread of uvm. */
class Program extends EventEmitter {
  #child = spawn(program, [], { stdio: ['pipe', 'pipe', 'inherit'], env: {} });
  #waiting = [];
  #isReady = false;
  #id;

  constructor (firmware) {
    super();
    // The program has its own copy of the sandbox, so only the id counts.
    this.#id = /__id_uvm: "([^"]+)"/.exec(firmware)?.[1];
    this.#child.stdin.on('error', () => {});
    this.#child.on('close', (code) => this.emit('exit', code));
    let rest = Buffer.alloc(0);
    this.#child.stdout.on('data', (data) => {
      rest = Buffer.concat([rest, data]);
      while (rest.length >= 5 && rest.length >= 5 + rest.readUInt32LE(0)) {
        const end = 5 + rest.readUInt32LE(0);
        this.#take(rest[4], rest.subarray(5, end).toString());
        rest = rest.subarray(end);
      }
    });
    this.#send(HELLO, hello);
  }

  #take (kind, text) {
    if (kind === LOCKED) {
      this.#send(INIT, JSON.stringify({ mode: 'sandbox', memoryLimit: 512 << 20, stackLimit: 12 << 20 }));
    } else if (kind === READY) {
      this.#isReady = true;
      this.#tell(Flatted.stringify([`load.${this.#id}`]));
      this.#waiting.splice(0).forEach((event) => this.#send(RAW_EVENT, event));
    } else if (kind === EVENT || kind === CONSOLE) {
      this.#tell(text);
    } else if (kind === FAULT || kind === REFUSED) {
      this.emit('error', new Error(text));
    }
  }

  #tell (event) { this.emit('message', { __id_uvm: this.#id, __emit_uvm: event }); }

  #send (kind, text) {
    const payload = Buffer.from(text), head = Buffer.alloc(5);
    head.writeUInt32LE(payload.length);
    head[4] = kind;
    this.#child.stdin.write(Buffer.concat([head, payload]));
  }

  postMessage ({ __emit_uvm: event }) {
    if (this.#isReady) this.#send(RAW_EVENT, event);
    else this.#waiting.push(event);
  }

  terminate () { this.#child.kill('SIGKILL'); return Promise.resolve(0); }
}
// Texts that uvm reads while it builds a worker.
Object.assign(Program, { __self: '', __exceptionHandler: '', __bootCodeExecutor: () => '' });
const worker = require.resolve('uvm/lib/worker.js');
require.cache[worker] = { id: worker, filename: worker, loaded: true, exports: Program };

// The program runs the edition for browsers, and the tests ask for `window` to know that.
globalThis.window = {};
process.chdir(source);
const mocha = new Mocha({ timeout: 20_000, color: false, reporter: options.only ? 'spec' : 'dot', grep: options.only });
const tests = fs.readdirSync('test/unit', { recursive: true }).filter((file) => file.endsWith('.test.js')).sort();
for (const file of ['_bootstrap.js', ...tests]) mocha.addFile(path.resolve('test/unit', file));
const counts = { passed: 0, pending: 0 };
const failed = [];
mocha.run(() => {
  const surprises = failed.filter((title) => !(title in KNOWN));
  const repaired = options.only ? [] : Object.keys(KNOWN).filter((title) => !failed.includes(title));
  for (const title of failed) console.log(`failed: ${title}: ${KNOWN[title] ?? 'NOT KNOWN'}`);
  for (const title of repaired) console.log(`passes now, take it out of KNOWN: ${title}`);
  console.log(`${counts.passed} passed, ${counts.pending} pending, ${failed.length} failed`);
  process.exit(surprises.length + repaired.length > 0 ? 1 : 0);
}).on('pass', () => counts.passed++).on('pending', () => counts.pending++).on('fail', (test) => failed.push(test.fullTitle()));
