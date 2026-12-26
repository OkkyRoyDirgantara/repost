//! The lock of the window process: `sandbox_init`, as in `script-host`, but with what WebKit needs.
use std::ffi::{CStr, CString, c_char, c_int};
use std::ptr;

#[link(name = "sandbox")]
unsafe extern "C" {
    fn sandbox_init(profile: *const c_char, flags: u64, errorbuf: *mut *mut c_char) -> c_int;
    fn sandbox_free_error(errorbuf: *mut c_char);
}

fn quoted(path: &str) -> String {
    format!("\"{}\"", path.replace('\\', "\\\\").replace('"', "\\\""))
}

/// `extra` is added at the end, for trying rules.
pub fn apply(folder: &str, own: &str, extra: &str) -> Result<(), String> {
    let (folder, own) = (quoted(folder), quoted(own));
    let profile = format!(
        "(version 1)
(allow default)
(deny network*)
(deny process-exec*)
(deny process-fork)
(deny file-write*)
(allow file-write* (subpath {folder}) (literal \"/dev/null\"))
(deny file-read* (subpath \"/Users\") (subpath \"/Volumes\") (subpath \"/private/tmp\") (subpath \"/Applications\"))
(allow file-read* (subpath {folder}) (literal {own}))
{extra}
"
    );
    let profile = CString::new(profile).map_err(|error| error.to_string())?;
    let mut err: *mut c_char = ptr::null_mut();
    // SAFETY: the profile is NUL-terminated and `err` is a valid out pointer.
    if unsafe { sandbox_init(profile.as_ptr(), 0, &mut err) } == 0 {
        return Ok(());
    }
    if err.is_null() {
        return Err("no reason".into());
    }
    // SAFETY: a non-null error buffer is a NUL-terminated string that we must free.
    let text = unsafe { CStr::from_ptr(err) }.to_string_lossy().into_owned();
    // SAFETY: came from sandbox_init and is not used again.
    unsafe { sandbox_free_error(err) };
    Err(text)
}
