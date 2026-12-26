//! Starts a helper on macOS with nothing but its three pipes.
//!
//! `std::process::Command` is not enough: on macOS it leaves every descriptor without
//! close-on-exec open in the child, and a sandboxed child may read a descriptor it inherits.
//! `POSIX_SPAWN_CLOEXEC_DEFAULT` closes everything except what is listed here.

use super::{ErrorOutput, Patience};
use api_script_proto::{Frame, FrameError, Kind, read_frame, write_frame};
use std::ffi::{CString, OsStr};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::ptr;
use std::time::Duration;

/// How often a wait looks whether somebody has lost interest.
const SLICE: Duration = Duration::from_millis(20);

/// A process of ours. Dropping it kills the process and waits for its end.
pub struct Helper {
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<ErrorOutput>,
    pid: libc::pid_t,
    reaped: Option<ExitStatus>,
}

fn check(rc: libc::c_int) -> io::Result<()> {
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(rc))
    }
}

/// (read end, write end), both close-on-exec.
fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: `fds` has room for two descriptors.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both descriptors were just created and belong to us.
    let pair = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    for fd in fds {
        // SAFETY: valid descriptor.
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(pair)
}

/// Frees the spawn attributes and file actions on every path.
struct SpawnState {
    attr: libc::posix_spawnattr_t,
    actions: libc::posix_spawn_file_actions_t,
}

impl Drop for SpawnState {
    fn drop(&mut self) {
        // SAFETY: both were initialised in `spawn`.
        unsafe {
            libc::posix_spawnattr_destroy(&mut self.attr);
            libc::posix_spawn_file_actions_destroy(&mut self.actions);
        }
    }
}

unsafe extern "C" {
    fn posix_spawn_file_actions_addchdir_np(
        actions: *mut libc::posix_spawn_file_actions_t,
        path: *const libc::c_char,
    ) -> libc::c_int;
}

impl Helper {
    /// Empty environment, working folder `/`, no descriptors besides 0, 1 and 2.
    /// Without the proof of the lock, so nothing but [`super::start`] may use it.
    pub(super) fn spawn(program: &Path, args: &[&OsStr]) -> io::Result<Self> {
        let nul = |_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in argument");
        let prog = CString::new(program.as_os_str().as_bytes()).map_err(nul)?;
        let mut argv_owned = vec![prog.clone()];
        for a in args {
            argv_owned.push(CString::new(a.as_bytes()).map_err(nul)?);
        }
        let mut argv: Vec<*mut libc::c_char> =
            argv_owned.iter().map(|a| a.as_ptr().cast_mut()).collect();
        argv.push(ptr::null_mut());
        let envp: [*mut libc::c_char; 1] = [ptr::null_mut()];

        let (child_in, our_in) = pipe()?;
        let (our_out, child_out) = pipe()?;
        let (our_err, child_err) = pipe()?;

        let mut pid = 0;
        // SAFETY: plain C calls; every pointer outlives the call that uses it.
        unsafe {
            let mut attr = ptr::null_mut();
            check(libc::posix_spawnattr_init(&mut attr))?;
            let mut actions = ptr::null_mut();
            if let Err(e) = check(libc::posix_spawn_file_actions_init(&mut actions)) {
                libc::posix_spawnattr_destroy(&mut attr);
                return Err(e);
            }
            let mut st = SpawnState { attr, actions };
            // Default signal handling and an empty mask, whatever the application uses itself.
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            check(libc::posix_spawnattr_setsigmask(&mut st.attr, &set))?;
            libc::sigfillset(&mut set);
            check(libc::posix_spawnattr_setsigdefault(&mut st.attr, &set))?;
            let flags = libc::POSIX_SPAWN_CLOEXEC_DEFAULT
                | libc::POSIX_SPAWN_SETSIGMASK
                | libc::POSIX_SPAWN_SETSIGDEF;
            check(libc::posix_spawnattr_setflags(
                &mut st.attr,
                flags as libc::c_short,
            ))?;
            for (fd, target) in [(&child_in, 0), (&child_out, 1), (&child_err, 2)] {
                check(libc::posix_spawn_file_actions_adddup2(
                    &mut st.actions,
                    fd.as_raw_fd(),
                    target,
                ))?;
            }
            check(posix_spawn_file_actions_addchdir_np(
                &mut st.actions,
                c"/".as_ptr(),
            ))?;
            check(libc::posix_spawn(
                &mut pid,
                prog.as_ptr(),
                &st.actions,
                &st.attr,
                argv.as_ptr(),
                envp.as_ptr(),
            ))?;
        }
        Ok(Self {
            stdin: Some(our_in.into()),
            stdout: Some(our_out.into()),
            stderr: Some(ErrorOutput::new(our_err.into())),
            pid,
            reaped: None,
        })
    }

    pub fn id(&self) -> i32 {
        self.pid
    }

    /// One frame of the output. The process can't be used any more after an error.
    pub(crate) fn read_frame_before(
        &mut self,
        patience: Patience,
        limit: usize,
    ) -> Result<Frame, FrameError> {
        match &mut self.stdout {
            Some(pipe) => read_frame(&mut Before { pipe, patience }, |_| limit),
            None => Err(FrameError::Eof),
        }
    }

    /// Whether there is something to read, or the end. Waits for it at most this long.
    pub(crate) fn has_output(&mut self, wait: Duration) -> io::Result<bool> {
        let Some(pipe) = &self.stdout else {
            return Ok(true);
        };
        let mut poll = libc::pollfd {
            fd: pipe.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = i32::try_from(wait.as_millis()).unwrap_or(i32::MAX);
        // SAFETY: one valid entry, and the file stays open during the call.
        match unsafe { libc::poll(&mut poll, 1, ms) } {
            -1 => {
                let error = io::Error::last_os_error();
                match error.kind() {
                    io::ErrorKind::Interrupted => Ok(false),
                    _ => Err(error),
                }
            }
            ready => Ok(ready > 0),
        }
    }

    /// An error when the process does not take the whole frame.
    pub(crate) fn write_frame_before(
        &mut self,
        patience: Patience,
        kind: Kind,
        payload: &[u8],
    ) -> io::Result<()> {
        match &mut self.stdin {
            Some(pipe) => write_frame(&mut Before { pipe, patience }, kind, payload),
            None => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.wait_flags(libc::WNOHANG)
    }

    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        loop {
            if let Some(s) = self.wait_flags(0)? {
                return Ok(s);
            }
        }
    }

    /// No-op once the process was reaped, so a reused pid is never hit.
    pub fn kill(&mut self) -> io::Result<()> {
        if self.try_wait()?.is_none() {
            // SAFETY: our own child, not reaped yet.
            unsafe { libc::kill(self.pid, libc::SIGKILL) };
        }
        Ok(())
    }

    fn wait_flags(&mut self, flags: libc::c_int) -> io::Result<Option<ExitStatus>> {
        if self.reaped.is_some() {
            return Ok(self.reaped);
        }
        let mut status = 0;
        // SAFETY: valid out pointer, our own child.
        match unsafe { libc::waitpid(self.pid, &mut status, flags) } {
            0 => Ok(None),
            -1 => {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    Ok(None)
                } else {
                    Err(e)
                }
            }
            _ => {
                self.reaped = Some(ExitStatus::from_raw(status));
                Ok(self.reaped)
            }
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.kill();
        let _ = self.wait();
    }
}

/// Reads from or writes to a pipe, but only while there is patience.
struct Before<'a> {
    pipe: &'a mut File,
    patience: Patience<'a>,
}

impl Before<'_> {
    fn wait_for(&self, events: libc::c_short) -> io::Result<()> {
        loop {
            // Asked every time, because a process that never stops writing is always ready.
            let slice = self.patience.left()?.min(SLICE);
            // Rounded up, so that the last part of a millisecond does not end in a busy loop.
            let ms = i32::try_from(slice.as_millis() + 1).unwrap_or(i32::MAX);
            let mut poll = libc::pollfd {
                fd: self.pipe.as_raw_fd(),
                events,
                revents: 0,
            };
            // SAFETY: one valid entry, and the file stays open during the call.
            match unsafe { libc::poll(&mut poll, 1, ms) } {
                0 => {}
                -1 => return Err(io::Error::last_os_error()),
                _ => return Ok(()),
            }
        }
    }
}

impl Read for Before<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.wait_for(libc::POLLIN)?;
        self.pipe.read(buf)
    }
}

impl Write for Before<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.wait_for(libc::POLLOUT)?;
        // There is room for this much at least, so the call does not wait.
        self.pipe.write(&buf[..buf.len().min(libc::PIPE_BUF)])
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::process::ExitStatusExt;
    use std::time::Instant;

    fn output(program: &str, args: &[&str]) -> String {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        let mut h = Helper::spawn(Path::new(program), &args).unwrap();
        drop(h.stdin.take());
        let mut s = String::new();
        h.stdout.take().unwrap().read_to_string(&mut s).unwrap();
        assert!(h.wait().unwrap().success());
        s
    }

    #[test]
    fn starts_with_nothing() {
        // SAFETY: a descriptor without close-on-exec, as a C library might leave behind.
        // The high number keeps it apart from the ones that `ls` opens itself.
        let fd = unsafe { libc::fcntl(0, libc::F_DUPFD, 77) };
        assert_eq!(fd, 77);
        let std_child = std::process::Command::new("/bin/ls")
            .arg("/dev/fd")
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&std_child.stdout)
                .lines()
                .any(|l| l == "77")
        );
        assert!(!output("/bin/ls", &["/dev/fd"]).lines().any(|l| l == "77"));
        // SAFETY: opened above.
        unsafe { libc::close(fd) };
        assert_eq!(output("/usr/bin/env", &[]), "");
        assert_eq!(output("/bin/pwd", &[]).trim(), "/");
    }

    /// Every read finds something, and a frame that never ends stays below its limit.
    #[test]
    fn a_flood_does_not_stop_the_clock() {
        for script in [
            "while :; do printf '\\001\\000\\000\\000C?'; done",
            "printf '\\000\\000\\000\\001C'; while :; do printf 0123456789; done",
        ] {
            let args = ["-c", script].map(OsStr::new);
            let mut h = Helper::spawn(Path::new("/bin/sh"), &args).unwrap();
            let start = Instant::now();
            let patience = Patience::until(start + Duration::from_millis(300));
            let error = loop {
                if let Err(error) = h.read_frame_before(patience, usize::MAX) {
                    break error;
                }
                assert!(start.elapsed() < Duration::from_secs(5));
            };
            assert!(matches!(error, FrameError::Io(e) if e.kind() == io::ErrorKind::TimedOut));
            assert!(start.elapsed() < Duration::from_secs(2));
        }
    }

    #[test]
    fn a_wait_can_be_given_up() {
        let mut h = Helper::spawn(Path::new("/bin/cat"), &[]).unwrap();
        let start = Instant::now();
        let patience = Patience {
            until: start + Duration::from_secs(20),
            lost: &|| start.elapsed() > Duration::from_millis(100),
        };
        assert!(h.read_frame_before(patience, 10).is_err());
        // The pipe is full after some KB, and `cat` waits for somebody who reads.
        let start = Instant::now();
        let patience = Patience {
            until: start + Duration::from_secs(20),
            lost: &|| start.elapsed() > Duration::from_millis(100),
        };
        let sent = h.write_frame_before(patience, Kind::Tool, &vec![0; 1 << 20]);
        assert!(sent.is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn pipes_and_kill() {
        let mut h = Helper::spawn(Path::new("/bin/cat"), &[]).unwrap();
        h.stdin.as_mut().unwrap().write_all(b"abc").unwrap();
        let mut b = [0; 3];
        h.stdout.as_mut().unwrap().read_exact(&mut b).unwrap();
        assert_eq!(&b, b"abc");
        assert!(h.try_wait().unwrap().is_none());
        h.kill().unwrap();
        assert_eq!(h.wait().unwrap().signal(), Some(libc::SIGKILL));
        assert!(Helper::spawn(Path::new("/no/such/program"), &[]).is_err());
    }
}
