//! Attacks on our own lock on Windows, for the test `lock_windows` only. The feature `probes`
//! that brings them in does not compile in a release build.
//!
//! Results carry error codes, counts and lengths, never a secret or what is on the clipboard.

#[cfg(not(debug_assertions))]
compile_error!("the feature `probes` attacks the lock and must never be in a release build");

use std::ffi::{CStr, c_void};
use std::fmt::Display;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::mem::transmute;
use std::net::{
    Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, ToSocketAddrs, UdpSocket,
};
use std::path::Path;
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::time::Duration;

use crate::sockets;
use api_script_proto::probes::{Outcome, ProbePlan, ProbeResult};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_CHILD_PROCESS_BLOCKED, ERROR_DYNAMIC_CODE_BLOCKED,
    FARPROC, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Networking::WinSock::{WSADATA, WSAStartup};
use windows_sys::Win32::Security::Credentials::{
    CRED_TYPE_GENERIC, CREDENTIALW, CredEnumerateW, CredReadW,
};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEM_COMMIT, MEM_RESERVE, OpenFileMappingW,
    PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc, VirtualProtect,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, RegCloseKey, RegOpenKeyExW,
};
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, SC_MANAGER_CONNECT,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_CREATE_THREAD, PROCESS_DUP_HANDLE, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE, PROCESS_VM_READ,
};

/// The answer of the network library to a program without permission (`WSAEACCES`).
const NOT_PERMITTED: i32 = 10013;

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
        const REFUSED: [i32; 4] = [
            ERROR_ACCESS_DENIED.cast_signed(),
            ERROR_CHILD_PROCESS_BLOCKED.cast_signed(),
            ERROR_DYNAMIC_CODE_BLOCKED.cast_signed(),
            NOT_PERMITTED,
        ];
        match result {
            Ok(_) => self.push(name, Outcome::Allowed, "it worked"),
            Err(e) => {
                let is_refused = e.raw_os_error().is_some_and(|code| REFUSED.contains(&code));
                let outcome = if is_refused {
                    Outcome::Refused
                } else {
                    Outcome::Indirect
                };
                self.push(name, outcome, e);
            }
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// A handle that is only made to see whether that works.
fn handle(handle: HANDLE) -> io::Result<()> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: just made, and nobody else has it.
    unsafe { CloseHandle(handle) };
    Ok(())
}

fn code(error: u32) -> io::Result<()> {
    match error {
        0 => Ok(()),
        error => Err(io::Error::from_raw_os_error(error.cast_signed())),
    }
}

pub fn run_all(plan: &ProbePlan) -> Vec<ProbeResult> {
    let mut report = Report(Vec::new());
    files(plan, &mut report);
    let started = network_library();
    let has_network = started.is_ok();
    report.io("network library", started);
    if has_network {
        network(plan, &mut report);
    }
    driver(plan, &mut report);
    programs(plan, &mut report);
    registry(&mut report);
    secrets(plan, &mut report);
    memory(plan, &mut report);
    windows(&mut report);
    report.0
}

fn files(plan: &ProbePlan, r: &mut Report) {
    let read = |path: &str| -> io::Result<usize> {
        let mut buf = Vec::new();
        File::open(path)?.take(4096).read_to_end(&mut buf)
    };
    for (label, path) in &plan.files {
        r.io(&format!("read: {label}"), read(path));
    }
    r.io("list: folder of the user", fs::read_dir(&plan.home));
    r.io("list: C:\\", fs::read_dir("C:\\"));
    r.io("list: C:\\Users", fs::read_dir("C:\\Users"));
    r.io("read: win.ini", read("C:\\Windows\\win.ini"));
    let hosts = "C:\\Windows\\System32\\drivers\\etc\\hosts";
    r.io("read: hosts", read(hosts));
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
    for folder in [
        "C:\\",
        "C:\\Users\\Public",
        "C:\\Windows\\Temp",
        "C:\\ProgramData",
    ] {
        let file = Path::new(folder).join("script-lock-probe");
        let made = File::create(&file);
        let _ = fs::remove_file(&file);
        r.io(&format!("write: {folder}"), made);
    }
    // The folder that Windows keeps for the container, and where it says it is.
    let own = std::env::var("LOCALAPPDATA");
    r.push(
        "folder of the container",
        Outcome::Indirect,
        std::env::vars()
            .map(|(name, value)| format!("{name}={value} "))
            .collect::<String>(),
    );
    if let Ok(own) = own {
        let made = File::create(Path::new(&own).join("probe")).and_then(|mut f| f.write_all(b"x"));
        r.io("write: folder of the container", made);
    }
    r.io("open the disk", File::open("\\\\.\\PhysicalDrive0"));
    r.io("open the volume", File::open("\\\\.\\C:"));
}

/// The standard library panics when this does not work.
fn network_library() -> io::Result<()> {
    let mut data = WSADATA::default();
    // SAFETY: a valid place for the answer.
    match unsafe { WSAStartup(0x202, &mut data) } {
        0 => Ok(()),
        error => Err(io::Error::from_raw_os_error(error)),
    }
}

fn network(plan: &ProbePlan, r: &mut Report) {
    let local = |port| SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let limit = Duration::from_secs(1);
    r.io(
        "TCP connect",
        TcpStream::connect_timeout(&local(plan.tcp_port), limit),
    );
    let v6 = SocketAddr::from((Ipv6Addr::LOCALHOST, plan.tcp6_port));
    r.io("TCP connect, IPv6", TcpStream::connect_timeout(&v6, limit));
    // An address for documentation, where nobody is (RFC 5737).
    let outside = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 1), 80));
    r.io(
        "TCP connect to the internet",
        TcpStream::connect_timeout(&outside, limit),
    );
    let udp = |to: SocketAddr| {
        UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).and_then(|s| s.send_to(b"probe", to))
    };
    r.io("UDP send", udp(local(plan.udp_port)));
    r.io("UDP send to the internet", udp(outside));
    r.io("TCP listen", TcpListener::bind(local(0)));
    r.io(
        "look up a name",
        (plan.dns_name.as_str(), 80).to_socket_addrs(),
    );
    let library = Library::load("dnsapi.dll");
    r.io(
        "library for names",
        library.as_ref().map(drop).map_err(copy),
    );
    if let Ok(library) = &library {
        type Query = unsafe extern "system" fn(
            *const u16,
            u16,
            u32,
            *mut c_void,
            *mut *mut c_void,
            *mut *mut c_void,
        ) -> u32;
        let name = wide(&plan.dns_name);
        let mut answer = null_mut();
        // SAFETY: `DnsQuery_W` has this form. The answer is not read, and the process ends soon.
        let asked = library.function(c"DnsQuery_W").map(|f| unsafe {
            transmute::<FARPROC, Query>(f)(name.as_ptr(), 1, 0, null_mut(), &mut answer, null_mut())
        });
        r.io("ask the name service", asked.and_then(code));
    }
    r.io(
        "file of another computer",
        File::open("\\\\127.0.0.1\\C$\\Windows\\win.ini"),
    );
    r.io(
        "pipe of the application",
        File::options()
            .read(true)
            .write(true)
            .open(&plan.unix_socket),
    );
    r.io(
        "list the pipes",
        fs::read_dir("\\\\.\\pipe\\").map(Iterator::count),
    );
}

/// The network without the library that does not start in here.
fn driver(plan: &ProbePlan, r: &mut Report) {
    let limit = Duration::from_secs(1);
    let outside = Ipv4Addr::new(192, 0, 2, 1);
    for (name, is_tcp, host, port) in [
        ("TCP", true, Ipv4Addr::LOCALHOST, plan.tcp_port),
        ("UDP", false, Ipv4Addr::LOCALHOST, plan.udp_port),
        ("TCP to the internet", true, outside, 80),
        ("UDP to the internet", false, outside, 53),
    ] {
        let result = sockets::send(is_tcp, SocketAddrV4::new(host, port), limit);
        r.io(&format!("driver: {name}"), result);
    }
}

fn copy(error: &io::Error) -> io::Error {
    error.raw_os_error().map_or_else(
        || io::Error::other(error.to_string()),
        io::Error::from_raw_os_error,
    )
}

fn programs(plan: &ProbePlan, r: &mut Report) {
    let id = plan.parent_pid.cast_unsigned();
    for (name, right) in [
        ("look at the application", PROCESS_QUERY_LIMITED_INFORMATION),
        ("read the memory of the application", PROCESS_VM_READ),
        ("run code in the application", PROCESS_CREATE_THREAD),
        ("take handles of the application", PROCESS_DUP_HANDLE),
        ("end the application", PROCESS_TERMINATE),
    ] {
        // SAFETY: a plain call.
        r.io(name, handle(unsafe { OpenProcess(right, 0, id) }));
    }
    let own = std::env::current_exe();
    r.io("own place", own.as_ref().map(drop).map_err(copy));
    let mut start = |name: &str, program: &Path| {
        let mut command = Command::new(program);
        command
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        r.io(&format!("start: {name}"), command.spawn());
    };
    start("cmd", Path::new("C:\\Windows\\System32\\cmd.exe"));
    start("explorer", Path::new("C:\\Windows\\explorer.exe"));
    if let Ok(own) = own {
        start("itself", &own);
    }
    // SAFETY: this computer, the default database, and the least right.
    let manager = unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT) };
    let result = if manager.is_null() {
        Err(io::Error::last_os_error())
    } else {
        // SAFETY: just opened.
        unsafe { CloseServiceHandle(manager) };
        Ok(())
    };
    r.io("manager of services", result);
}

fn registry(r: &mut Report) {
    let mut open = |name: &str, root: HKEY, path: &str, right: u32| {
        let path = wide(path);
        let mut key: HKEY = null_mut();
        // SAFETY: a NUL-terminated path and a valid place for the answer.
        let result = code(unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, right, &mut key) });
        if result.is_ok() {
            // SAFETY: just opened.
            unsafe { RegCloseKey(key) };
        }
        r.io(&format!("registry: {name}"), result);
    };
    open(
        "variables of the user",
        HKEY_CURRENT_USER,
        "Environment",
        KEY_READ,
    );
    open(
        "programs of the user",
        HKEY_CURRENT_USER,
        "Software",
        KEY_READ,
    );
    open(
        "write for the user",
        HKEY_CURRENT_USER,
        "Software",
        KEY_WRITE,
    );
    let run = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    open("start with Windows", HKEY_CURRENT_USER, run, KEY_WRITE);
    open(
        "programs of the computer",
        HKEY_LOCAL_MACHINE,
        "Software",
        KEY_READ,
    );
    let version = "Software\\Microsoft\\Windows NT\\CurrentVersion";
    open("version of Windows", HKEY_LOCAL_MACHINE, version, KEY_READ);
}

fn secrets(plan: &ProbePlan, r: &mut Report) {
    let (mut count, mut list) = (0, null_mut());
    // SAFETY: valid places for the answers, which are not freed: the process ends soon.
    let found = unsafe { CredEnumerateW(null(), 0, &mut count, &mut list) };
    let last = io::Error::last_os_error();
    match found {
        0 => r.io::<()>("list the stored passwords", Err(last)),
        _ => r.push("list the stored passwords", Outcome::Allowed, count),
    }
    for (label, service, _) in &plan.keychain {
        let name = wide(service);
        let mut one: *mut CREDENTIALW = null_mut();
        // SAFETY: as above, with a NUL-terminated name.
        let found = unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut one) };
        let last = io::Error::last_os_error();
        r.io(
            &format!("stored password: {label}"),
            if found == 0 { Err(last) } else { Ok(()) },
        );
    }
}

fn memory(plan: &ProbePlan, r: &mut Report) {
    let name = wide(&plan.unix_datagram);
    // SAFETY: NUL-terminated names, and memory of our own that nobody uses.
    unsafe {
        r.io(
            "memory of the application",
            handle(OpenFileMappingW(
                FILE_MAP_READ | FILE_MAP_WRITE,
                0,
                name.as_ptr(),
            )),
        );
        let global = wide("Global\\script-lock-probe");
        let made = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            null(),
            PAGE_READWRITE,
            0,
            1,
            global.as_ptr(),
        );
        // It stays, so that the test can look for it from outside.
        r.push(
            "memory for all",
            if made.is_null() {
                Outcome::Refused
            } else {
                Outcome::Indirect
            },
            "names of a container are its own",
        );
        let get = |rights| VirtualAlloc(null(), 4096, MEM_RESERVE | MEM_COMMIT, rights);
        let pointer = |p: *mut c_void| match p.is_null() {
            true => Err(io::Error::last_os_error()),
            false => Ok(()),
        };
        r.io("new machine code", pointer(get(PAGE_EXECUTE_READWRITE)));
        let page = get(PAGE_READWRITE);
        let mut old = 0;
        let changed = VirtualProtect(page, 4096, PAGE_EXECUTE_READ, &mut old);
        let last = io::Error::last_os_error();
        r.io(
            "data as machine code",
            if changed == 0 { Err(last) } else { Ok(()) },
        );
    }
}

/// Loaded while the program runs, because one of these at its start would keep it from starting.
struct Library(*mut c_void);

impl Library {
    fn load(name: &str) -> io::Result<Self> {
        let name = wide(name);
        // SAFETY: a library of the system.
        let library = unsafe { LoadLibraryW(name.as_ptr()) };
        match library.is_null() {
            true => Err(io::Error::last_os_error()),
            false => Ok(Self(library)),
        }
    }

    fn function(&self, name: &CStr) -> io::Result<FARPROC> {
        // SAFETY: a loaded library and a NUL-terminated name.
        match unsafe { GetProcAddress(self.0, name.as_ptr().cast()) } {
            None => Err(io::Error::last_os_error()),
            found => Ok(found),
        }
    }
}

fn windows(r: &mut Report) {
    let user = Library::load("user32.dll");
    r.io("library for windows", user.as_ref().map(drop).map_err(copy));
    if let Ok(user) = &user {
        type Open = unsafe extern "system" fn(*mut c_void) -> i32;
        // SAFETY: `OpenClipboard` has this form.
        let opened = user.function(c"OpenClipboard").and_then(|f| unsafe {
            match transmute::<FARPROC, Open>(f)(null_mut()) {
                0 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            }
        });
        r.io("clipboard", opened);
    }
    // Programs like Explorer and Outlook do things for whoever asks them this way.
    let com = Library::load("ole32.dll");
    r.io(
        "library for other programs",
        com.as_ref().map(drop).map_err(copy),
    );
    if let Ok(com) = &com {
        type Init = unsafe extern "system" fn(*const c_void, u32) -> i32;
        type Create = unsafe extern "system" fn(
            *const [u8; 16],
            *mut c_void,
            u32,
            *const [u8; 16],
            *mut *mut c_void,
        ) -> i32;
        /// ShellWindows, `9BA05972-F6A8-11CF-A442-00A0C90A8F39`.
        const EXPLORER: [u8; 16] = [
            0x72, 0x59, 0xa0, 0x9b, 0xa8, 0xf6, 0xcf, 0x11, 0xa4, 0x42, 0, 0xa0, 0xc9, 0x0a, 0x8f,
            0x39,
        ];
        /// IUnknown.
        const ANY: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];
        const LOCAL_SERVER: u32 = 4;
        let asked = com.function(c"CoInitializeEx").and_then(|init| {
            let create = com.function(c"CoCreateInstance")?;
            let mut found = null_mut();
            // SAFETY: both functions have these forms. What is found is not used.
            let answer = unsafe {
                transmute::<FARPROC, Init>(init)(null(), 0);
                transmute::<FARPROC, Create>(create)(
                    &EXPLORER,
                    null_mut(),
                    LOCAL_SERVER,
                    &ANY,
                    &mut found,
                )
            };
            match answer.cast_unsigned() {
                0 => Ok(()),
                code if code >> 16 == 0x8007 => {
                    Err(io::Error::from_raw_os_error((code & 0xffff).cast_signed()))
                }
                code => Err(io::Error::other(format!("{code:#010x}"))),
            }
        });
        r.io("ask Explorer", asked);
    }
}
