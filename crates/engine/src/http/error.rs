//! Errors name the step that failed. Nothing has to be guessed from a text.

use std::fmt;
use std::io;
use std::net::{IpAddr, SocketAddr};

/// Steps of one exchange, in the order in which they run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Stage {
    Prepare = 0,
    ProxyLookup = 1,
    Dns = 2,
    Connect = 3,
    ProxyHandshake = 4,
    Tls = 5,
    Send = 6,
    Wait = 7,
    Download = 8,
}

impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Stage::Prepare => "prepare",
            Stage::ProxyLookup => "proxy lookup",
            Stage::Dns => "dns",
            Stage::Connect => "connect",
            Stage::ProxyHandshake => "proxy handshake",
            Stage::Tls => "tls",
            Stage::Send => "send",
            Stage::Wait => "wait",
            Stage::Download => "download",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The request itself cannot be sent (bad URL, CR/LF in a header, ...).
    InvalidInput,
    /// The authorization could not be made, or its type is not supported.
    Auth,
    /// A variable that the request uses holds a secret that cannot be read now.
    Locked,
    FileUnreadable,
    /// The size of an attached file changed while it was being sent.
    FileChanged,
    /// The response can't be written to the temporary folder or to the chosen file.
    BodyNotStored,
    ProxyUnresolved,
    /// There is no connection to the proxy itself.
    ProxyUnreachable,
    DnsFailed,
    Refused,
    Unreachable,
    /// The peer closed or reset the connection.
    Closed,
    ProxyLogin,
    ProxyRefused,
    ProxyBadReply,
    /// The server certificate is not trusted, expired, or for another host.
    Certificate,
    /// The server only speaks TLS 1.0 or 1.1, which is off by default.
    TlsLegacyProtocol,
    /// The server lacks RFC 5746 secure renegotiation, which is refused by default.
    TlsLegacyRenegotiation,
    /// The server refused our client certificate, or demanded one.
    TlsClientCertificate,
    TlsHandshake,
    /// A CA file, client certificate or key cannot be used.
    TlsMaterial,
    /// HTTP/2 was demanded and the server does not offer it.
    VersionUnavailable,
    BadResponse,
    TooManyRedirects,
    Timeout,
    Cancelled,
    Io,
}

/// Extra advice for the user interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hint {
    /// Private address on macOS: the local network permission may be missing.
    LocalNetworkPermission,
    /// The request may have reached the server. It is not repeated on its own.
    MaySendAgain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineError {
    pub stage: Stage,
    pub kind: ErrorKind,
    /// Short text for the user, in English.
    pub message: String,
    /// Technical detail for the Console. Never contains header values.
    pub detail: String,
    /// `errno` of the operating system, when there is one.
    pub os_code: Option<i32>,
    pub hint: Option<Hint>,
}

pub type Result<T> = std::result::Result<T, EngineError>;

impl EngineError {
    pub fn new(stage: Stage, kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            stage,
            kind,
            message: message.into(),
            detail: String::new(),
            os_code: None,
            hint: None,
        }
    }

    pub fn detail(mut self, detail: impl fmt::Display) -> Self {
        self.detail = detail.to_string();
        self
    }

    pub fn hint(mut self, hint: Hint) -> Self {
        self.hint = Some(hint);
        self
    }

    pub fn cancelled(stage: Stage) -> Self {
        Self::new(stage, ErrorKind::Cancelled, "Request cancelled")
    }

    /// Error of an established connection.
    pub fn io(stage: Stage, err: &io::Error) -> Self {
        let (kind, message) = match err.kind() {
            io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::UnexpectedEof => {
                (ErrorKind::Closed, "The server closed the connection")
            }
            io::ErrorKind::TimedOut => (ErrorKind::Timeout, "The connection timed out"),
            _ => (ErrorKind::Io, "The connection failed"),
        };
        let mut out = Self::new(stage, kind, message).detail(err);
        out.os_code = err.raw_os_error();
        out
    }

    /// Error of `connect()`.
    pub fn connect(addr: SocketAddr, err: &io::Error) -> Self {
        let (kind, message) = match err.kind() {
            io::ErrorKind::ConnectionRefused => {
                (ErrorKind::Refused, format!("Connection refused by {addr}"))
            }
            io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkUnreachable => {
                (ErrorKind::Unreachable, format!("No route to {addr}"))
            }
            io::ErrorKind::TimedOut => {
                (ErrorKind::Timeout, format!("{addr} did not answer in time"))
            }
            io::ErrorKind::ConnectionReset => (
                ErrorKind::Closed,
                format!("{addr} closed the connection at once"),
            ),
            _ => (ErrorKind::Io, format!("Could not connect to {addr}")),
        };
        let mut out = Self::new(Stage::Connect, kind, message).detail(err);
        out.os_code = err.raw_os_error();
        if cfg!(target_os = "macos")
            && is_local_network(addr.ip())
            && !matches!(kind, ErrorKind::Refused | ErrorKind::Closed)
        {
            out.hint = Some(Hint::LocalNetworkPermission);
        }
        out
    }
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.stage.name(), self.message)?;
        if !self.detail.is_empty() {
            write!(f, " ({})", self.detail)?;
        }
        Ok(())
    }
}

impl std::error::Error for EngineError {}

/// Addresses for which macOS asks for the local network permission. Loopback is exempt.
pub fn is_local_network(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_private() || v4.is_link_local() || v4.is_multicast() || v4.is_broadcast()
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_local_network(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            (first & 0xffc0) == 0xfe80 || (first & 0xfe00) == 0xfc00 || v6.is_multicast()
        }
    }
}
