//! The lock of the process (architecture section 7.3): what a script must not be able to do.

#[cfg(feature = "probes")]
pub mod probes;

use std::ffi::CStr;
use std::io::Read;

use api_lock::{Gate, Rules};
use api_script_proto::handshake::Locked;

/// Nothing is allowed except work on memory and on descriptors that are already open.
/// `hw.*` is needed by the Rust runtime (page size) when it starts a thread. The rest of
/// sysctl stays closed: `KERN_PROCARGS2` shows the environment of every program of this user.
///
/// The rules from `iokit-get-properties` on are for what `(deny default)` leaves open. The
/// numbers of the system calls: 251 to 265 are memory, semaphores and queues of System V, which
/// stay after the end of the process. 18, 347, 157 and 345 list the disks, 49 is the name of the
/// user, 142 the number of the computer, 501 and 522 are rules for the network.
///
/// No rule reaches `ioctl` on a pipe. With it the process can make macOS send `SIGIO` to the
/// application, a signal that does nothing to a program that does not ask for it.
const PROFILE: &CStr = c"(version 1)
(deny default)
(deny process-info*)
(allow process-info* (target self))
(allow signal (target self))
(allow sysctl-read (sysctl-name-prefix \"hw.\"))
(when (defined? 'iokit-get-properties)
  (deny iokit-get-properties))
(when (defined? 'syscall-unix)
  (deny syscall-unix (syscall-number
    18 49 142 157 251 252 253 254 255 256 257 258 259 260 261 262 263 264 265
    345 347 501 522)))
";

/// System services that a script must not be able to talk to: keychain, clipboard, and the one
/// that opens other applications.
const SERVICES: &[&CStr] = &[
    c"com.apple.SecurityServer",
    c"com.apple.securityd.xpc",
    c"com.apple.pasteboard.1",
    c"com.apple.coreservices.launchservicesd",
];

/// Call it first in `main`, while there is only one thread.
pub fn lock(input: &mut impl Read) -> Result<Locked, String> {
    let rules = Rules {
        profile: PROFILE,
        services: SERVICES,
    };
    Gate::open()?.lock(&rules, input)
}
