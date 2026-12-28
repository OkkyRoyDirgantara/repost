//! The lock of a helper program and the proof of it (architecture section 7.3).
//!
//! On macOS a program puts the lock on itself before it reads a single byte from outside.
//! `script-host` and `web-host` share it; each has its own [`Rules`]. On Windows the application
//! starts `script-host` inside the lock, and the program only proves it, with [`lock`].
//!
//! There is no option, variable or feature that leaves out a step: a program that cannot prove
//! its lock must end.
#![cfg(any(target_os = "macos", windows))]
#![allow(unsafe_code)] // Calls of the system that the standard library does not have.

#[cfg(target_os = "macos")]
mod fds;
#[cfg(target_os = "macos")]
mod lockdown;
#[cfg(target_os = "macos")]
mod parent;
#[cfg(target_os = "macos")]
mod selfcheck;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
use std::ffi::CStr;
use std::io::Read;

use api_script_proto::frame::MAX_HANDSHAKE;
use api_script_proto::handshake::Hello;
#[cfg(target_os = "macos")]
use api_script_proto::handshake::Locked;
use api_script_proto::{Kind, read_frame};

#[cfg(windows)]
pub use windows::lock;

/// The first message, which must be this one.
fn read_hello(input: &mut impl Read) -> Result<Hello, String> {
    let first = read_frame(input, |_| MAX_HANDSHAKE).map_err(|e| format!("first message: {e}"))?;
    if first.kind != Kind::Hello {
        return Err(format!("first message: {:?} instead of Hello", first.kind));
    }
    serde_json::from_slice(&first.payload).map_err(|e| format!("first message: {e}"))
}

/// What a program must not be able to do.
#[cfg(target_os = "macos")]
pub struct Rules {
    /// In the language of `sandbox_init`. Files of the user, writing, the network, other
    /// programs and the memory of System V have to be closed in every profile: the proof tries
    /// them all.
    pub profile: &'static CStr,
    /// System services that the program must not reach.
    pub services: &'static [&'static CStr],
}

/// A program that has not locked itself yet, and has read nothing.
#[cfg(target_os = "macos")]
pub struct Gate {
    parent: parent::Parent,
    closed_files: usize,
}

#[cfg(target_os = "macos")]
impl Gate {
    /// Call it first in `main`, while there is only one thread. The time zone and the list of
    /// open files can only be read before the lock.
    pub fn open() -> Result<Self, String> {
        lockdown::load_time_zone();
        let left_open = fds::extra()?;
        fds::close(&left_open);
        if !fds::extra()?.is_empty() {
            return Err("a file of the application could not be closed".into());
        }
        Ok(Self {
            parent: parent::Parent::watch()?,
            closed_files: left_open.len(),
        })
    }

    /// Locks the program for good, reads the first message, and tries what the lock forbids.
    pub fn lock(self, rules: &Rules, input: &mut impl Read) -> Result<Locked, String> {
        lockdown::apply(rules.profile)?;
        lockdown::limit_resources()?;

        let hello = read_hello(input)?;
        let refused = selfcheck::prove(&hello, rules.services)?;

        self.parent.end_with_it()?;
        Ok(Locked {
            refused,
            closed_files: self.closed_files.try_into().unwrap_or(u32::MAX),
            variables: std::env::vars_os().count().try_into().unwrap_or(u32::MAX),
            utc_offset: lockdown::utc_offset(),
        })
    }
}
