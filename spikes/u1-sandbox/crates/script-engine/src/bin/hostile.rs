//! hostile [script-host]: input that could crash native code. A crash would
//! show as "the script process ended"; an error or a normal end is fine.

use script_engine::probe::Probe;
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let probe = Probe::from_args()?;
    let deep = "[".repeat(1_000_000);
    let nested = "[".repeat(200_000) + &"]".repeat(200_000);
    let cases: Vec<(&str, &str, &str)> = vec![
        ("open brackets as JSON", "pm.response.json()", &deep),
        ("nested JSON", "pm.response.json()", &nested),
        ("nested JSON, moderate", "let j = pm.response.json(), n = 0; while (Array.isArray(j)) { j = j[0]; n++; } pm.environment.set('n', n);", &nested[199_000..201_000]),
        ("deep object to console", "let o = {}; for (let i = 0; i < 1e5; i++) o = { o }; console.log(o);", ""),
        ("deep object to environment", "let o = {}; for (let i = 0; i < 1e5; i++) o = { o }; pm.environment.set('o', o);", ""),
        ("deep structuredClone", "let o = {}; for (let i = 0; i < 1e5; i++) o = { o }; structuredClone(o);", ""),
        ("deep free", "let o = {}; for (let i = 0; i < 3e6; i++) o = { o }; o = null; pm.environment.set('ok', 1);", ""),
        ("deep regex", "new RegExp('('.repeat(1e5) + ')'.repeat(1e5)).test('a')", ""),
        ("deep source", "eval('('.repeat(1e5) + '1' + ')'.repeat(1e5))", ""),
        ("long rope", "let s = ''; for (let i = 0; i < 1e6; i++) s = 'a' + s + 'b'; pm.environment.set('n', s.length);", ""),
        ("cycle to console", "const a = {}; a.a = a; console.log(a); pm.environment.set('a', a);", ""),
        ("lone surrogates", "console.log('\\ud800'); pm.environment.set('s', '\\ud800'); pm.test('\\udfff', () => {});", ""),
        ("NUL and controls", "console.log('a\\u0000b\\u001b[31m'); pm.environment.set('s\\u0000', '\\u0000');", ""),
        ("detached buffer", "const b = new ArrayBuffer(8), v = new Uint8Array(b); b.transfer?.(); new TextDecoder().decode(v); Buffer.from(v).toString('hex');", ""),
        ("valueOf changes the buffer", "const v = new Uint8Array(new ArrayBuffer(1 << 20, { maxByteLength: 1 << 20 })); Buffer.from(v).toString('hex', { valueOf () { v.buffer.resize(0); return 0; } }, 1 << 20);", ""),
        ("replaced built-ins", "Array.prototype.push = () => { throw 1; }; Object.prototype.toString = null; JSON.stringify = null; Map.prototype.get = null; pm.environment.set('a', 1); console.log({ a: 1 });", ""),
        ("poisoned prototype", "Object.defineProperty(Object.prototype, 'reason', { get () { throw new Error('p'); } }); pm.environment.set('a', { b: 1 }); pm.test('t', () => {});", ""),
        ("throws a proxy", "throw new Proxy({}, { get () { throw new Error('nested'); } });", ""),
        ("error with getters", "const e = new Error('x'); Object.defineProperty(e, 'message', { get () { throw 1; } }); throw e;", ""),
        ("generator and finally", "const g = (function* () { try { while (true) yield 1; } finally { throw new Error('f'); } })(); g.next(); g.return();", ""),
        ("huge array index", "const a = []; a[4294967294] = 1; console.log(a.length); pm.environment.set('a', a);", ""),
        ("Atomics and shared memory", "const s = new Int32Array(new SharedArrayBuffer(1 << 20)); Atomics.add(s, 0, 1); structuredClone(s); console.log(s.length);", ""),
    ];
    for (name, code, body) in cases {
        let mut runner = probe.runner();
        let mut host = probe.host()?;
        let o = probe.run(&mut runner, &mut host, code, Some(body.as_bytes()), json!({ "values": [] }));
        let error = o.error();
        println!("{} {name}: {:.0} ms, {}, {}", if error.contains("process ended") { "CRASH" } else { "ok   " }, o.time.as_secs_f64() * 1e3, if o.result.host_lost { "stopped" } else { "kept" }, if error.is_empty() { "no error".into() } else { error.lines().next().unwrap_or_default().chars().take(110).collect::<String>() });
    }
    Ok(())
}
