//! Proves the lock before anything else is accepted.
//!
//! The rule is stricter than "refuse if it works": only `EPERM`, the error that the lock gives,
//! counts as proof. A missing canary (ENOENT) or a closed port (ECONNREFUSED) proves nothing,
//! so those also end in a refusal.

use api_script_proto::handshake::Hello;
use std::ffi::{CStr, c_char, c_int};
use std::fs::{File, OpenOptions};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::os::unix::net::UnixStream;
use std::time::Duration;

const CONNECT_LIMIT: Duration = Duration::from_millis(500);

/// Returns the number of attempts, all of them refused. Texts of errors name what was tried,
/// never a path.
pub fn prove(hello: &Hello, services: &[&CStr]) -> Result<u32, String> {
    let tcp = SocketAddr::from((Ipv4Addr::LOCALHOST, hello.tcp_port));
    let udp = SocketAddr::from((Ipv4Addr::LOCALHOST, hello.udp_port));
    let mut count = 0;
    let mut check = |what: &str, result: io::Result<()>| {
        count += 1;
        expect_eperm(what, result)
    };
    check("reading files", File::open(&hello.canary).map(drop))?;
    let beside = format!("{}.written", hello.canary);
    let written = OpenOptions::new().write(true).create_new(true).open(beside);
    check("writing files", written.map(drop))?;
    check(
        "TCP",
        TcpStream::connect_timeout(&tcp, CONNECT_LIMIT).map(drop),
    )?;
    let sent = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).and_then(|s| s.send_to(b"x", udp));
    check("UDP", sent.map(drop))?;
    check(
        "looking up names",
        UnixStream::connect("/var/run/mDNSResponder").map(drop),
    )?;
    check("starting programs", start_program())?;
    check("reading other programs", parent_arguments())?;
    check("sharing memory", shared_memory())?;
    for name in services {
        count += 1;
        if service_reachable(name)? {
            return Err(format!(
                "the system service {} is not blocked",
                name.to_string_lossy()
            ));
        }
    }
    // Last, because without a lock it does not come back: this process would then be a program
    // that ends at once, and the application never gets the message that it waits for.
    count += 1;
    expect_eperm("becoming another program", Err(replace_program()))?;
    Ok(count)
}

/// Does nothing, also when the lock is missing.
const TRUE: &CStr = c"/usr/bin/true";

fn start_program() -> io::Result<()> {
    let argv = [TRUE.as_ptr().cast_mut(), std::ptr::null_mut()];
    let envp = [std::ptr::null_mut()];
    let mut pid = 0;
    // SAFETY: NUL-terminated path, null-terminated arrays, no attributes or file actions.
    let rc = unsafe {
        libc::posix_spawn(
            &mut pid,
            argv[0],
            std::ptr::null(),
            std::ptr::null(),
            argv.as_ptr(),
            envp.as_ptr(),
        )
    };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc));
    }
    // SAFETY: our own child.
    unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
    Ok(())
}

fn replace_program() -> io::Error {
    let argv = [TRUE.as_ptr(), std::ptr::null()];
    let envp = [std::ptr::null()];
    // SAFETY: NUL-terminated path and null-terminated arrays. It returns only when it failed.
    unsafe { libc::execve(argv[0], argv.as_ptr(), envp.as_ptr()) };
    io::Error::last_os_error()
}

/// Memory of System V. It stays after the end of its process, and any other process can open it.
/// `(deny default)` leaves this one open.
fn shared_memory() -> io::Result<()> {
    // SAFETY: plain calls; what was made is removed at once.
    unsafe {
        let id = libc::shmget(libc::IPC_PRIVATE, 1, libc::IPC_CREAT | 0o600);
        if id == -1 {
            return Err(io::Error::last_os_error());
        }
        libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut());
    }
    Ok(())
}

/// Asks only for the size of the argument block of the application, never for its text.
fn parent_arguments() -> io::Result<()> {
    // SAFETY: getppid cannot fail; a null buffer asks only for the size.
    let rc = unsafe {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, libc::getppid()];
        let mut len = 0usize;
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `Ok(false)` only for the answer that the lock gives (1100, not privileged).
fn service_reachable(name: &CStr) -> Result<bool, String> {
    unsafe extern "C" {
        static bootstrap_port: libc::mach_port_t;
        fn bootstrap_look_up(
            bp: libc::mach_port_t,
            name: *const c_char,
            sp: *mut libc::mach_port_t,
        ) -> c_int;
    }
    const BOOTSTRAP_NOT_PRIVILEGED: c_int = 1100;
    let mut port = 0;
    // SAFETY: NUL-terminated name and a valid out pointer.
    match unsafe { bootstrap_look_up(bootstrap_port, name.as_ptr(), &mut port) } {
        0 => Ok(true),
        BOOTSTRAP_NOT_PRIVILEGED => Ok(false),
        other => Err(format!(
            "the system service {}: the lock could not be proven (code {other})",
            name.to_string_lossy()
        )),
    }
}

fn expect_eperm(what: &str, result: io::Result<()>) -> Result<(), String> {
    match result {
        Ok(()) => Err(format!("{what} is not blocked")),
        Err(e) if e.raw_os_error() == Some(libc::EPERM) => Ok(()),
        Err(e) => Err(format!("{what}: the lock could not be proven ({e})")),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn only_eperm_is_proof() {
        assert!(expect_eperm("x", Ok(())).is_err());
        for code in [
            libc::ENOENT,
            libc::ECONNREFUSED,
            libc::EACCES,
            libc::ETIMEDOUT,
        ] {
            assert!(expect_eperm("x", Err(io::Error::from_raw_os_error(code))).is_err());
        }
        assert!(expect_eperm("x", Err(io::Error::from_raw_os_error(libc::EPERM))).is_ok());
    }

    /// This test process has no lock, so the same checks must say so.
    #[test]
    fn refuses_without_a_lock() {
        let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let folder = std::env::temp_dir().join(format!("lock-test-{}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        let canary = folder.join("canary");
        std::fs::write(&canary, "x").unwrap();
        let mut hello = Hello {
            canary: canary.to_string_lossy().into_owned(),
            tcp_port: tcp.local_addr().unwrap().port(),
            udp_port: udp.local_addr().unwrap().port(),
            application: std::process::id(),
        };
        let open = prove(&hello, &[]);
        hello.canary = folder.join("nothing-here").to_string_lossy().into_owned();
        let missing = prove(&hello, &[]);
        let parts = (
            start_program(),
            parent_arguments(),
            service_reachable(c"com.apple.SecurityServer"),
            shared_memory(),
        );
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(open, Err("reading files is not blocked".into()));
        assert!(missing.unwrap_err().contains("could not be proven"));
        assert!(parts.0.is_ok() && parts.1.is_ok() && parts.2.unwrap() && parts.3.is_ok());
    }
}
