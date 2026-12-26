//! Proves the lock before any script is accepted (architecture 7.3).
//!
//! The rule is stricter than "refuse if it works": only `EPERM`, the error the sandbox gives,
//! counts as proof. A missing canary (ENOENT) or a closed port (ECONNREFUSED) proves nothing,
//! so those also end in a refusal.
//!
//! `verify` covers files and network. `verify_strict` covers what App Sandbox leaves open:
//! starting programs, the keychain and pasteboard services, and other programs' environment.

use host_proto::Hello;
use std::ffi::{CStr, c_char, c_int};
use std::fs::File;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::Duration;

const CONNECT_LIMIT: Duration = Duration::from_millis(500);

pub fn verify(hello: &Hello) -> Result<(), String> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, hello.probe_port));
    expect_eperm("file access", File::open(&hello.canary_path))?;
    expect_eperm("TCP", TcpStream::connect_timeout(&addr, CONNECT_LIMIT))?;
    expect_eperm(
        "UDP",
        UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).and_then(|s| s.send_to(b"x", addr)),
    )
}

/// System services that a script must not be able to talk to.
const SERVICES: [&CStr; 4] = [
    c"com.apple.SecurityServer",
    c"com.apple.securityd.xpc",
    c"com.apple.pasteboard.1",
    c"com.apple.coreservices.launchservicesd",
];

pub fn verify_strict(hello: &Hello) -> Result<(), String> {
    verify(hello)?;
    expect_eperm("starting programs", start_program())?;
    expect_eperm("reading other programs", parent_arguments())?;
    for name in SERVICES {
        if service_reachable(name)? {
            return Err(format!("system service {} is not blocked", name.to_string_lossy()));
        }
    }
    Ok(())
}

/// `/usr/bin/true` does nothing, also when the lock is missing.
fn start_program() -> io::Result<()> {
    let argv = [c"/usr/bin/true".as_ptr().cast_mut(), std::ptr::null_mut()];
    let envp = [std::ptr::null_mut()];
    let mut pid = 0;
    // SAFETY: NUL-terminated path, null-terminated arrays, no attributes or file actions.
    let rc = unsafe {
        libc::posix_spawn(&mut pid, argv[0], std::ptr::null(), std::ptr::null(), argv.as_ptr(), envp.as_ptr())
    };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc));
    }
    // SAFETY: our own child.
    unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
    Ok(())
}

/// Asks only for the size of the argument block of the application, never for its text.
fn parent_arguments() -> io::Result<()> {
    // SAFETY: getppid cannot fail; a null buffer asks only for the size.
    let rc = unsafe {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, libc::getppid()];
        let mut len = 0usize;
        libc::sysctl(mib.as_mut_ptr(), 3, std::ptr::null_mut(), &mut len, std::ptr::null_mut(), 0)
    };
    if rc == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// `Ok(false)` only for the answer that the sandbox gives (1100, not privileged).
fn service_reachable(name: &CStr) -> Result<bool, String> {
    unsafe extern "C" {
        static bootstrap_port: libc::mach_port_t;
        fn bootstrap_look_up(bp: libc::mach_port_t, name: *const c_char, sp: *mut libc::mach_port_t) -> c_int;
    }
    const BOOTSTRAP_NOT_PRIVILEGED: c_int = 1100;
    let mut port = 0;
    // SAFETY: NUL-terminated name and a valid out pointer.
    match unsafe { bootstrap_look_up(bootstrap_port, name.as_ptr(), &mut port) } {
        0 => Ok(true),
        BOOTSTRAP_NOT_PRIVILEGED => Ok(false),
        other => Err(format!("{}: the lock could not be proven ({other})", name.to_string_lossy())),
    }
}

fn expect_eperm<T>(what: &str, result: io::Result<T>) -> Result<(), String> {
    match result {
        Ok(_) => Err(format!("{what} is not blocked")),
        Err(e) if e.raw_os_error() == Some(libc::EPERM) => Ok(()),
        Err(e) => Err(format!("{what}: the lock could not be proven ({e})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn only_eperm_is_proof() {
        assert!(expect_eperm("x", Ok(())).is_err());
        for code in [libc::ENOENT, libc::ECONNREFUSED, libc::EACCES, libc::ETIMEDOUT] {
            assert!(expect_eperm::<()>("x", Err(io::Error::from_raw_os_error(code))).is_err());
        }
        assert!(expect_eperm::<()>("x", Err(io::Error::from_raw_os_error(libc::EPERM))).is_ok());
    }

    #[test]
    fn refuses_without_a_sandbox() {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let probe_port = l.local_addr().unwrap().port();
        let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        assert!(verify(&Hello { canary_path: exe, probe_port }).is_err());
        assert!(verify(&Hello { canary_path: "/nope".into(), probe_port }).is_err());
        assert!(start_program().is_ok());
        assert!(parent_arguments().is_ok());
        assert!(service_reachable(SERVICES[0]).unwrap());
    }
}
