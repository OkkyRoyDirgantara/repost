//! Frames between the application and `script-host`: length (u32 LE), kind (u8), payload.
//! Everything read from the other side is untrusted, so nothing here panics on input.

use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

/// Largest payload of one frame. Bodies are sent as several frames.
pub const MAX_FRAME: u32 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    /// app -> host: `Hello`
    Hello = 1,
    /// host -> app: `Ready`
    Ready = 2,
    /// host -> app: `Refused`; the process ends after it
    Refused = 3,
    /// app -> host: a script (here only echoed back)
    Run = 4,
    /// host -> app: result of a script
    Done = 5,
    /// app -> host: `ProbePlan` (test builds only)
    Probe = 6,
    /// host -> app: `Vec<ProbeResult>` (test builds only)
    ProbeReport = 7,
}

impl Kind {
    fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            1 => Self::Hello,
            2 => Self::Ready,
            3 => Self::Refused,
            4 => Self::Run,
            5 => Self::Done,
            6 => Self::Probe,
            7 => Self::ProbeReport,
            _ => return None,
        })
    }
}

/// First message. Tells the host which file and port must NOT be reachable.
#[derive(Debug, Serialize, Deserialize)]
pub struct Hello {
    pub canary_path: String,
    pub probe_port: u16,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Ready {
    /// Names only, never values.
    pub env_names: Vec<String>,
    /// Descriptors above 2 that were open at start.
    pub extra_fds: Vec<i32>,
    /// `sandbox_check(getpid())`, information only; the proof is the self-check.
    pub sandboxed: bool,
    pub cwd: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Refused {
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProbePlan {
    /// (label, path)
    pub files: Vec<(String, String)>,
    pub write_target: String,
    pub home: String,
    pub tcp_port: u16,
    pub udp_port: u16,
    pub unix_socket: String,
    pub dns_name: String,
    /// (label, service, account)
    pub keychain: Vec<(String, String, String)>,
    /// Service of an item created by /usr/bin/security, readable by that tool without a dialog.
    pub security_tool_item: Option<(String, String)>,
    pub parent_pid: i32,
    pub child_program: Option<String>,
    pub open_target_app: Option<String>,
    pub leaked_fd: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    /// Refused by the system.
    Denied,
    /// It worked, or came further than it should.
    Allowed,
    /// Failed for a reason that does not prove a lock.
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeResult {
    pub name: String,
    pub outcome: Outcome,
    pub detail: String,
}

pub fn write_frame(w: &mut impl Write, kind: Kind, payload: &[u8]) -> io::Result<()> {
    let len = u32::try_from(payload.len()).ok().filter(|l| *l <= MAX_FRAME);
    let Some(len) = len else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "frame too large"));
    };
    w.write_all(&len.to_le_bytes())?;
    w.write_all(&[kind as u8])?;
    w.write_all(payload)?;
    w.flush()
}

pub fn write_json(w: &mut impl Write, kind: Kind, value: &impl Serialize) -> io::Result<()> {
    write_frame(w, kind, &serde_json::to_vec(value)?)
}

/// Returns `None` at a clean end of the stream.
pub fn read_frame(r: &mut impl Read) -> io::Result<Option<(Kind, Vec<u8>)>> {
    let mut len = [0u8; 4];
    let mut got = 0;
    while got < 4 {
        match r.read(&mut len[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let len = u32::from_le_bytes(len);
    if len > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut kind = [0u8; 1];
    r.read_exact(&mut kind)?;
    let kind = Kind::from_u8(kind[0])
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "unknown frame kind"))?;
    let mut payload = vec![0; len as usize];
    r.read_exact(&mut payload)?;
    Ok(Some((kind, payload)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_limits() {
        let mut buf = Vec::new();
        write_frame(&mut buf, Kind::Run, b"abc").unwrap();
        assert_eq!(read_frame(&mut buf.as_slice()).unwrap(), Some((Kind::Run, b"abc".to_vec())));
        assert!(read_frame(&mut [].as_slice()).unwrap().is_none());
        // Hostile input: huge length, unknown kind, cut frame.
        assert!(read_frame(&mut [0xff, 0xff, 0xff, 0xff, 4].as_slice()).is_err());
        assert!(read_frame(&mut [0, 0, 0, 0, 99].as_slice()).is_err());
        assert!(read_frame(&mut [3, 0, 0, 0, 4, b'a'].as_slice()).is_err());
        assert!(write_frame(&mut Vec::new(), Kind::Run, &vec![0; MAX_FRAME as usize + 1]).is_err());
    }
}
