//! Asks Windows itself whether a process is locked. The answer of the process alone is only its
//! word. The application has put the lock on, so this finds a version of Windows that took the
//! order and did something else.

use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr;

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Security::{
    EqualSid, GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation,
    TOKEN_APPCONTAINER_INFORMATION, TOKEN_GROUPS, TOKEN_INFORMATION_CLASS, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenAppContainerSid, TokenCapabilities, TokenIntegrityLevel, TokenIsAppContainer,
};
use windows_sys::Win32::System::JobObjects::IsProcessInJob;
use windows_sys::Win32::System::Threading::{
    GetProcessMitigationPolicy, OpenProcessToken, PROCESS_MITIGATION_POLICY,
    ProcessChildProcessPolicy, ProcessDynamicCodePolicy, ProcessSystemCallDisablePolicy,
};

use super::super::Program;
use super::pipe::owned;
use super::spawn::Helper;

/// `SECURITY_MANDATORY_LOW_RID`: below everything that belongs to the user.
const LOW: u32 = 0x1000;

/// The first part of the lock that is not there, or `None` when it is complete.
pub(in super::super) fn allowed(
    _kind: Program,
    helper: &Helper,
    _canary: &Path,
) -> Option<&'static str> {
    missing(helper).unwrap_or(Some("everything"))
}

fn missing(helper: &Helper) -> io::Result<Option<&'static str>> {
    let mut token = ptr::null_mut();
    // SAFETY: an open process and a valid place for the answer.
    if unsafe { OpenProcessToken(helper.process(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = owned(token)?;
    let ask = |what| information(token.as_raw_handle(), what);

    let is_container = ask(TokenIsAppContainer)?;
    if is_container.first().is_none_or(|word| *word as u32 == 0) {
        return Ok(Some("everything"));
    }
    let own = ask(TokenAppContainerSid)?;
    let permissions = ask(TokenCapabilities)?;
    let level = ask(TokenIntegrityLevel)?;
    // SAFETY: Windows filled each buffer with the structure that belongs to the question. The
    // identifiers in them point into the same buffer, which is still there.
    let (is_ours, count, level) = unsafe {
        let own = &*own.as_ptr().cast::<TOKEN_APPCONTAINER_INFORMATION>();
        let sid = own.TokenAppContainer;
        let label = &*level.as_ptr().cast::<TOKEN_MANDATORY_LABEL>();
        let last = u32::from(*GetSidSubAuthorityCount(label.Label.Sid)).saturating_sub(1);
        (
            !sid.is_null() && EqualSid(sid, helper.container().sid()) != 0,
            (*permissions.as_ptr().cast::<TOKEN_GROUPS>()).GroupCount,
            *GetSidSubAuthority(label.Label.Sid, last),
        )
    };
    let mut in_job = 0;
    // SAFETY: two open handles and a valid place for the answer.
    let asked = unsafe { IsProcessInJob(helper.process(), helper.job(), &mut in_job) };
    let found = [
        (!is_ours, "another container"),
        (count != 0, "a permission of the container"),
        (level > LOW, "writing files"),
        (
            asked == 0 || in_job == 0,
            "living on without the application",
        ),
        (!is_on(helper, ProcessSystemCallDisablePolicy), "windows"),
        (!is_on(helper, ProcessChildProcessPolicy), "other programs"),
        (!is_on(helper, ProcessDynamicCodePolicy), "new machine code"),
    ];
    Ok(found
        .iter()
        .find(|(is_missing, _)| *is_missing)
        .map(|(_, what)| *what))
}

/// The answer in words, because the structures have to start at such a place.
fn information(token: HANDLE, what: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<usize>> {
    let mut words = vec![0usize; 128];
    let mut bytes = 0;
    // SAFETY: the buffer is as long as said.
    let answered = unsafe {
        GetTokenInformation(
            token,
            what,
            words.as_mut_ptr().cast(),
            size_of_val(words.as_slice()) as u32,
            &mut bytes,
        )
    };
    match answered {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(words),
    }
}

/// The three policies that are asked for are one word each, with "forbidden" as its first bit.
fn is_on(helper: &Helper, policy: PROCESS_MITIGATION_POLICY) -> bool {
    let mut flags = 0u32;
    // SAFETY: the structure of these policies is one word of 32 bits.
    let answered = unsafe {
        GetProcessMitigationPolicy(
            helper.process(),
            policy,
            (&raw mut flags).cast(),
            size_of::<u32>(),
        )
    };
    answered != 0 && flags & 1 == 1
}
