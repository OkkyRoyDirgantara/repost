//! The start on Windows, and the lock that goes with it (architecture section 7.3).

mod container;
pub(super) mod kernel;
mod pipe;
pub(super) mod spawn;

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

/// Text for a function of Windows. What is in it has no NUL.
fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}
