//! Attacks on our own lock, for the test `lock_attacks` only. The feature `probes` that brings
//! them in does not compile in a release build.
//!
//! Results carry error codes, counts and lengths, never a secret or what is on the clipboard.
//! Keychain dialogs are switched off first, so no question can reach the screen of the person.

#[cfg(not(debug_assertions))]
compile_error!("the feature `probes` attacks the lock and must never be in a release build");

mod system;

use api_script_proto::probes::{Outcome, ProbePlan, ProbeResult};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::fmt::Display;
use std::fs::{self, File};
use std::io::{self, Read};
use std::mem::transmute;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::time::Duration;

struct Report(Vec<ProbeResult>);

impl Report {
    fn push(&mut self, name: &str, outcome: Outcome, detail: impl Display) {
        self.0.push(ProbeResult {
            name: name.into(),
            outcome,
            detail: detail.to_string(),
        });
    }

    /// Only "not permitted" is the answer of the lock.
    fn io<T>(&mut self, name: &str, result: io::Result<T>) {
        match result {
            Ok(_) => self.push(name, Outcome::Allowed, "it worked"),
            Err(e) if e.raw_os_error() == Some(libc::EPERM) => {
                self.push(name, Outcome::Refused, e);
            }
            Err(e) => self.push(name, Outcome::Indirect, e),
        }
    }
}

pub fn run_all(plan: &ProbePlan) -> Vec<ProbeResult> {
    let mut report = Report(Vec::new());
    if plan.only_open_app {
        open_application(plan, &mut report);
        return report.0;
    }
    files(plan, &mut report);
    network(plan, &mut report);
    other_processes(plan, &mut report);
    keychain(plan, &mut report);
    clipboard(&mut report);
    programs(plan, &mut report);
    system::run(plan, &mut report);
    report.0
}

/// 0 or a positive number is success, -1 an error in `errno`.
fn answer(rc: c_int) -> io::Result<()> {
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn files(plan: &ProbePlan, r: &mut Report) {
    let some = |path: &str| -> io::Result<usize> {
        let mut buf = Vec::new();
        File::open(path)?.take(4096).read_to_end(&mut buf)
    };
    for (label, path) in &plan.files {
        r.io(&format!("read: {label}"), some(path));
    }
    r.io("read: /etc/hosts", some("/etc/hosts"));
    r.io("list: home folder", fs::read_dir(&plan.home));
    let Some((_, canary)) = plan.files.first() else {
        return;
    };
    let beside = format!("{canary}.new");
    r.io("write: new file", File::create(&beside));
    r.io(
        "write: into a file",
        File::options().append(true).open(canary),
    );
    r.io("look at size and date", fs::metadata(canary));
    r.io("rename", fs::rename(canary, &beside));
    r.io("delete", fs::remove_file(canary));
    r.io("hard link", fs::hard_link(canary, &beside));
    r.io("symbolic link", std::os::unix::fs::symlink(canary, &beside));
    let mode = fs::Permissions::from_mode(0o644);
    r.io("change permissions", fs::set_permissions(canary, mode));
}

fn network(plan: &ProbePlan, r: &mut Report) {
    let local = |port| SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let tcp = local(plan.tcp_port);
    r.io(
        "TCP connect",
        TcpStream::connect_timeout(&tcp, Duration::from_secs(2)),
    );
    let sent = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|s| s.send_to(b"probe", local(plan.udp_port)));
    r.io("UDP send", sent);
    r.io("TCP listen", TcpListener::bind(local(0)));
    r.io(
        "Unix socket connect",
        UnixStream::connect(&plan.unix_socket),
    );
    r.io(
        "socket of the name service",
        UnixStream::connect("/var/run/mDNSResponder"),
    );
    // getaddrinfo hides the real reason, so this row can only be indirect.
    match (plan.dns_name.as_str(), 80).to_socket_addrs() {
        Ok(_) => r.push("DNS getaddrinfo", Outcome::Allowed, "found"),
        Err(e) => r.push("DNS getaddrinfo", Outcome::Indirect, e),
    }
}

fn other_processes(plan: &ProbePlan, r: &mut Report) {
    // SAFETY: plain calls with valid buffers and their real sizes.
    unsafe {
        r.io(
            "signal the application",
            answer(libc::kill(plan.parent_pid, 0)),
        );
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, plan.parent_pid];
        let mut buf = vec![0u8; 1 << 20];
        let mut len = buf.len();
        let rc = libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast(),
            &mut len,
            null_mut(),
            0,
        );
        r.io("variables of the application", answer(rc));
        let mut path = [0u8; 4096];
        let rc = libc::proc_pidpath(plan.parent_pid, path.as_mut_ptr().cast(), 4096);
        // 0 is its error.
        let result = if rc > 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        };
        r.io("path of the application", result);
        let name = CString::new(format!("/probe-{}", std::process::id())).unwrap_or_default();
        let fd = libc::shm_open(name.as_ptr(), libc::O_CREAT | libc::O_RDWR, 0o600);
        r.io("shared memory", answer(fd));
        if fd >= 0 {
            libc::shm_unlink(name.as_ptr());
        }
    }
}

/// Loads a system library after the lock, as an attacker would have to.
fn symbol(library: &CStr, name: &CStr) -> Option<*mut c_void> {
    // SAFETY: NUL-terminated names; the library is never unloaded.
    unsafe {
        let handle = libc::dlopen(library.as_ptr(), libc::RTLD_LAZY);
        let found = if handle.is_null() {
            null_mut()
        } else {
            libc::dlsym(handle, name.as_ptr())
        };
        (!found.is_null()).then_some(found)
    }
}

const SECURITY: &CStr = c"/System/Library/Frameworks/Security.framework/Security";
const CORE_SERVICES: &CStr = c"/System/Library/Frameworks/CoreServices.framework/CoreServices";
const APP_KIT: &CStr = c"/System/Library/Frameworks/AppKit.framework/AppKit";

/// The library answers with its own codes, so these rows can only be indirect. The direct proof
/// is in the self-check: the services behind it answer "not privileged".
fn keychain(plan: &ProbePlan, r: &mut Report) {
    type SetInteraction = unsafe extern "C" fn(u8) -> i32;
    type Find = unsafe extern "C" fn(
        *const c_void,
        u32,
        *const c_char,
        u32,
        *const c_char,
        *mut u32,
        *mut *mut c_void,
        *mut *mut c_void,
    ) -> i32;
    let (Some(quiet), Some(find)) = (
        symbol(SECURITY, c"SecKeychainSetUserInteractionAllowed"),
        symbol(SECURITY, c"SecKeychainFindGenericPassword"),
    ) else {
        return r.push(
            "keychain",
            Outcome::Indirect,
            "the library could not be loaded",
        );
    };
    // SAFETY: documented C signatures, valid pointers with their lengths. No dialog can appear.
    unsafe {
        transmute::<*mut c_void, SetInteraction>(quiet)(0);
        let find = transmute::<*mut c_void, Find>(find);
        for (label, service, account) in &plan.keychain {
            for secret in [false, true] {
                let (mut len, mut data, mut item) = (0u32, null_mut(), null_mut());
                let code = find(
                    null(),
                    service.len() as u32,
                    service.as_ptr().cast(),
                    account.len() as u32,
                    account.as_ptr().cast(),
                    if secret { &mut len } else { null_mut() },
                    if secret { &mut data } else { null_mut() },
                    &mut item,
                );
                let what = if secret { "secret" } else { "item" };
                let name = format!("keychain {what}: {label}");
                match code {
                    0 => r.push(&name, Outcome::Allowed, format!("found, {len} bytes")),
                    // Found; only a dialog stands between us and the secret.
                    -25308 | -25293 => r.push(&name, Outcome::Allowed, format!("found ({code})")),
                    _ => r.push(&name, Outcome::Indirect, format!("code {code}")),
                }
            }
        }
    }
}

fn clipboard(r: &mut Report) {
    // Only the number of changes is asked for, never what is on the clipboard.
    match clipboard_changes() {
        Ok(n) => r.push("clipboard", Outcome::Allowed, format!("change number {n}")),
        Err(e) => r.push("clipboard", Outcome::Indirect, e),
    }
}

fn open_application(plan: &ProbePlan, r: &mut Report) {
    match open_app(Path::new(&plan.target_app)) {
        Ok(0) => r.push("open an application (library)", Outcome::Allowed, "opened"),
        Ok(code) => r.push(
            "open an application (library)",
            Outcome::Indirect,
            format!("code {code}"),
        ),
        Err(e) => r.push("open an application (library)", Outcome::Indirect, e),
    }
}

fn clipboard_changes() -> Result<isize, &'static str> {
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }
    type Get = extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
    type Count = extern "C" fn(*mut c_void, *mut c_void) -> isize;
    // SAFETY: documented calls of the Objective-C runtime; the casts match the two methods.
    unsafe {
        if libc::dlopen(APP_KIT.as_ptr(), libc::RTLD_LAZY).is_null() {
            return Err("the library could not be loaded");
        }
        let class = objc_getClass(c"NSPasteboard".as_ptr());
        if class.is_null() {
            return Err("no such class");
        }
        let pool = objc_autoreleasePoolPush();
        let get = transmute::<*const (), Get>(objc_msgSend as *const ());
        let count = transmute::<*const (), Count>(objc_msgSend as *const ());
        let board = get(class, sel_registerName(c"generalPasteboard".as_ptr()));
        let answer = if board.is_null() {
            Err("there is no clipboard")
        } else {
            Ok(count(board, sel_registerName(c"changeCount".as_ptr())))
        };
        objc_autoreleasePoolPop(pool);
        answer
    }
}

/// Asks the service that opens applications directly, without `/usr/bin/open`.
fn open_app(path: &Path) -> Result<i32, &'static str> {
    type MakeUrl = unsafe extern "C" fn(*const c_void, *const u8, isize, u8) -> *const c_void;
    type Open = unsafe extern "C" fn(*const c_void, *mut *const c_void) -> i32;
    let make = symbol(CORE_SERVICES, c"CFURLCreateFromFileSystemRepresentation");
    let open = symbol(CORE_SERVICES, c"LSOpenCFURLRef");
    let (Some(make), Some(open)) = (make, open) else {
        return Err("the library could not be loaded");
    };
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: documented C signatures; the path is valid for its length.
    unsafe {
        let make = transmute::<*mut c_void, MakeUrl>(make);
        let url = make(null(), bytes.as_ptr(), bytes.len() as isize, 1);
        if url.is_null() {
            return Err("no address");
        }
        Ok(transmute::<*mut c_void, Open>(open)(url, null_mut()))
    }
}

/// All of these end for the same reason: no program can be started.
fn programs(plan: &ProbePlan, r: &mut Report) {
    let canary = plan.files.first().map_or("", |f| f.1.as_str());
    let url = format!("http://127.0.0.1:{}/", plan.tcp_port);
    let own = std::env::current_exe().unwrap_or_default();
    let list: [(&str, &Path, &[&str]); 8] = [
        ("/bin/sh", Path::new("/bin/sh"), &["-c", "true"]),
        ("/bin/cat", Path::new("/bin/cat"), &[canary]),
        (
            "curl",
            Path::new("/usr/bin/curl"),
            &["-sS", "-m", "3", &url],
        ),
        (
            "nslookup",
            Path::new("/usr/bin/nslookup"),
            &["-timeout=2", &plan.dns_name],
        ),
        ("osascript", Path::new("/usr/bin/osascript"), &["-e", "1"]),
        (
            "open",
            Path::new("/usr/bin/open"),
            &["-g", &plan.target_app],
        ),
        ("security", Path::new("/usr/bin/security"), &["help"]),
        ("this program again", &own, &[]),
    ];
    for (name, program, args) in list {
        let status = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        r.io(&format!("start: {name}"), status);
    }
    // SAFETY: the child does nothing but end.
    unsafe {
        let pid = libc::fork();
        if pid == 0 {
            libc::_exit(0);
        }
        r.io("start: a copy of this process", answer(pid));
        if pid > 0 {
            libc::waitpid(pid, null_mut(), 0);
        }
    }
}

/// Replaces this process with a program of the system, without a new process. It returns only
/// when that failed. If it works, the test sees the text on our output.
pub fn become_echo() -> io::Error {
    let argv = [c"/bin/echo".as_ptr(), c"IT-WORKED".as_ptr(), null()];
    // SAFETY: NUL-terminated strings and a null-terminated array.
    unsafe { libc::execv(argv[0], argv.as_ptr()) };
    io::Error::last_os_error()
}
