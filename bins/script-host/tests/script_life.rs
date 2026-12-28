//! A send that is cancelled, a reader that is slow or gone, a program that is missing, and
//! responses that scripts can't read.
#![cfg(any(target_os = "macos", windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod script_common;

use api_scripts::Phase::{PostResponse, PreRequest};
use api_scripts::{
    Answer, Before, NotRun, ResponseBody, ScriptEvent, ScriptEventKind, ScriptHosts, ScriptJob,
    ScriptRun, SentRequest,
};
use script_common::backend::TestBackend;
use script_common::{Bench, hosts, program, response, scripts};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_ends_the_script_at_once_and_keeps_what_arrived() {
    for code in [
        "pm.environment.set('a', 1); console.log('before'); pm.test('t', () => {}); while (true);",
        "console.log('before'); pm.test('t', () => {}); pm.sendRequest('http://slow.test/');",
        "console.log('before'); pm.test('t', () => {}); setInterval(() => {}, 1);",
    ] {
        let mut bench = Bench::new();
        bench.backend = Arc::new(TestBackend {
            answers: Some(Arc::new(|_| Box::pin(std::future::pending()))),
            ..TestBackend::default()
        });
        let (cancel, cancelled) = (bench.cancel.clone(), Arc::new(Mutex::new(None)));
        let at = cancelled.clone();
        bench.on_event = Some(Arc::new(move |event| {
            if matches!(event.kind, ScriptEventKind::Test(_)) {
                cancel.cancel();
                *at.lock().unwrap() = Some(Instant::now());
            }
        }));
        // The events before the endless loop arrive while it runs.
        let list = [
            (PreRequest, "pm.environment.set('first', 1)"),
            (PreRequest, code),
            (PreRequest, "console.log('never')"),
        ];
        let outcome = bench.send(&list, Answer::Failed).await;
        let time = cancelled.lock().unwrap().unwrap().elapsed();
        assert!(time < Duration::from_millis(50), "{time:?}");
        assert!(outcome.ready.is_none());
        assert_eq!(
            (outcome.logs(), outcome.tests()),
            (vec!["before".into()], vec!["ok t".into()]),
            "{code}"
        );
        assert_eq!(outcome.changes(), ["environment first = 1"]);
        assert_eq!((outcome.summary.passed, outcome.summary.errors), (1, 0));
        // After a cancel nothing arrives any more, not even that the script is over.
        assert!(matches!(
            outcome.events.last().unwrap().kind,
            ScriptEventKind::Test(_)
        ));
    }
}

/// Everything but times, in one line for each event.
fn line(event: &ScriptEvent) -> String {
    let what = match &event.kind {
        ScriptEventKind::Finished { failed, .. } => format!("finished {failed}"),
        ScriptEventKind::Log(entry) => format!("log {}", entry.text),
        other => format!("{other:?}"),
    };
    format!("{} {what}", event.script.source.len())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_at_any_time_loses_and_doubles_nothing() {
    let busy = "for (let i = 0; i < 40; i++) { console.log(i); pm.test('t' + i, () => pm.expect(i % 7).to.not.eql(3)); }
        pm.environment.set('n', (pm.environment.get('n') || 0) + 1); await pm.sendRequest('http://main.test/x');";
    let failing = "setTimeout(() => { console.warn('late'); pm.globals.set('g', 1); throw new Error('e'); }, 1);";
    let list = [
        (PreRequest, busy),
        (PreRequest, failing),
        (
            PreRequest,
            "pm.request.headers.add('A: 1'); pm.visualizer.set('<b>', {});",
        ),
        (PostResponse, busy),
        (PostResponse, "pm.execution.setNextRequest('x'); throw 1;"),
    ];
    let mut bench = Bench::new();
    bench.backend = Arc::new(TestBackend {
        answers: Some(Arc::new(|_| {
            Box::pin(async {
                tokio::time::sleep(Duration::from_millis(2)).await;
                Ok(response(ResponseBody::Memory("1".into())))
            })
        })),
        ..TestBackend::default()
    });
    let whole = bench.send(&list, Answer::Failed).await;
    let lines: Vec<String> = whole.events.iter().map(line).collect();
    assert_eq!(lines.iter().filter(|l| l.contains(" log ")).count(), 81);
    assert_eq!(lines.iter().filter(|l| l.contains(" finished ")).count(), 5);
    let changes = |events: &[ScriptEvent]| {
        let list = events.iter().filter_map(|event| match &event.kind {
            ScriptEventKind::Variables(list) => Some(list.clone()),
            _ => None,
        });
        let mut names: Vec<_> = list.flatten().map(|change| change.key).collect();
        names.sort();
        names.dedup();
        names
    };
    let mut lengths = std::collections::BTreeSet::new();
    for round in 0..60_u32 {
        bench.cancel = CancellationToken::new();
        // Half of them at an event, the others at a time.
        let (cancel, at) = (
            bench.cancel.clone(),
            (round / 2) as usize * lines.len() / 30,
        );
        let seen = std::sync::atomic::AtomicUsize::new(0);
        bench.on_event = (round % 2 == 0).then(|| -> Arc<dyn Fn(&ScriptEvent) + Send + Sync> {
            Arc::new(move |_| {
                if seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == at {
                    cancel.cancel();
                }
            })
        });
        let (cancel, wait) = (bench.cancel.clone(), whole.time * (round + 1) / 60);
        let timer = (round % 2 == 1).then(|| {
            tokio::spawn(async move {
                tokio::time::sleep(wait).await;
                cancel.cancel();
            })
        });
        let outcome = bench.send(&list, Answer::Failed).await;
        if let Some(timer) = timer {
            timer.abort();
        }
        let got: Vec<String> = outcome.events.iter().map(line).collect();
        assert!(got.len() <= lines.len(), "{got:#?}");
        assert_eq!(got, lines[..got.len()], "round {round}");
        let mut kept: Vec<_> = outcome
            .summary
            .changes
            .iter()
            .map(|c| c.key.clone())
            .collect();
        kept.sort();
        // The list arrives as one event. The cancel can come between taking it over and the event.
        let told = changes(&outcome.events);
        assert!(
            told.iter().all(|name| kept.contains(name)),
            "{told:?} {kept:?}"
        );
        let tests = got.iter().filter(|l| l.contains(" Test(")).count();
        let summary = &outcome.summary;
        let counted = summary.passed + summary.failed;
        assert!(
            counted == tests || counted == tests + 1,
            "{counted} {tests}"
        );
        lengths.insert(got.len());
    }
    println!("CANCEL ended after {lengths:?} of {} events", lines.len());
    assert!(lengths.len() > 20);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_before_the_first_script() {
    let bench = Bench::new();
    bench.cancel.cancel();
    let outcome = bench.pre("console.log(1)").await;
    assert!(outcome.ready.is_none() && outcome.events.is_empty());
    // Also when there is nothing to run.
    assert!(bench.send(&[], Answer::Failed).await.ready.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn scripts_wait_for_a_slow_reader() {
    let mut bench = Bench::new();
    bench.limits.script = Duration::from_millis(1500);
    let (events, mut arrived) = mpsc::channel::<ScriptEvent>(1);
    // More than fits into the pipe, so the script itself has to wait.
    let code = "const s = 'x'.repeat(4000); for (let i = 0; i < 300; i++) console.log(i, s);";
    let job = ScriptJob {
        scripts: scripts(&[(PreRequest, code)]),
        scopes: bench.scopes.clone(),
        limits: bench.limits.clone(),
    };
    let mut run = ScriptRun::new(
        job,
        bench.hosts.clone(),
        bench.backend.clone(),
        events,
        CancellationToken::new(),
    );
    let item = api_core::json::parse(&bench.item).unwrap();
    let running = tokio::spawn(async move {
        assert!(matches!(run.before(item).await, Before::Send(_)));
        run.finish()
    });
    let (mut logs, mut errors) = (0, Vec::new());
    while let Some(event) = arrived.recv().await {
        // Longer than the time limit of the script, which can't help it.
        tokio::time::sleep(Duration::from_millis(10)).await;
        match event.kind {
            ScriptEventKind::Log(_) => logs += 1,
            ScriptEventKind::Error(error) => errors.push(error.to_string()),
            _ => {}
        }
    }
    assert_eq!((logs, errors), (300, Vec::new()));
    assert_eq!(running.await.unwrap().errors, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reader_that_left_stops_nothing() {
    let bench = Bench::new();
    let (events, arrived) = mpsc::channel::<ScriptEvent>(1);
    drop(arrived);
    let job = ScriptJob {
        scripts: scripts(&[(PreRequest, "console.log(1); pm.environment.set('a', 1)")]),
        scopes: bench.scopes.clone(),
        limits: bench.limits.clone(),
    };
    let mut run = ScriptRun::new(
        job,
        bench.hosts.clone(),
        bench.backend.clone(),
        events,
        CancellationToken::new(),
    );
    let item = api_core::json::parse(&bench.item).unwrap();
    assert!(matches!(run.before(item).await, Before::Send(_)));
    run.after(SentRequest::default(), Answer::Failed).await;
    assert_eq!(run.finish().changes.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_program_the_request_goes_on() {
    let mut bench = Bench::new();
    bench.hosts = ScriptHosts::with_program(
        tokio::runtime::Handle::current(),
        PathBuf::from("/nowhere/script-host"),
    );
    bench.hosts.keep_ready(true);
    let error = bench.hosts.check().await.unwrap_err();
    assert_eq!(error.code, api_scripts::codes::UNAVAILABLE);
    let outcome = bench
        .send(
            &[(PreRequest, "1"), (PreRequest, "2"), (PostResponse, "3")],
            Answer::Failed,
        )
        .await;
    assert!(outcome.ready.is_some());
    assert_eq!(
        outcome.summary.unavailable.as_ref().unwrap().code,
        api_scripts::codes::UNAVAILABLE
    );
    // Said once, and not that any script had started.
    assert!(matches!(
        outcome.events.as_slice(),
        [ScriptEvent {
            kind: ScriptEventKind::Unavailable(_),
            ..
        }]
    ));
    // A program that is no script-host.
    bench.hosts = ScriptHosts::with_program(
        tokio::runtime::Handle::current(),
        PathBuf::from(if cfg!(windows) {
            r"C:\Windows\System32\hostname.exe"
        } else {
            "/usr/bin/true"
        }),
    );
    assert!(bench.hosts.check().await.is_err());
    assert!(hosts().check().await.is_ok());
    assert!(program().exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn responses_that_scripts_can_not_read() {
    let mut bench = Bench::new();
    let list = [
        (PreRequest, "console.log('pre')"),
        (PostResponse, "console.log('never')"),
        (PostResponse, "console.log('never')"),
    ];
    let not_run = |outcome: &script_common::Outcome| {
        outcome.find(|kind| match kind {
            ScriptEventKind::TestsNotRun(cause) => Some(*cause),
            _ => None,
        })
    };
    let outcome = bench.send(&list, Answer::Incomplete).await.fine();
    assert_eq!(
        (outcome.logs(), not_run(&outcome)),
        (vec!["pre".into()], vec![NotRun::Incomplete])
    );
    assert_eq!(outcome.summary.not_run, Some(NotRun::Incomplete));
    bench.limits.body = 10;
    let large = || Answer::Response(response(ResponseBody::Memory("12345678901".into())));
    let outcome = bench.send(&list, large()).await.fine();
    assert_eq!(
        (outcome.logs(), not_run(&outcome)),
        (vec!["pre".into()], vec![NotRun::TooLarge])
    );
    assert_eq!(
        NotRun::TooLarge.to_string(),
        "Tests did not run: the response is too large for scripts"
    );
    // Without Post-response scripts there is nothing to say.
    let outcome = bench.send(&list[..1], large()).await.fine();
    assert!(not_run(&outcome).is_empty() && outcome.summary.not_run.is_none());
}
