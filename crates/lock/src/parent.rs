//! Ends this process together with the application, also while a script never ends.
//!
//! The end of the input pipe is not enough: when the application sent more than was read, the
//! reader waits for the script and would never see that the pipe is closed.

use std::io;

/// Registered before the lock, because it names another process.
pub struct Parent {
    queue: libc::c_int,
}

impl Parent {
    pub fn watch() -> Result<Self, String> {
        let gone = || "the application has ended".to_owned();
        // SAFETY: getppid and kqueue have no arguments and cannot break anything.
        let (parent, queue) = unsafe { (libc::getppid(), libc::kqueue()) };
        if queue == -1 {
            return Err(format!(
                "watching the application: {}",
                io::Error::last_os_error()
            ));
        }
        if parent <= 1 {
            return Err(gone());
        }
        let change = libc::kevent {
            ident: parent.unsigned_abs() as usize,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD | libc::EV_ONESHOT,
            fflags: libc::NOTE_EXIT,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        // SAFETY: one valid change, no room for events, no time limit needed.
        let rc =
            unsafe { libc::kevent(queue, &change, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
        if rc == -1 {
            let error = io::Error::last_os_error();
            return Err(match error.raw_os_error() {
                Some(libc::ESRCH) => gone(),
                _ => format!("watching the application: {error}"),
            });
        }
        // It may have ended just before, and its number may already belong to another program.
        // SAFETY: as above.
        if unsafe { libc::getppid() } != parent {
            return Err(gone());
        }
        Ok(Self { queue })
    }

    /// Starts the thread that waits for the end of the application.
    pub fn end_with_it(self) -> Result<(), String> {
        let wait = move || {
            loop {
                // SAFETY: an all-zero event is valid, and there is room for exactly one.
                let n = unsafe {
                    let mut event: libc::kevent = std::mem::zeroed();
                    libc::kevent(
                        self.queue,
                        std::ptr::null(),
                        0,
                        &mut event,
                        1,
                        std::ptr::null(),
                    )
                };
                let interrupted =
                    n == -1 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted;
                if !interrupted {
                    // No clean-up: the other threads may be busy and nobody reads the output.
                    // SAFETY: ends the process at once.
                    unsafe { libc::_exit(0) };
                }
            }
        };
        std::thread::Builder::new()
            .name("parent".into())
            .stack_size(64 << 10)
            .spawn(wait)
            .map(|_| ())
            .map_err(|e| format!("watching the application: {e}"))
    }
}
