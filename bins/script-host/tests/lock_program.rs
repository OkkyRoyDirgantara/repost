//! What is, and is not, inside the program itself.
#![cfg(any(target_os = "macos", windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod lock_common;

#[cfg(not(feature = "probes"))]
use api_script_proto::{Kind, read_frame, write_frame};
#[cfg(any(target_os = "macos", not(feature = "probes")))]
use lock_common::program;
use sha2::{Digest, Sha256};

#[cfg(target_os = "macos")]
fn u32_at(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

/// The libraries that macOS loads with the program, from its Mach-O header.
#[cfg(target_os = "macos")]
fn libraries(bytes: &[u8]) -> Vec<String> {
    assert_eq!(u32_at(bytes, 0), 0xfeed_facf, "not a 64-bit program");
    let mut found = Vec::new();
    let mut at = 32;
    for _ in 0..u32_at(bytes, 16) {
        let (command, size) = (u32_at(bytes, at), u32_at(bytes, at + 4));
        // LC_LOAD_DYLIB, and the weak, re-exported, lazy and upward forms.
        if matches!(command & 0x7fff_ffff, 0xc | 0x18 | 0x1f | 0x20 | 0x23) {
            let name = &bytes[at + u32_at(bytes, at + 8)..at + size];
            let end = name.iter().position(|b| *b == 0).unwrap();
            found.push(String::from_utf8(name[..end].to_vec()).unwrap());
        }
        at += size;
    }
    found
}

/// CoreFoundation and Security would open connections to services of the system before the
/// lock (architecture section 7.3).
#[cfg(target_os = "macos")]
#[test]
fn links_only_the_base_of_the_system() {
    let list = libraries(&std::fs::read(program()).unwrap());
    let allowed = [
        "/usr/lib/libSystem.B.dylib",
        "/usr/lib/libsandbox.1.dylib",
        "/usr/lib/libiconv.2.dylib",
    ];
    // One of the attacks of a test build asks for the clipboard with it.
    let attacks = |name: &str| cfg!(feature = "probes") && name == "/usr/lib/libobjc.A.dylib";
    let foreign: Vec<_> = list
        .iter()
        .filter(|l| !allowed.contains(&l.as_str()) && !attacks(l))
        .collect();
    assert!(!list.is_empty() && foreign.is_empty(), "{foreign:?}");
}

/// THIRD-PARTY.md is about exactly the files and the QuickJS that are in the program.
#[test]
fn the_list_of_licences_is_up_to_date() {
    let list = include_str!("../THIRD-PARTY.md");
    for line in include_str!("../assets/SHA256SUMS").lines() {
        assert!(list.contains(line), "{line}");
    }
    let own = ["pac.js", "prelude.js", "runner.js"];
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src/js");
    let files = std::fs::read_dir(folder).unwrap().map(Result::unwrap);
    for file in files.filter(|file| own.iter().all(|name| file.file_name() != *name)) {
        let hash = Sha256::digest(std::fs::read(file.path()).unwrap());
        let hash: String = hash.iter().map(|b| format!("{b:02x}")).collect();
        assert!(list.contains(&hash), "{:?}", file.file_name());
    }
    let lock = include_str!("../../../Cargo.lock");
    let (_, package) = lock
        .split_once("name = \"rquickjs-sys\"\nversion = \"")
        .unwrap();
    let version = package.split('"').next().unwrap();
    assert!(
        list.contains(&format!("rquickjs-sys {version} (MIT)")),
        "{version}"
    );
}

#[cfg(not(feature = "probes"))]
#[test]
fn has_no_attack_list() {
    let program_bytes = std::fs::read(program()).unwrap();
    let has = |text: &[u8]| program_bytes.windows(text.len()).any(|w| w == text);
    let (own, attacks): (&[u8], [&[u8]; 3]) = if cfg!(windows) {
        let attacks = [&b"PhysicalDrive0"[..], b"CredEnumerateW", b"OpenClipboard"];
        (b"starting programs", attacks)
    } else {
        let find = b"SecKeychainFindGenericPassword";
        (b"/usr/bin/true", [find, b"NSPasteboard", b"IT-WORKED"])
    };
    assert!(has(own), "the self-check is missing");
    assert!(attacks.iter().all(|text| !has(text)));

    let mut helper = api_scripts::process::start(program()).unwrap();
    write_frame(helper.stdin.as_mut().unwrap(), Kind::Probe, b"{}").unwrap();
    let answer = read_frame(helper.stdout.as_mut().unwrap(), |_| 1 << 20).unwrap();
    assert_eq!(answer.kind, Kind::Fault);
    assert!(String::from_utf8_lossy(&answer.payload).contains("expected Init, got Probe"));
}

/// There is nothing to set: arguments and variables change nothing about the lock.
#[cfg(target_os = "macos")]
#[test]
fn arguments_and_variables_change_nothing() {
    use api_script_proto::Kind;
    use api_script_proto::handshake::{Locked, PROOFS};
    use lock_common::{Raw, Target};
    use std::process::Command;

    let target = Target::new();
    let mut command = Command::new("/usr/bin/env");
    command.args(["-i", "SCRIPT_HOST_NO_LOCK=1", "NO_LOCK=1", "NO_NATIVE=1"]);
    command
        .arg(program())
        .args(["--no-lock", "--unsafe", "--no-sandbox"]);
    let mut raw = Raw::start(command);
    raw.send(Kind::Hello, &target.hello());
    let answer = raw.read().unwrap();
    assert_eq!(answer.kind, Kind::Locked);
    let locked: Locked = serde_json::from_slice(&answer.payload).unwrap();
    assert_eq!(locked.refused, PROOFS);
    // Nor does the program look at them at all.
    let bytes = std::fs::read(program()).unwrap();
    for word in [&b"NO_LOCK"[..], b"--no-", b"--unsafe"] {
        assert!(!bytes.windows(word.len()).any(|w| w == word));
    }
}

#[cfg(not(feature = "probes"))]
#[test]
#[ignore = "separate run: cargo test -p script-host --features probes --test lock_attacks (on Windows lock_windows) -- --nocapture"]
fn attack_list() {
    panic!(
        "this needs another build: cargo test -p script-host --features probes --test lock_attacks, \
         or lock_windows on Windows"
    );
}
