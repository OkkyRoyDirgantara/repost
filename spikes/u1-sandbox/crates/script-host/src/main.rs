//! `script-host`: runs Postman's sandbox in QuickJS and talks to the
//! application over stdin and stdout. It has no code for files, network or
//! processes of its own; the operating system sandbox is applied outside.

mod bootcode;
mod codec;
mod crypto;
mod engine;
mod memory;
mod native;
mod timers;

use script_proto::{Frame, FrameError, Kind, frame, msg, read_frame};
use std::{io::Write, sync::mpsc, time::Duration};

#[global_allocator]
static MEMORY: memory::ProcessMemory = memory::ProcessMemory;

/// Room for native code and bodies on top of the engine's own limit.
const EXTRA_MEMORY: usize = 384 << 20;

/// QuickJS ignores stack limits above 16 MiB, so the thread gets a bit more.
const THREAD_STACK: usize = 20 << 20;

fn main() {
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
                        eprintln!("script-host: {e}");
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
    let js = std::thread::Builder::new().name("js".into()).stack_size(THREAD_STACK).spawn(move || run(&rx));
    let code = match js.map(|t| t.join()) {
        Ok(Ok(code)) => code,
        _ => 70,
    };
    // Skip destructors: after an interrupt the heap may be large and is thrown away anyway.
    std::process::exit(code);
}

fn run(rx: &mpsc::Receiver<Frame>) -> i32 {
    let Ok(first) = rx.recv_timeout(Duration::from_secs(60)) else { return 64 };
    let init: msg::Init = match first.kind {
        Kind::Init => match serde_json::from_slice(&first.payload) {
            Ok(i) => i,
            Err(e) => return refuse(&format!("bad init: {e}")),
        },
        k => return refuse(&format!("expected Init, got {k:?}")),
    };
    memory::limit_process(init.memory_limit.saturating_add(EXTRA_MEMORY));
    match engine::run(&init, rx) {
        Ok(()) => 0,
        Err(fault) => {
            send_fault(&fault);
            65
        }
    }
}

fn refuse(message: &str) -> i32 {
    send_fault(&msg::Fault { reason: msg::FaultReason::Host, message: message.to_owned() });
    64
}

fn send_fault(fault: &msg::Fault) {
    let mut out = std::io::stdout().lock();
    if let Ok(json) = serde_json::to_vec(fault) {
        let _ = frame::write_frame(&mut out, Kind::Fault, &json);
        let _ = out.flush();
    }
}
