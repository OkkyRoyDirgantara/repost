#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::{Duration, Instant};

use api_store::drafts::{self, AT_LATEST, DraftTimer, QUIET};
use api_store::{Draft, StoreError, StoreEvent, Trust, db};
use common::expect_event;
use proptest::prelude::*;

fn draft(doc: impl Into<String>) -> Draft {
    Draft {
        tab_id: "t1".into(),
        doc: doc.into(),
        trust: Trust::Trusted,
    }
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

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
    let (dir, store, workspace) = common::store();
    common::open_tab(&store, "t1", &workspace);
    let events = store.events();
    let saved = |event: &StoreEvent| matches!(event, StoreEvent::DraftSaved { .. });

    // One change, then quiet: about 500 ms.
    let start = Instant::now();
    store.put_draft(draft("1"), start).unwrap();
    expect_event(&events, saved);
    let quiet = start.elapsed();
    // Typing without a pause: about 1 s, and the newest text is what is stored.
    let start = Instant::now();
    let mut n = 0;
    loop {
        n += 1;
        store
            .put_draft(draft(format!("typed {n}")), Instant::now())
            .unwrap();
        if events.next_timeout(Duration::from_millis(50)).is_some() {
            break;
        }
    }
    let typing = start.elapsed();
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

    // Dropping the last handle also saves, and tells who still listens that it is over.
    store
        .put_draft(draft("after flush"), Instant::now())
        .unwrap();
    drop(store);
    expect_event(&events, |event| *event == StoreEvent::Stopped);
    assert_eq!(events.next_timeout(Duration::from_secs(1)), None);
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
    let (_dir, store, workspace) = common::store();
    common::open_tab(&store, "t1", &workspace);
    let events = store.events();
    store.put_draft(draft("safe"), Instant::now()).unwrap();
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let result: Result<(), _> = store.wait(|s| {
        s.conn.execute_batch("BEGIN; DELETE FROM workspace;")?;
        s.emit(StoreEvent::Restarted);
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
    // A command that failed tells nobody about changes it did not make.
    assert_eq!(
        events.try_next(),
        Some(StoreEvent::DraftSaved {
            tab_id: "t1".into()
        })
    );
    assert_eq!(events.try_next(), None);
}

#[test]
fn a_failed_draft_is_kept_and_retried() {
    let (_dir, store, workspace) = common::store();
    let events = store.events();
    // The tab row is missing, so the first write must fail.
    store.put_draft(draft("text"), Instant::now()).unwrap();
    assert!(matches!(
        store.flush(Duration::from_secs(1)),
        Err(StoreError::DraftsNotSaved(1))
    ));
    let failed = expect_event(&events, |_| true);
    let StoreEvent::DraftFailed { tab_id, error } = failed else {
        panic!("{failed:?}");
    };
    assert_eq!(
        (tab_id.as_str(), error.code.as_str()),
        ("t1", "store.database")
    );
    assert_eq!(error.message, "Something went wrong with the data file");
    assert!(!error.detail.contains("text"), "{}", error.detail);
    common::open_tab(&store, "t1", &workspace);
    expect_event(&events, |event| {
        matches!(event, StoreEvent::DraftSaved { .. })
    });
}

#[test]
fn a_saved_item_leaves_no_draft_behind() {
    let (_dir, store, workspace) = common::store();
    common::open_tab(&store, "t1", &workspace);
    store.put_draft(draft("old"), Instant::now()).unwrap();
    store.discard_draft("t1").wait().unwrap();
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
    let (_dir, store, workspace) = common::store();
    common::open_tab(&store, "t1", &workspace);
    store
        .put_draft(draft("just typed"), Instant::now())
        .unwrap();
    // A short job does not force a write ...
    let stored = store.wait(|s| drafts::load(&s.conn, "t1")).unwrap();
    assert_eq!(stored, None);
    // ... but it sees the newest text all the same ...
    let newest = store.wait(|s| s.newest_draft("t1")).unwrap();
    assert_eq!(newest.unwrap().doc, "just typed");
    // ... and a long one writes it first.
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
    let (_dir, store, workspace) = common::store();
    for tab in ["t1", "t2"] {
        common::open_tab(&store, tab, &workspace);
    }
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

/// Quit: everything is written, the thread ends, and the database is closed.
#[test]
fn shutdown_writes_everything_and_ends() {
    let (dir, store, workspace) = common::store();
    common::open_tab(&store, "t1", &workspace);
    let other = store.clone();
    store.put_draft(draft("on quit"), Instant::now()).unwrap();
    store.shutdown().unwrap();
    assert!(matches!(
        other.put_draft(draft("too late"), Instant::now()),
        Err(StoreError::Stopped)
    ));
    assert!(matches!(other.settings().wait(), Err(StoreError::Stopped)));
    let conn = db::open(dir.path()).unwrap();
    assert_eq!(drafts::load(&conn, "t1").unwrap().unwrap().doc, "on quit");

    // A draft that cannot be written makes Quit answer with an error. The app then stays
    // open and asks (architecture section 13).
    let (_dir, store, _) = common::store();
    store.put_draft(draft("no tab"), Instant::now()).unwrap();
    assert!(matches!(
        store.flush_drafts().wait(),
        Err(StoreError::DraftsNotSaved(1))
    ));
}

/// Architecture section 5.1, rule 8: when the thread has ended on its own, the next command
/// starts it again and the UI is told to send its drafts once more.
#[test]
fn a_dead_thread_is_started_again() {
    let (_dir, store, workspace) = common::store();
    common::open_tab(&store, "t1", &workspace);
    let events = store.events();
    store
        .put_draft(draft("lost with the thread"), Instant::now())
        .unwrap();
    store.end_thread_like_a_crash();
    // Whoever holds unsaved text hears of it at once, also when no command follows.
    assert_eq!(events.try_next(), Some(StoreEvent::Crashed));

    // The command that finds the thread gone is not lost.
    let tabs = store.tabs(workspace.as_str()).wait().unwrap();
    assert_eq!(common::tab_ids(&tabs), ["t1"]);
    assert_eq!(tabs[0].draft, None, "what was only in memory is gone");
    assert_eq!(events.try_next(), Some(StoreEvent::Restarted));

    store
        .put_draft(draft("sent again"), Instant::now())
        .unwrap();
    store.flush(Duration::from_secs(2)).unwrap();
    let tabs = store.tabs(workspace.as_str()).wait().unwrap();
    assert_eq!(tabs[0].draft.as_ref().unwrap().doc, "sent again");
    assert_eq!(
        db::integrity_problems(&db::open(_dir.path()).unwrap()).unwrap(),
        Vec::<String>::new()
    );
}

/// The answer of a command is a plain future: no runtime is needed to drive it.
/// Whoever gets the answer of a command finds the events of that command in the queue.
#[test]
fn the_events_of_a_command_come_before_its_answer() {
    let (_dir, store, workspace) = common::store();
    let events = store.events();
    for round in 0..200 {
        let made = store.create_collection(&*workspace, "c").wait();
        assert!(made.is_ok());
        assert_eq!(
            events.try_next(),
            Some(StoreEvent::CollectionsChanged {
                workspace_id: workspace.clone()
            }),
            "round {round}"
        );
    }
    // A command that fails tells nobody anything.
    assert!(store.create_collection("gone", "c").wait().is_err());
    assert_eq!(events.try_next(), None);
}

#[test]
fn replies_and_events_work_as_futures() {
    use std::future::Future;
    use std::pin::pin;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Poll, Wake, Waker};

    struct Count(AtomicUsize, std::thread::Thread);
    impl Wake for Count {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
            self.1.unpark();
        }
    }
    let count = Arc::new(Count(AtomicUsize::new(0), std::thread::current()));
    let waker = Waker::from(count.clone());
    let mut context = Context::from_waker(&waker);

    let (_dir, store, workspace) = common::store();
    let mut events = pin!(store.events());
    assert!(futures_poll(events.as_mut(), &mut context).is_pending());

    // A command that takes a moment: the first poll finds nothing, the waker is called
    // when the answer is there.
    let mut reply = pin!(store.call(|_| {
        std::thread::sleep(Duration::from_millis(100));
        Ok(7)
    }));
    assert!(reply.as_mut().poll(&mut context).is_pending());
    let end = Instant::now() + Duration::from_secs(5);
    let answer = loop {
        if let Poll::Ready(answer) = reply.as_mut().poll(&mut context) {
            break answer;
        }
        assert!(Instant::now() < end);
        std::thread::park_timeout(Duration::from_millis(500));
    };
    assert_eq!(answer.unwrap(), 7);
    assert!(count.0.load(Ordering::SeqCst) >= 1);

    // The stream wakes its task for an event, and ends when storage stops.
    let woken = count.0.load(Ordering::SeqCst);
    store
        .create_collection(workspace.as_str(), "C")
        .wait()
        .unwrap();
    assert_eq!(
        futures_poll(events.as_mut(), &mut context),
        Poll::Ready(Some(StoreEvent::CollectionsChanged {
            workspace_id: workspace.clone()
        }))
    );
    assert!(count.0.load(Ordering::SeqCst) > woken);
    assert!(futures_poll(events.as_mut(), &mut context).is_pending());
    store.shutdown().unwrap();
    assert_eq!(
        futures_poll(events.as_mut(), &mut context),
        Poll::Ready(Some(StoreEvent::Stopped))
    );
    assert_eq!(
        futures_poll(events.as_mut(), &mut context),
        Poll::Ready(None)
    );

    // Two handles of one store are the same subscription identity; another store is not.
    let (_dir2, other, _) = common::store();
    assert!(store == store.after_drafts() && store != other);
}

fn futures_poll(
    stream: std::pin::Pin<&mut api_store::StoreEvents>,
    context: &mut std::task::Context<'_>,
) -> std::task::Poll<Option<StoreEvent>> {
    futures_core::Stream::poll_next(stream, context)
}
