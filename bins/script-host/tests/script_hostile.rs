//! Scripts that never end, use up the memory, break the engine or throw strange things. Each
//! ends within its limit plus half a second, by itself: the application would stop the process
//! only much later here. The next script of the same send works as usual.
#![cfg(any(target_os = "macos", windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod script_common;

use api_scripts::{Answer, Phase, ResponseBody};
use script_common::{Bench, response};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

/// The computers of CI with Windows need longer until the memory is used up.
const LIMIT: Duration = Duration::from_secs(if cfg!(windows) { 4 } else { 1 });
/// Half a second, the 50 ms before the program ends itself, and time for a busy computer.
const LATE: Duration = Duration::from_millis(1500);

const TIMEOUT: &str = "script execution timeout";
const STUCK: &str = "sandbox not responding";
const MEMORY: &str = "the script used too much memory";
const STACK: &str = "Maximum call stack size exceeded";
const UNREADABLE: &str = "The script threw a value that cannot be read";
const FINE: &str = "";

/// Name, script, body of the response, and a part of the last error.
type Case = (&'static str, &'static str, String, &'static str);

/// Scripts of one send share the built-in objects, as in Postman. After these the next script of
/// the same send does not work, but the next send does.
const SPOIL_THE_REST: [&str; 3] = ["no push", "no lists", "a prototype that throws"];

fn cases() -> Vec<Case> {
    let endless = [
        ("while(true)", "while (true) {}", STUCK),
        (
            "while(true) in a test",
            "pm.test('x', () => { while (true) {} })",
            STUCK,
        ),
        (
            "while(true) that catches errors",
            "while (true) { try { while (true) {} } catch (e) {} finally { continue; } }",
            STUCK,
        ),
        (
            "promises: a chain",
            "const f = () => Promise.resolve().then(f); f();",
            STUCK,
        ),
        (
            "promises: await in a loop",
            "while (true) await null;",
            STUCK,
        ),
        (
            "queueMicrotask",
            "const f = () => queueMicrotask(f); f();",
            STUCK,
        ),
        (
            "timers: a chain",
            "const f = () => setTimeout(f, 0); f();",
            TIMEOUT,
        ),
        ("timers: an interval", "setInterval(() => {}, 1);", TIMEOUT),
        (
            "timers: setImmediate",
            "const f = () => setImmediate(f); f();",
            TIMEOUT,
        ),
        (
            "timers: one of an hour",
            "setTimeout(() => {}, 3600000);",
            TIMEOUT,
        ),
        (
            "a promise that never settles",
            "await new Promise(() => {});",
            TIMEOUT,
        ),
        (
            "pm.test in a chain of timers",
            "let i = 0; const f = () => { pm.test('t' + i++, () => {}); setTimeout(f, 50); }; f();",
            TIMEOUT,
        ),
        ("regex", "/^(a+)+$/.test('a'.repeat(40) + 'b');", STUCK),
        (
            "regex in replace",
            "('x'.repeat(50000)).replace(/(x+x+)+y/g, '');",
            STUCK,
        ),
        (
            "a getter",
            "const p = new Proxy({}, { get () { while (true); } }); pm.environment.set('x', p.a);",
            STUCK,
        ),
        ("recursion", "const f = () => f(); f();", STACK),
        (
            "recursion that catches",
            "const f = () => { try { f(); } finally { f(); } }; f();",
            STUCK,
        ),
        ("eval", "while (true) eval('1+1');", STUCK),
        // Native code that does not look at the time.
        (
            "PBKDF2 with 4 billion rounds",
            "require('crypto-js').PBKDF2('p', 's', { iterations: 4000000000 });",
            STUCK,
        ),
        (
            "a long text from many small ones",
            "let s = ''; for (let i = 0; i < 1e6; i++) s = 'a' + s + 'b'; pm.environment.set('n', s.length);",
            STUCK,
        ),
        (
            "a list with one large index",
            "const a = []; a[4294967294] = 1; pm.environment.set('a', a);",
            STUCK,
        ),
        ("join of a huge list", "Array(1 << 28).join('abc')", STUCK),
        // After the script itself has ended.
        (
            "toJSON of a variable",
            "pm.environment.set('a', { toJSON () { while (true); } });",
            STUCK,
        ),
        (
            "toJSON of the visualizer",
            "pm.visualizer.set('', { toJSON () { while (true); } });",
            STUCK,
        ),
        (
            "message of an error",
            "throw { get message () { while (true); } };",
            STUCK,
        ),
        (
            "headers of the request",
            "pm.request.headers = new Proxy({}, { get () { while (true); } });",
            STUCK,
        ),
        (
            "a template of the visualizer",
            "pm.visualizer.set('{{#each a}}{{#each ../a}}{{#each ../../a}}{{#each ../../../a}}x{{/each}}{{/each}}{{/each}}{{/each}}', { a: new Array(1000).fill(0) });",
            STUCK,
        ),
        // What the sandbox itself needs to notice the end.
        (
            "no push",
            "Array.prototype.push = () => { throw 1; }; pm.sendRequest('http://main.test/');",
            "The changes of this script are lost: 1",
        ),
        (
            "no lists",
            "Array.prototype.forEach = Array.prototype[Symbol.iterator] = null;",
            STUCK,
        ),
    ];
    let memory = [
        (
            "lists",
            "const a = []; while (true) a.push(new Array(1000).fill(1));",
            MEMORY,
        ),
        (
            "a text that doubles",
            "let s = 'x'; while (true) s += s;",
            "string too long",
        ),
        (
            "typed arrays",
            "const a = []; while (true) a.push(new Uint8Array(1 << 26).fill(1));",
            MEMORY,
        ),
        (
            "random bytes",
            "const a = []; while (true) a.push(crypto.getRandomValues(new Uint8Array(65536)));",
            MEMORY,
        ),
        (
            "native text",
            "const a = [], b = new Uint8Array(1 << 24).fill(97), t = new TextDecoder(); while (true) a.push(t.decode(b));",
            MEMORY,
        ),
        (
            "native bytes",
            "const a = [], s = 'x'.repeat(1 << 24), t = new TextEncoder(); while (true) a.push(t.encode(s));",
            MEMORY,
        ),
        ("1 GB at once", "new Uint8Array(1 << 30)", MEMORY),
        // QuickJS loses an object when it is refused memory at these places. Freeing the engine
        // then ends the process before it has told the reason.
        (
            "small buffers",
            "const b = Buffer.from('abc'), a = [], pad = new Uint8Array(42e7); while (true) a.push(b.slice(1, 1));",
            MEMORY,
        ),
        (
            "small buffers after a promise",
            "const pad = new Uint8Array(35e7); await null; [].inGroups.apply(Buffer.from('abc'), [Infinity, {}]);",
            MEMORY,
        ),
        (
            "a script that catches it",
            "const a = []; while (true) { try { a.push(new Uint8Array(1 << 26)); } catch { a.push(1); } }",
            MEMORY,
        ),
    ];
    let strange = [
        (
            "a deep object in the Console",
            "let o = {}; for (let i = 0; i < 1e5; i++) o = { o }; console.log(o);",
            FINE,
        ),
        (
            "a deep object in a variable",
            "let o = {}; for (let i = 0; i < 1e5; i++) o = { o }; pm.environment.set('o', o);",
            STACK,
        ),
        (
            "300 levels in a variable",
            "let o = {}; for (let i = 0; i < 300; i++) o = { o }; pm.environment.set('o', o);",
            "a value has more than 200 levels",
        ),
        (
            "a deep object in structuredClone",
            "let o = {}; for (let i = 0; i < 1e5; i++) o = { o }; structuredClone(o);",
            STACK,
        ),
        (
            "a deep object that is freed",
            "let o = {}; for (let i = 0; i < 1e6; i++) o = { o }; o = null;",
            FINE,
        ),
        (
            "a deep regex",
            "new RegExp('('.repeat(1e5) + ')'.repeat(1e5)).test('a')",
            "too many captures",
        ),
        (
            "deep code",
            "eval('('.repeat(1e5) + '1' + ')'.repeat(1e5))",
            STACK,
        ),
        (
            "a cycle",
            "const a = {}; a.a = a; console.log(a); pm.environment.set('a', a);",
            FINE,
        ),
        (
            "lone surrogates",
            "console.log('\\ud800'); pm.environment.set('s', '\\ud800'); pm.test('\\udfff', () => {});",
            FINE,
        ),
        (
            "control characters",
            "console.log('a\\u0000b\\u001b[31m'); pm.environment.set('s\\u0000', '\\u0000');",
            FINE,
        ),
        (
            "a detached buffer",
            "const b = new ArrayBuffer(8), v = new Uint8Array(b); b.transfer(); Buffer.from(v).toString('hex'); new TextDecoder().decode(v);",
            "detached",
        ),
        (
            "a buffer that shrinks while it is read",
            "const v = new Uint8Array(new ArrayBuffer(1 << 20, { maxByteLength: 1 << 20 })); Buffer.from(v).toString('hex', { valueOf () { v.buffer.resize(0); return 0; } }, 1 << 20);",
            FINE,
        ),
        (
            "shared memory",
            "const s = new Int32Array(new SharedArrayBuffer(1 << 20)); Atomics.add(s, 0, 1); structuredClone(s); console.log(s.length);",
            FINE,
        ),
        (
            "Atomics.wait",
            "Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0);",
            "cannot block",
        ),
        (
            "a prototype that throws",
            "Object.defineProperty(Object.prototype, 'reason', { get () { throw new Error('p'); } }); pm.environment.set('a', { b: 1 }); pm.test('t', () => {});",
            FINE,
        ),
        (
            "a proxy as error",
            "throw new Proxy({}, { get () { throw new Error('nested'); } });",
            UNREADABLE,
        ),
        (
            "an error with getters",
            "const e = new Error('x'); Object.defineProperty(e, 'message', { get () { throw 1; } }); throw e;",
            UNREADABLE,
        ),
        (
            "an error in finally",
            "const g = (function* () { try { while (true) yield 1; } finally { throw new Error('f'); } })(); g.next(); g.return();",
            "Error: f",
        ),
        (
            "no promises",
            "Promise.prototype.then = null;",
            "not a function",
        ),
        (
            "a request without headers and address",
            "pm.request.headers = null; pm.request.url = null;",
            FINE,
        ),
    ];
    let mut cases: Vec<Case> = Vec::new();
    for (name, code, error) in endless.into_iter().chain(memory).chain(strange) {
        cases.push((name, code, "{}".into(), error));
    }
    let nested = "[".repeat(200_000) + &"]".repeat(200_000);
    cases.push((
        "open brackets as JSON",
        "pm.response.json()",
        "[".repeat(1_000_000),
        STACK,
    ));
    cases.push(("nested JSON", "pm.response.json()", nested, STACK));
    cases
}

#[tokio::test(flavor = "multi_thread")]
async fn hostile_scripts_end_in_time_and_the_next_one_works() {
    let mut bench = Bench::new();
    bench.limits.script = LIMIT;
    bench.limits.kill_after = Duration::from_secs(60);
    let bench = Arc::new(bench);
    let places = Arc::new(Semaphore::new(4));
    let mut running = tokio::task::JoinSet::new();
    for (name, code, body, want) in cases() {
        let (bench, places) = (bench.clone(), places.clone());
        running.spawn(async move {
            let _place = places.acquire_owned().await.unwrap();
            let answer = Answer::Response(response(ResponseBody::Memory(body.into())));
            let next = "pm.test('next', () => {});";
            let mut scripts = vec![(Phase::PostResponse, code)];
            if !SPOIL_THE_REST.contains(&name) {
                scripts.push((Phase::PostResponse, next));
            }
            let mut outcome = bench.send(&scripts, answer).await;
            let last = outcome
                .errors()
                .last()
                .map(ToString::to_string)
                .unwrap_or_default();
            println!("{:5.0} ms {name}: {last}", outcome.time.as_secs_f64() * 1e3);
            let is_fine = if want.is_empty() {
                last.is_empty()
            } else if want == STUCK && name.starts_with("promises") {
                // Each turn of the chain keeps something, so the memory can end first.
                last.contains(STUCK) || last.contains(MEMORY)
            } else {
                last.contains(want)
            };
            let mut problems = Vec::new();
            if !is_fine {
                problems.push(format!("{name}: \"{last}\" instead of \"{want}\""));
            }
            if outcome.time > LIMIT + LATE {
                problems.push(format!("{name}: {:?}", outcome.time));
            }
            if scripts.len() == 1 {
                outcome = bench.test(next).await;
            }
            if outcome.tests().last().map(String::as_str) != Some("ok next") {
                problems.push(format!("{name}: the next script did not run"));
            }
            problems
        });
    }
    let problems: Vec<String> = running.join_all().await.into_iter().flatten().collect();
    assert!(problems.is_empty(), "{problems:#?}");
}
