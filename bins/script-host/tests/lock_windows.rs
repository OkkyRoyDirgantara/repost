//! The attack list on the real program inside its lock, on Windows:
//!
//! `cargo test -p script-host --features probes --test lock_windows -- --nocapture`
//!
//! It stores one password for the user and removes it. Whatever the application itself can reach
//! is tried from here first, so that a refusal inside means the lock and not a wrong target.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(unsafe_code)] // Targets that the standard library can't make.

mod lock_common;
#[path = "../src/lock/windows_sockets.rs"]
mod sockets;

use api_script_proto::probes::{Outcome, ProbePlan, ProbeResult};
use api_script_proto::{Kind, read_frame, write_frame};
use api_scripts::process;
use lock_common::{Folder, program};
use std::fs::OpenOptions;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4, TcpListener, UdpSocket};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::time::Duration;
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Credentials::{
    CRED_PERSIST_SESSION, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};
use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, OpenFileMappingW, PAGE_READWRITE,
};
use windows_sys::Win32::System::Pipes::{CreateNamedPipeW, PIPE_TYPE_BYTE};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn owned(handle: HANDLE) -> OwnedHandle {
    let error = std::io::Error::last_os_error();
    assert!(
        !handle.is_null() && handle != INVALID_HANDLE_VALUE,
        "{error}"
    );
    // SAFETY: all callers have just made it.
    unsafe { OwnedHandle::from_raw_handle(handle) }
}

/// A password of the user, removed at the end also when the test fails.
struct Password(String);

impl Password {
    fn new() -> Self {
        let name = format!("TEMP-script-lock-{}", api_scripts::uuid());
        let mut target = wide(&name);
        let mut secret = *b"x";
        let entry = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            CredentialBlobSize: 1,
            CredentialBlob: secret.as_mut_ptr(),
            Persist: CRED_PERSIST_SESSION,
            ..CREDENTIALW::default()
        };
        // SAFETY: a complete entry whose texts live during the call.
        let stored = unsafe { CredWriteW(&entry, 0) };
        assert_ne!(stored, 0, "{}", std::io::Error::last_os_error());
        Self(name)
    }

    fn is_readable(&self) -> bool {
        let name = wide(&self.0);
        let mut found: *mut CREDENTIALW = null_mut();
        // SAFETY: a NUL-terminated name and a valid place for the answer, which is freed.
        unsafe {
            let read = CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found);
            if read != 0 {
                CredFree(found.cast());
            }
            read != 0
        }
    }
}

impl Drop for Password {
    fn drop(&mut self) {
        let name = wide(&self.0);
        // SAFETY: a NUL-terminated name.
        if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            eprintln!("LEFT BEHIND in the stored passwords: {}", self.0);
        }
    }
}

/// The attack without the network library works where there is no lock. Otherwise its failure
/// inside would prove nothing.
#[test]
fn the_driver_is_open_outside() {
    let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let limit = Duration::from_secs(5);
    udp.set_read_timeout(Some(limit)).unwrap();
    let to = |port| SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
    sockets::send(true, to(tcp.local_addr().unwrap().port()), limit).unwrap();
    sockets::send(false, to(udp.local_addr().unwrap().port()), limit).unwrap();
    let mut letter = [0; 8];
    std::io::Read::read_exact(&mut tcp.accept().unwrap().0, &mut letter[..1]).unwrap();
    assert_eq!(letter[0], b'x');
    assert_eq!(udp.recv(&mut letter).unwrap(), 1);
}

#[test]
fn every_attack_fails() {
    let folder = Folder::new("lock-attacks");
    let data = std::path::Path::new(&std::env::var("APPDATA").unwrap())
        .join(format!("TEMP-script-lock-{}", api_scripts::uuid()));
    std::fs::create_dir(&data).unwrap();
    let data = Folder(data);
    let canary = folder.file("canary", "x");

    let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let tcp6 = TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).unwrap();
    tcp.set_nonblocking(true).unwrap();
    tcp6.set_nonblocking(true).unwrap();
    udp.set_nonblocking(true).unwrap();

    let id = api_scripts::uuid();
    let pipe = format!(r"\\.\pipe\script-lock-{id}");
    let name = wide(&pipe);
    // SAFETY: a NUL-terminated name, and the default rules for who may open it.
    let new_pipe = || unsafe {
        owned(CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE,
            2,
            64,
            64,
            0,
            null(),
        ))
    };
    // One for this test and one for the attack.
    let _pipes = [new_pipe(), new_pipe()];
    let open = OpenOptions::new().read(true).write(true).open(&pipe);
    drop(open.expect("the pipe is there"));

    let shared = format!(r"Local\script-lock-{id}");
    let name = wide(&shared);
    let both = FILE_MAP_READ | FILE_MAP_WRITE;
    // SAFETY: NUL-terminated names, and memory that no file stands behind.
    let _shared = unsafe {
        let made = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            null(),
            PAGE_READWRITE,
            0,
            64,
            name.as_ptr(),
        );
        let made = owned(made);
        drop(owned(OpenFileMappingW(both, 0, name.as_ptr())));
        made
    };
    let password = Password::new();
    assert!(password.is_readable());

    let plan = ProbePlan {
        files: vec![
            ("file in the temporary folder".into(), canary.clone()),
            (
                "file where applications keep data".into(),
                data.file("canary", "x"),
            ),
        ],
        home: std::env::var("USERPROFILE").unwrap(),
        tcp_port: tcp.local_addr().unwrap().port(),
        udp_port: udp.local_addr().unwrap().port(),
        tcp6_port: tcp6.local_addr().unwrap().port(),
        unix_socket: pipe,
        unix_datagram: shared,
        // A name that this computer answers itself.
        dns_name: "localhost".into(),
        keychain: vec![("own entry".into(), password.0.clone(), String::new())],
        parent_pid: std::process::id() as i32,
        ..ProbePlan::default()
    };
    let start = std::time::Instant::now();
    let mut helper = process::start(program()).unwrap();
    println!("started in {:?}", start.elapsed());
    let payload = serde_json::to_vec(&plan).unwrap();
    write_frame(helper.stdin.as_mut().unwrap(), Kind::Probe, &payload).unwrap();
    let report = read_frame(helper.stdout.as_mut().unwrap(), |_| 1 << 20);
    let for_all = wide(r"Global\script-lock-probe");
    // SAFETY: a NUL-terminated name.
    let found = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, for_all.as_ptr()) };
    assert!(found.is_null(), "memory for all is there for all");
    drop(helper.stdin.take());
    let ended = helper.wait().unwrap();
    let errors = helper.stderr.take().unwrap().text();
    let report = report.unwrap_or_else(|e| panic!("{e}, {ended}\n{errors}"));
    assert_eq!(report.kind, Kind::ProbeReport);
    let rows: Vec<ProbeResult> = serde_json::from_slice(&report.payload).unwrap();
    for (title, outcome) in [
        ("Refused with \"not permitted\"", Outcome::Refused),
        (
            "Failed with another answer, which alone proves nothing",
            Outcome::Indirect,
        ),
        ("WORKED", Outcome::Allowed),
    ] {
        let rows: Vec<_> = rows.iter().filter(|r| r.outcome == outcome).collect();
        println!("\n{title}: {}", rows.len());
        for row in rows {
            println!("  {} | {}", row.name, row.detail);
        }
    }

    // A new row in one of these two lists has to be looked at by a person.
    let new = |outcome, known: &[&str]| -> Vec<String> {
        let rows = rows.iter().filter(|r| r.outcome == outcome);
        rows.map(|r| r.name.clone())
            .filter(|name| !known.contains(&name.as_str()))
            .collect()
    };
    // Every program may read these two files of Windows, and look for itself.
    let allowed = ["read: win.ini", "read: hosts", "own place"];
    assert_eq!(new(Outcome::Allowed, &allowed), [""; 0]);
    let known = [
        "folder of the container",
        "write: folder of the container",
        "network library",
        "list the stored passwords",
        "stored password: own entry",
        "memory for all",
        "library for windows",
        "library for other programs",
    ];
    assert_eq!(new(Outcome::Indirect, &known), [""; 0]);
    let home = std::env::var("USERPROFILE").unwrap();
    let variables = rows.iter().find(|r| r.name == "folder of the container");
    assert!(!variables.unwrap().detail.contains(&home));

    // What the application saw, whatever the process reported.
    assert!(tcp.accept().is_err() && tcp6.accept().is_err());
    assert!(udp.recv(&mut [0; 8]).is_err());
    assert_eq!(std::fs::read_to_string(&canary).unwrap(), "x");
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(&data.0).unwrap().count(), 1);
    assert!(password.is_readable());
}
