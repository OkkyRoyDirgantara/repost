//! How long scripts take (NFR-09): an empty script under 50 ms with a ready process and under
//! 500 ms without one. One test in a program of its own, so that nothing runs beside it.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod script_common;

use api_scripts::Phase::{PostResponse, PreRequest};
use api_scripts::{Answer, ResponseBody};
use script_common::{Bench, Outcome, response};
use std::time::{Duration, Instant};

/// Median and slowest of some runs, in milliseconds.
fn show(what: &str, mut times: Vec<Duration>) -> f64 {
    times.sort();
    let ms = |time: Duration| time.as_secs_f64() * 1e3;
    let median = ms(times[times.len() / 2]);
    println!(
        "SPEED {what}: median {median:.1} ms, slowest {:.1} ms, {} runs",
        ms(times[times.len() - 1]),
        times.len()
    );
    median
}

async fn repeat(
    bench: &Bench,
    count: usize,
    is_ready: bool,
    list: &[(api_scripts::Phase, &str)],
    body: &str,
) -> Vec<Duration> {
    let mut times = Vec::new();
    for _ in 0..count {
        bench.hosts.keep_ready(is_ready);
        while is_ready && bench.hosts.ready_id().is_none() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let body = ResponseBody::Memory(body.to_owned().into());
        let outcome: Outcome = bench
            .send(list, Answer::Response(response(body)))
            .await
            .fine();
        times.push(outcome.time);
    }
    times
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_script_costs_little() {
    let bench = Bench::new();
    let start = Instant::now();
    // The system checks a new program before it runs for the first time.
    bench.pre(";").await.fine();
    println!(
        "SPEED the first process of a new build: {:.0} ms",
        start.elapsed().as_secs_f64() * 1e3
    );
    let empty = [(PreRequest, ";")];
    let test = [(
        PostResponse,
        "pm.test('status', () => pm.response.to.have.status(200)); pm.test('body', () => pm.expect(pm.response.json().a).to.eql(1));",
    )];
    let cold = show(
        "empty script, no process ready",
        repeat(&bench, 20, false, &empty, "").await,
    );
    let warm = show(
        "empty script, a process is ready",
        repeat(&bench, 30, true, &empty, "").await,
    );
    show(
        "two tests, a process is ready",
        repeat(&bench, 20, true, &test, r#"{"a":1}"#).await,
    );
    let six = [
        PreRequest,
        PreRequest,
        PreRequest,
        PostResponse,
        PostResponse,
        PostResponse,
    ]
    .map(|phase| (phase, ";"));
    show(
        "six empty scripts, a process is ready",
        repeat(&bench, 20, true, &six, "").await,
    );
    assert!(cold < 500.0, "{cold}");
    assert!(warm < 50.0, "{warm}");
}
