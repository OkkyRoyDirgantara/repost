//! Turns a failure of the HTTP layer into the one error shape of the application. Each kind
//! has its own code and its own advice (FR-RES-09).

use api_core::error::{AppError, ErrorCode};

use crate::http::error::{EngineError, ErrorKind, Hint};

/// Stable names of the failures. The UI may branch on them, never on a message.
pub mod codes {
    use api_core::error::ErrorCode;

    pub const INVALID_REQUEST: ErrorCode = ErrorCode::new("engine.invalid_request");
    pub const AUTH: ErrorCode = ErrorCode::new("engine.auth");
    pub const SECRET: ErrorCode = ErrorCode::new("engine.secret");
    pub const FILE_UNREADABLE: ErrorCode = ErrorCode::new("engine.file_unreadable");
    pub const FILE_CHANGED: ErrorCode = ErrorCode::new("engine.file_changed");
    pub const DNS: ErrorCode = ErrorCode::new("engine.dns");
    pub const REFUSED: ErrorCode = ErrorCode::new("engine.refused");
    pub const UNREACHABLE: ErrorCode = ErrorCode::new("engine.unreachable");
    pub const CLOSED: ErrorCode = ErrorCode::new("engine.closed");
    pub const CERTIFICATE: ErrorCode = ErrorCode::new("engine.certificate");
    pub const TLS: ErrorCode = ErrorCode::new("engine.tls");
    pub const TLS_LEGACY: ErrorCode = ErrorCode::new("engine.tls_legacy");
    pub const CLIENT_CERTIFICATE: ErrorCode = ErrorCode::new("engine.client_certificate");
    pub const PROXY: ErrorCode = ErrorCode::new("engine.proxy");
    pub const PROXY_LOGIN: ErrorCode = ErrorCode::new("engine.proxy_login");
    pub const HTTP_VERSION: ErrorCode = ErrorCode::new("engine.http_version");
    pub const BAD_RESPONSE: ErrorCode = ErrorCode::new("engine.bad_response");
    pub const TOO_MANY_REDIRECTS: ErrorCode = ErrorCode::new("engine.too_many_redirects");
    pub const TIMEOUT: ErrorCode = ErrorCode::new("engine.timeout");
    pub const CANCELLED: ErrorCode = ErrorCode::new("engine.cancelled");
    pub const IO: ErrorCode = ErrorCode::new("engine.io");
    /// The response body can't be written, for example because the disk is full.
    pub const DISK: ErrorCode = ErrorCode::new("engine.disk");
    /// A paused download that is asked for again after its connection was closed.
    pub const PAUSED_GONE: ErrorCode = ErrorCode::new("engine.paused_gone");
}

fn code_and_advice(kind: ErrorKind) -> (ErrorCode, &'static str) {
    use codes::*;
    match kind {
        ErrorKind::InvalidInput => (INVALID_REQUEST, ""),
        ErrorKind::Auth => (AUTH, ""),
        ErrorKind::Locked => (
            SECRET,
            "The notice at the top of the window says what to do about stored secrets.",
        ),
        ErrorKind::FileUnreadable => (
            FILE_UNREADABLE,
            "Check that the file still exists and choose it again.",
        ),
        ErrorKind::FileChanged => (FILE_CHANGED, "Send the request again."),
        ErrorKind::BodyNotStored => (
            DISK,
            "Check the free disk space, and that the folder can be written.",
        ),
        ErrorKind::DnsFailed => (
            DNS,
            "Check the host name for typing mistakes, and check the network connection.",
        ),
        ErrorKind::Refused => (
            REFUSED,
            "Check that the server is running and that the port is right.",
        ),
        ErrorKind::Unreachable => (
            UNREACHABLE,
            "Check the network connection, VPN and firewall.",
        ),
        ErrorKind::Closed => (
            CLOSED,
            "The server or something between closed the connection. Check scheme and port \
             (http or https), then try again.",
        ),
        ErrorKind::Certificate => (
            CERTIFICATE,
            "If you trust this server, add its certificate authority in Settings, or turn off \
             SSL certificate verification for this request.",
        ),
        ErrorKind::TlsLegacyProtocol => (
            TLS_LEGACY,
            "If there is no way around this server, turn on \"Allow TLS 1.0 and 1.1\" in the \
             settings of this request. It makes the connection less safe.",
        ),
        ErrorKind::TlsLegacyRenegotiation => (
            TLS_LEGACY,
            "If there is no way around this server, turn on \"Allow servers without secure \
             renegotiation\" in the settings of this request. It makes the connection less safe.",
        ),
        ErrorKind::TlsClientCertificate | ErrorKind::TlsMaterial => (
            CLIENT_CERTIFICATE,
            "Check the certificate files and the passphrase in Settings.",
        ),
        ErrorKind::TlsHandshake => (
            TLS,
            "Check that the address uses the right scheme and port for HTTPS.",
        ),
        ErrorKind::ProxyLogin => (
            PROXY_LOGIN,
            "Check the user name and password of the proxy in Settings.",
        ),
        ErrorKind::ProxyUnresolved
        | ErrorKind::ProxyUnreachable
        | ErrorKind::ProxyRefused
        | ErrorKind::ProxyBadReply => (
            PROXY,
            "Check the proxy in Settings and in the system. The request was not sent directly.",
        ),
        ErrorKind::VersionUnavailable => (
            HTTP_VERSION,
            "Choose \"Auto\" or HTTP/1.1 as the HTTP version of this request.",
        ),
        ErrorKind::BadResponse => (
            BAD_RESPONSE,
            "The server did not answer with valid HTTP. Check scheme and port.",
        ),
        ErrorKind::TooManyRedirects => (
            TOO_MANY_REDIRECTS,
            "Raise the limit in the request settings, or turn off \"Follow redirects\" to see \
             the first answer.",
        ),
        ErrorKind::Timeout => (
            TIMEOUT,
            "Raise the request timeout in Settings, or check why the server is slow.",
        ),
        ErrorKind::Cancelled => (CANCELLED, ""),
        _ => (IO, ""),
    }
}

/// The error for the user. `message` says what happened and what to try, `detail` holds the
/// technical text for the Console. Neither contains header values, bodies or passwords.
pub fn app_error(err: &EngineError) -> AppError {
    let (code, advice) = code_and_advice(err.kind);
    let mut message = err.message.trim_end_matches('.').to_string();
    message.push('.');
    for part in [
        advice,
        match err.hint {
            Some(Hint::LocalNetworkPermission) => {
                "This is an address in your local network. On macOS, check that the app is \
                 allowed under System Settings > Privacy & Security > Local Network."
            }
            Some(Hint::MaySendAgain) => {
                "The request may have reached the server, so it was not sent a second time."
            }
            None => "",
        },
    ] {
        if !part.is_empty() {
            message.push(' ');
            message.push_str(part);
        }
    }
    let mut detail = format!("stage: {}", err.stage.name());
    if !err.detail.is_empty() {
        detail.push_str(", ");
        detail.push_str(&err.detail);
    }
    if let Some(os) = err.os_code {
        detail.push_str(&format!(", system error {os}"));
    }
    AppError::new(code, message).with_detail(detail)
}

/// The error without the secret values of the request. A host or header name can come from a
/// secret variable, and the texts of errors go to the Console and to logs.
pub(crate) fn without_secrets(mut err: EngineError, masker: &crate::mask::Masker) -> EngineError {
    err.message = masker.text(&err.message);
    err.detail = masker.text(&err.detail);
    err
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::collections::BTreeMap;
    use std::io;

    use super::*;
    use crate::http::connect::no_address;
    use crate::http::error::Stage;

    /// FR-RES-09: the user can tell the failures apart, and each one says what to try.
    #[test]
    fn each_kind_has_its_code_and_advice() {
        use ErrorKind::*;
        let kinds = [
            (InvalidInput, codes::INVALID_REQUEST),
            (Auth, codes::AUTH),
            (FileUnreadable, codes::FILE_UNREADABLE),
            (FileChanged, codes::FILE_CHANGED),
            (BodyNotStored, codes::DISK),
            (ProxyUnresolved, codes::PROXY),
            (ProxyUnreachable, codes::PROXY),
            (ProxyRefused, codes::PROXY),
            (ProxyBadReply, codes::PROXY),
            (ProxyLogin, codes::PROXY_LOGIN),
            (DnsFailed, codes::DNS),
            (Refused, codes::REFUSED),
            (Unreachable, codes::UNREACHABLE),
            (Closed, codes::CLOSED),
            (Certificate, codes::CERTIFICATE),
            (TlsLegacyProtocol, codes::TLS_LEGACY),
            (TlsLegacyRenegotiation, codes::TLS_LEGACY),
            (TlsClientCertificate, codes::CLIENT_CERTIFICATE),
            (TlsMaterial, codes::CLIENT_CERTIFICATE),
            (TlsHandshake, codes::TLS),
            (VersionUnavailable, codes::HTTP_VERSION),
            (BadResponse, codes::BAD_RESPONSE),
            (TooManyRedirects, codes::TOO_MANY_REDIRECTS),
            (Timeout, codes::TIMEOUT),
            (Cancelled, codes::CANCELLED),
            (Io, codes::IO),
        ];
        let mut texts = BTreeMap::new();
        for (kind, code) in kinds {
            let mut err = EngineError::new(Stage::Wait, kind, "What happened").detail("os text");
            err.os_code = Some(54);
            let shown = app_error(&err);
            assert_eq!(shown.code, code, "{kind:?}");
            assert_eq!(
                shown.detail, "stage: wait, os text, system error 54",
                "{kind:?}"
            );
            let advice = shown.message.strip_prefix("What happened.").expect("text");
            // For these the message of the engine already says what is wrong.
            let is_clear = matches!(kind, InvalidInput | Auth | Cancelled | Io);
            assert_eq!(advice.is_empty(), is_clear, "{kind:?}");
            if !is_clear {
                let other = texts.insert(advice.to_string(), code);
                assert!(other.is_none_or(|other| other == code), "{kind:?}");
            }
        }
        assert_eq!(texts.len(), 18);
    }

    /// A private address that can't be reached may only need the permission of macOS.
    #[test]
    fn the_local_network_hint_is_shown_where_it_can_help() {
        let shown = |addr: &str, kind: io::ErrorKind| {
            let addr = addr.parse().expect("address");
            app_error(&EngineError::connect(addr, &kind.into())).message
        };
        let has_hint = |text: &str| text.contains("Privacy & Security > Local Network");
        for addr in [
            "192.168.1.5:80",
            "10.0.0.1:80",
            "172.20.0.1:80",
            "169.254.1.1:80",
            "[fe80::1]:80",
            "[fd00::1]:80",
            "[::ffff:192.168.1.5]:80",
        ] {
            let text = shown(addr, io::ErrorKind::HostUnreachable);
            assert_eq!(has_hint(&text), cfg!(target_os = "macos"), "{text}");
            // The server answered, so the permission is there.
            assert!(!has_hint(&shown(addr, io::ErrorKind::ConnectionRefused)));
        }
        for addr in [
            "127.0.0.1:80",
            "[::1]:80",
            "93.184.216.34:80",
            "172.32.0.1:80",
        ] {
            assert!(!has_hint(&shown(addr, io::ErrorKind::HostUnreachable)));
        }
        let name = |host: &str| app_error(&no_address(host)).message;
        assert_eq!(has_hint(&name("Printer.local")), cfg!(target_os = "macos"));
        assert!(!has_hint(&name("local.example.com")) && !has_hint(&name("local")));
    }
}
