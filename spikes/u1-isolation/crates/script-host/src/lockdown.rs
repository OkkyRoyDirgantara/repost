//! Locks that the host puts on itself, before it reads a single byte from the application.
//!
//! `sandbox_init` is marked deprecated, although large browsers rely on the same mechanism
//! (general knowledge, not checked in this spike). It fails if the process already runs in App Sandbox, so it is an alternative to the
//! entitlement and cannot be stacked on top of it.

use std::ffi::{CStr, c_char, c_int};
use std::ptr;

/// Nothing is allowed except work on memory and on descriptors that are already open.
/// `hw.*` is needed by the Rust runtime (page size) when it starts a thread. The rest of
/// sysctl stays closed: `KERN_PROCARGS2` shows the environment of every program of this user.
const PROFILE: &CStr = c"(version 1)
(deny default)
(deny process-info*)
(allow process-info* (target self))
(allow signal (target self))
(allow sysctl-read (sysctl-name-prefix \"hw.\"))
";

#[link(name = "sandbox")]
unsafe extern "C" {
    fn sandbox_init(profile: *const c_char, flags: u64, errorbuf: *mut *mut c_char) -> c_int;
    fn sandbox_free_error(errorbuf: *mut c_char);
}

pub fn apply_seatbelt() -> Result<(), String> {
    let mut err: *mut c_char = ptr::null_mut();
    // SAFETY: the profile is NUL-terminated and `err` is a valid out pointer.
    let rc = unsafe { sandbox_init(PROFILE.as_ptr(), 0, &mut err) };
    if rc == 0 {
        return Ok(());
    }
    if err.is_null() {
        return Err(format!("sandbox_init failed: {}", std::io::Error::last_os_error()));
    }
    // SAFETY: a non-null error buffer is a NUL-terminated string that we must free.
    let text = unsafe { CStr::from_ptr(err) }.to_string_lossy().into_owned();
    unsafe { sandbox_free_error(err) };
    Err(format!("sandbox_init failed: {text}"))
}

/// No new processes. A hard limit cannot be raised again without root.
pub fn forbid_new_processes() -> Result<(), String> {
    let zero = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: valid pointer to a complete struct.
    if unsafe { libc::setrlimit(libc::RLIMIT_NPROC, &zero) } != 0 {
        return Err(format!("setrlimit failed: {}", std::io::Error::last_os_error()));
    }
    Ok(())
}

/// Offset from UTC in seconds at `when` (Unix time), as JavaScript's `Date` would see it.
pub fn utc_offset(when: libc::time_t) -> Option<i64> {
    // SAFETY: a zeroed `tm` is valid and both pointers live for the call.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        (!libc::localtime_r(&when, &mut tm).is_null()).then_some(tm.tm_gmtoff)
    }
}

/// Lets libc read the zone file while it still may. Without this, `localtime` behind the lock
/// finds no zone and answers UTC without any error.
pub fn load_time_zone() {
    unsafe extern "C" {
        fn tzset();
    }
    // SAFETY: no other thread exists yet, so nobody reads the environment at the same time.
    unsafe { tzset() };
    let _ = utc_offset(0);
}

/// Whether the system says this process is sandboxed. Information only.
pub fn is_sandboxed() -> bool {
    type Check = unsafe extern "C" fn(libc::pid_t, *const c_char, c_int) -> c_int;
    // SAFETY: looks up a symbol of libSystem; it is private, so it may be missing.
    let sym = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"sandbox_check".as_ptr()) };
    if sym.is_null() {
        return false;
    }
    // SAFETY: known C signature; a null operation asks only "is it sandboxed".
    unsafe { std::mem::transmute::<*mut libc::c_void, Check>(sym)(libc::getpid(), ptr::null(), 0) != 0 }
}
