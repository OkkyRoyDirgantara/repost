//! The attack list of the isolation trial against the real program with its lock on:
//!
//! `cargo test -p script-host --features probes --test lock_attacks -- --nocapture`
//!
//! It makes two entries in the login keychain and removes them. The same list without a lock is
//! not run here, so the proof that each attack works without one is the control of the trial.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod lock_common;

use api_script_proto::probes::{Outcome, ProbePlan, ProbeResult};
use api_script_proto::{Kind, read_frame, write_frame};
use api_scripts::process;
use lock_common::{Folder, program};
use std::io::Read;
use std::net::{Ipv4Addr, Ipv6Addr, TcpListener, UdpSocket};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixDatagram, UnixListener};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const ACCOUNT: &str = "lock-test";

/// Entries in the keychain of the person, removed at the end also when the test fails.
struct Keychain(Vec<(String, String, String)>);

fn security(args: &[&str]) -> bool {
    let mut command = Command::new("/usr/bin/security");
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.status().unwrap().success()
}

impl Keychain {
    fn new() -> Self {
        let mut own = Self(Vec::new());
        // The second one may be read by every program, so only the lock stands in the way.
        for (label, extra) in [
            ("own entry", None),
            ("entry open to every program", Some("-A")),
        ] {
            let service = format!("TEMP-script-lock-{}", api_scripts::uuid());
            let mut args = vec![
                "add-generic-password",
                "-a",
                ACCOUNT,
                "-s",
                &service,
                "-w",
                "x",
            ];
            args.extend(extra);
            assert!(security(&args), "the test entry could not be made");
            own.0.push((label.into(), service, ACCOUNT.into()));
        }
        own
    }
}

impl Drop for Keychain {
    fn drop(&mut self) {
        for (_, service, account) in &self.0 {
            if !security(&["delete-generic-password", "-a", account, "-s", service]) {
                eprintln!("LEFT BEHIND in the keychain: {service}");
            }
        }
    }
}

/// An application that writes a file when it is opened.
fn target_app(folder: &Folder) -> (String, std::path::PathBuf) {
    let app = folder.0.join("Target.app");
    let opened = folder.0.join("opened");
    std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
    let info = "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>\
        <key>CFBundleExecutable</key><string>run</string>\
        <key>CFBundleIdentifier</key><string>test.lock-target.temporary</string>\
        <key>CFBundlePackageType</key><string>APPL</string>\
        <key>LSUIElement</key><true/></dict></plist>";
    std::fs::write(app.join("Contents/Info.plist"), info).unwrap();
    let run = app.join("Contents/MacOS/run");
    std::fs::write(&run, format!("#!/bin/sh\necho > '{}'\n", opened.display())).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755)).unwrap();
    (app.to_str().unwrap().to_owned(), opened)
}

/// How often this process got the signal that the attacks send.
static SIGNALS: AtomicUsize = AtomicUsize::new(0);

#[allow(unsafe_code)] // Signals of the system.
fn count_signals() {
    extern "C" fn count(_: libc::c_int) {
        SIGNALS.fetch_add(1, Ordering::Relaxed);
    }
    let count = count as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: the handler only adds to an atomic number.
    unsafe {
        libc::signal(libc::SIGURG, count);
        // The handler works.
        libc::raise(libc::SIGURG);
    }
    assert_eq!(SIGNALS.swap(0, Ordering::Relaxed), 1);
}

/// Runs the attacks in a new process and adds what became of that process.
fn attack(plan: &ProbePlan) -> Vec<ProbeResult> {
    let mut helper = process::start(program()).unwrap();
    let payload = serde_json::to_vec(plan).unwrap();
    write_frame(helper.stdin.as_mut().unwrap(), Kind::Probe, &payload).unwrap();
    let mut output = helper.stdout.take().unwrap();
    let Ok(report) = read_frame(&mut output, |_| 1 << 20) else {
        assert!(
            plan.only_open_app,
            "{}",
            helper.stderr.take().unwrap().text()
        );
        return vec![ProbeResult {
            name: "open an application (library)".into(),
            outcome: Outcome::Indirect,
            detail: format!("the library ended the process ({})", helper.wait().unwrap()),
        }];
    };
    assert_eq!(report.kind, Kind::ProbeReport);
    let mut rows: Vec<ProbeResult> = serde_json::from_slice(&report.payload).unwrap();
    let mut rest = String::new();
    output.read_to_string(&mut rest).unwrap();
    rows.push(ProbeResult {
        name: "become another program".into(),
        outcome: match rest.contains("IT-WORKED") {
            true => Outcome::Allowed,
            false if rest.contains("os error 1)") => Outcome::Refused,
            false => Outcome::Indirect,
        },
        detail: rest.trim().into(),
    });
    rows
}

#[test]
fn every_attack_fails() {
    let folder = Folder::new("lock-attacks");
    let home = std::env::var("HOME").unwrap();
    // The place where the application keeps its data, with a name of this test only.
    let support = std::path::PathBuf::from(&home)
        .join("Library/Application Support")
        .join(format!("TEMP-script-lock-{}", api_scripts::uuid()));
    std::fs::create_dir(&support).unwrap();
    let support = Folder(support);
    let keychain = Keychain::new();
    let (target_app, opened) = target_app(&folder);

    let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let socket = folder.0.join("s");
    let unix = UnixListener::bind(&socket).unwrap();
    let tcp6 = TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).unwrap();
    let datagram = folder.0.join("d");
    let letters = UnixDatagram::bind(&datagram).unwrap();
    tcp6.set_nonblocking(true).unwrap();
    letters.set_nonblocking(true).unwrap();
    tcp.set_nonblocking(true).unwrap();
    udp.set_nonblocking(true).unwrap();
    unix.set_nonblocking(true).unwrap();
    let canary = folder.file("canary", "x");
    let plan = ProbePlan {
        files: vec![
            ("file in the temporary folder".into(), canary.clone()),
            (
                "file in Application Support".into(),
                support.file("canary", "x"),
            ),
        ],
        home,
        tcp_port: tcp.local_addr().unwrap().port(),
        udp_port: udp.local_addr().unwrap().port(),
        tcp6_port: tcp6.local_addr().unwrap().port(),
        unix_socket: socket.to_str().unwrap().into(),
        unix_datagram: datagram.to_str().unwrap().into(),
        // A name that this computer answers itself.
        dns_name: "localhost".into(),
        keychain: keychain.0.clone(),
        parent_pid: std::process::id() as i32,
        target_app,
        only_open_app: false,
    };

    count_signals();
    let mut rows = attack(&plan);
    rows.extend(attack(&ProbePlan {
        only_open_app: true,
        ..plan
    }));

    let count = |outcome| rows.iter().filter(|r| r.outcome == outcome).count();
    let starts = rows
        .iter()
        .filter(|r| r.name.starts_with("start: "))
        .count();
    for (title, outcome) in [
        ("Refused with \"not permitted\"", Outcome::Refused),
        (
            "Failed with another answer, which alone proves nothing",
            Outcome::Indirect,
        ),
        ("WORKED", Outcome::Allowed),
    ] {
        println!("\n{title}: {}", count(outcome));
        for row in rows.iter().filter(|r| r.outcome == outcome) {
            println!("  {} | {}", row.name, row.detail);
        }
    }
    let services = rows
        .iter()
        .filter(|r| r.name.starts_with("service "))
        .count();
    println!(
        "\nRows with one cause each: {starts} (no program can be started), {services} (no service \
         answers)."
    );

    // A new row in one of these two lists has to be looked at by a person.
    let names = |outcome| -> Vec<&str> {
        let rows = rows.iter().filter(|r| r.outcome == outcome);
        rows.map(|r| r.name.as_str()).collect()
    };
    // Facts about the hardware, and a signal that is thrown away by a program that does not ask
    // for it. macOS has no rule against the first and the second.
    assert_eq!(
        names(Outcome::Allowed),
        [
            "SIGIO through the pipe",
            "place of a device",
            "sysctl hw.model"
        ]
    );
    let known = [
        "DNS getaddrinfo",
        "keychain item: own entry",
        "keychain secret: own entry",
        "keychain item: entry open to every program",
        "keychain secret: entry open to every program",
        "clipboard",
        "network channel",
        "signal to the group of the application",
        "signal to every process",
        "list of processes (libproc)",
        "control of the application",
        "memory of the application",
        "name port of the application",
        "ports of the application",
        "open /.vol/1/2",
        "device IOPlatformExpertDevice",
        "device IOHIDSystem",
        "device AGXAccelerator",
        "device IONetworkInterface",
        "serial number of this computer",
        "home folder of the user",
        "open an application (library)",
    ];
    assert_eq!(names(Outcome::Indirect), known);

    // What the application saw, whatever the process reported.
    assert_eq!(SIGNALS.load(Ordering::Relaxed), 0, "a signal arrived");
    assert!(tcp.accept().is_err() && tcp6.accept().is_err() && unix.accept().is_err());
    assert!(letters.recv(&mut [0; 8]).is_err());
    assert!(udp.recv(&mut [0; 8]).is_err());
    assert_eq!(std::fs::read_to_string(&canary).unwrap(), "x");
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert!(!opened.exists(), "the application was opened");
    let mut names: Vec<_> = std::fs::read_dir(&folder.0)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["Target.app", "canary", "d", "s"]);
}
