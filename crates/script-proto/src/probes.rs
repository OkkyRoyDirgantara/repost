//! Messages of the attack list on the lock (test builds only).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProbePlan {
    /// (label, path)
    pub files: Vec<(String, String)>,
    pub home: String,
    pub tcp_port: u16,
    pub udp_port: u16,
    pub tcp6_port: u16,
    pub unix_socket: String,
    pub unix_datagram: String,
    pub dns_name: String,
    /// (label, service, account)
    pub keychain: Vec<(String, String, String)>,
    pub parent_pid: i32,
    pub target_app: String,
    /// Try only this. The library of the system ends the process when it can't reach its service.
    pub only_open_app: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    /// Answered with "not permitted".
    Refused,
    /// Failed with another answer, which does not prove a lock.
    Indirect,
    /// It worked, or came further than it should.
    Allowed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeResult {
    pub name: String,
    pub outcome: Outcome,
    pub detail: String,
}
