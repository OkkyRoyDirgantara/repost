//! The lock of the real program: it is always on, it is proven, and without the proof there is
//! no work. On the systems that have a lock.
#![cfg(any(target_os = "macos", windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod lock_common;

#[cfg(target_os = "macos")]
use api_script_proto::handshake::{Locked, PROOFS};
use api_script_proto::{Kind, read_frame, write_frame};
use api_scripts::process::{self, StartError};
#[cfg(target_os = "macos")]
use lock_common::Folder;
use lock_common::{HARMLESS, Raw, Target, program};
use std::process::Command;

const INIT: &[u8] = br#"{"mode":"codegen","memoryLimit":268435456,"stackLimit":1048576}"#;

#[test]
fn locks_itself_and_then_takes_work() {
    // The application looks for it at its real place, which on Windows is written differently.
    let mut helper = process::start(&program().canonicalize().unwrap()).unwrap();
    let (input, output) = (
        helper.stdin.as_mut().unwrap(),
        helper.stdout.as_mut().unwrap(),
    );
    write_frame(input, Kind::Init, INIT).unwrap();
    let ready = read_frame(output, |_| 1 << 20).unwrap();
    assert_eq!(ready.kind, Kind::Ready);
    drop(helper.stdin.take());
    assert!(helper.wait().unwrap().success());
    assert_eq!(helper.stderr.take().unwrap().text(), "");
}

/// A program of the system that knows nothing about a lock.
#[test]
fn another_program_is_not_accepted() {
    match process::start(HARMLESS.as_ref()) {
        Err(StartError::NotLocked(_)) => {}
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("accepted without a proof"),
    }
}

/// On Windows the application puts the lock on, so without the application there is none. The
/// program must notice that, whatever it is told and whatever it is started with.
#[cfg(windows)]
#[test]
fn refuses_outside_of_the_lock() {
    let target = Target::new();
    for (args, kind, payload) in [
        (&[][..], Kind::Hello, &target.hello()[..]),
        (&["--no-lock", "--unsafe"], Kind::Hello, &target.hello()),
        (&[], Kind::Hello, b"{}"),
        (&[], Kind::Init, INIT),
    ] {
        let mut command = Command::new(program());
        command.args(args);
        let mut raw = Raw::start(command);
        raw.send(kind, payload);
        let reason = "the lock failed: the program was started outside of it".to_owned();
        assert_eq!(raw.refusal(), (reason, Some(77)));
    }
    assert!(target.tcp.accept().is_err() && target.udp.recv(&mut [0; 4]).is_err());
    assert_eq!(std::fs::read_dir(&target.folder.0).unwrap().count(), 1);
}

/// Windows makes a folder for each container. It is gone before the first script runs.
#[cfg(windows)]
#[test]
fn leaves_no_folder_behind() {
    let packages = std::path::Path::new(&std::env::var("LOCALAPPDATA").unwrap()).join("Packages");
    let ours = || {
        std::fs::read_dir(&packages)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".script-"))
            .collect::<Vec<_>>()
    };
    let _helper = process::start(program()).unwrap();
    // The other tests start processes as well, so wait for a moment without any.
    let start = std::time::Instant::now();
    while !ours().is_empty() {
        assert!(start.elapsed().as_secs() < 10, "{:?}", ours());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Nothing comes along: no variables, no open files. Local time still works behind the lock.
#[cfg(target_os = "macos")]
#[test]
fn starts_with_nothing_and_keeps_local_time() {
    let target = Target::new();
    // `Command` passes on every file that is not marked, unlike our own start.
    let mut shell = Command::new("/bin/sh");
    shell
        .args(["-c", "exec \"$0\" 7</dev/null 8</dev/null"])
        .arg(program());
    let mut raw = Raw::start(shell);
    raw.send(Kind::Hello, &target.hello());
    let answer = raw.read().unwrap();
    assert_eq!(
        answer.kind,
        Kind::Locked,
        "{}",
        String::from_utf8_lossy(&answer.payload)
    );
    let locked: Locked = serde_json::from_slice(&answer.payload).unwrap();
    // `sh` itself sets PWD, SHLVL and _.
    assert!(locked.variables <= 3, "{locked:?}");
    // Files that were open in whoever runs this test come along as well.
    assert_eq!(locked.refused, PROOFS);
    assert!(locked.closed_files >= 2, "{locked:?}");

    let zone = Command::new("/bin/date")
        .arg("+%z")
        .output()
        .unwrap()
        .stdout;
    let zone: i64 = String::from_utf8(zone).unwrap().trim().parse().unwrap();
    assert_eq!(locked.utc_offset, (zone / 100 * 60 + zone % 100) * 60);

    assert!(target.tcp.accept().is_err() && target.udp.recv(&mut [0; 4]).is_err());
    assert_eq!(std::fs::read_dir(&target.folder.0).unwrap().count(), 1);
}

#[cfg(target_os = "macos")]
#[test]
fn our_own_start_passes_nothing_on() {
    let target = Target::new();
    let mut plain = Raw::start(Command::new(program()));
    plain.send(Kind::Hello, &target.hello());
    let answer = plain.read().unwrap();
    let locked: Locked = serde_json::from_slice(&answer.payload).unwrap();
    assert_eq!((locked.variables, locked.refused), (0, PROOFS));
}

#[cfg(target_os = "macos")]
#[test]
fn refuses_with_a_reason_and_code_77() {
    let case = |kind: Kind, payload: &[u8]| {
        let mut raw = Raw::start(Command::new(program()));
        raw.send(kind, payload);
        raw.refusal()
    };
    // Work before the proof.
    let (reason, code) = case(Kind::Init, INIT);
    assert_eq!(code, Some(77));
    assert_eq!(reason, "first message: Init instead of Hello");
    let (reason, code) = case(Kind::Hello, b"{}");
    assert_eq!(code, Some(77));
    assert!(
        reason.starts_with("first message: missing field"),
        "{reason}"
    );
    let (reason, code) = case(Kind::Hello, &vec![b' '; 65 << 10]);
    assert_eq!(code, Some(77));
    assert!(reason.contains("above the limit"), "{reason}");
    // The application is gone before it said anything.
    let mut silent = Raw::start(Command::new(program()));
    drop(silent.0.stdin.take());
    assert_eq!(
        silent.refusal(),
        ("first message: end of stream".into(), Some(77))
    );
}

/// The case "the lock is missing": inside another sandbox that allows everything, macOS does not
/// let the program put on its own. It must notice that and refuse, with no way around it.
#[cfg(target_os = "macos")]
#[test]
fn refuses_when_the_lock_cannot_be_put_on() {
    let folder = Folder::new("no-lock");
    let wrapper = folder.file(
        "script-host",
        &format!(
            "#!/bin/sh\nexec /usr/bin/sandbox-exec -p '(version 1)(allow default)' '{}'\n",
            program().display()
        ),
    );
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o700);
    std::fs::set_permissions(&wrapper, mode).unwrap();
    match process::start(wrapper.as_ref()) {
        Err(StartError::NotLocked(reason)) => {
            assert!(reason.starts_with("the lock failed"), "{reason}");
        }
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("accepted without a lock"),
    }
    assert_eq!(Raw::start(Command::new(&wrapper)).refusal().1, Some(77));
}
