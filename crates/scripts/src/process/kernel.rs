//! Asks macOS itself whether a process is locked. The answer of the process alone is only its
//! word: a wrong program in the place of ours could send the same bytes.
//!
//! `sandbox_check` is not documented by Apple, but it is part of libSystem, and WebKit and
//! Chromium build on it. A process can't leave its lock, so an answer stays true.

use std::ffi::{CStr, CString, c_char, c_int};
use std::path::Path;

use super::{Helper, Program};

unsafe extern "C" {
    fn sandbox_check(pid: libc::pid_t, operation: *const c_char, filter: c_int, ...) -> c_int;
}

const NO_FILTER: c_int = 0;
const PATH: c_int = 1;
/// Without an entry in the log of the system for each question.
const NO_REPORT: c_int = 0x4000_0000;
const DENIED: c_int = 1;

/// The parts of the lock without which nothing is given to a window. It has to read fonts and
/// talk to services of the system.
const OF_WINDOW: [&CStr; 4] = [
    c"file-write*",
    c"network*",
    c"process-exec*",
    c"process-fork",
];

/// The same for scripts.
const EVERYTHING: [&CStr; 6] = [
    c"file-read*",
    c"file-write*",
    c"network*",
    c"process-exec*",
    c"process-fork",
    c"mach-lookup",
];

/// The first thing that the process may still do, or `None` when it is locked. Our own process
/// is never locked, so a wrong question would be found by the tests.
pub(super) fn allowed(kind: Program, helper: &Helper, canary: &Path) -> Option<&'static str> {
    let pid = helper.id();
    // SAFETY: NUL-terminated names that live during the call. The filters that are used take no
    // argument (`NO_FILTER`) or one path.
    unsafe {
        if sandbox_check(pid, std::ptr::null(), NO_FILTER) != DENIED {
            return Some("everything");
        }
        let path = canary.to_str().and_then(|path| CString::new(path).ok());
        let Some(path) = path else {
            return Some("an unknown file");
        };
        for what in [c"file-read*", c"file-write*"] {
            if sandbox_check(pid, what.as_ptr(), PATH | NO_REPORT, path.as_ptr()) != DENIED {
                return what.to_str().ok();
            }
        }
        let whole = match kind {
            Program::ScriptHost => &EVERYTHING[..],
            Program::WebHost => &OF_WINDOW[..],
        };
        whole
            .iter()
            .find(|what| sandbox_check(pid, what.as_ptr(), NO_FILTER | NO_REPORT) != DENIED)
            .and_then(|what| what.to_str().ok())
    }
}
