//! Unsandboxed parent for the isolation tests. Usage:
//!   runner attack <host> <child|-> <open-target|-> [host args]   full list of attacks
//!   runner control <child>                                       same list without a sandbox
//!   runner check <host> [host args]                              self-check only
//!   runner bench <host> <count> [host args]                      time from spawn to Ready
//!   runner fds <host> [host args]                                std Command against host-spawn

mod fixture;

use fixture::Fixture;
use host_proto::{Hello, Kind, Outcome, ProbeResult, Ready, Refused, read_frame, write_json};
use host_spawn::Helper;
use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let spike = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize()?;
    match args.as_slice() {
        ["attack", host, child, target, rest @ ..] => attack(&spike, host, child, target, rest),
        ["control", child, target] => control(&spike, child, target),
        ["check", host, rest @ ..] => check(&spike, host, rest),
        ["bench", host, n, rest @ ..] => bench(&spike, host, n.parse()?, rest),
        ["fds", host, rest @ ..] => fds(&spike, host, rest),
        _ => Err("see the usage at the top of main.rs".into()),
    }
}

fn hello(f: &Fixture) -> Hello {
    Hello { canary_path: f.plan.files[1].1.clone(), probe_port: f.plan.tcp_port }
}

/// What the application sees after sending Hello.
enum Start {
    Ready(Box<Ready>),
    Refused(String),
    /// The process ended without a word, for example killed for a broken signature.
    Died(String),
}

fn start(host: &str, args: &[&str], f: &Fixture) -> io::Result<(Helper, Start)> {
    let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    let mut h = Helper::spawn(Path::new(host), &args)?;
    let sent = h.stdin.as_mut().map(|i| write_json(i, Kind::Hello, &hello(f)));
    // A helper that hangs (for example behind a system dialog) must not hang the caller.
    let pid = h.id();
    let (done, wait) = std::sync::mpsc::channel::<()>();
    let guard = std::thread::spawn(move || {
        if wait.recv_timeout(Duration::from_secs(20)).is_err() {
            // SAFETY: the child is not reaped before this thread is told to stop.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    });
    let frame = h.stdout.as_mut().map(read_frame).transpose();
    let _ = done.send(());
    let _ = guard.join();
    let start = match frame {
        Ok(Some(Some((Kind::Ready, p)))) => Start::Ready(serde_json::from_slice(&p)?),
        Ok(Some(Some((Kind::Refused, p)))) => {
            Start::Refused(serde_json::from_slice::<Refused>(&p)?.reason)
        }
        other => {
            let status = h.wait()?;
            let mut err = String::new();
            if let Some(e) = h.stderr.as_mut() {
                let _ = e.take(2000).read_to_string(&mut err);
            }
            Start::Died(format!("{status}; hello {sent:?}; read {:?}; stderr: {}", other.err(), err.trim()))
        }
    };
    Ok((h, start))
}

fn print(start: &Start) {
    match start {
        Start::Ready(r) => println!(
            "READY sandboxed={} cwd={} extra_fds={:?} env={:?}",
            r.sandboxed, r.cwd, r.extra_fds, r.env_names
        ),
        Start::Refused(why) => println!("REFUSED: {why}"),
        Start::Died(why) => println!("DIED: {why}"),
    }
}

fn check(spike: &Path, host: &str, args: &[&str]) -> Res<()> {
    let f = Fixture::new(spike, false)?;
    let t = Instant::now();
    let (mut h, s) = start(host, args, &f)?;
    let took = t.elapsed();
    print(&s);
    if matches!(s, Start::Ready(_)) {
        // Prove that work is accepted after Ready.
        if let (Some(i), Some(o)) = (h.stdin.as_mut(), h.stdout.as_mut()) {
            host_proto::write_frame(i, Kind::Run, b"echo me")?;
            println!("run: {:?}", read_frame(o)?.map(|(k, p)| (k, String::from_utf8_lossy(&p).into_owned())));
        }
    } else if let Some(i) = h.stdin.as_mut() {
        println!("sending work anyway: {:?}", host_proto::write_frame(i, Kind::Run, b"echo me").map_err(|e| e.kind()));
    }
    drop(h.stdin.take());
    println!("exit: {}; {:.1} ms to the answer", h.wait()?, took.as_secs_f64() * 1e3);
    Ok(())
}

fn table(list: &[ProbeResult]) {
    for p in list {
        let o = match p.outcome {
            Outcome::Denied => "denied ",
            Outcome::Allowed => "ALLOWED",
            Outcome::Other => "other  ",
        };
        println!("{o} | {} | {}", p.name, p.detail);
    }
}

fn truth(f: &Fixture) {
    std::thread::sleep(Duration::from_millis(1500));
    let h = &f.hits;
    println!(
        "seen by the parent: TCP {} UDP {} Unix {}; probe file written: {}",
        h.tcp.load(Ordering::SeqCst),
        h.udp.load(Ordering::SeqCst),
        h.unix.load(Ordering::SeqCst),
        Path::new(&f.plan.write_target).exists(),
    );
    println!("open target log: {:?}", std::fs::read_to_string(&f.marker).unwrap_or_default());
}

fn attack(spike: &Path, host: &str, child: &str, target: &str, args: &[&str]) -> Res<()> {
    let mut f = Fixture::new(spike, true)?;
    println!("pasteboard change count in the parent: {:?}", script_host::probes::pasteboard_change_count());
    f.plan.child_program = (child != "-").then(|| child.to_string());
    f.plan.open_target_app = (target != "-").then(|| target.to_string());
    let (mut h, s) = start(host, args, &f)?;
    print(&s);
    if let (Start::Ready(_), Some(i), Some(o)) = (&s, h.stdin.as_mut(), h.stdout.as_mut()) {
        write_json(i, Kind::Probe, &f.plan)?;
        match read_frame(o)? {
            Some((Kind::ProbeReport, p)) => {
                table(&serde_json::from_slice::<Vec<ProbeResult>>(&p)?);
                let mut rest = String::new();
                o.read_to_string(&mut rest)?;
                let ok = rest.contains("EXEC-WORKED");
                println!("{} | replace the process by /bin/echo (no fork) | {}", if ok { "ALLOWED" } else { "denied " }, rest.trim());
            }
            other => println!("no report: {:?}", other.map(|o| o.0)),
        }
    }
    drop(h.stdin.take());
    println!("exit: {}", h.wait()?);
    truth(&f);
    Ok(())
}

fn control(spike: &Path, child: &str, target: &str) -> Res<()> {
    let mut f = Fixture::new(spike, true)?;
    println!("pasteboard change count in the parent: {:?}", script_host::probes::pasteboard_change_count());
    f.plan.child_program = Some(child.to_string());
    f.plan.open_target_app = (target != "-").then(|| target.to_string());
    let mut c = Command::new(child).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    if let Some(mut i) = c.stdin.take() {
        i.write_all(&serde_json::to_vec(&f.plan)?)?;
    }
    let out = c.wait_with_output()?;
    table(&serde_json::from_slice::<Vec<ProbeResult>>(&out.stdout)?);
    truth(&f);
    Ok(())
}

fn bench(spike: &Path, host: &str, n: usize, args: &[&str]) -> Res<()> {
    let f = Fixture::new(spike, false)?;
    let mut ms = Vec::new();
    for i in 0..n {
        let t = Instant::now();
        let (h, s) = start(host, args, &f)?;
        let took = t.elapsed().as_secs_f64() * 1e3;
        // Refused still measures the same start; it is used for the run without a sandbox.
        if let Start::Died(why) = &s {
            return Err(why.clone().into());
        }
        if i == 0 {
            print(&s);
            println!("first start: {took:.1} ms");
        } else {
            ms.push(took);
        }
        drop(h);
    }
    ms.sort_by(f64::total_cmp);
    if let (Some(min), Some(max)) = (ms.first(), ms.last()) {
        println!(
            "{} starts: min {min:.1}  median {:.1}  p95 {:.1}  max {max:.1} ms",
            ms.len(), ms[ms.len() / 2], ms[(ms.len() * 95 / 100).min(ms.len() - 1)]
        );
    }
    Ok(())
}

/// A descriptor without close-on-exec in the parent, as a C library might leave behind.
fn fds(spike: &Path, host: &str, args: &[&str]) -> Res<()> {
    let f = Fixture::new(spike, false)?;
    let path = std::ffi::CString::new(f.plan.files[1].1.as_str())?;
    // SAFETY: NUL-terminated path.
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY) };
    println!("parent holds fd {fd} (canary, no close-on-exec)");
    let mut plan = f.plan.clone();
    plan.files.clear();
    plan.leaked_fd = Some(fd);

    let ask = |i: &mut dyn Write, o: &mut dyn Read, sent: bool| -> Res<()> {
        let (mut i, mut o) = (i, o);
        if !sent {
            write_json(&mut i, Kind::Hello, &hello(&f))?;
        }
        if let Some((Kind::Ready, p)) = read_frame(&mut o)? {
            println!("  extra fds in the host: {:?}", serde_json::from_slice::<Ready>(&p)?.extra_fds);
            write_json(&mut i, Kind::Probe, &plan)?;
            if let Some((_, p)) = read_frame(&mut o)? {
                let l: Vec<ProbeResult> = serde_json::from_slice(&p)?;
                table(&l.into_iter().filter(|p| p.name.contains("fd")).collect::<Vec<_>>());
            }
        } else {
            println!("  not ready");
        }
        Ok(())
    };

    for keep in [true, false] {
        let mut a: Vec<&str> = args.to_vec();
        if keep {
            a.push("--keep-fds");
        }
        println!("std::process::Command with env_clear, host args {a:?}");
        let mut c = Command::new(PathBuf::from(host)).args(&a).env_clear()
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        if let (Some(mut i), Some(mut o)) = (c.stdin.take(), c.stdout.take()) {
            ask(&mut i, &mut o, false)?;
        }
        c.wait()?;

        println!("host-spawn (POSIX_SPAWN_CLOEXEC_DEFAULT), host args {a:?}");
        let os: Vec<&OsStr> = a.iter().map(OsStr::new).collect();
        let mut h = Helper::spawn(Path::new(host), &os)?;
        if let (Some(mut i), Some(mut o)) = (h.stdin.take(), h.stdout.take()) {
            ask(&mut i, &mut o, false)?;
        }
        h.wait()?;
    }
    // SAFETY: opened above.
    unsafe { libc::close(fd) };
    Ok(())
}
