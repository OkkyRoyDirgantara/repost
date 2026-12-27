#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Tests that need more than one process: several copies of the app on one data folder, and
//! SIGKILL in the middle of work. The other processes are this test program itself, started
//! again with a role (see [`child_entry`]). Everything happens in temporary folders.
//!
//! The long versions are ignored and run by hand:
//!
//! ```text
//! cargo test -p api-store --release --test process -- --ignored --nocapture kill_test_drafts
//! cargo test -p api-store --release --test process -- --ignored --nocapture kill_test_migration
//! cargo test -p api-store --release --test process -- --ignored --nocapture timings
//! ```
//!
//! `KILL_WORKERS` and `KILL_ROUNDS` set the size of the first, `KILLS` of the second.

mod common;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use api_core::json::{self, Value};
use api_store::schema::{MIGRATIONS, Migration};
use api_store::secrets::{SecretKey, Vault};
use api_store::{
    Draft, NewTab, Place, Start, StoreEvent, TabKind, Trust, collection, db, drafts, search, trash,
};
use common::generate::{self, Rng};
use rusqlite::Connection;

const ROLE: &str = "API_STORE_TEST_ROLE";
const ARGS: &str = "API_STORE_TEST_ARGS";
/// What a child says to its parent comes after this mark. The test harness of the child
/// writes its own text to the same output, also in front of the mark on the same line.
const MARK: &str = "@@ ";
/// No child lives longer than this, whatever happens to the test that started it.
const CHILD_LIFE: Duration = Duration::from_secs(120);

/// Not a test of its own: the way into the roles that other tests start as processes.
/// Without a role it does nothing.
#[test]
fn child_entry() {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    std::thread::spawn(|| {
        std::thread::sleep(CHILD_LIFE);
        std::process::exit(3);
    });
    let args: Vec<String> = std::env::var(ARGS)
        .unwrap_or_default()
        .split('\n')
        .map(str::to_owned)
        .collect();
    match role.as_str() {
        "app" => app(
            Path::new(&args[0]),
            args.get(1).is_some_and(|a| a == "with-helper"),
        ),
        "session" => session(Path::new(&args[0])),
        "typist" => typist(
            Path::new(&args[0]),
            args[1].parse().unwrap(),
            args[2].parse().unwrap(),
        ),
        "migrating" => drop(db::open_with(Path::new(&args[0]), &heavy_migration()).unwrap()),
        "open" => open(Path::new(&args[0]), args.get(1).map(String::as_str)),
        other => panic!("unknown role {other}"),
    }
    // The answer of a role is its output, not the summary of the test harness.
    std::io::stdout().flush().unwrap();
    std::process::exit(0);
}

fn child(role: &str, args: &[&str]) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["child_entry", "--exact", "--nocapture"])
        .env(ROLE, role)
        .env(ARGS, args.join("\n"));
    command
}

fn say(text: &str) {
    println!("{MARK}{text}");
}

fn heard(line: &str) -> Option<&str> {
    let (_, said) = line.trim_end().split_once(MARK)?;
    Some(said)
}

/// The next line that the child wrote for us. Empty when it has ended.
fn line(out: &mut BufReader<ChildStdout>) -> String {
    loop {
        let mut text = String::new();
        if out.read_line(&mut text).unwrap() == 0 {
            return String::new();
        }
        if let Some(said) = heard(&text) {
            return said.to_owned();
        }
    }
}

fn said(output: &std::process::Output) -> Vec<String> {
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines().filter_map(heard).map(str::to_owned).collect()
}

fn now_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_micros() as u64
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

// ---------------------------------------------------------------------------------------
// Several copies on one data folder
// ---------------------------------------------------------------------------------------

/// The start of the real app, until it would show its window.
fn app(dir: &Path, with_helper: bool) {
    match api_store::start(dir).unwrap() {
        Start::AlreadyRunning { asked } => say(&format!("second asked={asked}")),
        Start::First(running) => {
            running.folder.listen(|| say("show")).unwrap();
            if with_helper {
                // Nobody waits for it: it has to be alive when this process is killed.
                #[allow(clippy::zombie_processes)]
                match cfg!(windows) {
                    true => Command::new("ping")
                        .args(["-n", "6", "127.0.0.1"])
                        .stdout(Stdio::null())
                        .spawn(),
                    false => Command::new("/bin/sleep").arg("5").spawn(),
                }
                .unwrap();
            }
            say("first");
            // Runs until the test ends it.
            let _ = std::io::stdin().read(&mut [0]);
        }
    }
}

type Files = BTreeMap<String, (u64, SystemTime, Vec<u8>)>;

fn files(dir: &Path) -> Files {
    let entries = std::fs::read_dir(dir).unwrap().map(|entry| {
        let entry = entry.unwrap();
        let meta = std::fs::symlink_metadata(entry.path()).unwrap();
        let content = if meta.is_file() && !common::is_locked(&entry.path()) {
            std::fs::read(entry.path()).unwrap()
        } else {
            Vec::new()
        };
        (
            entry.file_name().to_string_lossy().into_owned(),
            (meta.len(), meta.modified().unwrap(), content),
        )
    });
    entries.collect()
}

fn start_app(dir: &Path, extra: Option<&str>) -> Child {
    let dir = dir.to_str().unwrap();
    let args: Vec<&str> = std::iter::once(dir).chain(extra).collect();
    child("app", &args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

fn end(mut child: Child) {
    let _ = child.kill();
    child.wait().unwrap();
}

fn copies_of_the_app(second_copies: usize, rounds: usize, together: usize) {
    let parent = common::folder();
    let dir = parent.path().join("data");
    let mut first = start_app(&dir, None);
    let mut out = BufReader::new(first.stdout.take().unwrap());
    assert_eq!(line(&mut out), "first");
    let before = files(&dir);
    let mut slowest = Duration::ZERO;
    for _ in 0..second_copies {
        let t = Instant::now();
        let second = start_app(&dir, None).wait_with_output().unwrap();
        slowest = slowest.max(t.elapsed());
        assert!(second.status.success());
        assert_eq!(said(&second), ["second asked=true"]);
        assert_eq!(line(&mut out), "show");
    }
    assert!(files(&dir) == before, "a second copy changed something");
    println!(
        "{second_copies} second copies: all ended, the first one was asked to show itself each time, {} files unchanged (content, size, time), slowest {:.0} ms",
        before.len(),
        slowest.as_secs_f64() * 1e3
    );

    // Killed without cleaning up: lock and old socket file must not block.
    first.kill().unwrap();
    first.wait().unwrap();
    // A pipe of Windows is no file.
    let left = dir.join("app.sock").exists() || cfg!(windows);
    assert!(left, "the kill left a socket file");
    let mut next = start_app(&dir, Some("with-helper"));
    let mut out = BufReader::new(next.stdout.take().unwrap());
    assert_eq!(line(&mut out), "first");
    // Its helper process lives on after the kill, but does not hold the lock.
    next.kill().unwrap();
    next.wait().unwrap();
    let mut after = start_app(&dir, None);
    let mut out = BufReader::new(after.stdout.take().unwrap());
    assert_eq!(line(&mut out), "first");
    end(after);
    println!(
        "after SIGKILL the next start gets the folder, also while a helper of the killed app still runs"
    );

    // Started at the same moment on a folder that does not exist yet.
    for round in 0..rounds {
        let _ = std::fs::remove_dir_all(&dir);
        let mut copies: Vec<Child> = (0..together).map(|_| start_app(&dir, None)).collect();
        let words: Vec<String> = copies
            .iter_mut()
            .map(|copy| line(&mut BufReader::new(copy.stdout.take().unwrap())))
            .collect();
        let firsts = words.iter().filter(|word| *word == "first").count();
        assert_eq!(firsts, 1, "round {round}: {words:?}");
        assert!(
            words
                .iter()
                .all(|word| word == "first" || word.starts_with("second")),
            "round {round}: {words:?}"
        );
        copies.into_iter().for_each(end);
    }
    println!("{rounds} rounds of {together} copies started together: always exactly one runs");
}

/// Architecture section 5.1, rule 9.
#[test]
fn only_one_copy_runs_on_a_data_folder() {
    copies_of_the_app(4, 3, 6);
}

/// The size that spike U5 ran.
#[test]
#[ignore = "about a minute; run by hand"]
fn only_one_copy_runs_on_a_data_folder_long() {
    copies_of_the_app(20, 10, 12);
}

// ---------------------------------------------------------------------------------------
// Recovery after a kill
// ---------------------------------------------------------------------------------------

const TYPED_AT_ONCE: &str = r#"{"name":"typed a moment before the kill"}"#;

/// A session of the app: a collection, three tabs, unsaved content in each.
fn session(dir: &Path) {
    let Start::First(running) = api_store::start(dir).unwrap() else {
        panic!("the folder is in use");
    };
    let store = &running.store;
    let workspace = running.startup.workspace_id.clone();
    let c = store.create_collection(&*workspace, "Work").wait().unwrap();
    let saved = store
        .create_request(Place::in_collection(&*c.id), "Saved")
        .wait()
        .unwrap();
    let tab = |id: &str, kind| NewTab {
        id: id.to_owned(),
        ..NewTab::new(&*workspace, kind)
    };
    store
        .open_tab(tab("saved", TabKind::Request).showing(&*saved.id, 1))
        .wait()
        .unwrap();
    store
        .open_tab(tab("never saved", TabKind::Request))
        .wait()
        .unwrap();
    store
        .open_tab(tab("collection", TabKind::Collection).showing(&*c.id, 1))
        .wait()
        .unwrap();
    store.activate_tab("never saved").wait().unwrap();
    store.session_restored().wait().unwrap();
    let draft = |tab: &str, doc: &str| Draft {
        tab_id: tab.to_owned(),
        doc: doc.to_owned(),
        trust: Trust::Trusted,
    };
    let events = store.events();
    store
        .put_draft(
            draft("saved", r#"{"name":"Saved","request":"edited"}"#),
            Instant::now(),
        )
        .unwrap();
    store
        .put_draft(
            draft(
                "never saved",
                r#"{"name":"New","request":"https://new.example"}"#,
            ),
            Instant::now(),
        )
        .unwrap();
    // Nobody flushes: the draft rule alone must bring these to disk.
    for _ in 0..2 {
        events
            .wait_for(Duration::from_secs(5), |event| {
                matches!(event, StoreEvent::DraftSaved { .. })
            })
            .unwrap();
    }
    say("drafts saved");
    store
        .put_draft(draft("collection", TYPED_AT_ONCE), Instant::now())
        .unwrap();
    say("typed");
    let _ = std::io::stdin().read(&mut [0]);
}

/// FR-APP-05 and NFR-04: after a kill the next start shows the same tabs with their
/// unsaved content, and at most the last second of typing is gone.
#[test]
fn a_killed_app_comes_back_with_its_tabs_and_drafts() {
    let parent = common::folder();
    let dir = parent.path().join("data");
    for wait_before_kill in [Duration::from_millis(1300), Duration::ZERO] {
        let _ = std::fs::remove_dir_all(&dir);
        let mut app = child("session", &[dir.to_str().unwrap()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(app.stdout.take().unwrap());
        assert_eq!(line(&mut out), "drafts saved");
        assert_eq!(line(&mut out), "typed");
        std::thread::sleep(wait_before_kill);
        app.kill().unwrap(); // SIGKILL
        app.wait().unwrap();

        let running = common::start(&dir);
        let startup = &running.startup;
        assert!(!startup.first_start && !startup.tabs_held_back);
        assert_eq!(
            common::tab_ids(&startup.tabs),
            ["saved", "never saved", "collection"]
        );
        let active: Vec<_> = startup.tabs.iter().filter(|tab| tab.is_active).collect();
        assert_eq!(common::tab_ids(&[active[0].clone()]), ["never saved"]);
        assert_eq!(
            startup.tabs[0].draft.as_ref().unwrap().doc,
            r#"{"name":"Saved","request":"edited"}"#
        );
        assert_eq!(
            startup.tabs[1].draft.as_ref().unwrap().doc,
            r#"{"name":"New","request":"https://new.example"}"#
        );
        assert_eq!(startup.tabs[1].target_id, None);
        let last = startup.tabs[2]
            .draft
            .as_ref()
            .map(|draft| draft.doc.as_str());
        if wait_before_kill.is_zero() {
            // Less than a second old: it may be there or not, but never half.
            assert!(last.is_none() || last == Some(TYPED_AT_ONCE), "{last:?}");
        } else {
            assert_eq!(
                last,
                Some(TYPED_AT_ONCE),
                "older than a second, so it must be on disk"
            );
        }
        assert_eq!(startup.sidebar[0].collection.name, "Work");
        assert_eq!(startup.sidebar[0].nodes.len(), 1);
        let problems = running
            .store
            .wait(|s| db::integrity_problems(&s.conn))
            .unwrap();
        assert_eq!(problems, Vec::<String>::new());
        running.store.shutdown().unwrap();
    }
}

// ---------------------------------------------------------------------------------------
// The kill test of spike U5
// ---------------------------------------------------------------------------------------

const TABS: u64 = 3;

fn checksum(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Notes how long a job kept the storage thread busy, when that is long.
fn timed<T>(log: &Path, what: &str, detail: i64, job: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = job();
    let ms = start.elapsed().as_millis();
    if ms >= 100
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(log)
    {
        let _ = file.write_all(format!("{what} {ms} {detail}\n").as_bytes());
    }
    result
}

/// The real app start and the real storage thread, with a simulated user.
fn typist(dir: &Path, first_seq: u64, seed: u64) {
    // The lock of the killed process before us must be free again.
    let Start::First(running) = api_store::start(dir).unwrap() else {
        panic!("folder is still locked");
    };
    let store = running.store.clone();
    let workspace = running.startup.workspace_id.clone();
    if running.startup.first_start {
        for tab in 0..TABS {
            let tab = NewTab {
                id: format!("tab{tab}"),
                ..NewTab::new(&*workspace, TabKind::Request)
            };
            store.open_tab(tab).wait().unwrap();
        }
    }
    store.session_restored().wait().unwrap();
    let events = store.events();
    std::thread::spawn(move || {
        while let Some(event) = events.next_timeout(Duration::from_secs(3600)) {
            if let StoreEvent::DraftFailed { error, .. } = event {
                eprintln!("draft failed: {}", error.detail);
            }
        }
    });

    // Second thread: imports, deletes, Undo, saves, cleaning, one after another.
    let busy = store.clone();
    let mut rng = Rng(seed | 1);
    let noise = Rng(rng.next());
    let jobs = dir.join("jobs.log");
    std::thread::spawn(move || {
        let mut rng = noise;
        let vault = Vault::new("k", &SecretKey::random().unwrap());
        for round in 0..u64::MAX {
            // Without pauses the jobs would push out every draft at once and
            // the 500 ms / 1 s rule would not be tested at all.
            std::thread::sleep(Duration::from_millis(rng.below(1500) as u64));
            let count = 50 + rng.below(400);
            let text = generate::collection(&format!("Import {count}"), count, rng.below(3000));
            let rows =
                collection::split(json::parse(&text).unwrap(), &|v: &Value| vault.seal(v)).unwrap();
            let workspace = workspace.clone();
            let log = jobs.clone();
            busy.after_drafts()
                .wait(move |s| {
                    timed(&log, "import", count as i64, || {
                        let tx = s.conn.transaction()?;
                        collection::insert(&tx, &workspace, &rows, Trust::Untrusted)?;
                        Ok(tx.commit()?)
                    })
                })
                .unwrap();
            for _ in 0..10 {
                let pick = rng.next() as i64 & i64::MAX;
                let log = jobs.clone();
                busy.wait(move |s| {
                    timed(&log, "item", 0, || {
                        let tx = s.conn.transaction()?;
                        let (id, deleted, doc, rev): (String, bool, String, i64) = tx.query_row(
                            "SELECT id, deleted_at IS NOT NULL, doc, rev FROM node ORDER BY pk LIMIT 1 OFFSET ?1 % (SELECT count(*) FROM node)",
                            [pick],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                        )?;
                        // An item inside a deleted folder answers NotFound, which is fine.
                        let _ = if deleted {
                            trash::restore_node(&tx, &id).map(drop)
                        } else if pick % 3 == 0 {
                            trash::delete_node(&tx, &id).map(drop)
                        } else if pick % 3 == 1 {
                            collection::save_doc(&tx, &id, &doc, rev).map(drop)
                        } else {
                            Ok(())
                        };
                        Ok(tx.commit()?)
                    })
                })
                .unwrap();
            }
            if round % 3 == 2 {
                let log = jobs.clone();
                // Keep the file small: remove old collections for good, one
                // command each.
                let old: Vec<String> = busy
                    .wait(|s| {
                        Ok(s.conn
                            .prepare("SELECT id FROM collection ORDER BY sort_key DESC LIMIT -1 OFFSET 5")?
                            .query_map([], |r| r.get(0))?
                            .collect::<Result<_, _>>()?)
                    })
                    .unwrap();
                let many = old.len() as i64;
                for id in old {
                    let log = log.clone();
                    busy.after_drafts()
                        .wait(move |s| {
                            timed(&log, "purge", 1, || {
                                let tx = s.conn.transaction()?;
                                trash::purge_collection(&tx, &id)?;
                                Ok(tx.commit()?)
                            })
                        })
                        .unwrap();
                }
                busy.after_drafts()
                    .wait(move |s| {
                        timed(&log, "forget_words", many, || {
                            search::forget_deleted_words(&s.conn)
                        })?;
                        timed(&log, "truncate_log", many, || {
                            db::truncate_log(&s.conn).map(drop)
                        })
                    })
                    .unwrap();
            }
        }
    });

    // The user: bursts of keys with pauses. Every edit is noted first with a
    // direct write, which survives the kill.
    let mut log = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(dir.join("edits.log"))
        .unwrap();
    for seq in first_seq..u64::MAX {
        let tab = rng.next() % TABS;
        let longest = if rng.below(20) == 0 { 40_000 } else { 300 };
        let text = format!("{seq}-").repeat(1 + rng.below(longest));
        log.write_all(format!("{seq} {tab} {}\n", now_us()).as_bytes())
            .unwrap();
        let doc = format!(
            "{{\"seq\":{seq},\"sum\":\"{:x}\",\"text\":\"{text}\"}}",
            checksum(&text)
        );
        let draft = Draft {
            tab_id: format!("tab{tab}"),
            doc,
            trust: Trust::Trusted,
        };
        store.put_draft(draft, Instant::now()).unwrap();
        let pause = match rng.below(20) {
            0 => 400 + rng.below(700),
            1..5 => 100 + rng.below(200),
            _ => 5 + rng.below(80),
        };
        std::thread::sleep(Duration::from_millis(pause as u64));
    }
}

struct Report {
    kills: usize,
    lost_ms: Vec<f64>,
    problems: Vec<String>,
    edits: u64,
    long_jobs: Vec<String>,
}

fn worker(number: u64, kills: usize) -> Report {
    let parent = common::folder();
    let dir = parent.path().join("data");
    let mut rng = Rng(0xDEAD + number * 7919);
    let mut report = Report {
        kills: 0,
        lost_ms: Vec::new(),
        problems: Vec::new(),
        edits: 0,
        long_jobs: Vec::new(),
    };
    let mut next_seq = 1;
    for round in 0..kills {
        let mut child = child(
            "typist",
            &[
                dir.to_str().unwrap(),
                &next_seq.to_string(),
                &rng.next().to_string(),
            ],
        )
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
        // Wait for the first edit of this run, then kill at a random moment.
        let wait = Instant::now();
        while edits(&dir).last().is_none_or(|e| e.0 < next_seq) {
            if let Some(status) = child.try_wait().unwrap() {
                report
                    .problems
                    .push(format!("round {round}: child ended by itself: {status}"));
                break;
            }
            assert!(
                wait.elapsed() < Duration::from_secs(30),
                "child does not start"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(50 + rng.below(3000) as u64));
        if let Some(status) = child.try_wait().unwrap() {
            report
                .problems
                .push(format!("round {round}: child ended by itself: {status}"));
        }
        let killed_at = now_us();
        child.kill().unwrap(); // SIGKILL
        let out = child.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&out.stderr);
        if !text.is_empty() {
            report.problems.push(format!("round {round}: {text}"));
        }
        report.kills += 1;

        // An edit that an earlier kill took is gone and was counted then.
        let edits: Vec<_> = edits(&dir)
            .into_iter()
            .filter(|e| e.0 >= next_seq)
            .collect();
        next_seq = edits.last().map_or(next_seq, |e| e.0 + 1);
        match check(&dir, &edits, killed_at) {
            Ok(lost) => report.lost_ms.push(lost),
            Err(e) => report.problems.push(format!("round {round}: {e}")),
        }
    }
    report.edits = next_seq - 1;
    let jobs = std::fs::read_to_string(dir.join("jobs.log")).unwrap_or_default();
    report.long_jobs = jobs.lines().map(str::to_owned).collect();
    report
}

fn edits(dir: &Path) -> Vec<(u64, u64, u64)> {
    let log = std::fs::read_to_string(dir.join("edits.log")).unwrap_or_default();
    let lines = log.lines().filter_map(|line| {
        let mut parts = line.split(' ').map(|part| part.parse().ok());
        Some((parts.next()??, parts.next()??, parts.next()??))
    });
    lines.collect()
}

/// Open as the next start would, check everything, and find the oldest edit
/// that did not reach the disk.
fn check(dir: &Path, edits: &[(u64, u64, u64)], killed_at: u64) -> Result<f64, String> {
    let conn = db::open(dir).map_err(|e| format!("open: {e}"))?;
    let problems = db::integrity_problems(&conn).map_err(|e| format!("integrity: {e}"))?;
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }
    let mut lost = 0u64;
    for tab in 0..TABS {
        let stored = match drafts::load(&conn, &format!("tab{tab}")).map_err(|e| e.to_string())? {
            None => 0,
            Some(draft) => {
                let doc = json::parse(&draft.doc).map_err(|e| format!("draft is damaged: {e}"))?;
                let text = doc
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or("draft without text")?;
                if doc.get("sum").and_then(Value::as_str) != Some(&format!("{:x}", checksum(text)))
                {
                    return Err("draft has a wrong checksum".into());
                }
                match doc.get("seq") {
                    Some(Value::Number(n)) => n.as_i64().unwrap_or(0) as u64,
                    _ => return Err("draft without number".into()),
                }
            }
        };
        if let Some(first_lost) = edits.iter().find(|e| e.1 == tab && e.0 > stored) {
            lost = lost.max(killed_at.saturating_sub(first_lost.2));
        }
    }
    // Imports are complete or absent.
    let mut statement = conn
        .prepare("SELECT c.name, (SELECT count(*) FROM node WHERE collection_id = c.id AND kind = 'request') FROM collection c")
        .map_err(|e| e.to_string())?;
    let rows: Vec<(String, i64)> = statement
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .and_then(|r| r.collect())
        .map_err(|e| e.to_string())?;
    for (name, count) in rows {
        if name != format!("Import {count}") {
            return Err(format!("half import: {name} has {count}"));
        }
    }
    // The search index knows exactly the visible items.
    let (indexed, visible): (i64, i64) = conn
        .query_row(
            "WITH RECURSIVE v(id) AS (SELECT id FROM node WHERE parent_id IS NULL AND deleted_at IS NULL UNION ALL SELECT n.id FROM node n JOIN v ON n.parent_id = v.id WHERE n.deleted_at IS NULL)
             SELECT (SELECT count(*) FROM node_search_docsize), (SELECT count(*) FROM v)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| e.to_string())?;
    if indexed != visible {
        return Err(format!(
            "search index has {indexed} items, {visible} are visible"
        ));
    }
    Ok(lost as f64 / 1e3)
}

fn env_number(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(default)
}

/// SIGKILL while a simulated user types into three tabs and a second thread imports,
/// deletes, restores, saves and cleans up. After every kill: the database is whole, no
/// import is half there, the search index fits, and no edit older than the draft rule
/// allows is lost.
#[test]
#[ignore = "minutes; run by hand: KILL_WORKERS=6 KILL_ROUNDS=50"]
fn kill_test_drafts() {
    let (workers, kills) = (
        env_number("KILL_WORKERS", 4) as u64,
        env_number("KILL_ROUNDS", 15),
    );
    let started = Instant::now();
    let reports: Vec<Report> = std::thread::scope(|scope| {
        let running: Vec<_> = (0..workers)
            .map(|w| scope.spawn(move || worker(w, kills)))
            .collect();
        running
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect()
    });
    let mut lost: Vec<f64> = reports
        .iter()
        .flat_map(|r| r.lost_ms.iter().copied())
        .collect();
    lost.sort_by(f64::total_cmp);
    let kills: usize = reports.iter().map(|r| r.kills).sum();
    println!(
        "{kills} kills in {:.0} s, {} edits typed",
        started.elapsed().as_secs_f64(),
        reports.iter().map(|r| r.edits).sum::<u64>()
    );
    println!(
        "age of the oldest lost edit: median {:.0} ms, 95% {:.0} ms, worst {:.0} ms",
        lost[lost.len() / 2],
        lost[lost.len() * 95 / 100],
        lost[lost.len() - 1]
    );
    let over = lost.iter().filter(|l| **l > 2000.0).count();
    println!("over 2000 ms: {over}");
    let long_jobs: Vec<_> = reports.iter().flat_map(|r| &r.long_jobs).collect();
    println!(
        "jobs that kept the storage thread for 100 ms or more: {}",
        long_jobs.len()
    );
    long_jobs
        .iter()
        .take(10)
        .for_each(|job| println!("  {job}"));
    let problems: Vec<_> = reports.iter().flat_map(|r| &r.problems).collect();
    println!("problems: {}", problems.len());
    problems.iter().take(20).for_each(|p| println!("  {p}"));
    assert!(problems.is_empty());
    assert_eq!(over, 0);
}

fn heavy_migration() -> Vec<Migration> {
    let ours = MIGRATIONS
        .iter()
        .map(|migration| Migration { sql: migration.sql });
    ours.chain([
        Migration {
            sql: "ALTER TABLE node ADD COLUMN extra TEXT; UPDATE node SET extra = 'v2', doc = doc || ' '; CREATE INDEX node_extra ON node(extra, name);",
        },
    ])
    .collect()
}

fn big_database(dir: &Path, requests: usize, example_bytes: usize, body_bytes: usize) {
    db::create_private_dir(dir).unwrap();
    let mut conn = db::open(dir).unwrap();
    let tx = conn.transaction().unwrap();
    let workspace = collection::create_workspace(&tx, "w").unwrap();
    let vault = Vault::new("k", &SecretKey::random().unwrap());
    let text = generate::collection_with_bodies("Big", requests, example_bytes, body_bytes);
    let rows = collection::split(json::parse(&text).unwrap(), &|v: &Value| vault.seal(v)).unwrap();
    collection::insert(&tx, &workspace, &rows, Trust::Trusted).unwrap();
    tx.commit().unwrap();
    db::truncate_log(&conn).unwrap();
}

/// SIGKILL at random moments of a backup and migration: the database is either the old
/// version or the new one, never in between, and the next start finishes the work.
#[test]
#[ignore = "about a minute; run by hand"]
fn kill_test_migration() {
    let kills = env_number("KILLS", 30);
    let parent = common::folder();
    let base = parent.path().join("base");
    big_database(&base, 2000, 10_000, 0);
    let dir: PathBuf = parent.path().join("data");
    let restore = || {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(base.join(db::DB_FILE), dir.join(db::DB_FILE)).unwrap();
    };
    let start = || {
        child("migrating", &[dir.to_str().unwrap()])
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    };
    restore();
    let t = Instant::now();
    assert!(start().wait().unwrap().success());
    let whole = t.elapsed();
    println!(
        "backup and migration of {:.0} MB take {:.0} ms",
        std::fs::metadata(base.join(db::DB_FILE)).unwrap().len() as f64 / 1e6,
        whole.as_secs_f64() * 1e3
    );
    let mut rng = Rng(99);
    let (mut old, mut new, mut with_backup) = (0, 0, 0);
    for _ in 0..kills {
        restore();
        let mut child = start();
        std::thread::sleep(whole.mul_f64(rng.below(1000) as f64 / 1000.0));
        child.kill().unwrap();
        child.wait().unwrap();
        // Look at it as the old version would.
        let conn = Connection::open(dir.join(db::DB_FILE)).unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(db::integrity_problems(&conn).unwrap(), Vec::<String>::new());
        let extra = conn.prepare("SELECT extra FROM node").is_ok();
        let old_version = version == MIGRATIONS.len() as i64;
        assert_eq!(extra, !old_version, "half migration");
        if old_version {
            old += 1
        } else {
            new += 1
        }
        // Every backup with a final name is complete.
        for backup in db::list_backups(&dir).unwrap() {
            let copy = Connection::open(&backup).unwrap();
            assert_eq!(db::integrity_problems(&copy).unwrap(), Vec::<String>::new());
            let nodes: i64 = copy
                .query_row("SELECT count(*) FROM node", [], |r| r.get(0))
                .unwrap();
            assert_eq!(nodes, 2240);
            with_backup += 1;
        }
        drop(conn);
        // The next start finishes the work.
        drop(db::open_with(&dir, &heavy_migration()).unwrap());
    }
    println!(
        "{kills} kills: {old} still old version, {new} new version, none in between; {with_backup} backups checked; next start always worked"
    );
}

// ---------------------------------------------------------------------------------------
// Timings
// ---------------------------------------------------------------------------------------

/// What the app does at start and when the sidebar shows a collection.
fn open(dir: &Path, table: Option<&str>) {
    let t = Instant::now();
    let conn = if table.is_some() {
        Connection::open(dir.join(db::DB_FILE)).unwrap()
    } else {
        db::open(dir).unwrap()
    };
    let opened = ms(t);
    let id: String = conn
        .query_row(
            "SELECT id FROM collection ORDER BY sort_key LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let count = match table {
        // Same query against a copy of the table with `doc` as last column.
        Some(table) => conn
            .prepare(&format!("SELECT id, parent_id, kind, name, method, url_text, script_trust FROM {table} WHERE collection_id = ?1 AND deleted_at IS NULL ORDER BY parent_id, sort_key"))
            .unwrap()
            .query_map([&id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })
            .unwrap()
            .filter(|r| r.is_ok())
            .count(),
        None => collection::load_tree(&conn, &id).unwrap().len(),
    };
    let tree = ms(t);
    let some: String = conn
        .query_row(
            "SELECT id FROM node WHERE kind = 'request' ORDER BY pk LIMIT 1 OFFSET 5",
            [],
            |r| r.get(0),
        )
        .unwrap();
    collection::load_doc(&conn, &some).unwrap();
    say(&format!("{opened:.1} {tree:.1} {:.1} {count}", ms(t)));
}

fn open_in_a_new_process(dir: &Path, table: Option<&str>) -> (Vec<f64>, f64) {
    let args: Vec<&str> = std::iter::once(dir.to_str().unwrap())
        .chain(table)
        .collect();
    let t = Instant::now();
    let out = child("open", &args).output().unwrap();
    let wall = ms(t);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let numbers = said(&out)[0]
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect();
    (numbers, wall)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// A copy whose bytes never went through the file cache. That needs `fcntl(F_NOCACHE)`,
/// which safe Rust cannot call, so the system's Python does the copy. False when there is
/// none: then only warm numbers are measured.
fn cold_copy(from: &Path, to: &Path) -> bool {
    const SCRIPT: &str = "import fcntl, os, sys\n\
        a = open(sys.argv[1], 'rb', buffering=0)\n\
        b = open(sys.argv[2], 'wb', buffering=0)\n\
        fcntl.fcntl(a, 48, 1)\n\
        fcntl.fcntl(b, 48, 1)\n\
        while True:\n\
        \x20   chunk = a.read(4 << 20)\n\
        \x20   if not chunk: break\n\
        \x20   b.write(chunk)\n\
        os.fsync(b.fileno())\n";
    if !cfg!(target_os = "macos") || !Path::new("/usr/bin/python3").exists() {
        return false;
    }
    Command::new("/usr/bin/python3")
        .args(["-I", "-c", SCRIPT])
        .arg(from.join(db::DB_FILE))
        .arg(to.join(db::DB_FILE))
        .status()
        .is_ok_and(|status| status.success())
}

/// The numbers of spike U5 for import, export, search and opening a big collection in a
/// new process. Prints them; the only checks are the limits of NFR-04 with room to spare.
#[test]
#[ignore = "minutes and gigabytes of temporary files; run by hand with --release --nocapture"]
fn timings() {
    let vault = Vault::new("k", &SecretKey::random().unwrap());
    let parent = common::folder();
    for (label, requests, example, body) in [
        ("2000 plain", 2000, 0, 0),
        ("2000 with 5 KB examples", 2000, 5000, 0),
        ("2000 with 25 KB examples (50 MB)", 2000, 25_000, 0),
        ("2000 with 50 KB bodies (100 MB)", 2000, 0, 50_000),
    ] {
        println!("== {label}");
        let dir = parent.path().join("bench");
        let _ = std::fs::remove_dir_all(&dir);
        db::create_private_dir(&dir).unwrap();
        let mut conn = db::open(&dir).unwrap();
        let tx = conn.transaction().unwrap();
        let workspace = collection::create_workspace(&tx, "w").unwrap();
        tx.commit().unwrap();
        let text = generate::collection_with_bodies("Big", requests, example, body);
        let t = Instant::now();
        let tree = json::from_bytes(text.as_bytes()).unwrap();
        let parse = ms(t);
        let t = Instant::now();
        let rows = collection::split(tree.clone(), &|v: &Value| vault.seal(v)).unwrap();
        let split = ms(t);
        let t = Instant::now();
        let tx = conn.transaction().unwrap();
        collection::insert(&tx, &workspace, &rows, Trust::Untrusted).unwrap();
        tx.commit().unwrap();
        let insert = ms(t);
        let t = Instant::now();
        db::truncate_log(&conn).unwrap();
        println!(
            "  file {:.1} MB: parse {parse:.0} ms, split {split:.0} ms, insert (blocks drafts) {insert:.0} ms, checkpoint {:.0} ms, database {:.1} MB",
            text.len() as f64 / 1e6,
            ms(t),
            std::fs::metadata(dir.join(db::DB_FILE)).unwrap().len() as f64 / 1e6
        );

        let reveal =
            |id: &str| Ok(vault.open(&api_store::secrets::SealedSecret::load(&conn, id)?)?);
        let t = Instant::now();
        let back = collection::export(&conn, &rows.id, &reveal).unwrap();
        let export = ms(t);
        assert!(back == tree, "round trip");
        println!("  export {export:.0} ms (same tree)");
        for word in ["user", "get inv", "id", "1999"] {
            let hits = search::find(&conn, &workspace, word, 50).unwrap().len();
            let times = (0..50).map(|_| {
                let t = Instant::now();
                search::find(&conn, &workspace, word, 50).unwrap();
                ms(t)
            });
            let time = median(times.collect());
            print!("  search {word:?} {time:.2} ms ({hits})");
            assert!(time < 50.0, "search must feel instant");
        }
        println!();
        let t = Instant::now();
        let copy = api_store::items::duplicate_collection(
            &conn.transaction().unwrap(),
            &mut api_store::secrets::Keeper::default(),
            &rows.id,
        )
        .map(drop);
        println!(
            "  duplicate of the whole collection, rolled back: {:.0} ms ({})",
            ms(t),
            if copy.is_ok() { "ok" } else { "failed" }
        );
        drop(conn);

        let warm: Vec<_> = (0..9).map(|_| open_in_a_new_process(&dir, None)).collect();
        let mut cold = Vec::new();
        for i in 0..7 {
            let copy = parent.path().join(format!("cold{i}"));
            std::fs::create_dir_all(&copy).unwrap();
            if cold_copy(&dir, &copy) {
                cold.push(open_in_a_new_process(&copy, None));
            }
            let _ = std::fs::remove_dir_all(copy);
        }
        for (kind, runs) in [("warm", warm), ("cold", cold)] {
            if runs.is_empty() {
                println!("  {kind}: not measured");
                continue;
            }
            let at = |i: usize| median(runs.iter().map(|r| r.0[i]).collect());
            let worst = runs.iter().map(|r| r.0[2]).fold(0.0, f64::max);
            println!(
                "  {kind}: open {:.1} ms, tree of {} rows ready {:.1} ms, first request loaded {:.1} ms (worst {worst:.1}), whole process {:.0} ms",
                at(0),
                runs[0].0[3],
                at(1),
                at(2),
                median(runs.iter().map(|r| r.1).collect())
            );
            // NFR-04: a collection of 2,000 requests is on the screen in well under a second.
            assert!(worst < 1000.0, "{worst}");
        }
    }

    // Price of one draft write for each durability level.
    for (label, sync, full) in [
        ("NORMAL", "NORMAL", false),
        ("FULL", "FULL", false),
        ("FULL + F_FULLFSYNC (what the app uses)", "FULL", true),
    ] {
        for size in [2_000, 100_000, 2_000_000] {
            let dir = parent.path().join("commits");
            let _ = std::fs::remove_dir_all(&dir);
            db::create_private_dir(&dir).unwrap();
            let mut conn = db::open(&dir).unwrap();
            conn.pragma_update(None, "synchronous", sync).unwrap();
            conn.pragma_update(None, "fullfsync", full).unwrap();
            let tx = conn.transaction().unwrap();
            let workspace = collection::create_workspace(&tx, "w").unwrap();
            tx.commit().unwrap();
            common::open_tab_in(&mut conn, &dir, "t", &workspace);
            let mut times: Vec<f64> = (0..60)
                .map(|i| {
                    let draft = Draft {
                        tab_id: "t".into(),
                        doc: format!("{{\"n\":{i},\"b\":\"{}\"}}", "y".repeat(size)),
                        trust: Trust::Trusted,
                    };
                    let t = Instant::now();
                    drafts::write(&conn, &draft).unwrap();
                    ms(t)
                })
                .collect();
            times.sort_by(f64::total_cmp);
            println!(
                "  {label}: draft of {size} bytes, median {:.2} ms, worst {:.2} ms",
                times[30], times[59]
            );
        }
    }
}
