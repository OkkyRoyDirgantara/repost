//! Starts the packaged app a few times. It closes itself after each run.
//! Usage: start_time EXECUTABLE RUNS
use harness::{generate, spike_dir};
use json_tree::Value;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use store::drafts::Trust;
use store::secrets::{SecretKey, Vault};
use store::{collection, db};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = spike_dir().join("out/start");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    {
        let mut conn = db::open(&dir).unwrap();
        let workspace = collection::create_workspace(&mut conn, "w").unwrap();
        let vault = Vault::new("k", &SecretKey::random().unwrap());
        let rows = collection::split(json_tree::parse(&generate::collection("Big", 2000, 5000)).unwrap(), &|v: &Value| vault.seal(v)).unwrap();
        let tx = conn.transaction().unwrap();
        collection::insert(&tx, &workspace, &rows, Trust::Trusted).unwrap();
        tx.commit().unwrap();
    }
    for run in 0..args[2].parse::<usize>().unwrap() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_micros().to_string();
        let mut child = Command::new(&args[1]).arg(&dir).arg(now).stdout(std::process::Stdio::piped()).spawn().unwrap();
        let start = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(10) { child.kill().unwrap(); println!("stopped after 10 s"); }
            std::thread::sleep(Duration::from_millis(20));
        }
        let out = child.wait_with_output().unwrap();
        println!("run {run}: {}", String::from_utf8_lossy(&out.stdout).trim().replace('\n', "; "));
        std::thread::sleep(Duration::from_millis(300));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
