//! Times for the database. `run` prepares folders and starts itself again for
//! each measurement, so that "open" is always a new process.
use harness::{generate, spike_dir};
use json_tree::Value;
use rusqlite::Connection;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;
use store::drafts::{Draft, Trust};
use store::secrets::{SecretKey, Vault};
use store::{collection, db, drafts, search};

fn ms(t: Instant) -> f64 { t.elapsed().as_secs_f64() * 1e3 }

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args[1].as_str() {
        "run" => run(),
        "open" => open(Path::new(&args[2]), args.get(3).map(String::as_str)),
        "commits" => commits(),
        _ => panic!("run | open DIR | commits"),
    }
}

fn fresh(name: &str) -> PathBuf {
    let dir = spike_dir().join("out/db").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// What the app does at start and when the sidebar shows a collection.
fn open(dir: &Path, table: Option<&str>) {
    let t = Instant::now();
    let conn = if table.is_some() { Connection::open(dir.join(db::DB_FILE)).unwrap() } else { db::open(dir).unwrap() };
    let opened = ms(t);
    let id: String = conn.query_row("SELECT id FROM collection ORDER BY sort_key LIMIT 1", [], |r| r.get(0)).unwrap();
    let count = match table {
        // Same query against a copy of the table with `doc` as last column.
        Some(table) => conn.prepare(&format!("SELECT id, parent_id, kind, name, method, url_text, script_trust FROM {table} WHERE collection_id = ?1 AND deleted_at IS NULL ORDER BY parent_id, sort_key")).unwrap()
            .query_map([&id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, Option<String>>(5)?))).unwrap().filter(|r| r.is_ok()).count(),
        None => collection::load_tree(&conn, &id).unwrap().len(),
    };
    let tree = ms(t);
    let some: String = conn.query_row("SELECT id FROM node WHERE kind = 'request' ORDER BY pk LIMIT 1 OFFSET 5", [], |r| r.get(0)).unwrap();
    collection::load_doc(&conn, &some).unwrap();
    println!("{opened:.1} {tree:.1} {:.1} {count}", ms(t));
}

/// Pages of the file in memory: (resident, all).
fn resident(path: &Path) -> (usize, usize) {
    let file = std::fs::File::open(path).unwrap();
    let len = file.metadata().unwrap().len() as usize;
    let page = 16384;
    let mut flags = vec![0i8; len.div_ceil(page)];
    unsafe {
        let map = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, file.as_raw_fd(), 0);
        assert!(map != libc::MAP_FAILED);
        assert_eq!(libc::mincore(map, len, flags.as_mut_ptr()), 0);
        libc::munmap(map, len);
    }
    (flags.iter().filter(|f| **f & 1 != 0).count(), flags.len())
}

/// A copy whose bytes never went through the file cache.
fn cold_copy(from: &Path, to: &Path) {
    use std::io::{Read, Write};
    let mut a = std::fs::File::open(from.join(db::DB_FILE)).unwrap();
    let mut b = std::fs::File::create(to.join(db::DB_FILE)).unwrap();
    unsafe {
        libc::fcntl(a.as_raw_fd(), libc::F_NOCACHE, 1);
        libc::fcntl(b.as_raw_fd(), libc::F_NOCACHE, 1);
    }
    let mut buffer = vec![0; 4 << 20];
    loop {
        let n = a.read(&mut buffer).unwrap();
        if n == 0 { break; }
        b.write_all(&buffer[..n]).unwrap();
    }
    b.sync_all().unwrap();
}

fn child(dir: &Path, table: Option<&str>) -> (Vec<f64>, f64) {
    let t = Instant::now();
    let out = Command::new(std::env::current_exe().unwrap()).arg("open").arg(dir).args(table).output().unwrap();
    let wall = ms(t);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    (String::from_utf8(out.stdout).unwrap().split_whitespace().map(|n| n.parse().unwrap()).collect(), wall)
}

fn median(mut v: Vec<f64>) -> f64 { v.sort_by(f64::total_cmp); v[v.len() / 2] }

fn run() {
    let vault = Vault::new("k", &SecretKey::random().unwrap());
    for (label, requests, example, body) in [("2000 plain", 2000, 0, 0), ("2000 with 5 KB examples", 2000, 5000, 0), ("2000 with 25 KB examples (50 MB)", 2000, 25_000, 0), ("2000 with 50 KB bodies (100 MB)", 2000, 0, 50_000)] {
        println!("== {label}");
        let dir = fresh("bench");
        let mut conn = db::open(&dir).unwrap();
        let workspace = collection::create_workspace(&mut conn, "w").unwrap();
        let text = generate::collection_with_bodies("Big", requests, example, body);
        let t = Instant::now();
        let tree = json_tree::from_bytes(text.as_bytes()).unwrap();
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
        println!("  file {:.1} MB: parse {parse:.0} ms, split {split:.0} ms, insert (blocks drafts) {insert:.0} ms, checkpoint {:.0} ms, database {:.1} MB", text.len() as f64 / 1e6, ms(t), std::fs::metadata(dir.join(db::DB_FILE)).unwrap().len() as f64 / 1e6);

        let reveal = |id: &str| Ok(vault.open(&store::secrets::SealedSecret::load(&conn, id)?)?);
        let t = Instant::now();
        let back = collection::export(&conn, &rows.id, &reveal).unwrap();
        let export = ms(t);
        assert!(back == tree, "round trip");
        let t = Instant::now();
        let n: i64 = conn.query_row("SELECT (SELECT count(*) FROM node WHERE doc LIKE '%\"$secret\"%') + (SELECT count(*) FROM example WHERE doc LIKE '%\"$secret\"%')", [], |r| r.get(0)).unwrap();
        println!("  export {export:.0} ms (same tree), scan of all docs for secret markers {:.0} ms ({n} found)", ms(t));
        for word in ["user", "get inv", "id", "1999"] {
            let hits = search::find(&conn, &workspace, word, 50).unwrap().len();
            let times = (0..50).map(|_| { let t = Instant::now(); search::find(&conn, &workspace, word, 50).unwrap(); ms(t) }).collect();
            print!("  search {word:?} {:.2} ms ({hits})", median(times));
        }
        println!();
        let all = collection::load_tree(&conn, &rows.id).unwrap();
        let t = Instant::now();
        let hits = all.iter().filter(|r| [&r.name, &r.url].into_iter().flatten().any(|s| s.to_lowercase().contains("user"))).count();
        println!("  substring filter in memory over {} rows: {:.2} ms ({hits})", all.len(), ms(t));

        // `doc` as the last column, everything else equal.
        conn.execute_batch("CREATE TABLE node_doc_last AS SELECT pk, id, collection_id, parent_id, kind, protocol, name, method, url_text, script_trust, oauth_token_id, sort_key, rev, created_at, updated_at, deleted_at, doc FROM node; CREATE INDEX ndl ON node_doc_last(collection_id, parent_id, sort_key);").unwrap();
        db::truncate_log(&conn).unwrap();
        drop(conn);

        for (what, table) in [("schema as documented", None), ("doc as last column", Some("node_doc_last"))] {
            let warm: Vec<_> = (0..9).map(|_| child(&dir, table)).collect();
            let mut cold = Vec::new();
            for i in 0..7 {
                let copy = fresh(&format!("cold{i}"));
                cold_copy(&dir, &copy);
                let (hot, pages) = resident(&copy.join(db::DB_FILE));
                assert!(hot * 100 <= pages, "{hot} of {pages} pages are cached");
                cold.push(child(&copy, table));
                let _ = std::fs::remove_dir_all(copy);
            }
            for (kind, runs) in [("warm", warm), ("cold", cold)] {
                let at = |i: usize| median(runs.iter().map(|r| r.0[i]).collect());
                let worst = runs.iter().map(|r| r.0[2]).fold(0.0, f64::max);
                println!("  {what}, {kind}: open {:.1} ms, tree of {} rows ready {:.1} ms, first request loaded {:.1} ms (worst {worst:.1}), whole process {:.0} ms", at(0), runs[0].0[3], at(1), at(2), median(runs.iter().map(|r| r.1).collect()));
            }
        }
    }
    let _ = std::fs::remove_dir_all(spike_dir().join("out/db"));
}

/// Price of one draft write for each durability level.
fn commits() {
    for (label, sync, full) in [("NORMAL", "NORMAL", false), ("FULL", "FULL", false), ("FULL + F_FULLFSYNC", "FULL", true)] {
        for size in [2_000, 100_000, 2_000_000] {
            let dir = fresh("commits");
            let mut conn = db::open(&dir).unwrap();
            conn.pragma_update(None, "synchronous", sync).unwrap();
            conn.pragma_update(None, "fullfsync", full).unwrap();
            let workspace = collection::create_workspace(&mut conn, "w").unwrap();
            drafts::open_tab(&conn, "t", &workspace, None).unwrap();
            let mut times: Vec<f64> = (0..60).map(|i| {
                let draft = Draft { tab_id: "t".into(), doc: format!("{{\"n\":{i},\"b\":\"{}\"}}", "y".repeat(size)), trust: Trust::Trusted };
                let t = Instant::now();
                drafts::write(&conn, &draft).unwrap();
                ms(t)
            }).collect();
            times.sort_by(f64::total_cmp);
            println!("  {label}: draft of {size} bytes, median {:.2} ms, worst {:.2} ms", times[30], times[59]);
        }
    }
    let _ = std::fs::remove_dir_all(spike_dir().join("out/db"));
}
