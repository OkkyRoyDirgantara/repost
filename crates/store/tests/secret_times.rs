#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! How long the work with secrets keeps the storage thread. By hand:
//!
//! ```text
//! cargo test -p api-store --test secret_times -- --ignored --nocapture
//! ```

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use api_store::{
    Draft, HistoryOutcome, NewHistory, Place, SendOrigin, StoreEvent, StoreHandle, Trust,
};
use common::{
    FakeKeychain, count, first_workspace, folder, open_tab, request_with, start, start_unlocked,
};

fn show(what: &str, mut times: Vec<f64>) -> f64 {
    times.sort_by(f64::total_cmp);
    let at = |part: usize| times[(times.len() - 1) * part / 100];
    println!(
        "{what:<52} median {:7.2} ms   95% {:7.2} ms   worst {:7.2} ms",
        at(50),
        at(95),
        at(100)
    );
    at(100)
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

fn draft(doc: String) -> Draft {
    Draft {
        tab_id: "t1".into(),
        doc,
        trust: Trust::Trusted,
    }
}

fn write(store: &StoreHandle, doc: String) -> f64 {
    let begin = Instant::now();
    store.put_draft(draft(doc), begin).unwrap();
    store.flush_drafts().wait().unwrap();
    ms(begin)
}

#[test]
#[ignore = "measures; run by hand"]
fn drafts() {
    let dir = folder();
    let running = start_unlocked(dir.path(), &Arc::default());
    let store = &running.store;
    open_tab(store, "t1", &first_workspace(&running));
    let url = |n: usize| format!("https://api.example/orders/{n}");
    let without = |n| {
        format!(
            r#"{{"name":"Orders","request":{{"method":"GET","url":"{}"}}}}"#,
            url(n)
        )
    };
    let big = |n, doc: String| {
        let filler = "a line of a long body ".repeat(50_000);
        doc.replacen(
            r#""name":"Orders""#,
            &format!(r#""name":"Orders {n}","description":"{filler}""#),
            1,
        )
    };
    let rounds = 200;
    show(
        "no secret",
        (0..rounds).map(|n| write(store, without(n))).collect(),
    );
    let shown = {
        write(store, request_with("hunter2", &url(0)));
        store.wait(|s| s.newest_draft("t1")).unwrap().unwrap().doc
    };
    let marked = |n: usize| shown.replace(&url(0), &url(n));
    show(
        "a marker",
        (0..rounds).map(|n| write(store, marked(n))).collect(),
    );
    show(
        "a typed secret that stays the same",
        (0..rounds)
            .map(|n| write(store, request_with("hunter2", &url(n))))
            .collect(),
    );
    show(
        "a new secret every time",
        (0..rounds)
            .map(|n| write(store, request_with(&format!("hunter{n}"), &url(n))))
            .collect(),
    );
    show(
        "1.1 MB, no secret",
        (0..50).map(|n| write(store, big(n, without(n)))).collect(),
    );
    show(
        "1.1 MB, a typed secret",
        (0..50)
            .map(|n| write(store, big(n, request_with("hunter2", &url(n)))))
            .collect(),
    );
}

/// NFR-04 as the user sees it: a key every 40 ms for some seconds, and at any moment nothing
/// older than 2 seconds is only in memory.
#[test]
#[ignore = "measures; run by hand"]
fn age_of_unsaved_typing() {
    let dir = folder();
    let running = start_unlocked(dir.path(), &Arc::default());
    let store = &running.store;
    open_tab(store, "t1", &first_workspace(&running));
    for with_secret in [false, true] {
        let events = store.events();
        let mut unsaved: Option<Instant> = None;
        let mut ages = Vec::new();
        let begin = Instant::now();
        let mut typed = String::new();
        while begin.elapsed() < Duration::from_secs(8) {
            typed.push('k');
            let now = Instant::now();
            let doc = if with_secret {
                request_with(&typed, "https://x")
            } else {
                request_with("", &format!("https://x/{typed}"))
            };
            store.put_draft(draft(doc), now).unwrap();
            unsaved.get_or_insert(now);
            let next = now + Duration::from_millis(40);
            while let Some(event) =
                events.next_timeout(next.saturating_duration_since(Instant::now()))
            {
                if matches!(event, StoreEvent::DraftSaved { .. })
                    && let Some(first) = unsaved.take()
                {
                    ages.push(ms(first));
                }
            }
        }
        let what = format!("oldest unsaved typing, secret: {with_secret}");
        assert!(show(&what, ages) < 2_000.0);
    }
}

fn fill(store: &StoreHandle, workspace: &str, requests: usize) {
    let collection = store.create_collection(workspace, "Big").wait().unwrap();
    let id = collection.id;
    store
        .wait(move |s| {
            let tx = s.conn.transaction()?;
            let first = api_store::items::create_request(&tx, &Place::in_collection(&*id), "R")?;
            for n in 0..requests {
                let url = format!("https://api.example/{n}/{}", "path/".repeat(400));
                let doc = request_with(&format!("hunter2-{n}"), &url);
                tx.execute(
                    "INSERT INTO node(id, collection_id, kind, name, doc, sort_key, created_at, updated_at)
                     VALUES (?1, ?2, 'request', 'R', ?3, ?4, 1, 1)",
                    rusqlite::params![api_store::new_id(), id, doc, n as f64],
                )?;
            }
            drop(first);
            Ok(tx.commit()?)
        })
        .unwrap();
}

#[test]
#[ignore = "measures; run by hand"]
fn big_folder() {
    let dir = folder();
    let keys = Arc::new(FakeKeychain::default());
    let requests = 10_000;
    {
        let running = start(dir.path());
        fill(&running.store, &first_workspace(&running), requests);
        common::make_it_m1(&running.store);
        running.store.shutdown().unwrap();
    }
    let size = |name: &str| std::fs::metadata(dir.path().join(name)).unwrap().len() / 1_000_000;
    println!(
        "{requests} requests with a secret as plain text, {} MB",
        size("data.db")
    );
    let running = start(dir.path());
    let store = running.store.clone();
    let begin = Instant::now();
    let unlocked = running.store.unlock_secrets(keys.clone());
    // Commands of the UI in the meantime.
    let mut waits = Vec::new();
    let done = std::thread::spawn(move || (unlocked.wait().unwrap(), Instant::now()));
    while !done.is_finished() {
        let asked = Instant::now();
        store.settings().wait().unwrap();
        waits.push(ms(asked));
        std::thread::sleep(Duration::from_millis(2));
    }
    let (_, end) = done.join().unwrap();
    println!(
        "sealing them once and cleaning the file: {:.0} ms",
        (end - begin).as_secs_f64() * 1e3
    );
    show("  a command of the UI meanwhile", waits);
    assert_eq!(
        count(&store, "SELECT count(*) FROM secret"),
        requests as i64
    );
    drop(store);
    running.store.shutdown().unwrap();
    drop(running);

    let mut starts = Vec::new();
    let mut first = Vec::new();
    for _ in 0..10 {
        let begin = Instant::now();
        let running = start(dir.path());
        starts.push(ms(begin));
        let begin = Instant::now();
        running.store.settings().wait().unwrap();
        first.push(ms(begin));
        running.store.shutdown().unwrap();
    }
    show("start", starts);
    show("the first command after it, behind the clean-up", first);

    let running = start_unlocked(dir.path(), &keys);
    let store = &running.store;
    let workspace = first_workspace(&running);
    open_tab(store, "t1", &workspace);
    let big = running.startup.sidebar[0].collection.id.clone();
    let begin = Instant::now();
    store.duplicate_collection(big).wait().unwrap();
    println!(
        "duplicate of that collection, with its own secrets: {:.0} ms",
        ms(begin)
    );
    let entry = |n: i64| NewHistory {
        origin: SendOrigin {
            workspace_id: workspace.clone(),
            tab_id: "t1".into(),
            node_id: None,
            environment_id: None,
            trust: Trust::Trusted,
        },
        at: n,
        method: "GET".into(),
        url_display: format!("https://api.example/orders/{n}?page=1"),
        outcome: HistoryOutcome::Completed,
        status: Some(200),
        duration_ms: Some(1),
        size_bytes: Some(1),
        doc: request_with("hunter2", "https://api.example"),
        response: None,
        body: None,
    };
    let timed = |work: &dyn Fn()| {
        let begin = Instant::now();
        work();
        ms(begin)
    };
    let add = |n| {
        store.add_history(entry(n)).wait().unwrap();
    };
    show(
        "add to the history",
        (0..5_100).map(|n| timed(&|| add(n))).collect(),
    );
    let list = |filter: &'static str| {
        store
            .history(&*workspace, filter, None, 100)
            .wait()
            .unwrap();
    };
    show(
        "the first 100 of 5000 entries",
        (0..50).map(|_| timed(&|| list(""))).collect(),
    );
    show(
        "a filter that finds nothing",
        (0..50).map(|_| timed(&|| list("zzz"))).collect(),
    );
    let send = || {
        let doc = request_with("hunter2", "https://api.example");
        store.send_context("t1", doc).wait().unwrap();
    };
    show(
        "the context of a send",
        (0..50).map(|_| timed(&send)).collect(),
    );
}
