//! The lock itself, and what has to be done just before it.
//!
//! Apple marks `sandbox_init` as deprecated. It fails when the process is already in a sandbox,
//! so it cannot be combined with the App Sandbox (architecture section 7.3).

use std::ffi::{CStr, c_char, c_int};
use std::{io, ptr};

#[link(name = "sandbox")]
unsafe extern "C" {
    fn sandbox_init(profile: *const c_char, flags: u64, errorbuf: *mut *mut c_char) -> c_int;
    fn sandbox_free_error(errorbuf: *mut c_char);
}

pub fn apply(profile: &CStr) -> Result<(), String> {
    let mut err: *mut c_char = ptr::null_mut();
    // SAFETY: the profile is NUL-terminated and `err` is a valid out pointer.
    let rc = unsafe { sandbox_init(profile.as_ptr(), 0, &mut err) };
    if rc == 0 {
        return Ok(());
    }
    if err.is_null() {
        return Err(format!("the lock failed: {}", io::Error::last_os_error()));
    }
    // SAFETY: a non-null error buffer is a NUL-terminated string that we must free.
    let text = unsafe { CStr::from_ptr(err) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: came from sandbox_init and is not used again.
    unsafe { sandbox_free_error(err) };
    Err(format!("the lock failed: {text}"))
}

/// A second line behind the lock: no bytes written to files, and no memory dump of a crash,
/// because it would hold the data of the script. Hard limits cannot be raised again.
pub fn limit_resources() -> Result<(), String> {
    let zero = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    for what in [libc::RLIMIT_FSIZE, libc::RLIMIT_CORE] {
        // SAFETY: valid pointer to a complete struct.
        if unsafe { libc::setrlimit(what, &zero) } != 0 {
            return Err(format!("resource limits: {}", io::Error::last_os_error()));
        }
    }
    Ok(())
}

/// Lets libc read the zone file while it still may. Without this, `localtime` behind the lock
/// finds no zone and answers UTC without any error.
pub fn load_time_zone() {
    unsafe extern "C" {
        fn tzset();
    }
    // SAFETY: no other thread exists yet, so nobody reads the environment at the same time.
    unsafe { tzset() };
    let _ = utc_offset();
}

/// Offset of local time from UTC in seconds, now, as JavaScript's `Date` would see it.
pub fn utc_offset() -> i64 {
    // SAFETY: a zeroed `tm` is valid and both pointers live for the call.
    unsafe {
        let now = libc::time(ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff
    }
}
