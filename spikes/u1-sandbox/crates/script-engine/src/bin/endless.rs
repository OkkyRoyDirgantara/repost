//! endless [script-host] [seconds]: scripts that never stop. Each must end
//! within limit + 1 s, and the next script must run as usual.

use script_engine::probe::{Probe, footprint, mb};
use serde_json::json;
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut probe = Probe::from_args()?;
    let seconds = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(2.0);
    probe.limits.script = Duration::from_secs_f64(seconds);
    let end = probe.limits.script + probe.limits.kill_after;
    let none = || json!({ "values": [] });
    let cases = [
        ("while(true)", "while (true) {}"),
        ("while(true) in a test", "pm.test('x', () => { while (true) {} })"),
        ("while(true) that catches errors", "while (true) { try { while (true) {} } catch (e) {} finally { continue; } }"),
        ("promise chain", "const f = () => Promise.resolve().then(f); f();"),
        ("async loop", "while (true) await null;"),
        ("queueMicrotask chain", "const f = () => queueMicrotask(f); f();"),
        ("timer chain", "const f = () => setTimeout(f, 0); f();"),
        ("interval", "setInterval(() => {}, 1);"),
        ("setImmediate chain", "const f = () => setImmediate(f); f();"),
        ("one timer of an hour", "setTimeout(() => {}, 3600000);"),
        ("promise that never settles", "await new Promise(() => {});"),
        ("test that never calls done", "pm.test('x', (done) => {});"),
        ("pm.test inside a timer chain", "let i = 0; const f = () => { pm.test('t' + i++, () => {}); setTimeout(f, 50); }; f();"),
        ("catastrophic regex", "/^(a+)+$/.test('a'.repeat(40) + 'b');"),
        ("catastrophic regex, replace", "('x'.repeat(50000)).replace(/(x+x+)+y/g, '');"),
        ("getter recursion by proxy", "const p = new Proxy({}, { get: (t, k, r) => { while (true) {} } }); pm.environment.set('x', p.a);"),
        ("endless recursion", "const f = () => f(); f();"),
        ("endless recursion that catches", "const f = () => { try { f(); } finally { f(); } }; f();"),
        ("memory: array growth", "const a = []; while (true) a.push(new Array(1000).fill(1));"),
        ("memory: string doubling", "let s = 'x'; while (true) s += s;"),
        ("memory: big typed arrays", "const a = []; while (true) a.push(new Uint8Array(1 << 26).fill(1));"),
        ("memory: random bytes", "const a = []; while (true) a.push(crypto.getRandomValues(new Uint8Array(65536)));"),
        ("memory: native text", "const a = [], b = new Uint8Array(1 << 24).fill(97), t = new TextDecoder(); while (true) a.push(t.decode(b));"),
        ("memory: native bytes", "const a = [], s = 'x'.repeat(1 << 24), t = new TextEncoder(); while (true) a.push(t.encode(s));"),
        ("memory: growth in promises", "const a = []; while (true) { a.push('y'.repeat(1e6) + a.length); await null; }"),
        ("memory: 1 GB at once", "new Uint8Array(1 << 30)"),
        ("huge join", "Array(1 << 28).join('abc')"),
        ("huge sort", "const a = Array.from({ length: 5e6 }, () => Math.random()); while (true) a.sort();"),
        ("JSON.stringify of a cycle of getters", "const o = { get a() { return o; } }; const s = () => { try { return JSON.stringify(o); } catch (e) { return s(); } }; s();"),
        ("BigInt power", "let x = 3n; while (true) x = x * x;"),
        ("native pbkdf2 with 4 billion rounds", "require('crypto-js').PBKDF2('p', 's', { iterations: 4000000000 });"),
        ("many timers", "for (let i = 0; i < 1e9; i++) setTimeout(() => {}, 1e6);"),
        ("eval loop", "while (true) eval('1+1');"),
        ("Atomics.wait", "Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0);"),
    ];
    let mut bad = 0;
    for (name, code) in cases {
        let mut runner = probe.runner();
        let mut host = probe.host()?;
        let pid = host.pid();
        // Watch the memory of the host while it runs.
        let (stop, watch) = std::sync::mpsc::channel::<()>();
        let watcher = std::thread::spawn(move || {
            let mut peak = 0;
            while watch.recv_timeout(Duration::from_millis(5)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                peak = footprint(pid).1.max(peak);
            }
            peak
        });
        let o = probe.run(&mut runner, &mut host, code, Some(b"{}"), none());
        drop(stop);
        let peak = watcher.join().unwrap_or(0);
        let late = o.time > end + Duration::from_millis(100);
        // The next send, as the application would do it.
        let mut next_host = if o.result.host_lost { probe.host()? } else { host };
        let next = probe.run(&mut runner, &mut next_host, "pm.test('next', () => pm.expect(pm.response.json().a).to.equal(1))", Some(br#"{"a":1}"#), none());
        let next_ok = next.result.error.is_none() && next.tests.len() == 1 && next.tests[0]["passed"] == true;
        if late || !next_ok {
            bad += 1;
        }
        println!(
            "{} {name}: {:.2} s, {}, \"{}\", host peak {:.0} MB, next script {} in {:.0} ms",
            if late || !next_ok { "BAD" } else { "ok " },
            o.time.as_secs_f64(),
            if o.result.host_lost { "process stopped" } else { "process kept" },
            o.error().lines().next().unwrap_or_default(),
            mb(peak),
            if next_ok { "ok" } else { "FAILED" },
            next.time.as_secs_f64() * 1e3,
        );
    }
    println!("{bad} bad");
    Ok(())
}
