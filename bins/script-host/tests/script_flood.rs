//! Scripts that send as much as they can. Whatever a script does, the application may need at
//! most 200 MB more for one send (architecture section 5.2).
//!
//! The highest memory use of a process can only be asked for as a whole, so [`floods`] starts
//! this test program again for each case.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod script_common;

use script_common::footprint::{footprint, mb};
use script_common::server::EchoServer;
use script_common::{Bench, Outcome};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const MOST: f64 = 200.0;
const MEMORY: &str = "the script used too much memory";

struct Case {
    name: &'static str,
    code: String,
    /// What has to be true at the end.
    check: fn(&Outcome),
}

fn ends_with(want: &'static str, outcome: &Outcome) {
    let errors = outcome.errors();
    let texts: Vec<String> = errors.iter().map(ToString::to_string).collect();
    assert!(texts.iter().any(|text| text.contains(want)), "{texts:?}");
}

fn is_done(outcome: &Outcome) {
    assert!(outcome.errors().is_empty(), "{:?}", outcome.errors());
}

fn cases(server: &EchoServer) -> Vec<Case> {
    let mut cases = Vec::new();
    let mut add = |name, code: &str, check: fn(&Outcome)| {
        let code = code.replace("$URL", &server.url("/x?size="));
        cases.push(Case { name, code, check });
    };
    add("nothing", ";", is_done);
    add(
        "console: short entries",
        "while (true) console.log('x', 1);",
        |o| {
            assert_eq!(o.logs().len(), 5000);
            ends_with("sandbox not responding", o);
        },
    );
    add(
        "console: entries of 1,000 characters",
        "const s = 'x'.repeat(1000); while (true) console.log(s);",
        |o| {
            assert_eq!(o.logs().len(), 5000);
        },
    );
    add(
        "console: entries of 900 KB",
        "const s = 'x'.repeat(900000); while (true) console.log(s);",
        |o| {
            assert!((10..20).contains(&o.logs().len()), "{}", o.logs().len());
        },
    );
    add(
        "console: entries of 10 MB",
        "const s = 'x'.repeat(1e7); while (true) console.log(s);",
        |o| {
            assert_eq!(o.logs().len(), 0);
            assert!(
                o.notices()[0].ends_with("log entries dropped"),
                "{:?}",
                o.notices()
            );
        },
    );
    add(
        "console: objects",
        "const o = _.range(200).map((i) => ({ i, s: 'text' })); while (true) console.log(o);",
        |o| ends_with("sandbox not responding", o),
    );
    add(
        "console: 100,000 entries, then the end",
        "for (let i = 0; i < 100000; i++) console.log('entry', i); pm.environment.set('done', 'yes'); pm.test('end', () => {});",
        |o| {
            is_done(o);
            assert_eq!(
                (o.logs().len(), o.tests().len(), o.summary.changes.len()),
                (5000, 1, 1)
            );
            assert_eq!(o.notices(), ["95000 log entries dropped"]);
        },
    );
    add(
        "variables: new names",
        "let i = 0; while (true) pm.environment.set('k' + i++, 'v');",
        |o| {
            assert_eq!(o.summary.changes.len(), 0);
        },
    );
    add(
        "variables: 10,000 names",
        "for (let i = 0; i < 10000; i++) pm.environment.set('k' + i, 'value ' + i);",
        |o| {
            is_done(o);
            assert_eq!(o.summary.changes.len(), 10_000);
        },
    );
    add(
        "variables: 10,001 names",
        "for (let i = 0; i < 10001; i++) pm.environment.set('k' + i, 'value ' + i);",
        |o| {
            ends_with("more than 10000 variables changed in one script", o);
        },
    );
    add(
        "variables: one name 100,000 times",
        "for (let i = 0; i < 1e5; i++) pm.environment.set('k', i);",
        |o| {
            is_done(o);
            assert_eq!(o.summary.changes.len(), 1);
        },
    );
    add(
        "variables: a value of 10 MB",
        "pm.environment.set('k', 'x'.repeat(1e7));",
        |o| {
            is_done(o);
            assert_eq!(o.summary.changes.len(), 1);
        },
    );
    add(
        "variables: a value of 20 MB",
        "pm.environment.set('k', 'x'.repeat(2e7));",
        |o| {
            ends_with("variable changes above 16 MB in one script", o);
        },
    );
    add(
        "variables: a value of 40 MB",
        "pm.environment.set('k', 'x'.repeat(4e7));",
        |o| {
            ends_with("more than 32 MB of results and requests in one script", o);
        },
    );
    // The two scripts of the second measurement: 847 and 1,200 MB in the trial.
    add(
        "variables: a list of 10 million numbers",
        "pm.environment.set('k', new Array(1e7).fill(1));",
        |o| {
            ends_with("in one script", o);
        },
    );
    add(
        "visualizer: a list of 15 million numbers",
        "pm.visualizer.set('x', new Array(1.5e7).fill(1));",
        |o| ends_with(MEMORY, o),
    );
    add(
        "variables: 3 million objects",
        "pm.environment.set('k', Array.from({ length: 3e6 }, () => ({})));",
        |o| ends_with(MEMORY, o),
    );
    add(
        "variables: 3 million lists",
        "pm.globals.set('k', Array.from({ length: 3e6 }, () => []));",
        |o| ends_with(MEMORY, o),
    );
    add(
        "variables: 1 million names in an object",
        "const o = {}; for (let i = 0; i < 1e6; i++) o['k' + i] = i; pm.globals.set('k', o);",
        |o| ends_with("variable changes above 16 MB in one script", o),
    );
    add(
        "tests: endless",
        "let i = 0; while (true) pm.test('t' + i++, () => {});",
        |o| {
            assert_eq!(o.tests().len(), 10_000);
            ends_with("more than 10000 test results in one script", o);
        },
    );
    add(
        "tests: names of 1 MB",
        "const s = 'x'.repeat(1e6); while (true) pm.test(s, () => {});",
        |o| {
            ends_with("more than 64 MB of results and requests in one script", o);
        },
    );
    add(
        "tests: errors of 1 MB",
        "const s = 'x'.repeat(1e6); while (true) pm.test('t', () => { throw new Error(s); });",
        |o| {
            ends_with("more than 64 MB of results and requests in one script", o);
        },
    );
    add(
        "tests: the old interface",
        "for (let i = 0; i < 1e5; i++) tests['t' + i] = false;",
        |o| {
            ends_with("more than 10000 test results in one script", o);
        },
    );
    add(
        "errors: endless",
        "const f = () => { setTimeout(f, 0); throw new Error('x'.repeat(1e5)); }; f();",
        |o| ends_with("more than 64 MB of results and requests in one script", o),
    );
    add(
        "requests: endless",
        "while (true) pm.sendRequest('$URL10');",
        |o| ends_with("more than 1000 requests in one script", o),
    );
    add(
        "requests: 500 at once",
        "const r = await Promise.all(Array.from({ length: 500 }, () => pm.sendRequest('$URL1000'))); pm.environment.set('done', r.length);",
        |o| {
            is_done(o);
            assert_eq!(o.summary.changes.len(), 1);
        },
    );
    add(
        "requests: a chain without end",
        "const f = () => pm.sendRequest('$URL10', f); f();",
        |o| {
            ends_with("more than 1000 requests in one script", o);
        },
    );
    add(
        "requests: 100 with 5 MB",
        "const raw = 'x'.repeat(5e6); for (let i = 0; i < 100; i++) pm.sendRequest({ url: '$URL10', method: 'POST', body: { mode: 'raw', raw } });",
        |o| {
            ends_with("more than 64 MB of results and requests in one script", o);
        },
    );
    add(
        "requests: many small values",
        "const header = Array.from({ length: 30000 }, () => ({ key: 'a', value: 'b' })); for (let i = 0; i < 12; i++) pm.sendRequest({ url: '$URL10', header });",
        |o| {
            // The SDK takes some seconds for them, so a slow computer reaches the limit.
            let late = |error: &api_scripts::ScriptError| error.message.contains("respond");
            assert!(o.errors().iter().all(late), "{:?}", o.errors());
        },
    );
    add(
        "requests: 100 responses of 20 MB",
        "for (let i = 0; i < 100; i++) pm.sendRequest('$URL20000000');",
        |o| ends_with(MEMORY, o),
    );
    add(
        "requests: 40 responses of 49 MB",
        "for (let i = 0; i < 40; i++) pm.sendRequest('$URL49000000');",
        |o| ends_with(MEMORY, o),
    );
    add(
        "requests: responses for a busy script",
        "for (let i = 0; i < 100; i++) pm.sendRequest('$URL20000000'); setTimeout(() => { while (true); }, 50);",
        |o| {
            ends_with("sandbox not responding", o);
        },
    );
    add(
        "requests: small responses for a busy script",
        "for (let i = 0; i < 100; i++) pm.sendRequest('$URL4000000'); setTimeout(() => { while (true); }, 50);",
        |o| {
            ends_with("sandbox not responding", o);
        },
    );
    add(
        "requests: a response of 1 GB",
        "pm.sendRequest('$URL1000000000', (e, r) => { pm.environment.set('done', String(e && e.message)); });",
        |o| {
            is_done(o);
            let changes = &o.summary.changes;
            assert_eq!(changes.len(), 1);
        },
    );
    add(
        "cookies: endless",
        "const j = pm.cookies.jar(); for (let i = 0; i < 11000; i++) j.set('http://main.test/', 'c' + i, 'v', () => {});",
        |o| {
            ends_with("more than 10000 cookie or vault calls in one script", o);
        },
    );
    add(
        "visualizer: 20 MB of data",
        "pm.visualizer.set('{{x}}', { x: 'y'.repeat(2e7) });",
        is_done,
    );
    // A message of 1 MB that is much more when each use of the text counts.
    add(
        "visualizer: one text of 1 MB, 60 times",
        "pm.visualizer.set('', { x: new Array(60).fill('y'.repeat(1e6)) });",
        is_done,
    );
    add(
        "visualizer: one text of 1 MB, 100 times",
        "pm.visualizer.set('', { x: new Array(100).fill('y'.repeat(1e6)) });",
        |o| {
            ends_with("more than 64 MB of results and requests in one script", o);
        },
    );
    add(
        "request: 400,000 small values",
        "pm.request.body = { mode: 'raw', x: new Array(4e5).fill('a') };",
        is_done,
    );
    add(
        "request: 600,000 small values",
        "pm.request.body = { mode: 'raw', x: new Array(6e5).fill('a') };",
        |o| {
            ends_with("more than 64 MB of results and requests in one script", o);
        },
    );
    add(
        "setNextRequest: a name of 30 MB",
        "pm.execution.setNextRequest('y'.repeat(3e7));",
        is_done,
    );
    add(
        "request: a body of 20 MB",
        "pm.request.body = { mode: 'raw', raw: 'y'.repeat(2e7) };",
        is_done,
    );
    add(
        "a frame of 31 MB that is only lists",
        "const a = []; for (let i = 0; i < 5e6; i++) a.push([]); pm.visualizer.set('', a);",
        |o| ends_with(MEMORY, o),
    );
    add(
        "everything at once",
        "
        for (let i = 0; i < 17; i++) console.log('x'.repeat(900000));
        for (let i = 0; i < 10; i++) pm.sendRequest('$URL4900000');
        for (let i = 0; i < 400; i++) pm.test('t', () => { throw new Error('y'.repeat(60000)); });
        pm.visualizer.set('{{x}}', { x: 'z'.repeat(7e6) });
        pm.environment.set('k', 'v'.repeat(1.5e7));",
        |o| {
            is_done(o);
            assert_eq!(
                (o.logs().len(), o.tests().len(), o.summary.changes.len()),
                (17, 400, 1)
            );
            assert!(o.summary.visualizer.is_some());
        },
    );
    // The script is busy while the responses arrive, so they wait in the application.
    add(
        "everything at once, with a request of 30 MB",
        "
        for (let i = 0; i < 17; i++) console.log('x'.repeat(900000));
        for (let i = 0; i < 10; i++) pm.sendRequest('$URL4900000');
        await new Promise((go) => setTimeout(go, 1));
        for (const end = Date.now() + 700; Date.now() < end;);
        for (let i = 0; i < 450; i++) pm.test('t', () => { throw new Error('y'.repeat(60000)); });
        pm.request.body = { mode: 'raw', raw: 'z'.repeat(3e7) };",
        |o| {
            is_done(o);
            assert_eq!((o.logs().len(), o.tests().len()), (17, 450));
        },
    );
    cases
}

/// One case. Prints a line that [`floods`] reads.
#[test]
#[ignore = "started by the test `floods`, once for each case"]
fn one_flood() {
    let number: usize = std::env::var("SCRIPT_FLOOD").unwrap().parse().unwrap();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let server = EchoServer::start();
        let case = cases(&server).swap_remove(number);
        let mut bench = Bench::new();
        // Enough to use up every limit. Those that end by themselves need the usual time.
        let is_endless = case.code.contains("while (true)") || case.code.contains("f();");
        bench.limits.script = Duration::from_secs(if is_endless { 3 } else { 10 });
        let me = i32::try_from(std::process::id()).unwrap();
        bench.pre("console.log(1)").await.fine();
        let before = footprint(me).0;
        let outcome = bench.send(&[(api_scripts::Phase::PreRequest, &case.code)], api_scripts::Answer::Failed).await;
        let growth = mb(footprint(me).1.saturating_sub(before));
        let error = outcome.errors().last().map(ToString::to_string).unwrap_or_default();
        println!(
            "FLOOD {growth:.0} MB\t{}: {:.2} s, {} log entries, {} tests, {} changes, {} errors, last \"{}\", {:?}",
            case.name,
            outcome.time.as_secs_f64(),
            outcome.logs().len(),
            outcome.tests().len(),
            outcome.summary.changes.len(),
            outcome.summary.errors,
            error.chars().take(80).collect::<String>(),
            outcome.notices(),
        );
        (case.check)(&outcome);
        // The next send works as usual.
        let next = bench.pre("pm.environment.set('ok', 1)").await.fine();
        assert_eq!(next.summary.changes.len(), 1);
        assert!(growth <= MOST, "{}: {growth:.0} MB", case.name);
    });
}

#[test]
fn floods() {
    let count = cases(&EchoServer::start()).len();
    let next = AtomicUsize::new(0);
    let work = || {
        let mut failed = Vec::new();
        loop {
            let number = next.fetch_add(1, Ordering::Relaxed);
            if number >= count {
                return failed;
            }
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "one_flood", "--ignored", "--nocapture"])
                .env("SCRIPT_FLOOD", number.to_string())
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&output.stdout);
            let line = text
                .lines()
                .find_map(|line| Some(line.split_once("FLOOD ")?.1));
            println!("{}", line.unwrap_or("no result"));
            if !output.status.success() {
                let errors = String::from_utf8_lossy(&output.stderr).into_owned();
                failed.push(format!("{}\n{errors}", line.unwrap_or("no result")));
            }
        }
    };
    let failed: Vec<String> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..3).map(|_| scope.spawn(work)).collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap())
            .collect()
    });
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
