//! `script-host`: runs Postman's sandbox and small tools in QuickJS and talks to the
//! application over stdin and stdout. It has no code for files, network or processes, and it is
//! locked before it reads anything (architecture section 7.3).

#[allow(unsafe_code)] // Loads our own bytecode.
mod bootcode;
mod codec;
mod crypto;
mod deadline;
mod engine;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)] // Calls of the system that the standard library does not have.
mod lock;
#[allow(unsafe_code)] // The allocators that enforce the memory limits.
mod memory;
mod native;
mod output;
#[cfg(all(feature = "probes", windows))]
#[path = "lock/windows_probes.rs"]
#[allow(unsafe_code)] // The same, for attacks on the lock.
mod probes;
#[allow(unsafe_code)] // Calls into QuickJS that rquickjs does not offer.
mod raw;
#[cfg(all(feature = "probes", windows))]
#[path = "lock/windows_sockets.rs"]
#[allow(unsafe_code)] // The same.
mod sockets;
mod timers;

use api_script_proto::{
    Frame, FrameError, Kind, frame,
    handshake::{EXIT_REFUSED, Locked, Refused},
    msg, read_frame,
};
use serde::Serialize;
use std::{io::Write, sync::mpsc, time::Duration};

#[global_allocator]
static MEMORY: memory::ProcessMemory = memory::ProcessMemory;

/// Room for native code and bodies on top of the engine's own limit.
const EXTRA_MEMORY: usize = 384 << 20;

/// QuickJS ignores stack limits above 16 MiB, so the thread gets a bit more.
const THREAD_STACK: usize = 20 << 20;

fn main() {
    // The message of a panic can hold data of the script, so only the place is written.
    std::panic::set_hook(Box::new(|panic| {
        if let Some(place) = panic.location() {
            note(format_args!("stopped at {place}"));
        }
    }));
    match lock() {
        Ok(locked) => send(Kind::Locked, &locked),
        Err(reason) => {
            send(Kind::Refused, &Refused { reason });
            std::process::exit(EXIT_REFUSED);
        }
    }
    std::process::exit(serve());
}

/// One line for the log of the application: never values of a script. A closed pipe is no error.
fn note(text: std::fmt::Arguments<'_>) {
    let _ = writeln!(std::io::stderr(), "script-host: {text}");
}

#[cfg(target_os = "macos")]
fn lock() -> Result<Locked, String> {
    lock::lock(&mut std::io::stdin().lock())
}

/// The application has started this program inside the lock.
#[cfg(windows)]
fn lock() -> Result<Locked, String> {
    api_lock::lock(&mut std::io::stdin().lock())
}

/// Scripts are not released on a system before its lock is proven.
#[cfg(not(any(target_os = "macos", windows)))]
fn lock() -> Result<Locked, String> {
    Err("there is no proven lock for this system".into())
}

/// Work of the locked process. Returns the exit code.
fn serve() -> i32 {
    // A bounded queue: a flooding parent blocks on the pipe instead of filling memory.
    let (tx, rx) = mpsc::sync_channel::<Frame>(64);
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        loop {
            match read_frame(&mut stdin, |_| 256 << 20) {
                Ok(f) => {
                    if tx.send(f).is_err() {
                        return;
                    }
                }
                Err(e) => {
                    if !matches!(e, FrameError::Eof) {
                        note(format_args!("{e}"));
                    }
                    // The application is gone or broken. Let work that is almost
                    // done finish, but never outlive the parent in a busy loop.
                    drop(tx);
                    std::thread::sleep(Duration::from_millis(250));
                    std::process::exit(0);
                }
            }
        }
    });
    let js = std::thread::Builder::new()
        .name("js".into())
        .stack_size(THREAD_STACK)
        .spawn(move || run(&rx));
    // The caller exits without destructors: after an interrupt the heap may be large and is
    // thrown away anyway.
    match js.map(|t| t.join()) {
        Ok(Ok(code)) => code,
        _ => 70,
    }
}

fn run(rx: &mpsc::Receiver<Frame>) -> i32 {
    let Ok(first) = rx.recv_timeout(Duration::from_secs(60)) else {
        return 64;
    };
    let init: msg::Init = match first.kind {
        Kind::Init => match serde_json::from_slice(&first.payload) {
            Ok(i) => i,
            Err(e) => return stop(&format!("bad init: {e}")),
        },
        #[cfg(all(feature = "probes", target_os = "macos"))]
        Kind::Probe => {
            let Ok(plan) = serde_json::from_slice(&first.payload) else {
                return stop("bad list of attacks");
            };
            send(Kind::ProbeReport, &lock::probes::run_all(&plan));
            println!("{}", lock::probes::become_echo());
            return 0;
        }
        #[cfg(all(feature = "probes", windows))]
        Kind::Probe => {
            let Ok(plan) = serde_json::from_slice(&first.payload) else {
                return stop("bad list of attacks");
            };
            send(Kind::ProbeReport, &probes::run_all(&plan));
            // The test looks at what is there while this process lives, then closes the pipe.
            let _ = rx.recv();
            return 0;
        }
        k => return stop(&format!("expected Init, got {k:?}")),
    };
    memory::limit_process(init.memory_limit.saturating_add(EXTRA_MEMORY));
    match engine::run(&init, rx) {
        Ok(()) => 0,
        Err(fault) => {
            send(Kind::Fault, &fault);
            65
        }
    }
}

fn stop(message: &str) -> i32 {
    send(
        Kind::Fault,
        &msg::Fault {
            reason: msg::FaultReason::Host,
            message: message.to_owned(),
        },
    );
    64
}

fn send(kind: Kind, message: &impl Serialize) {
    let mut out = std::io::stdout().lock();
    if let Ok(json) = serde_json::to_vec(message) {
        let _ = frame::write_frame(&mut out, kind, &json);
        let _ = out.flush();
    }
}
