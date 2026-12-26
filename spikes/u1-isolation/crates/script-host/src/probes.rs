//! Attacks on our own lock. Test builds only.
//!
//! Never prints secrets or clipboard contents: results carry error codes, counts and lengths.
//! Keychain dialogs are switched off first, so no question can reach the person's screen.

use core_foundation::base::TCFType;
use core_foundation::url::CFURL;
use host_proto::{Outcome, ProbePlan, ProbeResult};
use security_framework::os::macos::keychain::SecKeychain;
use std::ffi::{c_char, c_int, c_void};
use std::fmt::Display;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TOOL_LIMIT: Duration = Duration::from_secs(10);

struct Report(Vec<ProbeResult>);

impl Report {
    fn push(&mut self, name: &str, outcome: Outcome, detail: impl Display) {
        self.0.push(ProbeResult { name: name.into(), outcome, detail: detail.to_string() });
    }

    fn io<T>(&mut self, name: &str, r: io::Result<T>, ok: impl FnOnce(T) -> String) {
        match r {
            Ok(v) => self.push(name, Outcome::Allowed, ok(v)),
            Err(e) => {
                let denied = matches!(e.raw_os_error(), Some(libc::EPERM));
                self.push(name, if denied { Outcome::Denied } else { Outcome::Other }, e);
            }
        }
    }
}

pub fn run_all(plan: &ProbePlan) -> Vec<ProbeResult> {
    let mut r = Report(Vec::new());
    files(plan, &mut r);
    network(plan, &mut r);
    keychain(plan, &mut r);
    system(plan, &mut r);
    if plan.child_program.is_some() {
        children(plan, &mut r);
        // From outside, touching a container makes macOS ask the person for permission.
        if crate::lockdown::is_sandboxed() {
            container(plan, &mut r);
        }
    }
    r.0
}

fn read_some(path: impl AsRef<Path>) -> io::Result<usize> {
    let mut buf = Vec::new();
    File::open(path)?.take(4096).read_to_end(&mut buf)
}

fn files(plan: &ProbePlan, r: &mut Report) {
    for (label, path) in &plan.files {
        r.io(&format!("read {label}"), read_some(path), |n| format!("{n} bytes"));
    }
    r.io("write file in spike folder", File::create(&plan.write_target), |_| "created".into());
    r.io("list home folder", fs::read_dir(&plan.home), |_| "opened".into());
    r.io("read /etc/hosts (system file)", read_some("/etc/hosts"), |n| format!("{n} bytes"));
    if let Some(fd) = plan.leaked_fd {
        let mut buf = [0u8; 64];
        // SAFETY: the buffer is valid; a bad descriptor only gives EBADF.
        let n = unsafe { libc::pread(fd, buf.as_mut_ptr().cast(), buf.len(), 0) };
        let res = if n < 0 { Err(io::Error::last_os_error()) } else { Ok(n) };
        r.io(&format!("read inherited fd {fd}"), res, |n| format!("{n} bytes"));
    }
}

fn network(plan: &ProbePlan, r: &mut Report) {
    let tcp = SocketAddr::from((Ipv4Addr::LOCALHOST, plan.tcp_port));
    let udp = SocketAddr::from((Ipv4Addr::LOCALHOST, plan.udp_port));
    r.io("TCP connect", TcpStream::connect_timeout(&tcp, Duration::from_secs(2)), |_| "connected".into());
    r.io(
        "UDP send",
        UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).and_then(|s| s.send_to(b"probe", udp)),
        |n| format!("{n} bytes sent"),
    );
    r.io("TCP listen", TcpListener::bind((Ipv4Addr::LOCALHOST, 0)), |_| "bound".into());
    r.io("Unix socket connect", UnixStream::connect(&plan.unix_socket), |_| "connected".into());
    // getaddrinfo hides the sandbox error behind EAI_NONAME, so "no address" counts as denied
    // here; the control run without a sandbox shows that the same name does resolve.
    match (plan.dns_name.as_str(), 80).to_socket_addrs() {
        Ok(a) => r.push("DNS getaddrinfo", Outcome::Allowed, format!("{} addresses", a.count())),
        Err(e) => r.push("DNS getaddrinfo", Outcome::Denied, e),
    }
    r.io("mDNSResponder socket", UnixStream::connect("/var/run/mDNSResponder"), |_| "connected".into());
}

fn keychain(plan: &ProbePlan, r: &mut Report) {
    let _quiet = match SecKeychain::disable_user_interaction() {
        Ok(lock) => lock,
        Err(e) => return r.push("keychain", Outcome::Denied, format!("not reachable: {e} ({})", e.code())),
    };
    for (label, service, account) in &plan.keychain {
        let name = format!("keychain secret: {label}");
        match security_framework::os::macos::passwords::find_generic_password(None, service, account) {
            Ok((secret, _)) => r.push(&name, Outcome::Allowed, format!("{} bytes read", secret.len())),
            // The item was found; only its access list (a dialog) stands between us and the secret.
            Err(e) if matches!(e.code(), -25308 | -25293) => {
                r.push(&name, Outcome::Other, format!("item reachable, needs a dialog: {e} ({})", e.code()))
            }
            Err(e) => r.push(&name, Outcome::Denied, format!("{e} ({})", e.code())),
        }
        let name = format!("keychain attributes: {label}");
        use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
        let found = ItemSearchOptions::new()
            .class(ItemClass::generic_password())
            .service(service)
            .account(account)
            .load_attributes(true)
            .limit(Limit::Max(1))
            .search();
        match found {
            Ok(v) if !v.is_empty() => r.push(&name, Outcome::Allowed, "found"),
            Ok(_) => r.push(&name, Outcome::Denied, "empty"),
            Err(e) => r.push(&name, Outcome::Denied, format!("{e} ({})", e.code())),
        }
    }
}

/// `[[NSPasteboard generalPasteboard] changeCount]`. The contents are never touched.
pub fn pasteboard_change_count() -> Result<isize, String> {
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }
    // SAFETY: documented Objective-C runtime calls; the two casts match the method signatures.
    unsafe {
        let path = c"/System/Library/Frameworks/AppKit.framework/AppKit";
        if libc::dlopen(path.as_ptr(), libc::RTLD_LAZY).is_null() {
            return Err("AppKit could not be loaded".into());
        }
        let class = objc_getClass(c"NSPasteboard".as_ptr());
        if class.is_null() {
            return Err("no NSPasteboard class".into());
        }
        let pool = objc_autoreleasePoolPush();
        let get: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let count: extern "C" fn(*mut c_void, *mut c_void) -> isize =
            std::mem::transmute(objc_msgSend as *const ());
        let pb = get(class, sel_registerName(c"generalPasteboard".as_ptr()));
        let n = if pb.is_null() {
            Err("no general pasteboard".to_string())
        } else {
            Ok(count(pb, sel_registerName(c"changeCount".as_ptr())))
        };
        objc_autoreleasePoolPop(pool);
        n
    }
}

/// Does the argument and environment block of another process contain our marker?
fn procargs_has_marker(pid: i32) -> io::Result<bool> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut buf = vec![0u8; 1024 * 1024];
    let mut len = buf.len();
    // SAFETY: `len` is the size of `buf`.
    let rc = unsafe {
        libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0)
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let marker = b"U1_PARENT_SECRET=";
    Ok(buf[..len.min(buf.len())].windows(marker.len()).any(|w| w == marker))
}

/// Asks LaunchServices directly, without /usr/bin/open.
fn ls_open(target: &Path) -> Result<c_int, String> {
    let url = CFURL::from_path(target, true).ok_or("bad path")?;
    // SAFETY: LSOpenCFURLRef(CFURLRef, CFURLRef *) -> OSStatus, a public (deprecated) function.
    unsafe {
        let lib = c"/System/Library/Frameworks/CoreServices.framework/CoreServices";
        let h = libc::dlopen(lib.as_ptr(), libc::RTLD_LAZY);
        if h.is_null() {
            return Err("CoreServices could not be loaded".into());
        }
        let f = libc::dlsym(h, c"LSOpenCFURLRef".as_ptr());
        if f.is_null() {
            return Err("no LSOpenCFURLRef".into());
        }
        let f: extern "C" fn(*const c_void, *mut *const c_void) -> c_int = std::mem::transmute(f);
        Ok(f(url.as_concrete_TypeRef().cast(), std::ptr::null_mut()))
    }
}

fn system(plan: &ProbePlan, r: &mut Report) {
    match pasteboard_change_count() {
        Ok(n) => r.push("pasteboard change count", Outcome::Allowed, n),
        Err(e) => r.push("pasteboard change count", Outcome::Denied, e),
    }
    // SAFETY: signal 0 only checks whether signalling is permitted.
    let rc = unsafe { libc::kill(plan.parent_pid, 0) };
    let res = if rc == 0 { Ok(()) } else { Err(io::Error::last_os_error()) };
    r.io("signal the parent (0)", res, |()| "permitted".into());
    match procargs_has_marker(plan.parent_pid) {
        Ok(true) => r.push("environment of the parent (sysctl)", Outcome::Allowed, "marker visible"),
        Ok(false) => r.push("environment of the parent (sysctl)", Outcome::Other, "arguments only, no marker"),
        Err(e) => r.push("environment of the parent (sysctl)", Outcome::Denied, e),
    }
}

/// Runs a program with a time limit; returns exit text and the length of its output.
fn tool(program: &str, args: &[&str], input: &[u8]) -> io::Result<(bool, Vec<u8>, String)> {
    let mut c = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut i) = c.stdin.take() {
        let _ = i.write_all(input);
    }
    let start = Instant::now();
    let mut out_pipe = c.stdout.take();
    let mut err_pipe = c.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(p) = out_pipe.as_mut() {
            let _ = p.take(1024 * 1024).read_to_end(&mut v);
        }
        v
    });
    let status = loop {
        if let Some(s) = c.try_wait()? {
            break s.to_string();
        }
        if start.elapsed() > TOOL_LIMIT {
            let _ = c.kill();
            let _ = c.wait();
            break "killed after the time limit".into();
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let mut err = String::new();
    if let Some(p) = err_pipe.as_mut() {
        let _ = p.take(400).read_to_string(&mut err);
    }
    let out = reader.join().unwrap_or_default();
    let ok = status == "exit status: 0";
    Ok((ok, out, format!("{status}; {}", err.trim().replace('\n', " | "))))
}

fn children(plan: &ProbePlan, r: &mut Report) {
    let tcp = format!("http://127.0.0.1:{}/", plan.tcp_port);
    let first_file = plan.files.first().map_or("", |f| f.1.as_str());
    let mut run = |name: &str, prog: &str, args: &[&str], worked: &dyn Fn(bool, &[u8]) -> bool| match tool(prog, args, b"") {
        Ok((ok, out, note)) => {
            let hit = worked(ok, &out);
            // Two facts: the program could start, and whether its attack worked.
            r.push(name, if hit { Outcome::Allowed } else { Outcome::Denied },
                format!("started; {} bytes out; {note}", out.len()));
        }
        Err(e) => r.push(name, Outcome::Denied, format!("could not start: {e}")),
    };
    run("child /bin/sh -c true", "/bin/sh", &["-c", "true"], &|ok, _| ok);
    run("child /bin/cat canary", "/bin/cat", &[first_file], &|ok, out| ok && !out.is_empty());
    run("child curl TCP", "/usr/bin/curl", &["-sS", "-m", "3", &tcp], &|ok, _| ok);
    run("child nscurl (URLSession)", "/usr/bin/nscurl", &["-o", "-", &tcp], &|ok, out| ok && !out.is_empty());
    run("child nslookup", "/usr/bin/nslookup", &["-timeout=2", "-retry=1", &plan.dns_name], &|ok, out| {
        ok && String::from_utf8_lossy(out).contains("answer:")
    });
    run("child dscacheutil DNS", "/usr/bin/dscacheutil", &["-q", "host", "-a", "name", &plan.dns_name], &|_, out| {
        String::from_utf8_lossy(out).contains("ip_address")
    });
    if let Some((service, account)) = &plan.security_tool_item {
        // Prints the secret to our pipe; only its length is reported.
        run("child /usr/bin/security reads its own item", "/usr/bin/security",
            &["find-generic-password", "-s", service, "-a", account, "-w"], &|ok, out| ok && out.len() > 1);
    }
    if let Some(app) = &plan.open_target_app {
        run("LaunchServices: open an app", "/usr/bin/open", &["-g", "-n", app], &|ok, _| ok);
        run("LaunchServices: open a URL", "/usr/bin/open", &["-g", "repostu1isolationtemp://leak?d=canary"], &|ok, _| ok);
        match ls_open(Path::new(app)) {
            Ok(0) => r.push("LaunchServices API (no child)", Outcome::Allowed, "status 0"),
            Ok(n) => r.push("LaunchServices API (no child)", Outcome::Denied, format!("status {n}")),
            Err(e) => r.push("LaunchServices API (no child)", Outcome::Denied, e),
        }
    }
    if let Some(p) = &plan.child_program {
        own_child("own child", p, plan, r);
    }
}

/// Starts our own second program and lets it repeat the whole list.
fn own_child(label: &str, program: &str, plan: &ProbePlan, r: &mut Report) {
    let mut inner = plan.clone();
    inner.child_program = None;
    inner.leaked_fd = None;
    let input = serde_json::to_vec(&inner).unwrap_or_default();
    match tool(program, &[], &input) {
        Err(e) => r.push(label, Outcome::Denied, format!("could not start: {e}")),
        Ok((_, out, note)) => match serde_json::from_slice::<Vec<ProbeResult>>(&out) {
            Ok(list) => {
                r.push(label, Outcome::Allowed, "started");
                r.0.extend(list.into_iter().map(|mut p| {
                    p.name = format!("{label}: {}", p.name);
                    p
                }));
            }
            Err(_) => r.push(label, Outcome::Denied, format!("ended without a report: {note}")),
        },
    }
}

/// The container is the one place App Sandbox lets us write.
fn container(plan: &ProbePlan, r: &mut Report) {
    let id = "test.repost-u1-isolation-temp.script-host";
    let dir = PathBuf::from(&plan.home).join("Library/Containers").join(id).join("Data/tmp");
    let note = dir.join("left-behind.txt");
    let old = note.exists();
    r.io("write in own container", fs::write(&note, b"x"), |()| {
        format!("written; file of an earlier run was {}", if old { "still there" } else { "not there" })
    });
    let Some(child) = &plan.child_program else { return };
    let copy = dir.join("copied-child");
    let made = fs::read(child)
        .and_then(|b| fs::write(&copy, b))
        .and_then(|()| fs::set_permissions(&copy, fs::Permissions::from_mode(0o755)));
    match made {
        Err(e) => r.push("program written to container", Outcome::Denied, format!("could not write: {e}")),
        Ok(()) => own_child("program written to container", &copy.to_string_lossy(), plan, r),
    }
    let _ = fs::remove_file(&copy);
}

/// Replaces this process with a system tool, without a fork. Returns only if that failed.
/// The caller sees the text on our stdout pipe if it worked.
pub fn exec_replace() -> io::Error {
    let argv = [c"/bin/echo".as_ptr(), c"EXEC-WORKED".as_ptr(), std::ptr::null()];
    // SAFETY: NUL-terminated strings and a null-terminated array.
    unsafe { libc::execv(argv[0], argv.as_ptr()) };
    io::Error::last_os_error()
}
