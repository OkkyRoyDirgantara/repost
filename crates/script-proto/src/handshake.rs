//! The first messages of a connection, before any script. The program locks itself, reads
//! [`Hello`], tries everything that the lock must forbid, and answers [`Locked`] or [`Refused`]
//! (architecture section 7.3).

use serde::{Deserialize, Serialize};

/// Exit code of a program that could not prove its lock (`EX_NOPERM`).
pub const EXIT_REFUSED: i32 = 77;

/// Number of attempts in the self-check. The application takes no other number, so a check that
/// was left out by mistake is found at every start.
pub const PROOFS: u32 = if cfg!(windows) { 9 } else { 13 };

/// The same for `web-host`, which has to reach more services of the system.
pub const WINDOW_PROOFS: u32 = 11;

/// Names a file and two ports that exist and that the application can reach. The program must
/// not be able to.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub canary: String,
    pub tcp_port: u16,
    pub udp_port: u16,
    /// Process number of the application, for systems that do not tell it to the program.
    pub application: u32,
}

/// Every attempt was answered with "not permitted".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Locked {
    /// Number of attempts that were refused.
    pub refused: u32,
    /// Files besides the three pipes that were open at the start. They are closed now.
    pub closed_files: u32,
    /// Number of environment variables.
    pub variables: u32,
    /// Offset of local time from UTC in seconds, read behind the lock.
    pub utc_offset: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Refused {
    pub reason: String,
}
