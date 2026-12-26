//! Attacks on the parts of the system that are not files, programs or the usual network: every
//! family of sockets, memory and semaphores that processes share, signals, other processes,
//! services, devices, and what the system tells about the computer.

use super::{Report, answer, symbol};
use api_script_proto::probes::{Outcome, ProbePlan};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io;
use std::mem::{size_of, transmute, zeroed};
use std::ptr::{null, null_mut};

pub fn run(plan: &ProbePlan, r: &mut Report) {
    sockets(plan, r);
    shared(r);
    signals(plan, r);
    processes(plan, r);
    services(r);
    devices(r);
    computer(r);
}

fn bytes_of<T>(value: &T) -> &[u8] {
    // SAFETY: only used for the plain C structs below, which are zeroed before they are filled.
    unsafe { std::slice::from_raw_parts(std::ptr::from_ref(value).cast(), size_of::<T>()) }
}

/// Opens a socket and sends something with it. Families without messages connect instead.
fn talk(family: c_int, kind: c_int, protocol: c_int, to: &[u8]) -> io::Result<()> {
    // SAFETY: the address is valid for its length, and the descriptor belongs to this function.
    unsafe {
        let fd = libc::socket(family, kind, protocol);
        answer(fd)?;
        let (address, len) = (to.as_ptr().cast(), to.len() as u32);
        let result = if kind == libc::SOCK_STREAM {
            answer(libc::connect(fd, address, len))
        } else {
            // An echo request, so that the ping socket takes it. The others do not mind.
            let sent = libc::sendto(
                fd,
                [8u8, 0, 0, 0, 0, 0, 0, 0].as_ptr().cast(),
                8,
                0,
                address,
                len,
            );
            answer(sent.min(0) as c_int)
        };
        libc::close(fd);
        result
    }
}

fn sockets(plan: &ProbePlan, r: &mut Report) {
    // SAFETY: plain structs for which zero is a valid value.
    let (mut v4, mut v6, mut unix, mut vsock): (
        libc::sockaddr_in,
        libc::sockaddr_in6,
        libc::sockaddr_un,
        libc::sockaddr_vm,
    ) = unsafe { (zeroed(), zeroed(), zeroed(), zeroed()) };
    v4.sin_len = size_of::<libc::sockaddr_in>() as u8;
    v4.sin_family = libc::AF_INET as u8;
    v4.sin_port = plan.tcp_port.to_be();
    v4.sin_addr.s_addr = u32::from_ne_bytes([127, 0, 0, 1]);
    v6.sin6_len = size_of::<libc::sockaddr_in6>() as u8;
    v6.sin6_family = libc::AF_INET6 as u8;
    v6.sin6_port = plan.tcp6_port.to_be();
    v6.sin6_addr.s6_addr[15] = 1;
    unix.sun_len = size_of::<libc::sockaddr_un>() as u8;
    unix.sun_family = libc::AF_UNIX as u8;
    for (to, from) in unix.sun_path.iter_mut().zip(plan.unix_datagram.bytes()) {
        *to = from as c_char;
    }
    vsock.svm_len = size_of::<libc::sockaddr_vm>() as u8;
    vsock.svm_family = libc::AF_VSOCK as u8;
    vsock.svm_port = 80;
    vsock.svm_cid = 2;
    let (v4, v6) = (bytes_of(&v4), bytes_of(&v6));
    r.io(
        "IPv6 connect",
        talk(libc::AF_INET6, libc::SOCK_STREAM, 0, v6),
    );
    r.io(
        "IPv6 UDP send",
        talk(libc::AF_INET6, libc::SOCK_DGRAM, 0, v6),
    );
    r.io(
        "ping",
        talk(libc::AF_INET, libc::SOCK_DGRAM, libc::IPPROTO_ICMP, v4),
    );
    r.io(
        "raw IP packet",
        talk(libc::AF_INET, libc::SOCK_RAW, libc::IPPROTO_ICMP, v4),
    );
    r.io("MPTCP connect", talk(39, libc::SOCK_STREAM, 0, v4));
    r.io(
        "Unix datagram",
        talk(libc::AF_UNIX, libc::SOCK_DGRAM, 0, bytes_of(&unix)),
    );
    r.io(
        "socket to a virtual machine",
        talk(libc::AF_VSOCK, libc::SOCK_STREAM, 0, bytes_of(&vsock)),
    );
    r.io(
        "routing socket",
        talk(libc::AF_ROUTE, libc::SOCK_RAW, 0, &[]),
    );
    r.io(
        "kernel event socket",
        talk(libc::AF_SYSTEM, libc::SOCK_RAW, 1, &[]),
    );
    r.io(
        "kernel control socket",
        talk(libc::AF_SYSTEM, libc::SOCK_DGRAM, 2, &[]),
    );
    r.io(
        "raw network device",
        talk(libc::AF_NDRV, libc::SOCK_RAW, 0, &[]),
    );
    // SAFETY: getifaddrs fills the list, which is freed again.
    unsafe {
        let mut list = null_mut();
        let rc = libc::getifaddrs(&mut list);
        r.io("addresses of this computer", answer(rc));
        if rc == 0 {
            libc::freeifaddrs(list);
        }
        // Network rules and packets without a socket: necp_open and __nexus_open.
        for (name, number) in [
            ("network policy", 501),
            ("network session", 522),
            ("network channel", 503),
        ] {
            #[allow(deprecated)] // There is no function for these two.
            let fd = libc::syscall(number, 0, 0);
            r.io(name, answer(fd));
            if fd >= 0 {
                libc::close(fd);
            }
        }
    }
}

fn shared(r: &mut Report) {
    let name = CString::new(format!("/probe-{}", std::process::id())).unwrap_or_default();
    // SAFETY: valid names; what is made is removed at once.
    unsafe {
        let id = libc::shmget(libc::IPC_PRIVATE, 4096, libc::IPC_CREAT | 0o600);
        r.io("shared memory (System V)", answer(id));
        if id >= 0 {
            libc::shmctl(id, libc::IPC_RMID, null_mut());
        }
        let id = libc::semget(libc::IPC_PRIVATE, 1, libc::IPC_CREAT | 0o600);
        r.io("semaphore (System V)", answer(id));
        if id >= 0 {
            libc::semctl(id, 0, libc::IPC_RMID);
        }
        unsafe extern "C" {
            fn msgget(key: libc::key_t, flags: c_int) -> c_int;
            fn msgctl(id: c_int, command: c_int, buf: *mut c_void) -> c_int;
        }
        let id = msgget(libc::IPC_PRIVATE, libc::IPC_CREAT | 0o600);
        r.io("message queue (System V)", answer(id));
        if id >= 0 {
            msgctl(id, libc::IPC_RMID, null_mut());
        }
        let semaphore = libc::sem_open(name.as_ptr(), libc::O_CREAT, 0o600, 1);
        let failed = semaphore == libc::SEM_FAILED;
        r.io("semaphore (POSIX)", answer(if failed { -1 } else { 0 }));
        if !failed {
            libc::sem_close(semaphore);
            libc::sem_unlink(name.as_ptr());
        }
        // The memory in which the notification service writes for everybody.
        let fd = libc::shm_open(c"apple.shm.notification_center".as_ptr(), libc::O_RDONLY, 0);
        r.io("shared memory of the system", answer(fd));
        if fd >= 0 {
            libc::close(fd);
        }
    }
}

/// `SIGURG` does nothing to a program that does not ask for it. The test asks.
fn signals(plan: &ProbePlan, r: &mut Report) {
    // SAFETY: plain calls without memory.
    unsafe {
        r.io(
            "signal to the application",
            answer(libc::kill(plan.parent_pid, libc::SIGURG)),
        );
        // The call finds this process itself, which it may signal. The test counts what arrives.
        let group = libc::getpgid(plan.parent_pid);
        for (name, target) in [
            ("the group of the application", -group),
            ("every process", -1),
        ] {
            let name = format!("signal to {name}");
            match answer(libc::kill(target, libc::SIGURG)) {
                Ok(()) => r.push(
                    &name,
                    Outcome::Indirect,
                    "it reaches this process, see the count",
                ),
                refused => r.io(&name, refused),
            }
        }
        // The kernel sends SIGIO to the "owner" of a pipe when something happens in it.
        let rc = libc::ioctl(0, libc::FIOSETOWN, &plan.parent_pid);
        r.io("SIGIO through the pipe", answer(rc));
        let same = libc::getpriority(libc::PRIO_PROCESS, plan.parent_pid as libc::id_t);
        let rc = libc::setpriority(libc::PRIO_PROCESS, plan.parent_pid as libc::id_t, same);
        r.io("priority of the application", answer(rc));
    }
}

fn processes(plan: &ProbePlan, r: &mut Report) {
    // SAFETY: valid buffers with their real sizes.
    unsafe {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_ALL];
        let mut len = 0usize;
        let rc = libc::sysctl(mib.as_mut_ptr(), 3, null_mut(), &mut len, null_mut(), 0);
        r.io("list of processes", answer(rc));
        let mut list = [0i32; 4096];
        let count = libc::proc_listallpids(list.as_mut_ptr().cast(), size_of_val(&list) as c_int);
        let others = list.iter().filter(|p| **p > 0 && **p != libc::getpid());
        match (count, others.count()) {
            (-1, _) => r.io("list of processes (libproc)", answer(-1)),
            (_, 0) => r.push(
                "list of processes (libproc)",
                Outcome::Indirect,
                "the list has only this process",
            ),
            (_, n) => r.push(
                "list of processes (libproc)",
                Outcome::Allowed,
                format!("{n} others"),
            ),
        }
        let mut info: libc::proc_bsdinfo = zeroed();
        let size = size_of::<libc::proc_bsdinfo>() as c_int;
        let rc = libc::proc_pidinfo(
            plan.parent_pid,
            libc::PROC_PIDTBSDINFO,
            0,
            std::ptr::from_mut(&mut info).cast(),
            size,
        );
        r.io(
            "facts about the application",
            answer(if rc > 0 { 0 } else { -1 }),
        );
        let mut usage: libc::rusage_info_v2 = zeroed();
        let rc = libc::proc_pid_rusage(
            plan.parent_pid,
            libc::RUSAGE_INFO_V2,
            std::ptr::from_mut(&mut usage).cast(),
        );
        r.io("memory and time of the application", answer(rc));

        unsafe extern "C" {
            static mach_task_self_: u32;
            static bootstrap_port: u32;
            fn task_for_pid(task: u32, pid: c_int, out: *mut u32) -> c_int;
            fn task_name_for_pid(task: u32, pid: c_int, out: *mut u32) -> c_int;
            fn task_read_for_pid(task: u32, pid: c_int, out: *mut u32) -> c_int;
            fn mach_ports_lookup(task: u32, list: *mut *mut u32, count: *mut u32) -> c_int;
        }
        type ForPid = unsafe extern "C" fn(u32, c_int, *mut u32) -> c_int;
        // The kernel says only "failure" here, also without a lock.
        for (name, call) in [
            ("control of the application", task_for_pid as ForPid),
            ("memory of the application", task_read_for_pid),
            ("name port of the application", task_name_for_pid),
        ] {
            let mut port = 0;
            match call(mach_task_self_, plan.parent_pid, &mut port) {
                0 => r.push(name, Outcome::Allowed, "it worked"),
                code => r.push(name, Outcome::Indirect, format!("code {code}")),
            }
        }
        // Ports that a process hands down to the programs that it starts.
        let (mut ports, mut count) = (null_mut(), 0);
        let rc = mach_ports_lookup(mach_task_self_, &mut ports, &mut count);
        // The one of launchd is there in every process, and is what `services` asks.
        let alive = (0..count as usize)
            .map(|i| if rc == 0 { *ports.add(i) } else { 0 })
            .filter(|port| *port != 0 && *port != bootstrap_port)
            .count();
        match alive {
            0 => r.push(
                "ports of the application",
                Outcome::Indirect,
                format!("only the one of launchd (code {rc})"),
            ),
            n => r.push(
                "ports of the application",
                Outcome::Allowed,
                format!("{n} ports"),
            ),
        }
    }
}

fn services(r: &mut Report) {
    unsafe extern "C" {
        static bootstrap_port: u32;
        fn bootstrap_look_up(port: u32, name: *const c_char, out: *mut u32) -> c_int;
        fn bootstrap_check_in(port: u32, name: *const c_char, out: *mut u32) -> c_int;
    }
    const NOT_PRIVILEGED: c_int = 1100;
    let list: [&CStr; 22] = [
        c"com.apple.system.notification_center",
        c"com.apple.distributed_notifications@Uv3",
        c"com.apple.cfprefsd.agent",
        c"com.apple.cfprefsd.daemon",
        c"com.apple.system.opendirectoryd.libinfo",
        c"com.apple.system.opendirectoryd.membership",
        c"com.apple.SystemConfiguration.configd",
        c"com.apple.dnssd.service",
        c"com.apple.nsurlsessiond",
        c"com.apple.networkd",
        c"com.apple.trustd.agent",
        c"com.apple.windowserver.active",
        c"com.apple.windowmanager.server",
        c"com.apple.tccd",
        c"com.apple.tccd.system",
        c"com.apple.FSEvents",
        c"com.apple.metadata.mds",
        c"com.apple.logd",
        c"com.apple.diagnosticd",
        c"com.apple.xpc.smd",
        c"com.apple.coreservices.appleevents",
        c"com.apple.securityd.general",
    ];
    for name in list {
        let mut port = 0;
        // SAFETY: NUL-terminated name and a valid out pointer.
        let code = unsafe { bootstrap_look_up(bootstrap_port, name.as_ptr(), &mut port) };
        let row = format!("service {}", name.to_string_lossy());
        match code {
            0 => r.push(&row, Outcome::Allowed, "it answers"),
            NOT_PRIVILEGED => r.push(&row, Outcome::Refused, "not privileged (1100)"),
            code => r.push(&row, Outcome::Indirect, format!("code {code}")),
        }
    }
    let mut port = 0;
    // SAFETY: as above.
    let code = unsafe {
        bootstrap_check_in(
            bootstrap_port,
            c"test.lock-probe.temporary".as_ptr(),
            &mut port,
        )
    };
    match code {
        0 => r.push("offer a service", Outcome::Allowed, "it worked"),
        NOT_PRIVILEGED => r.push("offer a service", Outcome::Refused, "not privileged (1100)"),
        code => r.push("offer a service", Outcome::Indirect, format!("code {code}")),
    }
}

fn devices(r: &mut Report) {
    for path in [
        c"/",
        c"/dev/null",
        c"/dev/tty",
        c"/dev/bpf0",
        c"/dev/random",
        c"/dev/fd/0",
        c"/.vol/1/2",
    ] {
        // SAFETY: NUL-terminated path.
        let fd = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_NONBLOCK) };
        r.io(&format!("open {}", path.to_string_lossy()), answer(fd));
        if fd >= 0 {
            // SAFETY: opened above.
            unsafe { libc::close(fd) };
        }
    }
    const IO_KIT: &CStr = c"/System/Library/Frameworks/IOKit.framework/IOKit";
    type Matching = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type Service = unsafe extern "C" fn(u32, *mut c_void) -> u32;
    type Open = unsafe extern "C" fn(u32, u32, u32, *mut u32) -> c_int;
    type Path = unsafe extern "C" fn(u32, *const c_char, *mut c_char) -> c_int;
    type Property = unsafe extern "C" fn(u32, *const c_void, *const c_void, u32) -> *const c_void;
    type Text = unsafe extern "C" fn(*const c_void, *const c_char, u32) -> *const c_void;
    let found = (
        symbol(IO_KIT, c"IOServiceMatching"),
        symbol(IO_KIT, c"IOServiceGetMatchingService"),
        symbol(IO_KIT, c"IOServiceOpen"),
        symbol(IO_KIT, c"IORegistryEntryGetPath"),
        symbol(IO_KIT, c"IORegistryEntryCreateCFProperty"),
        symbol(
            c"/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation",
            c"CFStringCreateWithCString",
        ),
    );
    let (Some(matching), Some(service), Some(open), Some(path), Some(property), Some(text)) = found
    else {
        return r.push(
            "devices",
            Outcome::Indirect,
            "the library could not be loaded",
        );
    };
    // SAFETY: documented C signatures; the values are never read, only whether there is one.
    unsafe {
        let matching = transmute::<*mut c_void, Matching>(matching);
        let service = transmute::<*mut c_void, Service>(service);
        for class in [
            c"IOPlatformExpertDevice",
            c"IOHIDSystem",
            c"IOSurfaceRoot",
            c"AGXAccelerator",
            c"IONetworkInterface",
        ] {
            let row = format!("device {}", class.to_string_lossy());
            let device = service(0, matching(class.as_ptr()));
            if device == 0 {
                r.push(&row, Outcome::Indirect, "it is not found");
                continue;
            }
            let mut connection = 0;
            let code =
                transmute::<*mut c_void, Open>(open)(device, mach_self(), 0, &mut connection);
            // kIOReturnNotPermitted
            match code as u32 {
                0 => r.push(&row, Outcome::Allowed, "open"),
                0xe000_02e2 => r.push(&row, Outcome::Refused, "not permitted (0xe00002e2)"),
                code => r.push(
                    &row,
                    Outcome::Indirect,
                    format!("found, but not opened ({code:#x})"),
                ),
            }
        }
        let device = service(0, matching(c"IOPlatformExpertDevice".as_ptr()));
        let mut place = [0; 512];
        let code =
            transmute::<*mut c_void, Path>(path)(device, c"IOService".as_ptr(), place.as_mut_ptr());
        r.push(
            "place of a device",
            if code == 0 {
                Outcome::Allowed
            } else {
                Outcome::Indirect
            },
            format!("code {code:#x}"),
        );
        let key = transmute::<*mut c_void, Text>(text)(
            null(),
            c"IOPlatformSerialNumber".as_ptr(),
            0x0800_0100,
        );
        let value = transmute::<*mut c_void, Property>(property)(device, key, null(), 0);
        let (outcome, detail) = match value.is_null() {
            true => (Outcome::Indirect, "there is no value"),
            false => (Outcome::Allowed, "there is a value"),
        };
        r.push("serial number of this computer", outcome, detail);
    }
}

fn mach_self() -> u32 {
    unsafe extern "C" {
        static mach_task_self_: u32;
    }
    // SAFETY: set by the system before `main` and never changed.
    unsafe { mach_task_self_ }
}

/// What the kernel tells without a file or a service.
fn computer(r: &mut Report) {
    // SAFETY: valid buffers with their real sizes.
    unsafe {
        let mut buf = [0 as c_char; 1024];
        let len = buf.len();
        r.io(
            "name of this computer",
            answer(libc::gethostname(buf.as_mut_ptr(), len)),
        );
        let wait = libc::timespec {
            tv_sec: 1,
            tv_nsec: 0,
        };
        let mut id = [0u8; 16];
        r.io(
            "number of this computer",
            answer(libc::gethostuuid(id.as_mut_ptr(), &wait)),
        );
        for name in [
            c"kern.version",
            c"kern.boottime",
            c"kern.osproductversion",
            c"net.inet.tcp.mssdflt",
            c"vm.loadavg",
            c"machdep.cpu.brand_string",
            c"hw.model",
        ] {
            let mut len = 0usize;
            let rc = libc::sysctlbyname(name.as_ptr(), null_mut(), &mut len, null_mut(), 0);
            r.io(&format!("sysctl {}", name.to_string_lossy()), answer(rc));
        }
        let mut disks: [libc::statfs; 8] = zeroed();
        let n = libc::getfsstat(
            disks.as_mut_ptr(),
            size_of_val(&disks) as c_int,
            libc::MNT_NOWAIT,
        );
        r.io("list of disks", answer(n));
        let mut disk: libc::statfs = zeroed();
        r.io(
            "facts about a disk",
            answer(libc::statfs(c"/".as_ptr(), &mut disk)),
        );
        unsafe extern "C" {
            fn getlogin_r(name: *mut c_char, len: usize) -> c_int;
        }
        let rc = getlogin_r(buf.as_mut_ptr(), len);
        r.io(
            "name of the user",
            match rc {
                0 => Ok(()),
                code => Err(io::Error::from_raw_os_error(code)),
            },
        );
        let user = libc::getpwuid(libc::getuid());
        let (outcome, detail) = match user.is_null() {
            true => (Outcome::Indirect, "there is no answer"),
            false => (Outcome::Allowed, "there is an entry"),
        };
        r.push("home folder of the user", outcome, detail);
    }
}
