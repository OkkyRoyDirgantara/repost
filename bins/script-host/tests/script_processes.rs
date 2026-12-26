//! The processes that run scripts: when they start and end, and that no two sends share one.
//! One test in a program of its own, because it counts all processes of the program.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod script_common;

use api_scripts::Phase::{PostResponse, PreRequest};
use api_scripts::{
    Answer, ResponseBody, ScriptEvent, ScriptEventKind, ScriptHosts, ScriptJob, ScriptRun,
};
use script_common::backend::TestBackend;
use script_common::{Bench, response, scripts};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// The processes that this test program started and that are still there.
fn children() -> Vec<i32> {
    let me = std::process::id().to_string();
    let output = std::process::Command::new("/usr/bin/pgrep")
        .args(["-P", &me, "script-host"])
        .output()
        .unwrap();
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| line.parse().unwrap())
        .collect()
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

async fn ready(hosts: &ScriptHosts) -> i32 {
    hosts.keep_ready(true);
    until("a process is ready", || hosts.ready_id().is_some()).await;
    hosts.ready_id().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn processes() {
    let mut bench = Bench::new();
    assert!(children().is_empty());

    // Without a wish there is none before the first script, and none after the last one.
    bench.send(&[], Answer::Failed).await.fine();
    assert!(children().is_empty());
    bench.pre("1").await.fine();
    until("the process of a send ends", || children().is_empty()).await;

    // One is kept, and each send gets another one.
    let first = ready(&bench.hosts).await;
    bench.hosts.keep_ready(true);
    assert_eq!(children(), [first]);
    bench.pre("1").await.fine();
    until("the used one ends and another one starts", || {
        bench.hosts.ready_id().is_some_and(|id| id != first) && children().len() == 1
    })
    .await;
    // A send without scripts leaves it alone.
    let second = bench.hosts.ready_id().unwrap();
    bench.send(&[], Answer::Failed).await.fine();
    assert_eq!(bench.hosts.ready_id(), Some(second));
    // Another program ended it: the next send does not notice, neither at once nor later.
    kill(second);
    let outcome = bench.pre("console.log('works')").await.fine();
    assert_eq!(outcome.logs(), ["works"]);
    for wait in 0..12 {
        kill(ready(&bench.hosts).await);
        tokio::time::sleep(Duration::from_micros(300 * wait)).await;
        let outcome = bench.pre("console.log('works')").await.fine();
        assert_eq!(outcome.logs(), ["works"]);
        assert_eq!(outcome.events.len(), 3, "started, the entry, finished");
    }
    let third = ready(&bench.hosts).await;
    bench.hosts.keep_ready(false);
    until("nobody wants one", || children().is_empty()).await;
    assert_ne!(third, second);

    // All scripts of a send share one, but not after a stop.
    bench.limits.script = Duration::from_millis(300);
    let list = [
        (
            PreRequest,
            "shared = 1; pm.sendRequest('http://main.test/');",
        ),
        (PostResponse, "console.log(typeof shared); while (true);"),
        (PostResponse, "console.log(typeof shared)"),
    ];
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = asked.clone();
    bench.backend = Arc::new(TestBackend {
        answers: Some(Arc::new(move |_| {
            seen.lock().unwrap().push(children());
            Box::pin(async { Ok(response(ResponseBody::Memory("".into()))) })
        })),
        ..TestBackend::default()
    });
    let outcome = bench.send(&list, Answer::Failed).await;
    assert_eq!(outcome.logs(), ["number", "undefined"]);
    assert_eq!(asked.lock().unwrap()[0].len(), 1);
    until("all of them end", || children().is_empty()).await;

    // A script that is dropped in the middle takes its process with it.
    bench.limits.script = Duration::from_secs(10);
    let (hosts, limits) = (bench.hosts.clone(), bench.limits.clone());
    let (events, mut arrived) = mpsc::channel::<ScriptEvent>(16);
    let job = ScriptJob {
        scripts: scripts(&[(PreRequest, "console.log(1); while (true);")]),
        scopes: bench.scopes.clone(),
        limits,
    };
    let mut run = ScriptRun::new(
        job,
        hosts,
        bench.backend.clone(),
        events,
        CancellationToken::new(),
    );
    let running = tokio::spawn(async move { run.before(api_core::json::Value::Null).await });
    while !matches!(arrived.recv().await.unwrap().kind, ScriptEventKind::Log(_)) {}
    assert_eq!(children().len(), 1);
    running.abort();
    until("the script is gone", || children().is_empty()).await;

    several_sends_at_once().await;
    a_cancel_while_a_process_starts().await;
}

/// Each has a process and variables of its own, whatever happens to the one that is kept.
async fn several_sends_at_once() {
    let mut bench = Bench::new();
    bench.hosts.keep_ready(true);
    for round in 0..12 {
        match round % 3 {
            0 => kill(ready(&bench.hosts).await),
            1 => drop(ready(&bench.hosts).await),
            // It still starts.
            _ => {}
        }
        let running = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = running.clone();
        let (all_here, here) = (Arc::new(tokio::sync::Barrier::new(3)), children);
        bench.backend = Arc::new(TestBackend {
            answers: Some(Arc::new(move |_| {
                let (all_here, seen) = (all_here.clone(), seen.clone());
                Box::pin(async move {
                    if all_here.wait().await.is_leader() {
                        seen.lock().unwrap().push(here().len());
                    }
                    // None of them goes on before they are counted.
                    all_here.wait().await;
                    Ok(response(ResponseBody::Memory("1".into())))
                })
            })),
            ..TestBackend::default()
        });
        let code = |name: &str| {
            format!(
                "const old = [typeof mine, pm.environment.get('who'), pm.variables.get('who')]; mine = 1;
                pm.environment.set('who', '{name}'); pm.variables.set('who', '{name}');
                await pm.sendRequest('http://main.test/'); console.log(old, pm.environment.get('who'), pm.variables.get('who'));"
            )
        };
        let codes = ["a", "b", "c"].map(code);
        let send = |i: usize| bench.pre(&codes[i]);
        let (a, b, c) = tokio::join!(send(0), send(1), send(2));
        for (name, outcome) in [("a", a), ("b", b), ("c", c)] {
            let want = format!("[\"undefined\", undefined, undefined] {name} {name}");
            assert_eq!(outcome.fine().logs(), [want], "round {round}");
        }
        // One for each. Another one can be there already for the next send.
        let counts = running.lock().unwrap().clone();
        assert!(matches!(counts[..], [3 | 4]), "{counts:?}");
    }
    until("one is left", || children().len() == 1).await;
    bench.hosts.keep_ready(false);
    until("nobody wants one", || children().is_empty()).await;
}

async fn a_cancel_while_a_process_starts() {
    let mut bench = Bench::new();
    for round in 0..40_u64 {
        let is_wanted = round % 2 == 0;
        bench.hosts.keep_ready(is_wanted);
        bench.cancel = CancellationToken::new();
        let cancel = bench.cancel.clone();
        let stop = async {
            tokio::time::sleep(Duration::from_millis(round)).await;
            cancel.cancel();
        };
        let (outcome, ()) = tokio::join!(bench.pre("while (true);"), stop);
        assert!(outcome.ready.is_none() && outcome.summary.unavailable.is_none());
        if round % 5 == 0 {
            // In the middle of a start, and more than once.
            for is_wanted in [false, true, false, true, is_wanted] {
                bench.hosts.keep_ready(is_wanted);
            }
        }
    }
    bench.cancel = CancellationToken::new();
    bench.hosts.keep_ready(true);
    until("one is left", || {
        bench.hosts.ready_id().is_some() && children().len() == 1
    })
    .await;
    bench.pre("1").await.fine();
    bench.hosts.keep_ready(false);
    until("nobody wants one", || children().is_empty()).await;
}

#[allow(unsafe_code)] // The standard library only kills processes that it started itself.
fn kill(pid: i32) {
    assert!(children().contains(&pid));
    // SAFETY: a system call without pointers, for a child of this program.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
}
