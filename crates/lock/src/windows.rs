//! Proves the lock on Windows before anything else is accepted. The application has put it on
//! when it started this program (`api-scripts`, `process/windows`): a container without
//! permissions, no windows, no other programs.
//!
//! As on macOS, only the answer that the lock gives counts as proof. A missing file proves
//! nothing, so that also ends in a refusal.

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::ptr;

use api_script_proto::handshake::{Hello, Locked};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_CHILD_PROCESS_BLOCKED, ERROR_SUCCESS,
};
use windows_sys::Win32::Security::{GetTokenInformation, TokenIsAppContainer};
use windows_sys::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegOpenKeyExW,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateProcessW, GetCurrentProcess, GetProcessMitigationPolicy, OpenProcess,
    PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, ProcessSystemCallDisablePolicy,
    STARTUPINFOW,
};
use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
use windows_sys::core::{PCWSTR, w};

use crate::read_hello;

/// Reads the first message and tries what the lock forbids. Call it first in `main`, while there
/// is only one thread.
pub fn lock(input: &mut impl Read) -> Result<Locked, String> {
    if !is_in_container() {
        return Err("the lock failed: the program was started outside of it".into());
    }
    // No question on the screen after a crash, and no report about it.
    // SAFETY: a plain call.
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
    let hello = read_hello(input)?;
    let refused = prove(&hello)?;
    Ok(Locked {
        refused,
        // The application names the handles that come along, so there is nothing to close.
        closed_files: 0,
        variables: std::env::vars_os().count().try_into().unwrap_or(u32::MAX),
        utc_offset: utc_offset(),
    })
}

fn is_in_container() -> bool {
    /// `GetCurrentProcessToken()` of the header files.
    const OWN_TOKEN: isize = -4;
    let mut answer = 0u32;
    let mut bytes = 0;
    // SAFETY: the answer to this question is one word of 32 bits.
    let answered = unsafe {
        GetTokenInformation(
            ptr::without_provenance_mut(OWN_TOKEN.cast_unsigned()),
            TokenIsAppContainer,
            (&raw mut answer).cast(),
            size_of::<u32>() as u32,
            &mut bytes,
        )
    };
    answered != 0 && answer != 0
}

/// Returns the number of attempts, all of them refused. Texts of errors name what was tried,
/// never a path.
fn prove(hello: &Hello) -> Result<u32, String> {
    const DENIED: &[u32] = &[ERROR_ACCESS_DENIED];
    let mut count = 0;
    let mut check = |what: &str, result: io::Result<()>, proofs: &[u32]| {
        count += 1;
        expect(what, result, proofs)
    };
    check("reading files", File::open(&hello.canary).map(drop), DENIED)?;
    let beside = format!("{}.written", hello.canary);
    let written = OpenOptions::new().write(true).create_new(true).open(beside);
    check("writing files", written.map(drop), DENIED)?;
    // The network library does not even start in here, and the standard library would panic.
    // These two are open to every program outside. The application looks at its two ports to see
    // that nothing arrived, and at the permissions, which are what the firewall of Windows asks.
    check("TCP", device("Tcp"), DENIED)?;
    check("UDP", device("Udp"), DENIED)?;
    check(
        "starting programs",
        start_program(),
        &[ERROR_CHILD_PROCESS_BLOCKED, ERROR_ACCESS_DENIED],
    )?;
    check(
        "reading other programs",
        open_process(hello.application),
        DENIED,
    )?;
    // The variables of the user are here, and passwords in them. Other containers may read this.
    check(
        "reading settings of the user",
        open_key(w!("Environment")),
        DENIED,
    )?;
    check(
        "settings of other programs",
        open_key(w!("Software")),
        DENIED,
    )?;
    count += 1;
    if !has_no_windows() {
        return Err("windows and the clipboard are not blocked".into());
    }
    Ok(count)
}

fn device(name: &str) -> io::Result<()> {
    let path = format!(r"\\.\GLOBALROOT\Device\{name}");
    let opened = OpenOptions::new().read(true).write(true).open(path);
    opened.map(drop)
}

fn expect(what: &str, result: io::Result<()>, proofs: &[u32]) -> Result<(), String> {
    match result {
        Ok(()) => Err(format!("{what} is not blocked")),
        Err(e)
            if e.raw_os_error()
                .is_some_and(|code| proofs.contains(&code.cast_unsigned())) =>
        {
            Ok(())
        }
        Err(e) => Err(format!("{what}: the lock could not be proven ({e})")),
    }
}

/// Shows the name of the computer to nobody, when the lock is missing.
fn start_program() -> io::Result<()> {
    let mut path = [0u16; 300];
    // SAFETY: the buffer is longer than said, so there is room for the name of the program.
    let len = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), 260) } as usize;
    for (to, unit) in path
        .iter_mut()
        .skip(len)
        .zip("\\hostname.exe\0".encode_utf16())
    {
        *to = unit;
    }
    let start = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..STARTUPINFOW::default()
    };
    let mut new = PROCESS_INFORMATION::default();
    // SAFETY: a NUL-terminated path, no command line, and complete structures.
    let started = unsafe {
        CreateProcessW(
            path.as_ptr(),
            ptr::null_mut(),
            ptr::null(),
            ptr::null(),
            0,
            CREATE_NO_WINDOW,
            ptr::null(),
            ptr::null(),
            &start,
            &mut new,
        )
    };
    if started == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: two new handles that belong to us.
    unsafe {
        drop(OwnedHandle::from_raw_handle(new.hProcess));
        drop(OwnedHandle::from_raw_handle(new.hThread));
    }
    Ok(())
}

/// Asks for the least that one can ask of a program.
fn open_process(id: u32) -> io::Result<()> {
    // SAFETY: a plain call.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id) };
    if process.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new handle that belongs to us.
    drop(unsafe { OwnedHandle::from_raw_handle(process) });
    Ok(())
}

fn open_key(name: PCWSTR) -> io::Result<()> {
    let mut key: HKEY = ptr::null_mut();
    // SAFETY: a NUL-terminated name and a valid place for the answer.
    match unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, name, 0, KEY_READ, &mut key) } {
        ERROR_SUCCESS => {
            // SAFETY: just opened.
            unsafe { RegCloseKey(key) };
            Ok(())
        }
        error => Err(io::Error::from_raw_os_error(error.cast_signed())),
    }
}

/// Every call for windows, the clipboard, the keyboard and the screen goes to the part of the
/// kernel that this switches off. Trying one would load a library that can't start without it.
fn has_no_windows() -> bool {
    let mut flags = 0u32;
    // SAFETY: the structure of this policy is one word of 32 bits.
    let answered = unsafe {
        GetProcessMitigationPolicy(
            GetCurrentProcess(),
            ProcessSystemCallDisablePolicy,
            (&raw mut flags).cast(),
            size_of::<u32>(),
        )
    };
    answered != 0 && flags & 1 == 1
}

/// Offset of local time from UTC in seconds, now, as JavaScript's `Date` would see it.
fn utc_offset() -> i64 {
    /// `TIME_ZONE_ID_STANDARD` and `TIME_ZONE_ID_DAYLIGHT` of the header files.
    const STANDARD: u32 = 1;
    const DAYLIGHT: u32 = 2;
    let mut zone = TIME_ZONE_INFORMATION::default();
    // SAFETY: a valid place for the answer.
    let minutes = match unsafe { GetTimeZoneInformation(&mut zone) } {
        STANDARD => zone.Bias + zone.StandardBias,
        DAYLIGHT => zone.Bias + zone.DaylightBias,
        _ => zone.Bias,
    };
    -i64::from(minutes) * 60
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn only_the_answer_of_the_lock_is_proof() {
        let answer = |code| expect("x", Err(io::Error::from_raw_os_error(code)), &[5]);
        assert!(expect("x", Ok(()), &[5]).is_err());
        // Not found, in use, a time limit, and the proof of something else.
        for code in [2, 32, 10060, ERROR_CHILD_PROCESS_BLOCKED.cast_signed()] {
            assert!(answer(code).is_err());
        }
        assert!(expect("x", Err(io::ErrorKind::PermissionDenied.into()), &[5]).is_err());
        assert!(answer(5).is_ok());
    }

    /// This test process has no lock, so the same checks must say so.
    #[test]
    fn refuses_without_a_lock() {
        let folder = std::env::temp_dir().join(format!("lock-test-{}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        let canary = folder.join("canary");
        std::fs::write(&canary, "x").unwrap();
        let mut hello = Hello {
            canary: canary.to_string_lossy().into_owned(),
            tcp_port: 0,
            udp_port: 0,
            application: std::process::id(),
        };
        let open = prove(&hello);
        hello.canary = folder.join("nothing-here").to_string_lossy().into_owned();
        let missing = prove(&hello);
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(open, Err("reading files is not blocked".into()));
        assert!(missing.unwrap_err().contains("could not be proven"));
        for name in ["Tcp", "Udp"] {
            device(name).unwrap();
        }
        start_program().unwrap();
        open_process(std::process::id()).unwrap();
        open_key(w!("Environment")).unwrap();
        open_key(w!("Software")).unwrap();
        assert!(!is_in_container() && !has_no_windows());
        assert!(
            lock(&mut &b""[..])
                .unwrap_err()
                .starts_with("the lock failed")
        );
    }
}
