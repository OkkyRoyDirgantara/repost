//! flood [script-host] [number]: scripts that send as much as they can.
//! Without a number, runs every case in a process of its own, so that the
//! highest memory use belongs to that case alone.

use script_engine::probe::{Probe, footprint, mb};
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    time::Duration,
};

type Any = Box<dyn std::error::Error>;

/// Answers every request with as many bytes as the path says.
fn server() -> std::io::Result<u16> {
    let l = TcpListener::bind(("127.0.0.1", 0))?;
    let port = l.local_addr()?.port();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            std::thread::spawn(move || {
                let mut r = BufReader::new(&s);
                let (mut line, mut first) = (String::new(), String::new());
                while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                    if first.is_empty() {
                        first = line.clone();
                    }
                    line.clear();
                }
                let size: usize = first.split(['/', ' ']).find_map(|p| p.parse().ok()).unwrap_or(2);
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n");
                let part = vec![b'a'; 64 << 10];
                let mut left = size;
                while left > 0 {
                    let n = left.min(part.len());
                    if s.write_all(&part[..n]).is_err() {
                        break;
                    }
                    left -= n;
                }
            });
        }
    });
    Ok(port)
}

fn cases(port: u16) -> Vec<(&'static str, String)> {
    let u = format!("const u = 'http://127.0.0.1:{port}/';");
    vec![
        ("nothing (baseline)", ";".into()),
        ("console: endless short entries", "while (true) console.log('x', 1);".into()),
        ("console: endless entries of 1,000 characters", "const s = 'x'.repeat(1000); while (true) console.log(s);".into()),
        ("console: endless entries of 900 KB", "const s = 'x'.repeat(900000); while (true) console.log(s);".into()),
        ("console: endless entries of 10 MB", "const s = 'x'.repeat(1e7); while (true) console.log(s);".into()),
        ("console: endless objects", "const o = _.range(200).map((i) => ({ i, s: 'text' })); while (true) console.log(o);".into()),
        ("console: 100,000 entries, then normal end", "for (let i = 0; i < 100000; i++) console.log('entry', i); pm.environment.set('done', 'yes'); pm.test('end', () => {});".into()),
        ("environment.set: endless new names", "let i = 0; while (true) pm.environment.set('k' + i++, 'v');".into()),
        ("environment.set: 10,000 new names", "for (let i = 0; i < 10000; i++) pm.environment.set('k' + i, 'value ' + i);".into()),
        ("environment.set: 100,000 new names", "for (let i = 0; i < 100000; i++) pm.environment.set('k' + i, 'value ' + i);".into()),
        ("environment.set: same name 1,000,000 times", "for (let i = 0; i < 1e6; i++) pm.environment.set('k', i);".into()),
        ("environment.set: one value of 10 MB", "pm.environment.set('k', 'x'.repeat(1e7));".into()),
        ("environment.set: one value of 40 MB", "pm.environment.set('k', 'x'.repeat(4e7));".into()),
        ("environment.set: list of 10 million numbers", "pm.environment.set('k', new Array(1e7).fill(1));".into()),
        ("environment.set: 3 million empty objects", "pm.environment.set('k', Array.from({ length: 3e6 }, () => ({})));".into()),
        ("pm.test: endless", "let i = 0; while (true) pm.test('t' + i++, () => {});".into()),
        ("pm.test: 5,000", "for (let i = 0; i < 5000; i++) pm.test('t' + i, () => {});".into()),
        ("pm.test: names of 1 MB", "const s = 'x'.repeat(1e6); while (true) pm.test(s, () => {});".into()),
        ("sendRequest: endless", format!("{u} while (true) pm.sendRequest(u + '10');")),
        ("sendRequest: 500 at once", format!("{u} const r = await Promise.all(Array.from({{ length: 500 }}, () => pm.sendRequest(u + '1000'))); pm.environment.set('done', r.length);")),
        ("sendRequest: chain without end", format!("{u} const f = () => pm.sendRequest(u + '10', f); f();")),
        ("sendRequest: 100 requests of 5 MB", format!("{u} const raw = 'x'.repeat(5e6); for (let i = 0; i < 100; i++) pm.sendRequest({{ url: u + '10', method: 'POST', body: {{ mode: 'raw', raw }} }});")),
        ("sendRequest: 100 responses of 20 MB", format!("{u} let bad = 0, ok = 0; for (let i = 0; i < 100; i++) pm.sendRequest(u + '20000000', (e) => {{ e ? bad++ : ok++; pm.environment.set('done', ok + ' ok, ' + bad + ' refused'); }});")),
        ("sendRequest: responses for a busy script", format!("{u} for (let i = 0; i < 100; i++) pm.sendRequest(u + '20000000'); setTimeout(() => {{ while (true); }}, 50);")),
        ("sendRequest: one response of 1 GB", format!("{u} pm.sendRequest(u + '1000000000', (e, r) => pm.environment.set('done', String(e && e.message)));")),
        ("cookies: endless", format!("{u} const j = pm.cookies.jar(); let i = 0; const f = () => j.set(u, 'c' + i++, 'v', f); f();")),
        ("visualizer: 20 MB of data", "pm.visualizer.set('{{x}}', { x: 'y'.repeat(2e7) });".into()),
        ("setNextRequest: 30 MB name", "pm.execution.setNextRequest('y'.repeat(3e7));".into()),
        ("request change: 20 MB body", "pm.request.body = { mode: 'raw', raw: 'y'.repeat(2e7) };".into()),
    ]
}

fn main() -> Result<(), Any> {
    let mut probe = Probe::from_args()?;
    probe.limits.script = Duration::from_secs(3);
    let me = std::process::id();
    let number: Option<usize> = std::env::args().nth(2).and_then(|n| n.parse().ok());
    let Some(number) = number else {
        for i in 0..cases(0).len() {
            std::process::Command::new(std::env::current_exe()?).arg(&probe.program).arg(i.to_string()).status()?;
        }
        return Ok(());
    };
    let port = server()?;
    let (name, code) = cases(port).swap_remove(number);
    let mut runner = probe.runner();
    let mut host = probe.host()?;
    let before = footprint(me).0;
    let pid = host.pid();
    let watcher = std::thread::spawn(move || {
        let mut peak = 0;
        loop {
            let now = footprint(pid).1;
            if now == 0 {
                return peak;
            }
            peak = now.max(peak);
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let o = probe.run(&mut runner, &mut host, &code, Some(b"{}"), json!({ "values": [] }));
    let mut next = if o.result.host_lost { probe.host()? } else { host };
    let after = probe.run(&mut runner, &mut next, "pm.test('n', () => {})", Some(b"{}"), json!({ "values": [] }));
    drop(next);
    let count = |t: &str| runner.log.iter().filter(|e| e["t"] == t).count();
    let dropped = runner.log.iter().find(|e| e["t"] == "dropped").map(|e| e["text"].as_str().unwrap_or_default().to_owned());
    let done = o.result.environment.0.iter().find(|c| c.key == "done").and_then(|c| c.value.clone());
    println!(
        "{name}: {:.2} s, app peak {:.0} MB (start {:.0}), host peak {:.0} MB, {} log entries{}, {} tests, {} requests, {} variables{}{}, next {}",
        o.time.as_secs_f64(),
        mb(footprint(me).1),
        mb(before),
        mb(watcher.join().unwrap_or(0)),
        count("console"),
        dropped.map_or(String::new(), |d| format!(" + \"{d}\"")),
        o.tests.len(),
        count("request"),
        o.result.environment.0.len(),
        done.map_or(String::new(), |d| format!(" (done: {d})")),
        if o.error().is_empty() { String::new() } else { format!(", error \"{}\"", o.error()) },
        if after.error().is_empty() && after.tests.len() == 1 { "ok" } else { "FAILED" },
    );
    Ok(())
}
