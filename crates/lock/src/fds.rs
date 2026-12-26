//! Descriptors that were left open by whoever started us.

use std::fs;

/// Descriptors above 2 that are open right now. Call it before the lock: afterwards the folder
/// cannot be read any more.
pub fn extra() -> Result<Vec<i32>, String> {
    let list = fs::read_dir("/dev/fd").map_err(|e| format!("open files: {e}"))?;
    let numbers = list
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .filter(|fd| *fd > 2);
    let numbers: Vec<i32> = numbers.collect();
    // The folder itself was open while it was read. It is closed now, and so is not counted.
    Ok(numbers.into_iter().filter(|fd| is_open(*fd)).collect())
}

fn is_open(fd: i32) -> bool {
    // SAFETY: F_GETFD only reads the descriptor table.
    unsafe { libc::fcntl(fd, libc::F_GETFD) != -1 }
}

/// Second line of defence; the application must already have started us without them.
pub fn close(list: &[i32]) {
    for fd in list {
        // SAFETY: nothing in this process owns these descriptors yet.
        unsafe { libc::close(*fd) };
    }
}
