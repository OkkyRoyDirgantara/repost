//! Scripts that call everything they can reach with values of every kind. Whatever they do, the
//! process answers until it is told to stop, what arrives stays within its limits, and nothing of
//! another host or of the user is in it.
#![cfg(any(target_os = "macos", windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod script_common;

use api_scripts::{Answer, Phase, ResponseBody, ScriptCookie};
use script_common::backend::TestBackend;
use script_common::{Bench, response};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

const CODE: &str = r#"
    let state = SEED >>> 0;
    // With one of these for all, the messages of the sandbox have another form.
    for (const of of [Object, Array]) Object.defineProperty(of.prototype, 'toJSON', { value: undefined });
    const below = (n) => { state = (Math.imul(state, 1103515245) + 12345) >>> 0; return (state >>> 8) % n; };
    const pick = (list) => list[below(list.length)];
    const R = Reflect, own = Object.getOwnPropertyNames, start = Date.now(), now = Date.now, kept = [], say = console.info;
    const evil = (value) => ({ toString() { mess(); return value; }, valueOf() { mess(); return value; }, toJSON() { mess(); return value; }, then(f) { mess(); f(value); } });
    const mess = () => { const b = pick(kept); try { if (b && b.buffer) b.buffer.resize(below(5000)); } catch {} };
    const bytes = () => { const b = new Uint8Array(new ArrayBuffer(1000, { maxByteLength: 9000 })); kept.push(b); return b; };
    const make = [
        () => undefined, () => null, () => true, () => 0, () => -1, () => 1.5, () => NaN, () => Infinity, () => 300, () => 10n, () => Symbol('s'), () => '', () => 'x', () => '\ud800', () => 'x'.repeat(below(3000)),
        () => pick(['hex', 'base64', 'utf8', 'latin1', 'utf-16le', 'SHA-256', 'AES-CBC', 'raw', 'pkcs8', 'spki', 'http://main.test/', 'http://other.test/', 'session', '{"a":1}', '<a><b/></a>', '{{x}}', '{{$guid}}', 'get', '__proto__', 'constructor']),
        () => ({}), () => [], () => [1, [2, [3]]], () => ({ a: { b: 1 } }), () => () => 1, () => async () => { throw new Error('later'); }, () => new Proxy({}, { get: (t, k) => (k === Symbol.toPrimitive ? undefined : pick(make)()) }),
        bytes, () => new Uint8Array(16), () => new ArrayBuffer(32), () => new Uint8Array(new SharedArrayBuffer(8)), () => new DataView(new ArrayBuffer(8)), () => { const b = new Uint8Array(8); b.buffer.transfer(); return b; },
        () => evil(pick(['hex', 5, null, 'SHA-1'])), () => new Map([[{}, 1]]), () => new Set([1]), () => new Date(NaN), () => /x/gy, () => new Error('e'), () => Promise.resolve(1), () => Object.create(null), () => pm, () => pm.request, () => pm.response, () => pm.cookies, () => Buffer.from('abc'), () => ({ name: 'AES-GCM', iv: bytes(), length: 256, hash: 'SHA-256', public: 1 }),
        () => ({ url: 'http://main.test/', method: 'POST', body: { mode: pick(['raw', 'file', 'formdata', 'x']), raw: 'x', file: { src: '/etc/passwd' }, formdata: [{ key: 'f', type: 'file', src: ['/etc/passwd'] }] } }), () => pick(kept), () => ({ $secret: 's1' }), () => (error, value) => { kept.push(value); },
    ];
    // Not every name is there in every version.
    const roots = 'Buffer URL URLSearchParams TextDecoder TextEncoder crypto crypto.subtle structuredClone Blob File atob btoa queueMicrotask AbortController pm pm.test pm.expect pm.request pm.response pm.cookies pm.cookies.jar() pm.environment pm.globals pm.variables pm.collectionVariables pm.execution pm.visualizer pm.info postman CryptoJS _ cheerio xml2Json tv4 Array Object Function Promise Reflect Symbol JSON RegExp String Error Uint8Array ArrayBuffer DataView Map WeakRef BigInt Date console Math'
        .split(' ').map((name) => { try { return eval(name); } catch { return null; } })
        .concat(['ajv', 'chai', 'uuid', 'moment', 'csv-parse/lib/sync', 'postman-collection', 'events', 'stream', 'util', 'url', 'path', 'assert', 'querystring', 'string-decoder', 'timers', 'punycode'].map((name) => { try { return require(name); } catch { return null; } }));
    // Those that take the sandbox itself away, wait for ever, or only use up the time.
    const leave = /^(eval|Function|wait|waitAsync|skipRequest|repeat|padStart|padEnd|fill|range|rangeRight|times|debounce|throttle|setInterval|setTimeout|delay|defer|loadAsync|freeze|seal|preventExtensions|setPrototypeOf|defineProperty|defineProperties|deleteProperty|assign|set|PBKDF2|EvpKDF|generateKey|runInContext|mixin|noConflict|__defineGetter__|__defineSetter__|update|runRequest|populate|repopulate|assimilate)$/;
    // The list of changes that the sandbox keeps. Who breaks it breaks the result of the script.
    const inner = /^(mutations|_postman.*|toJSON|__proto__|prototype)$/;
    const members = (value) => { const out = []; for (let v = value, i = 0; v && i < 4; v = Object.getPrototypeOf(v), i++) out.push(...own(v)); return out; };
    let calls = 0;
    while (now() - start < 400) {
        let target = pick(roots), name = null, holder = null;
        for (let i = 0; i < 3; i++) {
            if (target === null || (typeof target !== 'object' && typeof target !== 'function')) break;
            const names = members(target);
            if (names.length === 0) break;
            name = pick(names); holder = target;
            if (inner.test(String(name))) { target = null; break; }
            try { target = target[name]; } catch { target = null; }
            if (typeof target === 'function' && below(3)) break;
        }
        if (typeof target !== 'function' || leave.test(String(name)) || leave.test(target.name)) continue;
        const args = Array.from({ length: below(5) }, () => pick(make)());
        // An error that nobody catches ends the script earlier.
        if (++calls % 50 === 0) say('CALLS ' + calls);
        let result;
        try { result = below(4) ? R.apply(target, below(5) ? holder : pick(make)(), args) : R.construct(target, args); } catch {}
        if (result && typeof result.catch === 'function') { try { result.catch(() => {}); } catch {} }
        if (below(4) === 0 && result) roots.push(result);
        if (below(20) === 0) await null;
    }
"#;

fn cookie(domain: &str, value: &str) -> ScriptCookie {
    ScriptCookie {
        name: "session".into(),
        value: value.into(),
        domain: domain.into(),
        path: "/".into(),
        ..ScriptCookie::default()
    }
}

/// `SCRIPT_FUZZ_SECS` makes it longer, and `SCRIPT_FUZZ_SEED` starts with another number.
#[tokio::test(flavor = "multi_thread")]
async fn whatever_a_script_calls() {
    let number = |name: &str, otherwise: u64| {
        std::env::var(name).map_or(otherwise, |text| text.parse().unwrap())
    };
    let end = Instant::now() + Duration::from_secs(number("SCRIPT_FUZZ_SECS", 4));
    let mut seed = number("SCRIPT_FUZZ_SEED", 1);
    let mut bench = Bench::new();
    bench.limits.script = Duration::from_secs(2);
    bench.backend = Arc::new(TestBackend {
        answers: Some(Arc::new(|_| {
            Box::pin(async { Ok(response(ResponseBody::Memory("{\"a\":1}".into()))) })
        })),
        ..TestBackend::default()
    });
    let bench = Arc::new(bench);
    let places = Arc::new(Semaphore::new(4));
    let mut running = tokio::task::JoinSet::new();
    let (mut sends, mut calls, mut unknown) = (0, 0_u64, Vec::new());
    let mut take = |(seed, count, wrong): (u64, u64, Vec<String>)| {
        sends += 1;
        calls += count;
        unknown.extend(wrong.into_iter().map(|text| format!("seed {seed}: {text}")));
    };
    while Instant::now() < end {
        let place = places.clone().acquire_owned().await.unwrap();
        while let Some(done) = running.try_join_next() {
            take(done.unwrap());
        }
        let bench = bench.clone();
        running.spawn(async move {
            let done = one(&bench, seed).await;
            drop(place);
            done
        });
        seed += 1;
    }
    for done in running.join_all().await {
        take(done);
    }
    println!("FUZZ {sends} sends, {calls} calls");
    assert!(unknown.is_empty(), "{}", unknown.join("\n"));
    assert!(calls > sends * 100, "it tried too little");
}

/// The seed, how many calls the script made, and what must not be.
async fn one(bench: &Bench, seed: u64) -> (u64, u64, Vec<String>) {
    {
        let mut jar = bench.backend.jar.lock().unwrap();
        jar.put(cookie("main.test", "mine"));
        jar.put(cookie("other.test", "s3cret-of-other"));
    }
    let code = CODE.replace("SEED", &seed.to_string());
    let answer = Answer::Response(response(ResponseBody::Memory(r#"{"a":[1,2]}"#.into())));
    let outcome = bench.send(&[(Phase::PostResponse, &code)], answer).await;
    let mut wrong = Vec::new();
    let shown = format!("{:?} {:?}", outcome.logs(), outcome.errors());
    if shown.contains("s3cret") {
        wrong.push("a cookie of another host".to_owned());
    }
    if outcome.time > bench.limits.script + Duration::from_secs(3) {
        wrong.push(format!("it took {:?}", outcome.time));
    }
    for error in outcome.errors() {
        let text = format!("{}: {}", error.name, error.message);
        if text.contains("process ended") || text.contains("cannot be read by the application") {
            wrong.push(text);
        }
    }
    let calls = outcome
        .logs()
        .iter()
        .rev()
        .find_map(|text| text.strip_prefix("CALLS ")?.parse().ok())
        .unwrap_or(0);
    (seed, calls, wrong)
}
