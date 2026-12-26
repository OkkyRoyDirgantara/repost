//! SIGKILL in the middle of typing, importing, deleting and migrating.
//! Usage: kill_test drafts WORKERS KILLS_EACH | migrate KILLS
//! Internal: kill_test child DIR SEQ SEED | kill_test migrating DIR
use harness::{Rng, generate, spike_dir};
use json_tree::Value;
use rusqlite::Connection;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use store::drafts::{Draft, Trust};
use store::schema::{MIGRATIONS, Migration};
use store::secrets::{SecretKey, Vault};
use store::{collection, db, drafts, lock, search, thread, trash};

const TABS: u64 = 3;

fn now_us() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_micros() as u64 }

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args[1].as_str() {
        "drafts" => parent(args[2].parse().unwrap(), args[3].parse().unwrap()),
        "child" => child(Path::new(&args[2]), args[3].parse().unwrap(), args[4].parse().unwrap()),
        "migrate" => migrate_parent(args[2].parse().unwrap()),
        "migrating" => drop(db::open_with(Path::new(&args[2]), &heavy_migration()).unwrap()),
        _ => panic!(),
    }
}

fn checksum(text: &str) -> u64 { text.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3)) }

/// Notes how long a job kept the storage thread busy, when that is long.
fn timed<T>(log: &Path, what: &str, detail: i64, job: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = job();
    let ms = start.elapsed().as_millis();
    if ms >= 100 {
        if let Ok(mut file) = std::fs::OpenOptions::new().append(true).create(true).open(log) { let _ = file.write_all(format!("{what} {ms} {detail}\n").as_bytes()); }
    }
    result
}

/// The real app start and the real storage thread, with a simulated user.
fn child(dir: &Path, first_seq: u64, seed: u64) {
    // The lock of the killed process before us must be free again.
    let lock::Outcome::First(folder) = lock::acquire(dir).unwrap() else { panic!("folder is still locked") };
    let mut conn = db::open(folder.path()).unwrap();
    let workspace: String = match conn.query_row("SELECT id FROM workspace", [], |r| r.get(0)) {
        Ok(id) => id,
        Err(_) => {
            let id = collection::create_workspace(&mut conn, "w").unwrap();
            for tab in 0..TABS { drafts::open_tab(&conn, &format!("tab{tab}"), &id, None).unwrap(); }
            id
        }
    };
    let (store, _thread) = thread::spawn(conn, |event| {
        if let thread::Event::DraftFailed { error, .. } = event { eprintln!("draft failed: {error}") }
    }).unwrap();

    // Second thread: imports, deletes, Undo, saves, cleaning, one after another.
    let busy = store.clone();
    let mut rng = Rng(seed | 1);
    let noise = Rng(rng.next());
    let jobs = spike_dir().join("out/jobs.log");
    std::thread::spawn(move || {
        let mut rng = noise;
        let vault = Vault::new("k", &SecretKey::random().unwrap());
        for round in 0u64.. {
            // Without pauses the jobs would push out every draft at once and
            // the 500 ms / 1 s rule would not be tested at all.
            std::thread::sleep(Duration::from_millis(rng.below(1500) as u64));
            let count = 50 + rng.below(400);
            let text = generate::collection(&format!("Import {count}"), count, rng.below(3000));
            let rows = collection::split(json_tree::parse(&text).unwrap(), &|v: &Value| vault.seal(v)).unwrap();
            let workspace = workspace.clone();
            let log = jobs.clone();
            busy.after_drafts().wait(move |s| timed(&log, "import", count as i64, || { let tx = s.conn.transaction()?; collection::insert(&tx, &workspace, &rows, Trust::Untrusted)?; Ok(tx.commit()?) })).unwrap();
            for _ in 0..10 {
                let pick = rng.next() as i64 & i64::MAX;
                let log = jobs.clone();
                busy.wait(move |s| timed(&log, "item", 0, || {
                    let tx = s.conn.transaction()?;
                    let (id, deleted, doc, rev): (String, bool, String, i64) = tx.query_row("SELECT id, deleted_at IS NOT NULL, doc, rev FROM node ORDER BY pk LIMIT 1 OFFSET ?1 % (SELECT count(*) FROM node)", [pick], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
                    // An item inside a deleted folder answers NotFound, which is fine.
                    let _ = if deleted { trash::restore_node(&tx, &id).map(drop) } else if pick % 3 == 0 { trash::delete_node(&tx, &id) } else if pick % 3 == 1 { collection::save_doc(&tx, &id, &doc, rev).map(drop) } else { Ok(()) };
                    Ok(tx.commit()?)
                })).unwrap();
            }
            if round % 3 == 2 {
                let log = jobs.clone();
                // Keep the file small: remove old collections for good, one
                // command each.
                let old: Vec<String> = busy.wait(|s| Ok(s.conn.prepare("SELECT id FROM collection ORDER BY sort_key DESC LIMIT -1 OFFSET 5")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)).unwrap();
                let many = old.len() as i64;
                for id in old {
                    let log = log.clone();
                    busy.after_drafts().wait(move |s| timed(&log, "purge", 1, || { let tx = s.conn.transaction()?; trash::purge_collection(&tx, &id)?; Ok(tx.commit()?) })).unwrap();
                }
                busy.after_drafts().wait(move |s| {
                    timed(&log, "forget_words", many, || search::forget_deleted_words(&s.conn))?;
                    timed(&log, "truncate_log", many, || db::truncate_log(&s.conn).map(drop))
                }).unwrap();
            }
        }
    });

    // The user: bursts of keys with pauses. Every edit is noted first with a
    // direct write, which survives the kill.
    let mut log = std::fs::OpenOptions::new().append(true).create(true).open(dir.join("edits.log")).unwrap();
    for seq in first_seq.. {
        let tab = rng.next() % TABS;
        let longest = if rng.below(20) == 0 { 40_000 } else { 300 };
        let text = format!("{seq}-").repeat(1 + rng.below(longest));
        log.write_all(format!("{seq} {tab} {}\n", now_us()).as_bytes()).unwrap();
        let doc = format!("{{\"seq\":{seq},\"sum\":\"{:x}\",\"text\":\"{text}\"}}", checksum(&text));
        store.put_draft(Draft { tab_id: format!("tab{tab}"), doc, trust: Trust::Trusted }, Instant::now()).unwrap();
        std::thread::sleep(Duration::from_millis(match rng.below(20) { 0 => 400 + rng.below(700), 1..5 => 100 + rng.below(200), _ => 5 + rng.below(80) } as u64));
    }
}

struct Report { kills: usize, lost_ms: Vec<f64>, problems: Vec<String>, edits: u64 }

fn parent(workers: u64, kills: usize) {
    let started = Instant::now();
    let reports: Vec<Report> = std::thread::scope(|s| {
        (0..workers).map(|w| s.spawn(move || worker(w, kills))).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut lost: Vec<f64> = reports.iter().flat_map(|r| r.lost_ms.iter().copied()).collect();
    lost.sort_by(f64::total_cmp);
    let kills: usize = reports.iter().map(|r| r.kills).sum();
    println!("{kills} kills in {:.0} s, {} edits typed", started.elapsed().as_secs_f64(), reports.iter().map(|r| r.edits).sum::<u64>());
    println!("age of the oldest lost edit: median {:.0} ms, 95% {:.0} ms, worst {:.0} ms", lost[lost.len() / 2], lost[lost.len() * 95 / 100], lost[lost.len() - 1]);
    println!("over 2000 ms: {}", lost.iter().filter(|l| **l > 2000.0).count());
    let problems: Vec<_> = reports.iter().flat_map(|r| &r.problems).collect();
    println!("problems: {}", problems.len());
    problems.iter().take(20).for_each(|p| println!("  {p}"));
}

fn worker(number: u64, kills: usize) -> Report {
    let dir = spike_dir().join(format!("out/kill{number}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut rng = Rng(0xDEAD + number * 7919);
    let mut report = Report { kills: 0, lost_ms: Vec::new(), problems: Vec::new(), edits: 0 };
    let mut next_seq = 1;
    for round in 0..kills {
        let mut child = Command::new(std::env::current_exe().unwrap()).arg("child").arg(&dir).arg(next_seq.to_string()).arg(rng.next().to_string()).stderr(Stdio::piped()).spawn().unwrap();
        // Wait for the first edit of this run, then kill at a random moment.
        let wait = Instant::now();
        while edits(&dir).last().is_none_or(|e| e.0 < next_seq) {
            if let Some(status) = child.try_wait().unwrap() { report.problems.push(format!("round {round}: child ended by itself: {status}")); break; }
            assert!(wait.elapsed() < Duration::from_secs(30), "child does not start");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(50 + rng.below(3000) as u64));
        if let Some(status) = child.try_wait().unwrap() { report.problems.push(format!("round {round}: child ended by itself: {status}")); }
        let killed_at = now_us();
        child.kill().unwrap(); // SIGKILL
        let out = child.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&out.stderr);
        if !text.is_empty() { report.problems.push(format!("round {round}: {text}")); }
        report.kills += 1;

        // An edit that an earlier kill took is gone and was counted then.
        let edits: Vec<_> = edits(&dir).into_iter().filter(|e| e.0 >= next_seq).collect();
        next_seq = edits.last().map_or(next_seq, |e| e.0 + 1);
        match check(&dir, &edits, killed_at) {
            Ok(lost) => report.lost_ms.push(lost),
            Err(e) => report.problems.push(format!("round {round}: {e}")),
        }
    }
    report.edits = next_seq - 1;
    let _ = std::fs::remove_dir_all(&dir);
    report
}

fn edits(dir: &Path) -> Vec<(u64, u64, u64)> {
    std::fs::read_to_string(dir.join("edits.log")).unwrap_or_default().lines().filter_map(|l| {
        let mut parts = l.split(' ').map(|p| p.parse().ok());
        Some((parts.next()??, parts.next()??, parts.next()??))
    }).collect()
}

/// Open as the next start would, check everything, and find the oldest edit
/// that did not reach the disk.
fn check(dir: &Path, edits: &[(u64, u64, u64)], killed_at: u64) -> Result<f64, String> {
    let conn = db::open(dir).map_err(|e| format!("open: {e}"))?;
    let problems = db::integrity_problems(&conn).map_err(|e| format!("integrity: {e}"))?;
    if !problems.is_empty() { return Err(problems.join("; ")); }
    let mut lost = 0u64;
    for tab in 0..TABS {
        let stored = match drafts::load(&conn, &format!("tab{tab}")).map_err(|e| e.to_string())? {
            None => 0,
            Some(draft) => {
                let doc = json_tree::parse(&draft.doc).map_err(|e| format!("draft is damaged: {e}"))?;
                let text = doc.get("text").and_then(Value::as_str).ok_or("draft without text")?;
                if doc.get("sum").and_then(Value::as_str) != Some(&format!("{:x}", checksum(text))) { return Err("draft has a wrong checksum".into()); }
                match doc.get("seq") { Some(Value::Number(n)) => n.as_i64().unwrap_or(0) as u64, _ => return Err("draft without number".into()) }
            }
        };
        if let Some(first_lost) = edits.iter().find(|e| e.1 == tab && e.0 > stored) {
            lost = lost.max(killed_at.saturating_sub(first_lost.2));
        }
    }
    // Imports are complete or absent.
    let mut statement = conn.prepare("SELECT c.name, (SELECT count(*) FROM node WHERE collection_id = c.id AND kind = 'request') FROM collection c").map_err(|e| e.to_string())?;
    let rows: Vec<(String, i64)> = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).and_then(|r| r.collect()).map_err(|e| e.to_string())?;
    for (name, count) in rows {
        if name != format!("Import {count}") { return Err(format!("half import: {name} has {count}")); }
    }
    // The search index knows exactly the visible items.
    let (indexed, visible): (i64, i64) = conn.query_row(
        "WITH RECURSIVE v(id) AS (SELECT id FROM node WHERE parent_id IS NULL AND deleted_at IS NULL UNION ALL SELECT n.id FROM node n JOIN v ON n.parent_id = v.id WHERE n.deleted_at IS NULL)
         SELECT (SELECT count(*) FROM node_search_docsize), (SELECT count(*) FROM v)", [], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?;
    if indexed != visible { return Err(format!("search index has {indexed} items, {visible} are visible")); }
    Ok(lost as f64 / 1e3)
}

fn heavy_migration() -> Vec<Migration> {
    vec![Migration { sql: MIGRATIONS[0].sql }, Migration { sql: "ALTER TABLE node ADD COLUMN extra TEXT; UPDATE node SET extra = 'v2', doc = doc || ' '; CREATE INDEX node_extra ON node(extra, name);" }]
}

fn migrate_parent(kills: usize) {
    let base = spike_dir().join("out/migrate-base");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let mut conn = db::open(&base).unwrap();
    let workspace = collection::create_workspace(&mut conn, "w").unwrap();
    let vault = Vault::new("k", &SecretKey::random().unwrap());
    let rows = collection::split(json_tree::parse(&generate::collection("Big", 2000, 10_000)).unwrap(), &|v: &Value| vault.seal(v)).unwrap();
    let tx = conn.transaction().unwrap();
    collection::insert(&tx, &workspace, &rows, Trust::Trusted).unwrap();
    tx.commit().unwrap();
    db::truncate_log(&conn).unwrap();
    drop(conn);
    let dir: PathBuf = spike_dir().join("out/migrate");
    let restore = || { let _ = std::fs::remove_dir_all(&dir); std::fs::create_dir_all(&dir).unwrap(); std::fs::copy(base.join(db::DB_FILE), dir.join(db::DB_FILE)).unwrap(); };
    let start = || Command::new(std::env::current_exe().unwrap()).arg("migrating").arg(&dir).spawn().unwrap();
    restore();
    let t = Instant::now();
    assert!(start().wait().unwrap().success());
    let whole = t.elapsed();
    println!("backup and migration of {:.0} MB take {:.0} ms", std::fs::metadata(base.join(db::DB_FILE)).unwrap().len() as f64 / 1e6, whole.as_secs_f64() * 1e3);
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
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(db::integrity_problems(&conn).unwrap(), Vec::<String>::new());
        let extra = conn.prepare("SELECT extra FROM node").is_ok();
        assert_eq!(extra, version == 2, "half migration");
        if version == 1 { old += 1 } else { new += 1 }
        // Every backup with a final name is complete.
        for backup in db::list_backups(&dir).unwrap() {
            let copy = Connection::open(&backup).unwrap();
            assert_eq!(db::integrity_problems(&copy).unwrap(), Vec::<String>::new());
            assert_eq!(copy.query_row("SELECT count(*) FROM node", [], |r| r.get::<_, i64>(0)).unwrap(), 2240);
            with_backup += 1;
        }
        drop(conn);
        // The next start finishes the work.
        drop(db::open_with(&dir, &heavy_migration()).unwrap());
    }
    println!("{kills} kills: {old} still old version, {new} new version, none in between; {with_backup} backups checked; next start always worked");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&base);
}
