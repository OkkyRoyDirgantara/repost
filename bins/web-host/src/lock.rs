//! What the window must not be able to do. WebKit shows the page in processes that Apple locks
//! by itself; this lock is for the case that a page gets out of them and into this one. It also
//! closes the network for the process of WebKit that would open connections.

use std::ffi::CStr;

use api_lock::Rules;

/// AppKit and WebKit need too many services for `(deny default)`, so the profile names what is
/// closed. For files it is the other way round: only what belongs to the system can be read.
///
/// The numbers of the system calls are memory, semaphores and queues of System V, which stay
/// after the end of the process.
///
/// Behind `(allow default)` one rule is sometimes not enough. macOS lets the process read the
/// arguments of other programs unless both `process-info*` and `sysctl-read` are closed, and it
/// makes shared memory unless both `ipc-sysv*` and the system calls are.
const PROFILE: &CStr = c"(version 1)
(allow default)
(deny network*)
(deny process-exec*)
(deny process-fork)
(deny signal (target others))
(deny process-info*)
(allow process-info* (target self))
(deny sysctl-read)
(allow sysctl-read (sysctl-name-prefix \"hw.\"))
(deny file-write*)
(deny file-read*)
(allow file-read*
  (literal \"/\")
  (subpath \"/System\")
  (subpath \"/usr/lib\")
  (subpath \"/usr/share\")
  (subpath \"/Library/Apple\")
  (subpath \"/Library/Fonts\")
  (subpath \"/private/var/db/timezone\")
  (literal \"/private/etc/localtime\")
  (literal \"/dev/null\")
  (literal \"/dev/random\")
  (literal \"/dev/urandom\"))
(allow file-write-data (literal \"/dev/null\"))
(deny appleevent-send)
(deny lsopen)
(deny job-creation)
(deny mach-lookup
  (global-name \"com.apple.SecurityServer\")
  (global-name \"com.apple.securityd.xpc\"))
(deny ipc-sysv*)
(when (defined? 'syscall-unix)
  (deny syscall-unix (syscall-number
    251 252 253 254 255 256 257 258 259 260 261 262 263 264 265)))
";

/// The keychain. The clipboard and the service that opens applications stay reachable, because
/// AppKit needs them.
const SERVICES: &[&CStr] = &[c"com.apple.SecurityServer", c"com.apple.securityd.xpc"];

pub const RULES: Rules = Rules {
    profile: PROFILE,
    services: SERVICES,
};
