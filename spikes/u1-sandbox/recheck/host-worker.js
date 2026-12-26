'use strict';
// Replaces uvm's worker with our script-host process. The firmware uvm sends
// is ignored: the host has its own copy of the same sandbox file.
const { EventEmitter } = require('node:events');
const { HostClient, KIND } = require('../node/lib/host-client');
const Flatted = require('flatted');

class HostWorker extends EventEmitter {
  constructor (firmware) {
    super();
    // `load.<id>` is announced as a Flatted array of an index and the text.
    const id = /__id_uvm: "([^"]+)"/.exec(firmware)?.[1];
    // Tests that pass their own bootcode cannot run in our host.
    this.id = id;
    this.queue = [];
    this.host = new HostClient();
    this.host.on('frame', (kind, payload) => {
      if (kind === KIND.Ready) {
        this.ready = true;
        this.#emit(Flatted.stringify(['load.' + id]));
        this.queue.splice(0).forEach((t) => this.host.send(KIND.RawEvent, t));
      }
      else if (kind === KIND.Event || kind === KIND.Console) this.#emit(payload.toString());
      else if (kind === KIND.Fault) this.emit('error', new Error(JSON.parse(payload).message));
      else if (kind === KIND.Notice && process.env.SHOW_NOTICES) console.error('notice', payload.toString());
    });
    this.host.on('close', (code) => { this.emit('exit', code); });
  }
  #emit (text) { this.emit('message', { __id_uvm: this.id, __emit_uvm: text }); }
  postMessage (m) {
    if (this.ready) this.host.send(KIND.RawEvent, m.__emit_uvm);
    else this.queue.push(m.__emit_uvm);
  }
  terminate () { this.host.kill(); return Promise.resolve(0); }
}
module.exports = HostWorker;
