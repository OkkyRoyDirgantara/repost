//! Starts a helper on Windows inside its lock, with nothing but its three pipes.
//!
//! Here the application puts the lock on, and not the helper itself: the process is born in a
//! container without permissions, and there is no moment in which it is outside.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::marker::PhantomData;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::os::windows::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::ptr;
use std::time::Duration;

use api_script_proto::{Frame, FrameError, Kind, read_frame, write_frame};
use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::Security::SECURITY_CAPABILITIES;
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DETACHED_PROCESS, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
    PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
    PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION, STARTF_USESTDHANDLES,
    STARTUPINFOEXW, STARTUPINFOW, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
};

use super::super::{ErrorOutput, Patience};
use super::container::Container;
use super::pipe::{self, Before, We, owned, pipe};
use super::wide;

/// Leaves out what Windows lets every container do, such as reading the settings of the user in
/// the registry and asking its name service.
const NOT_LIKE_EVERY_CONTAINER: u32 = 1;
const NO_OTHER_PROGRAMS: u32 = 1;

/// `PROCESS_CREATION_MITIGATION_POLICY_*` of winbase.h, all "always on". Without the first one
/// the process could reach windows, the clipboard and the screen, and the largest part of the
/// kernel that has had holes.
const MITIGATIONS: u64 = 1 << 28 // no calls to win32k
    | 1 << 8 // every library at another place, also the old ones
    | 1 << 12 // a damaged heap ends the process
    | 1 << 16 // memory at random places
    | 1 << 20 // from the whole range of 64 bits
    | 1 << 24 // a wrong handle ends the process
    | 1 << 32 // no libraries of keyboards and other extensions
    | 1 << 36 // no new machine code: the engine only interprets
    | 1 << 44 // only libraries of Microsoft
    | 1 << 48 // no fonts but those of the system
    | 1 << 52 // no libraries from the network
    | 1 << 56 // and none that a locked program wrote
    | 1 << 60; // those of the system first

/// What the system reports for a process that we ended.
const KILLED: u32 = 1;

/// A process of ours. Dropping it kills the process and waits for its end.
pub struct Helper {
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<ErrorOutput>,
    process: OwnedHandle,
    /// Windows ends the process when this handle is gone, also when the application crashed.
    job: OwnedHandle,
    container: Container,
    id: u32,
    ended: Option<ExitStatus>,
}

fn check(answer: windows_sys::core::BOOL) -> io::Result<()> {
    match answer {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// One process at most, and none that outlives the application.
fn job() -> io::Result<OwnedHandle> {
    // SAFETY: no attributes and no name.
    let job = owned(unsafe { CreateJobObjectW(ptr::null(), ptr::null()) })?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    // SAFETY: the structure that belongs to this kind of information, with its size.
    check(unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )
    })?;
    Ok(job)
}

/// The list of what a new process gets. It points to values of others, which `'a` keeps alive.
struct Attributes<'a> {
    /// In words, because the list has to start at such a place.
    memory: Vec<usize>,
    values: PhantomData<&'a ()>,
}

impl<'a> Attributes<'a> {
    fn new(count: u32) -> io::Result<Self> {
        let mut bytes = 0;
        // SAFETY: without a list this only says how large it is, as an error.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), count, 0, &mut bytes) };
        let mut memory = vec![0; bytes.div_ceil(size_of::<usize>())];
        // SAFETY: the memory is as large as Windows asked for.
        check(unsafe {
            InitializeProcThreadAttributeList(memory.as_mut_ptr().cast(), count, 0, &mut bytes)
        })?;
        Ok(Self {
            memory,
            values: PhantomData,
        })
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.memory.as_mut_ptr().cast()
    }

    /// `value` must be of the type that belongs to the attribute.
    fn set<T>(&mut self, attribute: u32, value: &'a T) -> io::Result<()> {
        // SAFETY: the list was initialised, and the value lives as long as the list.
        check(unsafe {
            UpdateProcThreadAttribute(
                self.list(),
                0,
                attribute as usize,
                ptr::from_ref(value).cast(),
                size_of::<T>(),
                ptr::null_mut(),
                ptr::null(),
            )
        })
    }
}

impl Drop for Attributes<'_> {
    fn drop(&mut self) {
        // SAFETY: `new` initialised it.
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

/// `C:\Windows`, from the system and not from a variable.
fn windows_folder() -> io::Result<Vec<u16>> {
    let mut path = vec![0; 261];
    // SAFETY: the buffer is as long as said.
    let len = unsafe { GetSystemWindowsDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    if len == 0 || len >= path.len() {
        return Err(io::Error::last_os_error());
    }
    path.truncate(len);
    Ok(path)
}

fn command_line(program: &Path, args: &[&OsStr]) -> io::Result<Vec<u16>> {
    let mut line = Vec::new();
    for part in std::iter::once(program.as_os_str()).chain(args.iter().copied()) {
        if !line.is_empty() {
            line.push(u16::from(b' '));
        }
        line.push(u16::from(b'"'));
        for unit in part.encode_wide() {
            if unit == 0 || unit == u16::from(b'"') {
                let text = "NUL or a quotation mark in an argument";
                return Err(io::Error::new(io::ErrorKind::InvalidInput, text));
            }
            line.push(unit);
        }
        line.push(u16::from(b'"'));
    }
    line.push(0);
    Ok(line)
}

impl Helper {
    /// The folder of Windows as working folder, no handles besides the three pipes, and two
    /// variables. Windows starts nothing in a container without `LOCALAPPDATA`, and makes the
    /// names of folders for it out of that. The real value has the name of the user in it.
    /// Without the proof of the lock, so nothing but [`super::super::start`] may use it.
    pub(in super::super) fn spawn(program: &Path, args: &[&OsStr]) -> io::Result<Self> {
        let (our_in, child_in) = pipe(We::Write)?;
        let (our_out, child_out) = pipe(We::Read)?;
        let (our_err, child_err) = pipe(We::ReadSlowly)?;
        let job = job()?;
        let container = Container::new()?;

        let handles: [HANDLE; 3] =
            [&child_in, &child_out, &child_err].map(AsRawHandle::as_raw_handle);
        let jobs: [HANDLE; 1] = [job.as_raw_handle()];
        let permissions = SECURITY_CAPABILITIES {
            AppContainerSid: container.sid(),
            ..SECURITY_CAPABILITIES::default()
        };
        let mut attributes = Attributes::new(6)?;
        attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles)?;
        attributes.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
        attributes.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &permissions)?;
        attributes.set(
            PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
            &NOT_LIKE_EVERY_CONTAINER,
        )?;
        attributes.set(
            PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY,
            &NO_OTHER_PROGRAMS,
        )?;
        attributes.set(PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, &MITIGATIONS)?;
        let start = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: size_of::<STARTUPINFOEXW>() as u32,
                dwFlags: STARTF_USESTDHANDLES,
                hStdInput: handles[0],
                hStdOutput: handles[1],
                hStdError: handles[2],
                ..STARTUPINFOW::default()
            },
            lpAttributeList: attributes.list(),
        };

        let mut folder = windows_folder()?;
        let mut variables = Vec::new();
        for name in ["LOCALAPPDATA=", "SystemRoot="] {
            variables.extend(name.encode_utf16());
            variables.extend(&folder);
            variables.push(0);
        }
        variables.push(0);
        folder.push(0);
        let mut line = command_line(program, args)?;
        let program = wide(program);
        let mut new = PROCESS_INFORMATION::default();
        // SAFETY: NUL-terminated texts, a block of variables with two of them at its end, and
        // the structure that the flag for the longer form announces. All live during the call.
        check(unsafe {
            CreateProcessW(
                program.as_ptr(),
                line.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                1,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | DETACHED_PROCESS,
                variables.as_ptr().cast(),
                folder.as_ptr(),
                (&raw const start).cast(),
                &mut new,
            )
        })?;
        let process = owned(new.hProcess)?;
        drop(owned(new.hThread)?);
        Ok(Self {
            stdin: Some(our_in),
            stdout: Some(our_out),
            stderr: Some(ErrorOutput::new(our_err)),
            process,
            job,
            container,
            id: new.dwProcessId,
            ended: None,
        })
    }

    pub fn id(&self) -> i32 {
        self.id.cast_signed()
    }

    pub(super) fn process(&self) -> HANDLE {
        self.process.as_raw_handle()
    }

    pub(super) fn job(&self) -> HANDLE {
        self.job.as_raw_handle()
    }

    pub(super) fn container(&self) -> &Container {
        &self.container
    }

    /// Takes away the last place where the process could write. Call it when it has started.
    pub(in super::super) fn forget_profile(&mut self) -> io::Result<()> {
        // A program that looks after the files of the computer can hold the new folder.
        for _ in 0..50 {
            if self.container.forget_profile().is_ok() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.container.forget_profile()
    }

    /// One frame of the output. The process can't be used any more after an error.
    pub(crate) fn read_frame_before(
        &mut self,
        patience: Patience,
        limit: usize,
    ) -> Result<Frame, FrameError> {
        match &self.stdout {
            Some(pipe) => read_frame(&mut Before { pipe, patience }, |_| limit),
            None => Err(FrameError::Eof),
        }
    }

    /// Whether there is something to read, or the end. Waits for it at most this long.
    pub(crate) fn has_output(&mut self, wait: Duration) -> io::Result<bool> {
        match &self.stdout {
            Some(pipe) => pipe::has_output(pipe, wait),
            None => Ok(true),
        }
    }

    /// An error when the process does not take the whole frame.
    pub(crate) fn write_frame_before(
        &mut self,
        patience: Patience,
        kind: Kind,
        payload: &[u8],
    ) -> io::Result<()> {
        match &self.stdin {
            Some(pipe) => write_frame(&mut Before { pipe, patience }, kind, payload),
            None => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.wait_at_most(0)
    }

    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        loop {
            if let Some(status) = self.wait_at_most(INFINITE)? {
                return Ok(status);
            }
        }
    }

    /// No-op once the process has ended.
    pub fn kill(&mut self) -> io::Result<()> {
        if self.try_wait()?.is_none() {
            // SAFETY: the handle is open, so it can't be another process. It fails when the
            // process has just ended by itself.
            unsafe { TerminateProcess(self.process(), KILLED) };
        }
        Ok(())
    }

    fn wait_at_most(&mut self, ms: u32) -> io::Result<Option<ExitStatus>> {
        if self.ended.is_some() {
            return Ok(self.ended);
        }
        // SAFETY: the handle is open.
        match unsafe { WaitForSingleObject(self.process(), ms) } {
            WAIT_OBJECT_0 => {}
            WAIT_TIMEOUT => return Ok(None),
            _ => return Err(io::Error::last_os_error()),
        }
        let mut code = 0;
        // SAFETY: an open handle and a valid place for the answer.
        check(unsafe { GetExitCodeProcess(self.process(), &mut code) })?;
        self.ended = Some(ExitStatus::from_raw(code));
        Ok(self.ended)
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.kill();
        let _ = self.wait();
    }
}
