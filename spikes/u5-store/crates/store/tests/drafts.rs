mod common;

use std::sync::mpsc;
use std::time::{Duration, Instant};

use proptest::prelude::*;
use store::drafts::{self, AT_LATEST, Draft, DraftTimer, QUIET, Trust};
use store::thread::{Event, spawn};
use store::{StoreError, db};

fn draft(doc: impl Into<String>) -> Draft {
    Draft {
        tab_id: "t1".into(),
        doc: doc.into(),
        trust: Trust::Trusted,
    }
}

proptest! {
    /// However the user types, a change waits at most one second.
    #[test]
    fn rule_500_ms_or_1_s(gaps in prop::collection::vec(0u64..900, 0..30)) {
        let start = Instant::now();
        let mut timer = DraftTimer::started(start);
        let mut now = start;
        for gap in gaps {
            now += Duration::from_millis(gap);
            if timer.due() <= now { break; }
            timer.changed(now);
            prop_assert_eq!(timer.due(), (now + QUIET).min(start + AT_LATEST));
        }
        prop_assert!(timer.due() <= start + AT_LATEST);
    }
}

#[test]
fn thread_writes_on_time() {
    let (dir, conn, workspace) = common::database();
    drafts::open_tab(&conn, "t1", &workspace, None).unwrap();
    let (events, inbox) = mpsc::channel();
    let (store, thread) = spawn(conn, move |event| {
        drop(events.send((event, Instant::now())))
    })
    .unwrap();

    // One change, then quiet: about 500 ms.
    let start = Instant::now();
    store.put_draft(draft("1"), start).unwrap();
    let (event, at) = inbox.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(matches!(event, Event::DraftSaved { .. }));
    let quiet = at - start;
    // Typing without a pause: about 1 s, and the newest text is what is stored.
    let start = Instant::now();
    let mut n = 0;
    let at = loop {
        n += 1;
        store
            .put_draft(draft(format!("typed {n}")), Instant::now())
            .unwrap();
        if let Ok((_, at)) = inbox.recv_timeout(Duration::from_millis(50)) {
            break at;
        }
    };
    let typing = at - start;
    println!("quiet: {quiet:?}, typing: {typing:?}");
    assert!(
        quiet >= QUIET && quiet < QUIET + Duration::from_millis(150),
        "{quiet:?}"
    );
    assert!(
        typing >= AT_LATEST - Duration::from_millis(60)
            && typing < AT_LATEST + Duration::from_millis(150),
        "{typing:?}"
    );

    store
        .put_draft(draft("last words"), Instant::now())
        .unwrap();
    store.flush(Duration::from_secs(2)).unwrap();
    let text = store
        .wait(|s| drafts::load(&s.conn, "t1"))
        .unwrap()
        .unwrap()
        .doc;
    assert_eq!(text, "last words");

    // Dropping the last handle also saves.
    store
        .put_draft(draft("after flush"), Instant::now())
        .unwrap();
    drop(store);
    thread.join().unwrap();
    assert_eq!(
        drafts::load(&db::open(dir.path()).unwrap(), "t1")
            .unwrap()
            .unwrap()
            .doc,
        "after flush"
    );
}

#[test]
fn a_panic_is_an_error_and_rolls_back() {
    let (_dir, conn, workspace) = common::database();
    drafts::open_tab(&conn, "t1", &workspace, None).unwrap();
    let (store, _thread) = spawn(conn, |_| {}).unwrap();
    store.put_draft(draft("safe"), Instant::now()).unwrap();
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let result: Result<(), _> = store.wait(|s| {
        s.conn.execute_batch("BEGIN; DELETE FROM workspace;")?;
        panic!("bug");
    });
    std::panic::set_hook(hook);
    assert!(matches!(result, Err(StoreError::Panicked)));
    let left = store
        .wait(|s| {
            Ok(s.conn
                .query_row("SELECT count(*) FROM workspace", [], |r| r.get::<_, i64>(0))?)
        })
        .unwrap();
    assert_eq!(left, 1);
    store.flush(Duration::from_secs(1)).unwrap();
}

#[test]
fn a_failed_draft_is_kept_and_retried() {
    let (_dir, conn, workspace) = common::database();
    let (events, inbox) = mpsc::channel();
    let (store, _thread) = spawn(conn, move |event| drop(events.send(event))).unwrap();
    // The tab row is missing, so the first write must fail.
    store.put_draft(draft("text"), Instant::now()).unwrap();
    assert!(matches!(
        store.flush(Duration::from_secs(1)),
        Err(StoreError::DraftsNotSaved(1))
    ));
    assert!(matches!(inbox.recv().unwrap(), Event::DraftFailed { .. }));
    store
        .wait(move |s| drafts::open_tab(&s.conn, "t1", &workspace, None))
        .unwrap();
    loop {
        match inbox.recv_timeout(Duration::from_secs(3)).unwrap() {
            Event::DraftSaved { .. } => break,
            Event::DraftFailed { .. } => {}
        }
    }
}

#[test]
fn a_saved_item_leaves_no_draft_behind() {
    let (_dir, conn, workspace) = common::database();
    drafts::open_tab(&conn, "t1", &workspace, None).unwrap();
    let (store, _thread) = spawn(conn, |_| {}).unwrap();
    store.put_draft(draft("old"), Instant::now()).unwrap();
    store.wait(|s| s.forget_draft("t1")).unwrap();
    std::thread::sleep(AT_LATEST + Duration::from_millis(200));
    assert!(
        store
            .wait(|s| drafts::load(&s.conn, "t1"))
            .unwrap()
            .is_none()
    );
}

/// Found by the kill test: a draft could wait its second and then the whole
/// length of an import.
#[test]
fn a_long_job_starts_after_the_waiting_drafts() {
    let (_dir, conn, workspace) = common::database();
    drafts::open_tab(&conn, "t1", &workspace, None).unwrap();
    let (store, _thread) = spawn(conn, |_| {}).unwrap();
    store
        .put_draft(draft("just typed"), Instant::now())
        .unwrap();
    // A short job does not force a write ...
    let stored = store.wait(|s| drafts::load(&s.conn, "t1")).unwrap();
    assert_eq!(stored, None);
    // ... a long one does.
    let stored = store
        .after_drafts()
        .wait(|s| drafts::load(&s.conn, "t1"))
        .unwrap();
    assert_eq!(stored.unwrap().doc, "just typed");
}

/// Drafts that are due together share a transaction. One that cannot be saved
/// must not take the others with it.
#[test]
fn one_bad_draft_does_not_stop_the_others() {
    let (_dir, conn, workspace) = common::database();
    for tab in ["t1", "t2"] {
        drafts::open_tab(&conn, tab, &workspace, None).unwrap();
    }
    let (store, _thread) = spawn(conn, |_| {}).unwrap();
    for tab in ["t1", "no such tab", "t2"] {
        store
            .put_draft(
                Draft {
                    tab_id: tab.into(),
                    ..draft(tab)
                },
                Instant::now(),
            )
            .unwrap();
    }
    assert!(matches!(
        store.flush(Duration::from_secs(2)),
        Err(StoreError::DraftsNotSaved(1))
    ));
    for tab in ["t1", "t2"] {
        let stored = store.wait(move |s| drafts::load(&s.conn, tab)).unwrap();
        assert_eq!(stored.unwrap().doc, tab);
    }
}
