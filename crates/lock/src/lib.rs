//! The lock that a helper program puts on itself before it reads a single byte from outside, and
//! the proof of it (architecture section 7.3). `script-host` and `web-host` share it; each has
//! its own [`Rules`].
//!
//! There is no option, variable or feature that leaves out a step: a program that cannot prove
//! its lock must end.
#![cfg(target_os = "macos")]
#![allow(unsafe_code)] // Calls of the system that the standard library does not have.

mod fds;
mod lockdown;
mod parent;
mod selfcheck;

use std::ffi::CStr;
use std::io::Read;

use api_script_proto::frame::MAX_HANDSHAKE;
use api_script_proto::handshake::{Hello, Locked};
use api_script_proto::{Kind, read_frame};

/// What a program must not be able to do.
pub struct Rules {
    /// In the language of `sandbox_init`. Files of the user, writing, the network, other
    /// programs and the memory of System V have to be closed in every profile: the proof tries
    /// them all.
    pub profile: &'static CStr,
    /// System services that the program must not reach.
    pub services: &'static [&'static CStr],
}

/// A program that has not locked itself yet, and has read nothing.
pub struct Gate {
    parent: parent::Parent,
    closed_files: usize,
}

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

        let first =
            read_frame(input, |_| MAX_HANDSHAKE).map_err(|e| format!("first message: {e}"))?;
        if first.kind != Kind::Hello {
            return Err(format!("first message: {:?} instead of Hello", first.kind));
        }
        let hello: Hello =
            serde_json::from_slice(&first.payload).map_err(|e| format!("first message: {e}"))?;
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
