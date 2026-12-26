'use strict';
// Speaks the script-host frame protocol. Development only.
const { spawn } = require('node:child_process');
const { EventEmitter } = require('node:events');
const path = require('node:path');

const KIND = { Init: 1, RawEvent: 2, Execute: 3, BodyChunk: 4, Reply: 5, Tool: 6, Ready: 64, Event: 65, Fault: 66, ToolResult: 67, Notice: 68, Console: 69 };
const HOST = process.env.SCRIPT_HOST || path.join(__dirname, '../../target/release/script-host');

class HostClient extends EventEmitter {
  constructor (init = {}) {
    super();
    this.child = spawn(HOST, [], { stdio: ['pipe', 'pipe', 'inherit'], env: {} });
    this.child.stdin.on('error', () => {});
    let buf = Buffer.alloc(0);
    this.child.stdout.on('data', (d) => {
      buf = buf.length ? Buffer.concat([buf, d]) : d;
      while (buf.length >= 5) {
        const n = buf.readUInt32LE(0);
        if (buf.length < 5 + n) break;
        const kind = buf[4], payload = buf.subarray(5, 5 + n);
        buf = buf.subarray(5 + n);
        this.emit('frame', kind, payload);
      }
    });
    this.child.on('close', (code, signal) => this.emit('close', code, signal));
    this.send(KIND.Init, JSON.stringify({ mode: 'sandbox', memoryLimit: 512 << 20, stackLimit: 12 << 20, ...init }));
  }
  send (kind, data) {
    const p = Buffer.isBuffer(data) ? data : Buffer.from(data);
    const h = Buffer.alloc(5);
    h.writeUInt32LE(p.length, 0);
    h[4] = kind;
    if (this.child.stdin.writable) { this.child.stdin.write(h); this.child.stdin.write(p); }
  }
  kill () { this.child.kill('SIGKILL'); }
}
module.exports = { HostClient, KIND, HOST };
