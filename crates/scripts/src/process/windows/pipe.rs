//! The pipes of a process on Windows. At our end one can wait with a time limit, and the runtime
//! can use it, which is not so with the pipes of `CreatePipe`.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_BROKEN_PIPE, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, OPEN_EXISTING,
    PIPE_ACCESS_INBOUND, PIPE_ACCESS_OUTBOUND, ReadFile, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    PeekNamedPipe,
};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use super::super::Patience;
use super::wide;

/// What a pipe holds at most.
const SIZE: u32 = 64 << 10;

/// How often a wait looks whether somebody has lost interest.
const SLICE: Duration = Duration::from_millis(20);

pub fn code(error: u32) -> Option<i32> {
    Some(error.cast_signed())
}

/// The handle, or what went wrong.
pub fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new handle that belongs to nobody else: all callers have just made it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum We {
    Read,
    /// Without a time limit: only a thread that waits for the end uses it.
    ReadSlowly,
    Write,
}

/// Our end, and the one that the new process inherits.
pub fn pipe(we: We) -> io::Result<(File, OwnedHandle)> {
    // Nobody can guess the name, and there is room for one visitor, which is us.
    let name = wide(format!(r"\\.\pipe\script-{}", crate::uuid()));
    let (ours, theirs) = match we {
        We::Read => (PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED, GENERIC_WRITE),
        We::ReadSlowly => (PIPE_ACCESS_INBOUND, GENERIC_WRITE),
        We::Write => (PIPE_ACCESS_OUTBOUND | FILE_FLAG_OVERLAPPED, GENERIC_READ),
    };
    // SAFETY: a NUL-terminated name, and the default rules for who may open it.
    let ours = owned(unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            ours | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            SIZE,
            SIZE,
            0,
            ptr::null(),
        )
    })?;
    let inherited = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: 1,
    };
    // SAFETY: a NUL-terminated name and complete attributes that live during the call.
    let theirs = owned(unsafe {
        CreateFileW(
            name.as_ptr(),
            theirs,
            0,
            &inherited,
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        )
    })?;
    Ok((ours.into(), theirs))
}

/// Whether there is something to read, or the end. Waits for it at most this long.
pub fn has_output(pipe: &File, wait: Duration) -> io::Result<bool> {
    let until = Instant::now() + wait;
    loop {
        let mut bytes = 0;
        // SAFETY: an open pipe, no buffer, and one valid place for an answer.
        let answered = unsafe {
            PeekNamedPipe(
                pipe.as_raw_handle(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                &mut bytes,
                ptr::null_mut(),
            )
        };
        if answered == 0 {
            let error = io::Error::last_os_error();
            return match error.raw_os_error() == code(ERROR_BROKEN_PIPE) {
                true => Ok(true),
                false => Err(error),
            };
        }
        if bytes > 0 || Instant::now() >= until {
            return Ok(bytes > 0);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Reads from or writes to a pipe, but only while there is patience.
pub struct Before<'a> {
    pub pipe: &'a File,
    pub patience: Patience<'a>,
}

impl Before<'_> {
    /// Starts something that Windows does by itself, and waits for its end.
    fn wait_for(
        &self,
        start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> windows_sys::core::BOOL,
    ) -> io::Result<usize> {
        // Asked every time, because a process that never stops writing is always ready.
        self.patience.left()?;
        // SAFETY: no name and no attributes.
        let event = owned(unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) })?;
        let pipe = self.pipe.as_raw_handle();
        let mut state = OVERLAPPED {
            hEvent: event.as_raw_handle(),
            ..OVERLAPPED::default()
        };
        if start(pipe, &mut state) == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != code(ERROR_IO_PENDING) {
                return Err(error);
            }
        }
        // From here on Windows may write to `state` and to the buffer of the caller, so nothing
        // returns before it is done with them.
        let given_up = loop {
            let slice = match self.patience.left() {
                Ok(left) => left.min(SLICE),
                Err(error) => break Some(error),
            };
            // SAFETY: the event is open.
            match unsafe {
                WaitForSingleObject(event.as_raw_handle(), slice.as_millis() as u32 + 1)
            } {
                WAIT_OBJECT_0 => break None,
                WAIT_TIMEOUT => {}
                _ => break Some(io::Error::last_os_error()),
            }
        };
        let mut bytes = 0;
        // SAFETY: the pipe is open and `state` is the one that was used to start.
        let done = unsafe {
            if given_up.is_some() {
                CancelIoEx(pipe, &state);
            }
            GetOverlappedResult(pipe, &state, &mut bytes, 1)
        };
        match given_up {
            // What came through at the last moment counts. The next call gives up.
            _ if done != 0 => Ok(bytes as usize),
            Some(error) => Err(error),
            None => Err(io::Error::last_os_error()),
        }
    }
}

impl Read for Before<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        // SAFETY: the buffer is as long as said, and `wait_for` returns when Windows has done.
        let read = self.wait_for(|pipe, state| unsafe {
            ReadFile(pipe, buf.as_mut_ptr(), len, ptr::null_mut(), state)
        });
        match read {
            // The other end is closed.
            Err(error) if error.raw_os_error() == code(ERROR_BROKEN_PIPE) => Ok(0),
            other => other,
        }
    }
}

impl Write for Before<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX).min(SIZE);
        // SAFETY: as for reading.
        self.wait_for(|pipe, state| unsafe {
            WriteFile(pipe, buf.as_ptr(), len, ptr::null_mut(), state)
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
