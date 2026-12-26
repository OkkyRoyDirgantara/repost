//! Descriptors that were left open by whoever started us.

/// Descriptors above 2 that are open right now. Call before anything else opens files.
pub fn extra() -> Vec<i32> {
    (3..4096)
        // SAFETY: F_GETFD only reads the descriptor table.
        .filter(|fd| unsafe { libc::fcntl(*fd, libc::F_GETFD) } != -1)
        .collect()
}

/// Second line of defence; the application must already have started us without them.
pub fn close(list: &[i32]) {
    for fd in list {
        // SAFETY: nothing in this process owns these descriptors yet.
        unsafe { libc::close(*fd) };
    }
}
