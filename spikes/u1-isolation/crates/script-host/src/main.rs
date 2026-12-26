//! Stand-in for the real `script-host`: same start-up order, no JavaScript engine.

use host_proto::{Hello, Kind, Ready, Refused, read_frame, write_frame, write_json};
use script_host::{fds, lockdown, selfcheck};
use std::io::{self, Write};
use std::process::ExitCode;

/// EX_NOPERM; tells the application that the lock could not be proven.
const EXIT_REFUSED: u8 = 77;

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("script-host: {e}");
            ExitCode::from(74)
        }
    }
}

fn run() -> io::Result<ExitCode> {
    let extra_fds = fds::extra();
    let mut args = std::env::args().skip(1);
    let (mut seatbelt, mut nproc, mut keep_fds, mut basic, mut tz) = (false, false, false, false, true);
    for a in args.by_ref() {
        match a.as_str() {
            "--seatbelt" => seatbelt = true,
            "--no-children" => nproc = true,
            "--keep-fds" => keep_fds = true, // only to show the leak in the spike
            "--no-tz" => tz = false, // only to show the silent fall back to UTC
            "--basic-check" => basic = true, // only to compare variants in the spike
            _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, "unknown argument")),
        }
    }
    if !keep_fds {
        fds::close(&extra_fds);
    }

    let mut out = io::stdout().lock();
    let mut input = io::stdin().lock();

    // 1. Lock first, before anything from outside is read.
    if tz {
        lockdown::load_time_zone();
    }
    let mut locks: Vec<fn() -> Result<(), String>> = Vec::new();
    if nproc {
        locks.push(lockdown::forbid_new_processes);
    }
    if seatbelt {
        locks.push(lockdown::apply_seatbelt);
    }
    for lock in locks {
        if let Err(reason) = lock() {
            return refuse(&mut out, reason);
        }
    }

    // 2. Prove the lock. Any other first message is an error.
    let Some((Kind::Hello, payload)) = read_frame(&mut input)? else {
        return refuse(&mut out, "no Hello".into());
    };
    let hello: Hello = serde_json::from_slice(&payload)?;
    let check = if basic { selfcheck::verify } else { selfcheck::verify_strict };
    if let Err(reason) = check(&hello) {
        return refuse(&mut out, reason);
    }
    let ready = Ready {
        env_names: std::env::vars_os().map(|(k, _)| k.to_string_lossy().into_owned()).collect(),
        extra_fds,
        sandboxed: lockdown::is_sandboxed(),
        cwd: std::env::current_dir().map_or_else(|e| e.to_string(), |p| p.display().to_string()),
    };
    write_json(&mut out, Kind::Ready, &ready)?;

    // 3. Only now is work accepted.
    while let Some((kind, payload)) = read_frame(&mut input)? {
        match kind {
            Kind::Run => write_frame(&mut out, Kind::Done, work(payload).as_bytes())?,
            #[cfg(feature = "probes")]
            Kind::Probe => {
                let plan = serde_json::from_slice(&payload)?;
                write_json(&mut out, Kind::ProbeReport, &script_host::probes::run_all(&plan))?;
                let e = script_host::probes::exec_replace();
                writeln!(out, "exec failed: {e}")?;
                return Ok(ExitCode::SUCCESS);
            }
            _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected frame")),
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn refuse(out: &mut impl Write, reason: String) -> io::Result<ExitCode> {
    write_json(out, Kind::Refused, &Refused { reason })?;
    Ok(ExitCode::from(EXIT_REFUSED))
}

/// Placeholder for a script: ordinary work that must still function behind the lock.
fn work(payload: Vec<u8>) -> String {
    let job = std::thread::Builder::new().stack_size(8 << 20).spawn(move || {
        let block = vec![7u8; 256 << 20];
        let mut random = [0u8; 16];
        // SAFETY: valid buffer, below the limit of 256 bytes.
        let entropy = unsafe { libc::getentropy(random.as_mut_ptr().cast(), random.len()) } == 0;
        let clock = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).is_ok();
        let sum: u64 = block.iter().step_by(4096).map(|b| u64::from(*b)).sum();
        let caught = std::panic::catch_unwind(|| std::panic::resume_unwind(Box::new(()))).is_err();
        // January and July, so a zone with summer time would show both offsets.
        let zone = [1_767_225_600, 1_782_864_000].map(lockdown::utc_offset);
        format!("utc offsets {zone:?}; in {} bytes; memory {} random {entropy} clock {clock} panic caught {caught}", payload.len(), sum > 0)
    });
    match job.map(std::thread::JoinHandle::join) {
        Ok(Ok(text)) => text,
        Ok(Err(_)) => "thread panicked".into(),
        Err(e) => format!("no thread: {e}"),
    }
}
