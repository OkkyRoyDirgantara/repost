//! An AppContainer without a single permission, made for one process and removed after its start.

use std::io;
use std::ptr;

use windows_sys::Win32::Foundation::ERROR_INVALID_NAME;
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeleteAppContainerProfile,
};
use windows_sys::Win32::Security::{FreeSid, PSID};

use super::wide;

/// Every process gets a container of its own, so none can find anything that another one left.
pub struct Container {
    name: Vec<u16>,
    sid: PSID,
    has_profile: bool,
}

// SAFETY: the identifier is memory that nobody changes until `drop` frees it.
unsafe impl Send for Container {}
// SAFETY: the same.
unsafe impl Sync for Container {}

/// The functions answer with a code of COM. Those that come from Windows itself have the usual
/// number inside.
fn check(code: i32) -> io::Result<()> {
    const FROM_WIN32: u32 = 0x8007_0000;
    match code.cast_unsigned() {
        _ if code >= 0 => Ok(()),
        code if code & 0xffff_0000 == FROM_WIN32 => {
            Err(io::Error::from_raw_os_error((code & 0xffff).cast_signed()))
        }
        code => Err(io::Error::other(format!("error {code:#010x}"))),
    }
}

impl Container {
    pub fn new() -> io::Result<Self> {
        let name = format!(
            "{}.script-{}",
            api_core::app::APP_NAME.to_lowercase(),
            crate::uuid().replace('-', "")
        );
        // Windows takes at most 64 characters.
        if name.len() > 64 {
            return Err(io::Error::from_raw_os_error(
                ERROR_INVALID_NAME.cast_signed(),
            ));
        }
        let name = wide(&name);
        let mut sid = ptr::null_mut();
        // SAFETY: NUL-terminated names, no permissions, and a valid place for the answer.
        check(unsafe {
            CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                ptr::null(),
                0,
                &mut sid,
            )
        })?;
        Ok(Self {
            name,
            sid,
            has_profile: true,
        })
    }

    pub fn sid(&self) -> PSID {
        self.sid
    }

    /// Windows gives each container a folder and a part of the registry, the only places where
    /// its process could write. It needs neither, and the container itself stays without them.
    pub fn forget_profile(&mut self) -> io::Result<()> {
        if self.has_profile {
            // SAFETY: the NUL-terminated name of the profile that `new` made.
            check(unsafe { DeleteAppContainerProfile(self.name.as_ptr()) })?;
            self.has_profile = false;
        }
        Ok(())
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        let _ = self.forget_profile();
        // SAFETY: `new` got it from Windows, and nobody uses it any more.
        unsafe { FreeSid(self.sid) };
    }
}
