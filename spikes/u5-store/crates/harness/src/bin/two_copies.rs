//! Several copies of the app on one data folder.
//! Usage: two_copies | two_copies app DIR [with-helper]
use harness::spike_dir;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};
use store::{collection, db, lock, thread};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "app") { app(Path::new(&args[2]), args.len() > 3) } else { test() }
}

/// The start of the real app: lock, database, storage thread, listener.
fn app(dir: &Path, with_helper: bool) {
    match lock::acquire(dir).unwrap() {
        lock::Outcome::AlreadyRunning { asked } => println!("second asked={asked}"),
        lock::Outcome::First(folder) => {
            let mut conn = db::open(folder.path()).unwrap();
            if conn.query_row("SELECT count(*) FROM workspace", [], |r| r.get::<_, i64>(0)).unwrap() == 0 {
                collection::create_workspace(&mut conn, "w").unwrap();
            }
            let (_store, _thread) = thread::spawn(conn, |_| {}).unwrap();
            folder.listen(|| println!("show")).unwrap();
            if with_helper { Command::new("/bin/sleep").arg("5").spawn().unwrap(); }
            println!("first");
            let _ = std::io::stdin().read(&mut [0]); // Runs until the test ends it.
        }
    }
}

type Files = BTreeMap<String, (u64, SystemTime, Vec<u8>)>;

fn files(dir: &Path) -> Files {
    std::fs::read_dir(dir).unwrap().map(|e| {
        let e = e.unwrap();
        let meta = std::fs::symlink_metadata(e.path()).unwrap();
        let content = if meta.is_file() { std::fs::read(e.path()).unwrap() } else { Vec::new() };
        (e.file_name().to_string_lossy().into_owned(), (meta.len(), meta.modified().unwrap(), content))
    }).collect()
}

fn start(dir: &Path, extra: Option<&str>) -> Child {
    Command::new(std::env::current_exe().unwrap()).arg("app").arg(dir).args(extra).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap()
}

fn line(out: &mut BufReader<ChildStdout>) -> String {
    let mut text = String::new();
    out.read_line(&mut text).unwrap();
    text.trim().to_owned()
}

fn test() {
    let dir = spike_dir().join("out/copies");
    let _ = std::fs::remove_dir_all(&dir);
    let mut first = start(&dir, None);
    let mut out = BufReader::new(first.stdout.take().unwrap());
    assert_eq!(line(&mut out), "first");
    let before = files(&dir);
    let mut slowest = Duration::ZERO;
    for _ in 0..20 {
        let t = Instant::now();
        let second = start(&dir, None).wait_with_output().unwrap();
        slowest = slowest.max(t.elapsed());
        assert!(second.status.success());
        assert_eq!(String::from_utf8_lossy(&second.stdout).trim(), "second asked=true");
        assert_eq!(line(&mut out), "show");
    }
    assert!(files(&dir) == before, "a second copy changed something");
    println!("20 second copies: all ended, first one was asked to show itself each time, {} files unchanged (content, size, time), slowest {:.0} ms", before.len(), slowest.as_secs_f64() * 1e3);

    // Killed without cleaning up: lock and old socket file must not block.
    first.kill().unwrap();
    first.wait().unwrap();
    assert!(dir.join("app.sock").exists(), "the kill left a socket file");
    let mut next = start(&dir, Some("with-helper"));
    let mut out = BufReader::new(next.stdout.take().unwrap());
    assert_eq!(line(&mut out), "first");
    // Its helper process lives on after the kill, but does not hold the lock.
    next.kill().unwrap();
    next.wait().unwrap();
    let mut after = start(&dir, None);
    let mut out = BufReader::new(after.stdout.take().unwrap());
    assert_eq!(line(&mut out), "first");
    after.kill().unwrap();
    after.wait().unwrap();
    println!("after SIGKILL the next start gets the folder, also while a helper of the killed app still runs");

    // Started at the same moment on a folder that does not exist yet.
    for round in 0..10 {
        let _ = std::fs::remove_dir_all(&dir);
        let mut copies: Vec<Child> = (0..12).map(|_| start(&dir, None)).collect();
        let words: Vec<String> = copies.iter_mut().map(|c| line(&mut BufReader::new(c.stdout.take().unwrap()))).collect();
        assert_eq!(words.iter().filter(|w| *w == "first").count(), 1, "round {round}: {words:?}");
        for mut copy in copies { let _ = copy.kill(); copy.wait().unwrap(); }
    }
    println!("10 rounds of 12 copies started together: always exactly one runs");
    let _ = std::fs::remove_dir_all(&dir);
}
