// Prelude of script-host. Runs before the sandbox and provides what QuickJS
// lacks. Evaluated as an expression; Rust calls the function once with its
// native helpers and keeps the returned object. Nothing here is reachable
// from user scripts except the globals defined with `define`.
(function (host, global) {
  'use strict';
  const define = (name, value) => Object.defineProperty(global, name, { value, writable: true, configurable: true, enumerable: false });
  // The sandbox removes or replaces globals later, so keep our own references.
  const {
    Array, ArrayBuffer, BigInt, Boolean, DataView, Date, DOMException, Error, EvalError, Function, Map, Math, Number, Object, Promise,
    RangeError, ReferenceError, RegExp, Set, SharedArrayBuffer, String, Symbol, SyntaxError, TypeError, URIError, Uint8Array, WeakMap, WeakRef, WeakSet,
  } = global;
  const typedArrays = new Map(['Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array', 'Int32Array', 'Uint32Array', 'Float16Array',
    'Float32Array', 'Float64Array', 'BigInt64Array', 'BigUint64Array'].map((n) => [n, global[n]]));
  const { apply } = Reflect;
  const u8 = (v) => {
    if (v instanceof Uint8Array) return v;
    if (ArrayBuffer.isView(v)) return new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
    if (v instanceof ArrayBuffer || (typeof SharedArrayBuffer === 'function' && v instanceof SharedArrayBuffer)) return new Uint8Array(v);
    return null;
  };

  // Libraries inside the sandbox may touch the global console; scripts get
  // their own. Upstream installs the same silent stand-in.
  define('console', new Proxy({}, { get: () => () => {} }));

  const HIDDEN = Symbol('hidden');
  /** Name of the result event of the running script. */
  let running = null;

  // --- timers -------------------------------------------------------------
  const timers = new Map();
  let lastTimer = 0;
  const arm = (fn, ms, args, repeat, min) => {
    // Browsers and Node turn odd delays into the shortest one.
    ms = Number(ms);
    if (!(ms >= min)) ms = min;
    if (ms > 2147483647) ms = min;
    const id = ++lastTimer;
    timers.set(id, { fn, args, ms, repeat });
    host.arm(id, ms);
    return id;
  };
  const disarm = (id) => {
    id = Number(id);
    if (timers.delete(id)) host.disarm(id);
  };
  const toFn = (fn) => {
    if (typeof fn === 'function') return fn;
    throw new TypeError('The "callback" argument must be of type function');
  };
  define('setTimeout', function setTimeout(fn, ms, ...args) { return arm(toFn(fn), ms, args, false, 1); });
  define('setInterval', function setInterval(fn, ms, ...args) { return arm(toFn(fn), ms, args, true, 1); });
  define('setImmediate', function setImmediate(fn, ...args) { return arm(toFn(fn), 0, args, false, 0); });
  define('clearTimeout', function clearTimeout(id) { disarm(id); });
  define('clearInterval', function clearInterval(id) { disarm(id); });
  define('clearImmediate', function clearImmediate(id) { disarm(id); });
  const fire = (id) => {
    const t = timers.get(id);
    if (!t) return;
    if (!t.repeat) timers.delete(id);
    try { apply(t.fn, undefined, t.args); }
    finally { if (t.repeat && timers.has(id)) host.arm(id, t.ms); }
  };

  // --- stack traces ---------------------------------------------------------
  // The sandbox defines a constant `Error.prepareStackTrace`, which only hides
  // QuickJS' accessor. The hook has to be installed through the accessor first.
  // The format is the one the sandbox asks V8 for.
  Error.prepareStackTrace = function (error, frames) {
    let text = `Error: ${error && error.message}`;
    if (Array.isArray(frames)) {
      for (const f of frames) {
        const name = f.getFunctionName();
        const file = f.getFileName();
        const at = file ? `${file}:${f.getLineNumber()}:${f.getColumnNumber()}` : 'native';
        text += name ? `\n    at ${name} (${at})` : `\n    at ${at}`;
      }
    }
    return text;
  };

  // --- text -----------------------------------------------------------------
  const encode = (s) => host.utf8Encode(String(s).toWellFormed());
  class TextEncoder {
    get encoding() { return 'utf-8'; }
    encode(input = '') { return encode(input); }
    encodeInto(source, dest) {
      let read = 0, written = 0;
      for (const ch of String(source).toWellFormed()) {
        const bytes = encode(ch);
        if (written + bytes.length > dest.length) break;
        dest.set(bytes, written);
        written += bytes.length;
        read += ch.length;
      }
      return { read, written };
    }
  }
  class TextDecoder {
    #label; #fatal; #ignoreBOM; #id = 0;
    constructor(label = 'utf-8', options = {}) {
      this.#label = host.encodingName(String(label));
      if (!this.#label) throw new RangeError(`The "${label}" encoding is not supported`);
      this.#fatal = Boolean(options?.fatal);
      this.#ignoreBOM = Boolean(options?.ignoreBOM);
    }
    get encoding() { return this.#label; }
    get fatal() { return this.#fatal; }
    get ignoreBOM() { return this.#ignoreBOM; }
    decode(input, options) {
      const bytes = input === undefined ? new Uint8Array(0) : u8(input);
      if (!bytes) throw new TypeError('The "input" argument must be an ArrayBuffer or a view on one');
      const stream = Boolean(options?.stream);
      if (!this.#id) {
        if (!stream) {
          const text = host.decode(this.#label, bytes, this.#fatal, this.#ignoreBOM);
          if (text === null) throw new TypeError('The encoded data was not valid for encoding ' + this.#label);
          return text;
        }
        this.#id = host.decoderNew(this.#label, this.#ignoreBOM);
      }
      const text = host.decoderPush(this.#id, bytes, this.#fatal, !stream);
      if (!stream || text === null) this.#id = 0;
      if (text === null) throw new TypeError('The encoded data was not valid for encoding ' + this.#label);
      return text;
    }
  }
  define('TextEncoder', TextEncoder);
  define('TextDecoder', TextDecoder);

  // --- URL ------------------------------------------------------------------
  const HREF = 0, FIELDS = ['href', 'origin', 'protocol', 'username', 'password', 'host', 'hostname', 'port', 'pathname', 'search', 'hash'];
  const formEncode = (s) => host.formEncode(String(s).toWellFormed());
  const formDecode = (s) => host.formDecode(s);
  let linkParams;
  class URLSearchParams {
    #list = [];
    #notify = null;
    static { linkParams = (p, query, fn) => { p.#notify = null; p.#list = URLSearchParams.#parse(query); p.#notify = fn; }; }
    static #parse(text) {
      if (text.startsWith('?')) text = text.slice(1);
      const out = [];
      for (const part of text.split('&')) {
        if (!part) continue;
        const i = part.indexOf('=');
        out.push(i < 0 ? [formDecode(part), ''] : [formDecode(part.slice(0, i)), formDecode(part.slice(i + 1))]);
      }
      return out;
    }
    constructor(init = '') {
      if (init === null || typeof init !== 'object') {
        this.#list = URLSearchParams.#parse(String(init).toWellFormed());
      } else if (typeof init[Symbol.iterator] === 'function') {
        for (const pair of init) {
          const p = [...pair];
          if (p.length !== 2) throw new TypeError('Each query pair must be an iterable [name, value] tuple');
          this.#list.push([String(p[0]).toWellFormed(), String(p[1]).toWellFormed()]);
        }
      } else {
        for (const k of Object.keys(init)) this.#list.push([k.toWellFormed(), String(init[k]).toWellFormed()]);
      }
    }
    #changed() { if (this.#notify) this.#notify(this.toString()); }
    get size() { return this.#list.length; }
    append(k, v) { this.#list.push([String(k).toWellFormed(), String(v).toWellFormed()]); this.#changed(); }
    delete(k, v) {
      k = String(k);
      this.#list = this.#list.filter((p) => !(p[0] === k && (v === undefined || p[1] === String(v))));
      this.#changed();
    }
    get(k) { k = String(k); const p = this.#list.find((p) => p[0] === k); return p ? p[1] : null; }
    getAll(k) { k = String(k); return this.#list.filter((p) => p[0] === k).map((p) => p[1]); }
    has(k, v) { k = String(k); return this.#list.some((p) => p[0] === k && (v === undefined || p[1] === String(v))); }
    set(k, v) {
      k = String(k); v = String(v);
      const i = this.#list.findIndex((p) => p[0] === k);
      if (i < 0) this.#list.push([k, v]);
      else this.#list = this.#list.filter((p, j) => j <= i || p[0] !== k).map((p, j) => (j === i ? [k, v] : p));
      this.#changed();
    }
    sort() { this.#list.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)); this.#changed(); }
    forEach(fn, self) { for (const [k, v] of this.#list) fn.call(self, v, k, this); }
    *entries() { for (let i = 0; i < this.#list.length; i++) yield [...this.#list[i]]; }
    *keys() { for (const p of this.entries()) yield p[0]; }
    *values() { for (const p of this.entries()) yield p[1]; }
    [Symbol.iterator]() { return this.entries(); }
    toString() { return this.#list.map((p) => formEncode(p[0]) + '=' + formEncode(p[1])).join('&'); }
    get [Symbol.toStringTag]() { return 'URLSearchParams'; }
  }
  class URL {
    #f; #params;
    constructor(url, base) {
      const f = host.urlParse(String(url).toWellFormed(), base === undefined ? null : String(base).toWellFormed());
      if (!f) {
        const e = new TypeError('Invalid URL');
        e.code = 'ERR_INVALID_URL';
        e.input = String(url);
        throw e;
      }
      this.#f = f;
      this.#params = new URLSearchParams();
      this.#link();
    }
    #link() { linkParams(this.#params, this.#f[9], (q) => { this.#f = host.urlSet(this.#f[HREF], 'search', q) || this.#f; }); }
    static #set(u, field, value) {
      const f = host.urlSet(u.#f[HREF], field, String(value).toWellFormed());
      if (!f) { if (field === 'href') throw new TypeError('Invalid URL'); return; }
      u.#f = f;
      if (field === 'href' || field === 'search') u.#link();
    }
    static {
      FIELDS.forEach((name, i) => {
        const desc = { get() { return this.#f[i]; }, enumerable: true, configurable: true };
        if (name !== 'origin') desc.set = function (v) { URL.#set(this, name, v); };
        Object.defineProperty(this.prototype, name, desc);
      });
    }
    get searchParams() { return this.#params; }
    toString() { return this.#f[HREF]; }
    toJSON() { return this.#f[HREF]; }
    get [Symbol.toStringTag]() { return 'URL'; }
    static canParse(url, base) { return Boolean(host.urlParse(String(url).toWellFormed(), base === undefined ? null : String(base).toWellFormed())); }
    static parse(url, base) { try { return new URL(url, base); } catch { return null; } }
  }
  define('URL', URL);
  define('URLSearchParams', URLSearchParams);

  // --- Blob and File ----------------------------------------------------------
  class Blob {
    #bytes; #type;
    constructor(parts = [], options = {}) {
      if (parts === null || typeof parts !== 'object' || typeof parts[Symbol.iterator] !== 'function') throw new TypeError('The "sources" argument must be a sequence');
      const chunks = [];
      let size = 0;
      for (const p of parts) {
        const b = p instanceof Blob ? p.#bytes : (u8(p)?.slice() ?? encode(p));
        chunks.push(b);
        size += b.length;
      }
      this.#bytes = new Uint8Array(size);
      let at = 0;
      for (const c of chunks) { this.#bytes.set(c, at); at += c.length; }
      const type = String(options?.type ?? '');
      this.#type = /^[\x20-\x7e]*$/.test(type) ? type.toLowerCase() : '';
    }
    get size() { return this.#bytes.length; }
    get type() { return this.#type; }
    async arrayBuffer() { return this.#bytes.slice().buffer; }
    async bytes() { return this.#bytes.slice(); }
    async text() { return host.decode('utf-8', this.#bytes, false, false); }
    slice(start, end, type = '') { return new Blob([this.#bytes.subarray(...[start, end].map((v) => (v === undefined ? v : Math.trunc(v))))], { type }); }
    get [Symbol.toStringTag]() { return 'Blob'; }
  }
  class File extends Blob {
    #name; #lastModified;
    constructor(parts, name, options = {}) {
      if (arguments.length < 2) throw new TypeError('The "fileBits" and "fileName" arguments must be specified');
      super(parts, options);
      this.#name = String(name);
      this.#lastModified = options?.lastModified === undefined ? Date.now() : Number(options.lastModified);
    }
    get name() { return this.#name; }
    get lastModified() { return this.#lastModified; }
    get [Symbol.toStringTag]() { return 'File'; }
  }
  define('Blob', Blob);
  define('File', File);

  // --- structuredClone ----------------------------------------------------------
  const cloneError = (v) => new DOMException(`${typeof v === 'object' ? '#<' + (v.constructor?.name ?? 'Object') + '>' : String(v)} could not be cloned.`, 'DataCloneError');
  const errorTypes = { Error, EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError };
  const clone = (v, seen) => {
    if (typeof v === 'symbol' || typeof v === 'function') throw cloneError(v);
    if (v === null || typeof v !== 'object') return v;
    if (seen.has(v)) return seen.get(v);
    const keep = (c) => { seen.set(v, c); return c; };
    if (Array.isArray(v)) {
      const out = keep(new Array(v.length));
      for (const k of Object.keys(v)) out[k] = clone(v[k], seen);
      return out;
    }
    if (v instanceof Date) return keep(new Date(v.getTime()));
    if (v instanceof RegExp) return keep(new RegExp(v.source, v.flags));
    if (v instanceof ArrayBuffer) return keep(v.slice(0));
    if (ArrayBuffer.isView(v)) {
      const buffer = clone(v.buffer, seen);
      return keep(v instanceof DataView ? new DataView(buffer, v.byteOffset, v.byteLength) : new (typedArrays.get(v[Symbol.toStringTag]))(buffer, v.byteOffset, v.length));
    }
    if (v instanceof Map) { const out = keep(new Map()); for (const [k, x] of [...v]) out.set(clone(k, seen), clone(x, seen)); return out; }
    if (v instanceof Set) { const out = keep(new Set()); for (const x of [...v]) out.add(clone(x, seen)); return out; }
    if (v instanceof Boolean || v instanceof Number || v instanceof String || v instanceof BigInt) return keep(Object(v.valueOf()));
    if (v instanceof Error) {
      const out = keep(Object.create((errorTypes[v.name] || Error).prototype));
      for (const k of ['stack', 'message', 'cause']) if (Object.hasOwn(v, k)) Object.defineProperty(out, k, { value: clone(v[k], seen), writable: true, configurable: true });
      return out;
    }
    if (v instanceof Blob) return keep(v);
    if (v instanceof WeakMap || v instanceof WeakSet || v instanceof WeakRef || v instanceof Promise) throw cloneError(v);
    const out = keep({});
    for (const k of Object.keys(v)) out[k] = clone(v[k], seen);
    return out;
  };
  define('structuredClone', function structuredClone(value) {
    if (arguments.length === 0) throw new TypeError('The "value" argument must be specified');
    return clone(value, new Map());
  });

  // --- events -------------------------------------------------------------------
  class Event {
    #type; #cancelable; #bubbles; #prevented = false; #time = Date.now();
    target = null; currentTarget = null;
    constructor(type, options = {}) {
      if (arguments.length === 0) throw new TypeError('The "type" argument must be specified');
      this.#type = String(type);
      this.#cancelable = Boolean(options?.cancelable);
      this.#bubbles = Boolean(options?.bubbles);
    }
    get type() { return this.#type; }
    get cancelable() { return this.#cancelable; }
    get bubbles() { return this.#bubbles; }
    get defaultPrevented() { return this.#prevented; }
    get timeStamp() { return this.#time; }
    preventDefault() { if (this.#cancelable) this.#prevented = true; }
    stopPropagation() {}
    stopImmediatePropagation() { stopped.add(this); }
  }
  const stopped = new WeakSet();
  const report = (e) => { arm(() => { throw e; }, 0, [], false, 0); };
  class EventTarget {
    #list = [];
    addEventListener(type, fn, options) {
      if (fn === null || fn === undefined) return;
      type = String(type);
      const once = Boolean(options?.once), signal = options?.signal;
      if (signal?.aborted || this.#list.some((l) => l.type === type && l.fn === fn)) return;
      this.#list.push({ type, fn, once });
      signal?.addEventListener('abort', () => this.removeEventListener(type, fn), { once: true });
    }
    removeEventListener(type, fn) { this.#list = this.#list.filter((l) => !(l.type === String(type) && l.fn === fn)); }
    dispatchEvent(event) {
      if (!(event instanceof Event)) throw new TypeError('The "event" argument must be an instance of Event');
      event.target = event.currentTarget = this;
      for (const l of this.#list.filter((l) => l.type === event.type)) {
        if (l.once) this.removeEventListener(l.type, l.fn);
        try { apply(typeof l.fn === 'function' ? l.fn : l.fn.handleEvent, typeof l.fn === 'function' ? this : l.fn, [event]); } catch (e) { report(e); }
        if (stopped.has(event)) break;
      }
      event.currentTarget = null;
      return !event.defaultPrevented;
    }
  }
  let makeSignal, abortSignal;
  class AbortSignal extends EventTarget {
    #aborted = false; #reason = undefined;
    onabort = null;
    constructor(key) { if (key !== HIDDEN) throw new TypeError('Illegal constructor'); super(); }
    static {
      makeSignal = () => new AbortSignal(HIDDEN);
      abortSignal = (s, reason) => {
        if (s.#aborted) return;
        s.#aborted = true;
        s.#reason = reason === undefined ? new DOMException('This operation was aborted', 'AbortError') : reason;
        const e = new Event('abort');
        if (typeof s.onabort === 'function') { try { apply(s.onabort, s, [e]); } catch (x) { report(x); } }
        s.dispatchEvent(e);
      };
    }
    get aborted() { return this.#aborted; }
    get reason() { return this.#reason; }
    throwIfAborted() { if (this.#aborted) throw this.#reason; }
    static abort(reason) { const s = makeSignal(); abortSignal(s, reason); return s; }
    static timeout(ms) { const s = makeSignal(); arm(() => abortSignal(s, new DOMException('The operation was aborted due to timeout', 'TimeoutError')), ms, [], false, 0); return s; }
    static any(signals) {
      const s = makeSignal();
      for (const o of [...signals]) {
        if (o.aborted) { abortSignal(s, o.reason); break; }
        o.addEventListener('abort', () => abortSignal(s, o.reason), { once: true });
      }
      return s;
    }
  }
  class AbortController {
    #signal = makeSignal();
    get signal() { return this.#signal; }
    abort(reason) { abortSignal(this.#signal, reason); }
  }
  define('Event', Event);
  define('EventTarget', EventTarget);
  define('AbortSignal', AbortSignal);
  define('AbortController', AbortController);

  // --- crypto -------------------------------------------------------------------
  // `crypto.subtle` covers hashing, HMAC, AES, PBKDF2, HKDF and RSASSA-PKCS1-v1_5
  // with raw, pkcs8 and spki keys. Anything else fails with NotSupportedError.
  const HASHES = { 'SHA-1': 160, 'SHA-256': 256, 'SHA-384': 384, 'SHA-512': 512 };
  const fail = (name, text) => new DOMException(text, name);
  const algorithm = (a) => {
    const given = typeof a === 'string' ? { name: a } : a;
    if (!given || typeof given !== 'object' || given.name === undefined) throw new TypeError('Algorithm: name: Missing or not a string');
    const name = String(given.name).toUpperCase();
    const known = ['HMAC', 'AES-CBC', 'AES-CTR', 'AES-GCM', 'PBKDF2', 'HKDF', 'RSASSA-PKCS1-v1_5', ...Object.keys(HASHES)].find((n) => n.toUpperCase() === name);
    if (!known) throw fail('NotSupportedError', `Unrecognized algorithm name: ${given.name}`);
    return { ...given, name: known };
  };
  const hashName = (h) => {
    const { name } = algorithm(h);
    if (!HASHES[name]) throw fail('NotSupportedError', 'Unrecognized hash name');
    return name;
  };
  const input = (v, what = 'data') => {
    const b = u8(v);
    if (!b) throw new TypeError(`The ${what} argument must be an ArrayBuffer or a view on one`);
    return b;
  };
  const result = (bytes, name = 'OperationError', text = 'The operation failed for an operation-specific reason') => {
    if (!bytes) throw fail(name, text);
    return bytes.buffer;
  };
  const secrets = new WeakMap();
  class CryptoKey {
    #info;
    constructor(key, info) { if (key !== HIDDEN) throw new TypeError('Illegal constructor'); this.#info = info; }
    get type() { return this.#info.type; }
    get extractable() { return this.#info.extractable; }
    get algorithm() { return this.#info.algorithm; }
    get usages() { return this.#info.usages; }
    get [Symbol.toStringTag]() { return 'CryptoKey'; }
  }
  const newKey = (type, algorithm, extractable, usages, bytes) => {
    const key = new CryptoKey(HIDDEN, { type, algorithm, extractable, usages });
    secrets.set(key, bytes);
    return key;
  };
  const use = (key, usage, name) => {
    const bytes = secrets.get(key);
    if (!bytes) throw new TypeError('The "key" argument must be a CryptoKey');
    if (name && key.algorithm.name !== name) throw fail('InvalidAccessError', 'Key algorithm mismatch');
    if (!key.usages.includes(usage)) throw fail('InvalidAccessError', `Unable to use this key to ${usage}`);
    return bytes;
  };
  const NONE = new Uint8Array(0);
  const cipher = (encrypt, a, key, data) => {
    const p = algorithm(a), secret = use(key, encrypt ? 'encrypt' : 'decrypt', p.name);
    const iv = input(p.name === 'AES-CTR' ? p.counter : p.iv, 'iv');
    const extra = p.name === 'AES-CTR' ? p.length : p.tagLength ?? 128;
    if ((p.name === 'AES-CTR' || p.name === 'AES-GCM') && extra !== 128) throw fail('NotSupportedError', `${p.name} supports a length of 128 only`);
    if (iv.length !== (p.name === 'AES-GCM' ? 12 : 16)) throw fail(p.name === 'AES-GCM' ? 'NotSupportedError' : 'OperationError', 'Invalid initialization vector length');
    return result(host.aes(p.name, encrypt, [secret, iv, input(data), p.additionalData === undefined ? NONE : input(p.additionalData)], extra));
  };
  const deriveBits = (a, key, bits, usage) => {
    const p = algorithm(a), secret = use(key, usage, p.name);
    if (!Number.isInteger(bits) || bits % 8) throw fail('OperationError', 'length must be a multiple of 8');
    const hash = hashName(p.hash), salt = input(p.salt, 'salt');
    if (p.name === 'PBKDF2') return result(host.pbkdf2(hash, secret, salt, Number(p.iterations), bits / 8));
    if (p.name === 'HKDF') return result(host.hkdf(hash, secret, salt, input(p.info, 'info'), bits / 8));
    throw fail('NotSupportedError', `${p.name} cannot derive bits`);
  };
  const importKey = (format, data, a, extractable, usages) => {
    const p = algorithm(a);
    usages = [...usages].map(String);
    extractable = Boolean(extractable);
    if (p.name === 'RSASSA-PKCS1-v1_5') {
      if (format !== 'pkcs8' && format !== 'spki') throw fail('NotSupportedError', `Unable to import RSA keys in the ${format} format`);
      const der = input(data, 'keyData').slice(), type = format === 'pkcs8' ? 'private' : 'public';
      const modulusLength = host.rsaCheck(type === 'private', der);
      if (!modulusLength) throw fail('DataError', 'Invalid keyData');
      return newKey(type, { name: p.name, modulusLength, hash: { name: hashName(p.hash) } }, extractable, usages, der);
    }
    if (format !== 'raw') throw fail('NotSupportedError', `Unable to import ${p.name} keys in the ${format} format`);
    const bytes = input(data, 'keyData').slice();
    if (p.name === 'HMAC') {
      if (!bytes.length) throw fail('DataError', 'Zero-length key is not supported');
      return newKey('secret', { name: 'HMAC', length: bytes.length * 8, hash: { name: hashName(p.hash) } }, extractable, usages, bytes);
    }
    if (p.name.startsWith('AES-')) {
      if (![16, 24, 32].includes(bytes.length)) throw fail('DataError', 'Invalid key length');
      return newKey('secret', { name: p.name, length: bytes.length * 8 }, extractable, usages, bytes);
    }
    if (extractable) throw fail('SyntaxError', `${p.name} keys are not extractable`);
    return newKey('secret', { name: p.name }, false, usages, bytes);
  };
  class SubtleCrypto {
    constructor(key) { if (key !== HIDDEN) throw new TypeError('Illegal constructor'); }
    async digest(a, data) { return result(host.digest(hashName(a), input(data))); }
    async importKey(format, data, a, extractable, usages) { return importKey(format, data, a, extractable, usages); }
    async exportKey(format, key) {
      const bytes = secrets.get(key), native = { secret: 'raw', private: 'pkcs8', public: 'spki' }[key?.type];
      if (!bytes) throw new TypeError('The "key" argument must be a CryptoKey');
      if (!key.extractable) throw fail('InvalidAccessError', 'key is not extractable');
      if (format !== native) throw fail('NotSupportedError', `Unable to export in the ${format} format`);
      return bytes.slice().buffer;
    }
    async generateKey(a, extractable, usages) {
      const p = algorithm(a);
      const bits = p.name === 'HMAC' ? p.length ?? (HASHES[hashName(p.hash)] > 256 ? 1024 : 512) : p.length;
      if (p.name !== 'HMAC' && !p.name.startsWith('AES-') || !(bits > 0 && bits <= 65536)) throw fail('NotSupportedError', `Unable to generate ${p.name} keys`);
      return importKey('raw', host.random(bits >>> 3), p, extractable, usages);
    }
    async encrypt(a, key, data) { return cipher(true, a, key, data); }
    async decrypt(a, key, data) { return cipher(false, a, key, data); }
    async sign(a, key, data) {
      const { name } = algorithm(a), secret = use(key, 'sign', name), hash = key.algorithm.hash?.name;
      return result(name === 'HMAC' ? host.hmac(hash, secret, input(data)) : host.rsaSign(hash, secret, input(data)));
    }
    async verify(a, key, signature, data) {
      const { name } = algorithm(a), secret = use(key, 'verify', name), hash = key.algorithm.hash?.name;
      const given = input(signature, 'signature');
      if (name !== 'HMAC') return Boolean(host.rsaVerify(hash, secret, given, input(data)));
      const mac = host.hmac(hash, secret, input(data));
      let diff = mac.length ^ given.length;
      for (let i = 0; i < mac.length; i++) diff |= mac[i] ^ given[i];
      return diff === 0;
    }
    async deriveBits(a, key, length) { return deriveBits(a, key, length, 'deriveBits'); }
    async deriveKey(a, key, target, extractable, usages) {
      const t = algorithm(target);
      const bits = t.length ?? (t.name === 'HMAC' ? (HASHES[hashName(t.hash)] > 256 ? 1024 : 512) : 0);
      return importKey('raw', deriveBits(a, key, bits, 'deriveKey'), t, extractable, usages);
    }
    get [Symbol.toStringTag]() { return 'SubtleCrypto'; }
  }
  const subtle = new SubtleCrypto(HIDDEN);
  class Crypto {
    get subtle() { return subtle; }
    getRandomValues(view) {
      if (!ArrayBuffer.isView(view) || view instanceof DataView || /Float/.test(view[Symbol.toStringTag])) throw new DOMException('The data argument must be an integer-type TypedArray', 'TypeMismatchError');
      if (view.byteLength > 65536) throw new DOMException(`The requested length exceeds 65,536 bytes`, 'QuotaExceededError');
      u8(view).set(host.random(view.byteLength));
      return view;
    }
    randomUUID() {
      const b = host.random(16);
      b[6] = (b[6] & 15) | 64;
      b[8] = (b[8] & 63) | 128;
      const h = Array.from(b, (x) => (x + 256).toString(16).slice(1)).join('');
      return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
    }
    get [Symbol.toStringTag]() { return 'Crypto'; }
  }
  define('Crypto', Crypto);
  define('CryptoKey', CryptoKey);
  define('SubtleCrypto', SubtleCrypto);
  define('crypto', new Crypto());

  // CryptoJS runs many thousand hash rounds in PBKDF2, which takes far longer
  // than a script may run. Same result, computed natively.
  const speedUpCryptoJS = (C) => {
    const toBytes = (w) => {
      const out = new Uint8Array(w.sigBytes);
      for (let i = 0; i < out.length; i++) out[i] = (w.words[i >>> 2] >>> (24 - (i % 4) * 8)) & 255;
      return out;
    };
    const proto = C.algo.PBKDF2, compute = proto.compute;
    proto.compute = function (password, salt) {
      const { hasher, iterations, keySize } = this.cfg;
      const hash = { SHA1: 'SHA-1', SHA256: 'SHA-256', SHA384: 'SHA-384', SHA512: 'SHA-512' }[['SHA1', 'SHA256', 'SHA384', 'SHA512'].find((n) => C.algo[n] === hasher)];
      if (!hash || !Number.isInteger(iterations) || iterations < 1 || !Number.isInteger(keySize)) return apply(compute, this, arguments);
      const words = (v) => toBytes(typeof v === 'string' ? C.enc.Utf8.parse(v) : v);
      const bytes = host.pbkdf2(hash, words(password), words(salt), iterations, keySize * 4);
      if (!bytes) return apply(compute, this, arguments);
      const out = [];
      for (let i = 0; i < bytes.length; i += 4) out.push((bytes[i] << 24) | (bytes[i + 1] << 16) | (bytes[i + 2] << 8) | bytes[i + 3]);
      return C.lib.WordArray.create(out, bytes.length);
    };
  };

  // --- faster Buffer --------------------------------------------------------------
  // The sandbox brings a Buffer written in JavaScript, which decodes text one
  // byte at a time into an array: a 50 MB body would take 800 MB. These
  // replacements give the results of Node's own Buffer, the one Postman's
  // desktop application uses.
  const speedUpBuffer = (Buffer) => {
    const names = { 'utf8': 'utf8', 'utf-8': 'utf8', 'hex': 'hex', 'base64': 'base64', 'latin1': 'latin1', 'binary': 'latin1' };
    const known = (e) => (e === undefined ? 'utf8' : typeof e === 'string' ? names[e] ?? names[e.toLowerCase()] : undefined);
    const wrap = (target, name, make) => {
      const old = target[name], fn = make(old);
      Object.defineProperty(fn, 'name', { value: old.name });
      Object.defineProperty(fn, 'length', { value: old.length });
      target[name] = fn;
    };
    const proto = Buffer.prototype;
    wrap(proto, 'toString', (old) => function (encoding, start, end) {
      const enc = known(encoding);
      if (!enc || !(this instanceof Uint8Array)) return apply(old, this, arguments);
      const max = this.length;
      start = start === undefined || !(start > 0) ? 0 : Math.trunc(start);
      end = end === undefined || end > max ? max : Math.trunc(end) || 0;
      if (start >= end) return '';
      return host.bytesToText(this, enc, start, end);
    });
    proto.toLocaleString = proto.toString;
    wrap(Buffer, 'from', (old) => function (value, encoding, length) {
      if (typeof value === 'string') {
        const enc = known(encoding === '' ? undefined : encoding);
        if (enc) return apply(old, Buffer, [host.textToBytes(enc === 'utf8' ? value.toWellFormed() : value, enc).buffer]);
      }
      return apply(old, this, arguments);
    });
    wrap(Buffer, 'byteLength', (old) => function (value, encoding) {
      if (typeof value === 'string' && known(encoding) === 'utf8') return host.utf8Length(value.toWellFormed());
      return apply(old, this, arguments);
    });
  };

  // --- locale methods -----------------------------------------------------------
  // QuickJS has no locale data: these methods ignore their arguments and give
  // other text than Postman. They keep working, but the user is told once per run.
  const told = new Set();
  const warnAbout = (target, type, name) => {
    const old = target[name];
    const fn = { [name](...args) {
      if (running !== null && !told.has(name)) {
        told.add(name);
        host.notice(`${type}.${name}() has no locale support here, so its result can differ from Postman's`);
      }
      return apply(old, this, args);
    } }[name];
    Object.defineProperty(fn, 'length', { value: old.length });
    Object.defineProperty(target, name, { value: fn, writable: true, configurable: true, enumerable: false });
  };
  for (const n of ['toLocaleString', 'toLocaleDateString', 'toLocaleTimeString']) warnAbout(Date.prototype, 'Date', n);
  warnAbout(Number.prototype, 'Number', 'toLocaleString');
  warnAbout(BigInt.prototype, 'BigInt', 'toLocaleString');
  warnAbout(String.prototype, 'String', 'localeCompare');

  // --- bridge -------------------------------------------------------------------
  // `bridge` was created by uvm's client code just before this call.
  const bridge = global.bridge;
  const post = bridge.dispatch;
  bridge.dispatch = function (...args) {
    if (running !== null && args[0] === running) {
      running = null;
      if (!host.finished()) return;
    }
    host.console(args[0] === 'execution.console');
    apply(post, this, args);
  };

  // The sandbox keeps its modules private. This short script runs in it once,
  // before any user script, and hands out what we need.
  const HOOK = Symbol('script-host');
  let toBuffer = null;
  const collect = () => {
    global[HOOK] = (Shown, CryptoJS) => {
      // Scripts see a wrapper; its prototype is the class all modules use.
      const inner = Object.getPrototypeOf(Shown);
      const Buffer = typeof inner === 'function' && typeof inner.from === 'function' ? inner : Shown;
      if (host.native) { speedUpBuffer(Buffer); speedUpCryptoJS(CryptoJS); }
      const from = Buffer.from;
      toBuffer = (bytes) => apply(from, Buffer, [bytes.buffer, bytes.byteOffset, bytes.length]);
    };
    const code = `const g = Function('return this')(); g[Object.getOwnPropertySymbols(g).find((s) => s.description === 'script-host')](Buffer, require('crypto-js'));`;
    apply(bridge.emit, bridge, ['execute', 'script-host', { listen: 'prerequest', script: { exec: [code] } }, {}, {}]);
  };
  const collected = () => {
    delete global[HOOK];
    return toBuffer !== null;
  };

  return {
    // Text form, exactly what upstream's host sends.
    dispatch: global.__uvm_dispatch,
    emit: (args) => apply(bridge.emit, bridge, args),
    execute: (m, body) => {
      if (body) {
        m.context.response ??= {};
        m.context.response.stream = toBuffer(body);
      }
      told.clear();
      running = 'execution.result.' + m.id;
      apply(bridge.emit, bridge, ['execute', m.id, m.event, m.context, m.options]);
    },
    reply: (m, body) => {
      if (body && m.args[2]) m.args[2].stream = toBuffer(body);
      apply(bridge.emit, bridge, [m.event, ...m.args]);
    },
    listens: (name) => bridge.listeners(name).length > 0,
    fire,
    // Codegen mode: { id, name, args } in, { id, value } or { id, error } out.
    tool: ({ id, name, args }) => {
      const tools = global.codegen;
      try {
        if (!Object.hasOwn(tools, name)) throw new Error(`unknown tool ${name}`);
        return JSON.stringify({ id, value: tools[name](...args) });
      } catch (e) {
        return JSON.stringify({ id, error: String(e?.message ?? e) });
      }
    },
    collect,
    collected,
  };
})
