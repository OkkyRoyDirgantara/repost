//! Life of the process: it ends with the application, leaves nothing behind, and says nothing
//! about scripts on its error output.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod lock_common;

use api_script_proto::{Frame, Kind, read_frame, write_frame};
use api_scripts::process::{self, Helper};
use lock_common::{is_running, program};
use serde_json::json;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The tests count files and processes of this program, so they run one after the other.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn alone() -> MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

fn send(helper: &mut Helper, kind: Kind, message: &serde_json::Value) {
    let payload = serde_json::to_vec(message).unwrap();
    write_frame(helper.stdin.as_mut().unwrap(), kind, &payload).unwrap();
}

fn read(helper: &mut Helper) -> Option<Frame> {
    read_frame(helper.stdout.as_mut().unwrap(), |_| 64 << 20).ok()
}

/// A locked process with the sandbox loaded.
fn sandbox() -> Helper {
    let mut helper = process::start(program()).unwrap();
    let init = json!({ "mode": "sandbox", "memoryLimit": 128 << 20, "stackLimit": 1 << 20, "initialize": {} });
    send(&mut helper, Kind::Init, &init);
    assert_eq!(read(&mut helper).unwrap().kind, Kind::Ready);
    helper
}

fn execute(helper: &mut Helper, code: &str, limit: Duration) {
    let ms = limit.as_millis() as u64;
    let message = json!({
        "id": "x",
        "event": { "listen": "test", "script": { "id": "s", "type": "text/javascript", "exec": [code] } },
        "context": { "request": { "url": "http://127.0.0.1/", "method": "GET" } },
        "options": { "timeout": ms, "cursor": {} },
        "timeoutMs": ms,
    });
    send(helper, Kind::Execute, &message);
}

/// Not a test of its own. The tests below start this program again with the variable set, so
/// that there is an "application" that can be killed.
#[test]
fn stand_in_application() {
    let Some(what) = std::env::var_os("STAND_IN_APPLICATION") else {
        return;
    };
    let mut helper = sandbox();
    if what == "endless" {
        // The long line is there to know that the loop has begun: it fills the output buffer.
        execute(
            &mut helper,
            "console.log('x'.repeat(100000)); while (true) {}",
            Duration::from_secs(60),
        );
        while read(&mut helper).unwrap().kind != Kind::Console {}
        // More than the process takes in, so it can't see the end of its input either.
        let mut input = helper.stdin.take().unwrap();
        std::thread::spawn(move || {
            (0..200).try_for_each(|_| write_frame(&mut input, Kind::BodyChunk, &[0; 32 << 10]))
        });
        std::thread::sleep(Duration::from_millis(500));
        assert!(helper.try_wait().unwrap().is_none());
    }
    println!("helper {}", helper.id());
    std::thread::sleep(Duration::from_secs(60));
}

/// Kills an application and returns how long its helper lived after that.
fn kill_application(what: &str) -> Duration {
    let mut application = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "stand_in_application", "--nocapture"])
        .env("STAND_IN_APPLICATION", what)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = BufReader::new(application.stdout.take().unwrap()).lines();
    let pid: i32 = lines
        .map_while(Result::ok)
        .find_map(|line| line.split_once("helper ")?.1.trim().parse().ok())
        .expect("the stand-in did not start");
    assert!(is_running(pid));
    application.kill().unwrap(); // SIGKILL: no clean-up of any kind.
    let start = Instant::now();
    application.wait().unwrap();
    while is_running(pid) && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(10));
    }
    start.elapsed()
}

#[test]
fn ends_within_a_second_when_the_application_is_killed() {
    let _alone = alone();
    for what in ["idle", "endless"] {
        let took = kill_application(what);
        println!("{what}: {took:?}");
        assert!(took < Duration::from_secs(1), "{what}: {took:?}");
    }
}

fn open_files() -> usize {
    std::fs::read_dir("/dev/fd").unwrap().count()
}

/// Children of this process, zombies included, without the `ps` that lists them.
fn children() -> Vec<String> {
    let ps = Command::new("/bin/ps")
        .args(["-axo", "ppid=,stat=,comm="])
        .output()
        .unwrap();
    let own = std::process::id().to_string();
    String::from_utf8_lossy(&ps.stdout)
        .lines()
        .filter(|line| line.split_whitespace().next() == Some(own.as_str()))
        .filter(|line| !line.ends_with("ps"))
        .map(str::to_owned)
        .collect()
}

fn canaries() -> usize {
    let list = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten();
    list.filter(|e| e.file_name().to_string_lossy().starts_with("script-lock-"))
        .count()
}

#[test]
fn hundreds_of_starts_leave_nothing_behind() {
    let _alone = alone();
    drop(process::start(program()).unwrap());
    let (files, folders) = (open_files(), canaries());
    let mut times = Vec::new();
    for i in 0..300 {
        let start = Instant::now();
        let mut helper = process::start(program()).unwrap();
        times.push(start.elapsed());
        match i % 3 {
            0 => drop(helper),
            1 => {
                drop(helper.stdin.take());
                assert!(helper.wait().unwrap().code().is_some());
            }
            _ => {
                assert!(process::start("/usr/bin/true".as_ref()).is_err());
                helper.kill().unwrap();
            }
        }
    }
    assert_eq!(open_files(), files);
    assert_eq!(canaries(), folders);
    assert_eq!(children(), Vec::<String>::new());
    times.sort();
    println!("start: median {:?}, slowest {:?}", times[150], times[299]);
    // Far above the normal value: this only finds a start that has become slow by an order.
    assert!(
        times[150] < Duration::from_millis(250),
        "median {:?}",
        times[150]
    );
}

/// Scripts that fail in every way. What they hold must not reach the error output, where it
/// would end up in a log.
#[test]
fn error_output_has_no_script_data() {
    let _alone = alone();
    let scripts = [
        "throw new Error('MARKER')",
        "Promise.reject(new Error('MARKER'))",
        "setTimeout(() => { throw 'MARKER' }, 1)",
        "const MARKER = () => MARKER(); MARKER()",
        "let MARKER = 'MARKER'; while (true) MARKER += MARKER",
        "const MARKER = []; while (true) MARKER.push('MARKER'.repeat(1000) + MARKER.length)",
        "syntax error MARKER",
        "console.log('MARKER'); console.error('MARKER')",
        "while (true) { const MARKER = 1 }",
    ];
    for code in scripts {
        let mut helper = sandbox();
        execute(&mut helper, code, Duration::from_millis(300));
        std::thread::sleep(Duration::from_millis(100));
        drop(helper.stdin.take());
        while read(&mut helper).is_some() {}
        let errors = helper.stderr.take().unwrap().text();
        assert_eq!(errors, "", "{code}");
    }
    // Input that is not of our protocol.
    let mut helper = sandbox();
    std::io::Write::write_all(helper.stdin.as_mut().unwrap(), b"\x06\0\0\0\xffMARKER").unwrap();
    while read(&mut helper).is_some() {}
    let errors = helper.stderr.take().unwrap().text();
    assert_eq!(errors, "script-host: unknown frame kind 255\n");
}

/// Prints the times of the roadmap. Nothing is judged here, because other work on the computer
/// changes them.
#[test]
#[ignore = "measurement: cargo test --release -p script-host --test process_life -- --ignored --nocapture start_times"]
fn start_times() {
    let _alone = alone();
    let measure = |name: &str, run: &dyn Fn()| {
        let mut times: Vec<f64> = (0..200)
            .map(|_| {
                let start = Instant::now();
                run();
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        let first = times[0];
        times.sort_by(f64::total_cmp);
        println!(
            "{name}: first {first:.1} ms, median {:.1}, p95 {:.1}, max {:.1}",
            times[100], times[190], times[199]
        );
    };
    measure("locked and proven", &|| {
        drop(process::start(program()).unwrap())
    });
    measure("with the sandbox of Postman", &|| drop(sandbox()));
    let load = Command::new("/usr/sbin/sysctl")
        .args(["-n", "vm.loadavg"])
        .output()
        .unwrap();
    println!(
        "load average {}",
        String::from_utf8_lossy(&load.stdout).trim()
    );
}
