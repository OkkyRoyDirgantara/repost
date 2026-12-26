// Starts scripts in the sandbox and tells the application what they did. A
// script can replace every built-in object and throw anything, so this keeps
// references of its own, and whatever comes from a script may fail when it is
// touched. Evaluated like `prelude.js`, right after it.
(function (host, global, web) {
  'use strict';
  const { Array, BigInt, Date, Error, Function, Number, Object, Proxy, Reflect, String, Symbol } = global;
  const { stringify, parse } = global.JSON;
  const { apply } = Reflect;
  const { slice: copyOf } = Array.prototype;
  const { indexOf, slice, startsWith } = String.prototype;
  const { exec } = global.RegExp.prototype;

  /** The script that runs now: its id, its number of lines, its request as it was. */
  let running = null;

  // --- errors ---------------------------------------------------------------------
  const UNREADABLE = { name: 'Error', message: 'The script threw a value that cannot be read' };
  const textOf = (v) => (typeof v === 'string' ? v : String(v));

  /** Name and message as texts. */
  const plainError = (error) => {
    try {
      if (error === null || (typeof error !== 'object' && typeof error !== 'function')) {
        return { name: 'Error', message: textOf(error) };
      }
      const { name, message } = error;
      return {
        name: name === undefined ? 'Error' : textOf(name),
        // `throw { code: 5 }`
        message: message === undefined ? (error instanceof Error ? '' : stringify(error) ?? textOf(error)) : textOf(message),
      };
    } catch {
      return UNREADABLE;
    }
  };

  // The sandbox puts four lines before a script, and spaces before its first line.
  const LINES_BEFORE = 4, SPACES_BEFORE = 20;
  const FRAME = /\n    at (?:.* \()?<input>:(\d+):(\d+)\)?(?=\n|$)/g;

  /** Where in the script an error comes from: `[line, column]`. 0 when it does not say. */
  const placeOf = (error) => {
    let isPastEnd = false;
    try {
      const { stack, message, name } = error;
      if (typeof stack !== 'string') return [0, 0];
      const text = apply(slice, stack, [0, 100000]), head = `Error: ${message}`;
      FRAME.lastIndex = apply(startsWith, text, [head]) ? head.length : 0;
      for (let found; (found = apply(exec, FRAME, [text])) !== null;) {
        let line = found[1] - LINES_BEFORE, column = +found[2];
        // Code from `eval` and from libraries looks the same. Most of it has other lines.
        if (line < 1 || line > running.lines) {
          isPastEnd ||= name === 'SyntaxError';
          continue;
        }
        if (line === 1) column = column > SPACES_BEFORE ? column - SPACES_BEFORE : 1;
        return [line, column];
      }
    } catch { /* A getter of the script. */ }
    // Something is not closed. The engine noticed it in the line after the script.
    return isPastEnd ? [running.lines, 0] : [0, 0];
  };

  const report = (error) => {
    const { name, message } = plainError(error);
    const [line, column] = placeOf(error);
    host.error(running.id, name, message, line, column);
  };

  // --- the request ------------------------------------------------------------------
  // Only the parts that a script changed go back to the application.
  const PARTS = ['url', 'method', 'header', 'body', 'auth'];
  const partsOf = (request) => {
    const json = request.toJSON(), parts = { __proto__: null };
    for (let i = 0; i < PARTS.length; i++) {
      const value = json[PARTS[i]];
      // A raw body can be large. It is compared as it is.
      const raw = i === 3 && typeof value?.raw === 'string' ? value.raw : null;
      parts[PARTS[i]] = { value, raw, text: stringify(raw === null ? value : { ...value, raw: 0 }) };
    }
    return parts;
  };
  const changedParts = (request) => {
    const now = partsOf(request), changed = {};
    for (let i = 0; i < PARTS.length; i++) {
      const name = PARTS[i], a = running.request[name], b = now[name];
      if (a.text === b.text && a.raw === b.raw) continue;
      // A body that is `null` is taken away, and one that is missing is sent as it was before.
      const isEmptied = b.value === null && (name === 'body' || name === 'auth');
      changed[name] = isEmptied ? {} : b.value ?? null;
    }
    return changed;
  };

  // --- pm.visualizer ------------------------------------------------------------------
  // Postman does this in another process, where the functions in the data do not arrive.
  let handlebars = null;
  const loadHandlebars = () => {
    handlebars = host.handlebars();
    // It leaves these behind, but only needs them while it loads. The sandbox makes a parameter
    // of every global name, and the first of them can't be one.
    delete global['__core-js_shared__'];
    delete global.globalThis;
  };
  const show = ({ template, data, options }) => {
    try {
      const values = data === undefined ? undefined : parse(stringify(data));
      if (handlebars === null) loadHandlebars();
      return { html: handlebars.compile(template, options)(values), data };
    } catch (e) {
      return { error: plainError(e).message, data };
    }
  };

  // --- events ------------------------------------------------------------------------
  // `bridge` was created by uvm's client code. The sandbox keeps the object.
  const bridge = global.bridge;
  const { dispatch } = bridge;
  const post = (args) => {
    host.log(args[0] === 'execution.console');
    apply(dispatch, bridge, args);
  };

  // --- the result of a script -----------------------------------------------------------
  const SCOPES = ['_variables', 'environment', 'collectionVariables', 'globals'];
  const resultOf = (execution) => {
    const result = { return: {} };
    for (let i = 0; i < SCOPES.length; i++) {
      result[SCOPES[i]] = { mutations: execution[SCOPES[i]].mutations };
    }
    try {
      if (execution.request) result.request = changedParts(execution.request);
    } catch (e) {
      const { name, message } = plainError(e);
      host.error(running.id, name, `The changes of the request are lost: ${message}`, 0, 0);
    }
    const { nextRequest, visualizer } = execution.return;
    if (nextRequest !== undefined) result.return.nextRequest = nextRequest;
    if (visualizer) result.return.visualizer = show(visualizer);
    return result;
  };
  const finish = (event, error, execution) => {
    if (host.finishing()) {
      try {
        post([event, error ? plainError(error) : null, resultOf(execution)]);
      } catch (e) {
        const { name, message } = plainError(e), text = `The changes of this script are lost: ${message}`;
        host.error(running.id, name, text, 0, 0);
        host.failed(running.id, name, text);
      }
    }
    running = null;
    host.finished();
  };

  // --- what the sandbox says and hears ----------------------------------------------------
  const plainTest = ({ name, passed, skipped, error }) => ({ name, passed, skipped, error: error ? plainError(error) : null });
  bridge.dispatch = function (...args) {
    const name = args[0];
    if (running !== null) {
      if (name === running.result) return finish(name, args[1], args[2]);
      if (name === running.error) return report(args[2]);
      // Second copies of the two events with the id of the script.
      if (name === 'execution.error' || name === 'execution.assertion') return;
      if (name === running.assertion) {
        const tests = args[2], plain = [];
        for (let i = 0; i < tests.length; i++) plain[i] = plainTest(tests[i]);
        args[2] = plain;
      }
    }
    post(args);
  };
  const emit = (name, args) => {
    const listeners = apply(copyOf, bridge.listeners(name), []);
    for (let i = 0; i < listeners.length; i++) apply(listeners[i], bridge, args);
  };

  // --- locale methods -----------------------------------------------------------------
  // QuickJS has no locale data: these methods ignore their arguments and give
  // other text than Postman. They keep working, but the user is told once per
  // method and script.
  const locale = [
    [Date.prototype, 'Date', 'toLocaleString'],
    [Date.prototype, 'Date', 'toLocaleDateString'],
    [Date.prototype, 'Date', 'toLocaleTimeString'],
    [Number.prototype, 'Number', 'toLocaleString'],
    [BigInt.prototype, 'BigInt', 'toLocaleString'],
    [String.prototype, 'String', 'localeCompare'],
  ];
  locale.forEach(([target, type, name], i) => {
    const old = target[name];
    const fn = { [name](...args) {
      if (running !== null && !running.told[i]) {
        running.told[i] = true;
        host.notice(`${type}.${name}() has no locale support here, so its result can differ from Postman's`);
      }
      return apply(old, this, args);
    } }[name];
    Object.defineProperty(fn, 'length', { value: old.length });
    Object.defineProperty(target, name, { value: fn, writable: true, configurable: true, enumerable: false });
  });

  // --- what is not supported ------------------------------------------------------------
  // Parts of `pm` that Postman has for other kinds of requests, or that need a service of
  // Postman. For a test like `if (pm.message)` they are not there. Any use says why it fails.
  const notSupported = (name) => () => { throw new Error(`pm.${name} is not supported`); };
  const addStubs = (pm) => {
    const target = Object.getPrototypeOf(pm);
    const add = (name, value) => Object.defineProperty(target, name, { value, writable: true, configurable: true, enumerable: false });
    for (const name of ['message', 'mock', 'state']) {
      const fail = notSupported(name);
      const traps = {};
      for (const trap of ['apply', 'construct', 'defineProperty', 'deleteProperty', 'get', 'getOwnPropertyDescriptor', 'getPrototypeOf', 'has', 'ownKeys', 'set']) traps[trap] = fail;
      add(name, host.hide(new Proxy(function () {}, traps)));
    }
    add('require', notSupported('require'));
  };

  // --- secret variables -------------------------------------------------------------------
  // The application learns the changes of a script when it is over. A value with the mark
  // "secret" goes there at once, because the next line can log it or send it.
  const LARGEST_SECRET = 65536;
  const tellSecrets = ({ VariableScope, VariableList }) => {
    const { set } = VariableScope.prototype, { oneNormalizedVariable } = VariableList.prototype;
    VariableScope.prototype.set = { set(key, value, options) {
      const result = apply(set, this, arguments);
      try {
        const row = apply(oneNormalizedVariable, this.values, [(this.prefix || '') + key]);
        if (running !== null && row.secret === true) {
          const text = stringify(row.value);
          if (typeof text === 'string' && text.length <= LARGEST_SECRET) host.secret(text);
        }
      } catch { /* The script has changed one of these, or the value has no text. */ }
      return result;
    } }.set;
  };

  // --- the inside of the sandbox -----------------------------------------------------------
  // The sandbox keeps its modules private. This short script runs in it once,
  // before any user script, and hands out what we need.
  const HOOK = Symbol('script-host');
  let toBuffer = null, Request = null;
  const collect = () => {
    global[HOOK] = (Shown, CryptoJS, sdk, pm) => {
      // Scripts see a wrapper; its prototype is the class all modules use.
      const inner = Object.getPrototypeOf(Shown);
      const Buffer = typeof inner === 'function' && typeof inner.from === 'function' ? inner : Shown;
      if (host.native) { web.speedUpBuffer(Buffer); web.speedUpCryptoJS(CryptoJS); }
      const from = Buffer.from;
      toBuffer = (bytes) => apply(from, Buffer, [bytes.buffer, bytes.byteOffset, bytes.length]);
      Request = sdk.Request;
      tellSecrets(sdk);
      addStubs(pm);
    };
    const code = `const g = Function('return this')(); g[Object.getOwnPropertySymbols(g).find((s) => s.description === 'script-host')](Buffer, require('crypto-js'), require('postman-collection'), pm);`;
    emit('execute', ['script-host', { listen: 'prerequest', script: { exec: [code] } }, {}, {}]);
  };
  const collected = () => {
    delete global[HOOK];
    return toBuffer !== null;
  };

  const countLines = (text) => {
    let lines = 1;
    for (let i = -1; (i = apply(indexOf, text, ['\n', i + 1])) >= 0;) lines++;
    return lines;
  };

  return {
    // Text form, exactly what upstream's host sends.
    dispatch: global.__uvm_dispatch,
    /** An error that nothing caught. Says whether somebody listens for it. */
    uncaught: (error) => {
      const event = 'uncaughtException';
      if (bridge.listeners(event).length === 0) return false;
      emit(event, [error]);
      return true;
    },
    execute: ({ id, event, context, options }, body) => {
      if (body) {
        context.response ??= {};
        context.response.stream = toBuffer(body);
      }
      running = {
        id,
        result: `execution.result.${id}`,
        error: `execution.error.${id}`,
        assertion: `execution.assertion.${id}`,
        lines: countLines(typeof event.script.exec === 'string' ? event.script.exec : event.script.exec.join('\n')),
        request: partsOf(new Request(context.request)),
        told: [],
      };
      emit('execute', [id, event, context, options]);
    },
    reply: ({ event, args }, body) => {
      if (body && args[2]) args[2].stream = toBuffer(body);
      emit(event, args);
    },
    fire: web.fire,
    // The tools: { id, name, args } in, { id, value } or { id, error } out.
    tool: ({ id, name, args }) => {
      const tools = global.codegen;
      try {
        if (!Object.hasOwn(tools, name)) throw new Error(`unknown tool ${name}`);
        return stringify({ id, value: tools[name](...args) });
      } catch (e) {
        return stringify({ id, error: String(e?.message ?? e) });
      }
    },
    collect,
    collected,
  };
})
