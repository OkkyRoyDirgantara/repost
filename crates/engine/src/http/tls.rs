//! TLS through OpenSSL. Contexts are built from explicit settings only: the certificate
//! directories that are compiled into OpenSSL are not used.

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use openssl::hash::MessageDigest;
use openssl::pkcs12::{ParsedPkcs12_2, Pkcs12};
use openssl::pkey::{PKey, Private};
use openssl::provider::Provider;
use openssl::sha::Sha256;
use openssl::ssl::{
    Ssl, SslContext, SslMethod, SslMode, SslOptions, SslRef, SslVerifyMode, SslVersion,
};
use openssl::x509::store::X509StoreBuilder;
use openssl::x509::verify::{X509CheckFlags, X509VerifyFlags};
use openssl::x509::{X509, X509Ref, X509VerifyResult};
use tokio_openssl::SslStream;

use crate::http::error::{EngineError, ErrorKind, Result, Stage};
use crate::http::io::BoxedIo;

#[derive(Clone)]
pub struct TlsSettings {
    pub verify: bool,
    pub system_roots: bool,
    /// PEM or DER files. A file that cannot be read stops the request.
    pub extra_ca: Vec<PathBuf>,
    pub client: Option<ClientCertificate>,
    /// Names as OpenSSL knows them, as in `tlsCipherSelection`.
    pub ciphers: Vec<String>,
    /// Names as in `tlsDisabledProtocols`: `TLSv1`, `TLSv1_1`, `TLSv1_2`, `TLSv1_3`.
    pub disabled_protocols: Vec<String>,
    /// Allows TLS 1.0 and 1.1. This lowers the OpenSSL security level to 0.
    pub allow_legacy_protocols: bool,
    /// Allows servers without RFC 5746.
    pub allow_legacy_renegotiation: bool,
}

impl Default for TlsSettings {
    fn default() -> Self {
        Self {
            verify: true,
            system_roots: true,
            extra_ca: Vec::new(),
            client: None,
            ciphers: Vec::new(),
            disabled_protocols: Vec::new(),
            allow_legacy_protocols: false,
            allow_legacy_renegotiation: false,
        }
    }
}

#[derive(Clone)]
pub enum ClientCertificate {
    Pem {
        certificate: PathBuf,
        key: PathBuf,
        passphrase: Option<String>,
    },
    Pfx {
        file: PathBuf,
        passphrase: Option<String>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TlsInfo {
    pub version: String,
    pub cipher: String,
    pub cipher_bits: i32,
    pub alpn: Option<String>,
    /// `None` when the certificate is trusted, else the reason.
    pub untrusted: Option<String>,
    pub chain: Vec<CertificateInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertificateInfo {
    pub subject: String,
    pub issuer: String,
    pub names: Vec<String>,
    pub not_before: String,
    pub not_after: String,
    pub sha256: String,
}

/// Identifies everything that decides whether a connection can be shared.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct TlsKey([u8; 32]);

/// A context with its key.
#[derive(Clone)]
pub struct TlsProfile {
    pub key: TlsKey,
    context: SslContext,
    verify: bool,
}

/// Stops OpenSSL from reading `openssl.cnf`. Its folder is fixed at build time to
/// `/usr/local/ssl`, which belongs to nobody on macOS and Windows, and such a file can turn off
/// TLS 1.3 or weaken the ciphers. Call it first in `main`, before any other use of OpenSSL.
pub fn init() {
    super::tls_init::init();
}

/// How many different TLS settings keep their context.
const MAX_CONTEXTS: usize = 16;

/// Loads roots once and keeps finished contexts.
#[derive(Default)]
pub struct TlsStore {
    roots: OnceLock<std::result::Result<Arc<Vec<X509>>, String>>,
    contexts: Mutex<HashMap<TlsKey, SslContext>>,
}

const LEGACY_SERVER_CONNECT: u64 = 0x4;

impl TlsStore {
    /// Reads the files again on every call, so a changed certificate is used at once. Blocking.
    pub fn profile(&self, settings: &TlsSettings) -> Result<TlsProfile> {
        init();
        let mut digest = Sha256::new();
        let flags = [
            settings.verify,
            settings.system_roots,
            settings.allow_legacy_protocols,
            settings.allow_legacy_renegotiation,
        ]
        .map(u8::from);
        digest.update(&flags);
        for list in [&settings.ciphers, &settings.disabled_protocols] {
            digest.update(&(list.len() as u64).to_le_bytes());
            for name in list {
                digest.update(name.as_bytes());
                digest.update(b"\0");
            }
        }
        let mut authorities = Vec::new();
        for path in &settings.extra_ca {
            let data = read(path, "CA file")?;
            digest.update(b"ca");
            digest.update(&openssl::sha::sha256(&data));
            authorities.push((path, data));
        }
        let client = settings
            .client
            .as_ref()
            .map(|c| ClientFiles::read(c, &mut digest))
            .transpose()?;
        let key = TlsKey(digest.finish());

        let mut contexts = self.contexts.lock().unwrap_or_else(PoisonError::into_inner);
        let context = match contexts.get(&key) {
            Some(context) => context.clone(),
            None => {
                let context = self.build(settings, &authorities, client.as_ref())?;
                if contexts.len() >= MAX_CONTEXTS {
                    contexts.clear();
                }
                contexts.insert(key.clone(), context.clone());
                context
            }
        };
        Ok(TlsProfile {
            key,
            context,
            verify: settings.verify,
        })
    }

    fn system_roots(&self) -> Result<Arc<Vec<X509>>> {
        let load = || {
            let loaded = rustls_native_certs::load_native_certs();
            let roots: Vec<X509> = loaded
                .certs
                .iter()
                .filter_map(|der| X509::from_der(der).ok())
                .collect();
            if roots.is_empty() {
                let errors: Vec<String> = loaded.errors.iter().map(ToString::to_string).collect();
                return Err(errors.join("; "));
            }
            Ok(Arc::new(roots))
        };
        self.roots.get_or_init(load).clone().map_err(|err| {
            material("The certificates of the operating system can't be read").detail(err)
        })
    }

    fn build(
        &self,
        settings: &TlsSettings,
        authorities: &[(&PathBuf, Vec<u8>)],
        client: Option<&ClientFiles<'_>>,
    ) -> Result<SslContext> {
        let internal = |e: openssl::error::ErrorStack| material("TLS setup failed").detail(e);
        let mut builder = SslContext::builder(SslMethod::tls_client()).map_err(internal)?;
        builder.set_mode(
            SslMode::AUTO_RETRY
                | SslMode::ACCEPT_MOVING_WRITE_BUFFER
                | SslMode::ENABLE_PARTIAL_WRITE
                | SslMode::RELEASE_BUFFERS,
        );
        let mut options = SslOptions::NO_COMPRESSION;
        if settings.allow_legacy_renegotiation {
            options |= SslOptions::from_bits_retain(LEGACY_SERVER_CONNECT as _);
        }
        for name in &settings.disabled_protocols {
            options |= match name.replace('.', "_").as_str() {
                "SSLv2" | "SSLv3" => SslOptions::empty(),
                "TLSv1" | "TLSv1_0" => SslOptions::NO_TLSV1,
                "TLSv1_1" => SslOptions::NO_TLSV1_1,
                "TLSv1_2" => SslOptions::NO_TLSV1_2,
                "TLSv1_3" => SslOptions::NO_TLSV1_3,
                other => return Err(material(format!("Unknown TLS version \"{other}\""))),
            };
        }
        builder.set_options(options);
        builder
            .set_min_proto_version(Some(if settings.allow_legacy_protocols {
                SslVersion::TLS1
            } else {
                SslVersion::TLS1_2
            }))
            .map_err(internal)?;

        let (tls13, older): (Vec<&str>, Vec<&str>) = settings
            .ciphers
            .iter()
            .map(String::as_str)
            .partition(|name| name.starts_with("TLS_"));
        let mut list = if older.is_empty() {
            "DEFAULT:!aNULL:!eNULL".to_string()
        } else {
            older.join(":")
        };
        if settings.allow_legacy_protocols {
            list.push_str(":@SECLEVEL=0");
        }
        let bad_cipher = |e| material("None of the chosen cipher suites is available").detail(e);
        builder.set_cipher_list(&list).map_err(bad_cipher)?;
        if !tls13.is_empty() {
            builder
                .set_ciphersuites(&tls13.join(":"))
                .map_err(bad_cipher)?;
        }

        let mut store = X509StoreBuilder::new().map_err(internal)?;
        // An added CA is trusted even when it is not a root, as in curl.
        store
            .set_flags(X509VerifyFlags::PARTIAL_CHAIN)
            .map_err(internal)?;
        if settings.system_roots {
            for root in self.system_roots()?.iter() {
                store.add_cert(root.clone()).map_err(internal)?;
            }
        }
        for (path, data) in authorities {
            let parsed = if data.windows(11).any(|w| w == b"-----BEGIN ") {
                X509::stack_from_pem(data)
            } else {
                X509::from_der(data).map(|c| vec![c])
            };
            let certificates = parsed
                .ok()
                .filter(|list| !list.is_empty())
                .ok_or_else(|| material(format!("{} contains no certificate", path.display())))?;
            for certificate in certificates {
                store.add_cert(certificate).map_err(internal)?;
            }
        }
        builder.set_cert_store(store.build());

        if let Some(client) = client {
            let identity = client.parse()?;
            let refused = |e| material("The client certificate can't be used").detail(e);
            builder
                .set_certificate(&identity.certificate)
                .map_err(refused)?;
            builder.set_private_key(&identity.key).map_err(refused)?;
            for extra in identity.chain {
                builder.add_extra_chain_cert(extra).map_err(refused)?;
            }
            builder.check_private_key().map_err(|e| {
                material("The private key does not belong to the client certificate").detail(e)
            })?;
        }
        Ok(builder.build())
    }
}

struct Identity {
    certificate: X509,
    key: PKey<Private>,
    chain: Vec<X509>,
}

enum ClientFiles<'a> {
    Pem {
        certificate: (&'a Path, Vec<u8>),
        key: (&'a Path, Vec<u8>),
        passphrase: &'a str,
    },
    Pfx {
        file: (&'a Path, Vec<u8>),
        passphrase: &'a str,
    },
}

impl<'a> ClientFiles<'a> {
    fn read(certificate: &'a ClientCertificate, digest: &mut Sha256) -> Result<Self> {
        let mut load = |path: &'a Path, what: &str| -> Result<(&'a Path, Vec<u8>)> {
            let data = read(path, what)?;
            digest.update(b"client");
            digest.update(&openssl::sha::sha256(&data));
            Ok((path, data))
        };
        let files = match certificate {
            ClientCertificate::Pem {
                certificate,
                key,
                passphrase,
            } => Self::Pem {
                certificate: load(certificate, "client certificate")?,
                key: load(key, "client key")?,
                passphrase: passphrase.as_deref().unwrap_or_default(),
            },
            ClientCertificate::Pfx { file, passphrase } => Self::Pfx {
                file: load(file, "PFX file")?,
                passphrase: passphrase.as_deref().unwrap_or_default(),
            },
        };
        let (Self::Pem { passphrase, .. } | Self::Pfx { passphrase, .. }) = &files;
        digest.update(&openssl::sha::sha256(passphrase.as_bytes()));
        Ok(files)
    }

    fn parse(&self) -> Result<Identity> {
        match self {
            Self::Pem {
                certificate,
                key,
                passphrase,
            } => {
                let mut chain = X509::stack_from_pem(&certificate.1)
                    .ok()
                    .filter(|list| !list.is_empty())
                    .ok_or_else(|| {
                        material(format!(
                            "{} contains no certificate",
                            certificate.0.display()
                        ))
                    })?;
                let certificate = chain.remove(0);
                // The callback stops OpenSSL from asking on the terminal.
                let key = PKey::private_key_from_pem_callback(&key.1, |buffer| {
                    let bytes = passphrase.as_bytes();
                    if bytes.len() > buffer.len() {
                        return Ok(0);
                    }
                    buffer[..bytes.len()].copy_from_slice(bytes);
                    Ok(bytes.len())
                })
                .map_err(|e| {
                    material(format!(
                        "Can't open the key {}. Check the passphrase",
                        key.0.display()
                    ))
                    .detail(e)
                })?;
                Ok(Identity {
                    certificate,
                    key,
                    chain,
                })
            }
            Self::Pfx { file, passphrase } => {
                let name = file.0.display();
                let pfx = Pkcs12::from_der(&file.1)
                    .map_err(|e| material(format!("{name} is not a PFX file")).detail(e))?;
                let parsed = open_pfx(&pfx, passphrase).or_else(|err| {
                    // OpenSSL before 1.1 and LibreSSL take each byte of the passphrase as one
                    // character.
                    if passphrase.is_ascii() {
                        return Err(err);
                    }
                    let bytes: String = passphrase.bytes().map(char::from).collect();
                    open_pfx(&pfx, &bytes)
                });
                let parsed = parsed.map_err(|e| {
                    material(format!("Can't open {name}. Check the passphrase")).detail(e)
                })?;
                let (Some(certificate), Some(key)) = (parsed.cert, parsed.pkey) else {
                    return Err(material(format!(
                        "{name} needs both a certificate and a private key"
                    )));
                };
                Ok(Identity {
                    certificate,
                    key,
                    chain: parsed.ca.into_iter().flatten().collect(),
                })
            }
        }
    }
}

fn open_pfx(
    pfx: &Pkcs12,
    passphrase: &str,
) -> std::result::Result<ParsedPkcs12_2, openssl::error::ErrorStack> {
    pfx.parse2(passphrase).or_else(|err| {
        // Files from old Windows versions use RC2-40, which is in the legacy provider.
        let unsupported = err
            .errors()
            .iter()
            .any(|e| e.reason().is_some_and(|r| r.contains("unsupported")));
        if unsupported && load_legacy_provider() {
            pfx.parse2(passphrase)
        } else {
            Err(err)
        }
    })
}

/// Loaded only when a file needs it, and kept until the program ends.
fn load_legacy_provider() -> bool {
    static LEGACY: OnceLock<Option<Provider>> = OnceLock::new();
    LEGACY
        .get_or_init(|| Provider::try_load(None, "legacy", true).ok())
        .is_some()
}

fn read(path: &Path, what: &str) -> Result<Vec<u8>> {
    std::fs::read(path)
        .map_err(|e| material(format!("Can't read the {what} {}", path.display())).detail(e))
}

fn material(message: impl Into<String>) -> EngineError {
    EngineError::new(Stage::Prepare, ErrorKind::TlsMaterial, message)
}

/// Which protocols are offered through ALPN.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Offer {
    Http1,
    Http2,
    Both,
    /// Used for the connection to an HTTPS proxy.
    Nothing,
}

impl Offer {
    fn wire(self) -> &'static [u8] {
        match self {
            Offer::Http1 => b"\x08http/1.1",
            Offer::Http2 => b"\x02h2",
            Offer::Both => b"\x02h2\x08http/1.1",
            Offer::Nothing => b"",
        }
    }
}

/// Runs the handshake over any byte stream, also over another TLS connection.
pub async fn handshake(
    io: BoxedIo,
    profile: &TlsProfile,
    server_name: &str,
    offer: Offer,
) -> Result<(SslStream<BoxedIo>, TlsInfo)> {
    let internal = |e: openssl::error::ErrorStack| {
        EngineError::new(Stage::Tls, ErrorKind::TlsHandshake, "TLS setup failed").detail(e)
    };
    let mut ssl = Ssl::new(&profile.context).map_err(internal)?;
    ssl.set_verify(if profile.verify {
        SslVerifyMode::PEER
    } else {
        // OpenSSL still checks the chain. The result is shown, but does not stop the request.
        SslVerifyMode::NONE
    });
    if !offer.wire().is_empty() {
        ssl.set_alpn_protos(offer.wire()).map_err(internal)?;
    }
    let ip = server_name.parse::<IpAddr>().ok();
    if ip.is_none() {
        ssl.set_hostname(server_name).map_err(internal)?;
    }
    let param = ssl.param_mut();
    param.set_hostflags(X509CheckFlags::NO_PARTIAL_WILDCARDS);
    match ip {
        Some(ip) => param.set_ip(ip).map_err(internal)?,
        None => param.set_host(server_name).map_err(internal)?,
    }
    ssl.set_connect_state();

    let mut stream = SslStream::new(ssl, io).map_err(internal)?;
    if let Err(err) = Pin::new(&mut stream).connect().await {
        return Err(handshake_error(&err, stream.ssl(), server_name));
    }
    let info = describe(stream.ssl());
    Ok((stream, info))
}

fn handshake_error(err: &openssl::ssl::Error, ssl: &SslRef, server_name: &str) -> EngineError {
    if let Some(io) = err.io_error() {
        return EngineError::io(Stage::Tls, io);
    }
    let mut out = classify(Stage::Tls, err);
    if out.kind == ErrorKind::Certificate {
        let verify = ssl.verify_result();
        out.message = format!(
            "The certificate of {server_name} is not trusted: {}",
            verify.error_string()
        );
        out.detail = format!("verify code {}", verify.as_raw());
    } else if has_reason(err, HANDSHAKE_FAILURE_ALERT) && ssl.peer_certificate().is_some() {
        // The server has sent its certificate, so version and cipher were already accepted and
        // only the client certificate is left. TLS 1.2 servers send this general alert when it
        // is missing.
        out.kind = ErrorKind::TlsClientCertificate;
        out.message = "The server refused the client certificate, or needs one".into();
    }
    out
}

const HANDSHAKE_FAILURE_ALERT: i32 = 1040;

fn has_reason(err: &openssl::ssl::Error, code: i32) -> bool {
    err.ssl_error()
        .is_some_and(|stack| stack.errors().iter().any(|e| e.reason_code() == code))
}

/// Turns an error of a TLS connection into a class. In TLS 1.3 the server refuses a client
/// certificate only after the handshake, so read errors come here too.
pub fn classify(stage: Stage, err: &openssl::ssl::Error) -> EngineError {
    const CERTIFICATE_VERIFY_FAILED: i32 = 134;
    const UNSUPPORTED_PROTOCOL: i32 = 258;
    const WRONG_VERSION_NUMBER: i32 = 267;
    const HTTP_REQUEST: i32 = 156;
    const UNEXPECTED_EOF: i32 = 294;
    const UNSAFE_LEGACY_RENEGOTIATION: i32 = 338;
    const ALERT: i32 = 1000;

    let codes: Vec<i32> = err
        .ssl_error()
        .map(|stack| stack.errors().iter().map(|e| e.reason_code()).collect())
        .unwrap_or_default();
    let has = |code: i32| codes.contains(&code);
    let (kind, message) = if has(CERTIFICATE_VERIFY_FAILED) {
        (
            ErrorKind::Certificate,
            "The server certificate is not trusted",
        )
    } else if has(UNSAFE_LEGACY_RENEGOTIATION) {
        (
            ErrorKind::TlsLegacyRenegotiation,
            "The server does not support secure renegotiation (RFC 5746)",
        )
    } else if has(UNSUPPORTED_PROTOCOL) || has(ALERT + 70) {
        (
            ErrorKind::TlsLegacyProtocol,
            "The server only supports a TLS version that is turned off, such as TLS 1.0 or 1.1",
        )
    } else if [42, 43, 44, 45, 46, 48, 116].iter().any(|a| has(ALERT + a)) {
        (
            ErrorKind::TlsClientCertificate,
            "The server refused the client certificate, or needs one",
        )
    } else if has(ALERT + 120) {
        (
            ErrorKind::VersionUnavailable,
            "The server does not offer the chosen HTTP version",
        )
    } else if has(WRONG_VERSION_NUMBER) || has(HTTP_REQUEST) {
        (
            ErrorKind::TlsHandshake,
            "The server does not speak TLS on this port. Try http:// instead",
        )
    } else if has(UNEXPECTED_EOF) {
        (
            ErrorKind::Closed,
            "The server closed the connection without a TLS goodbye",
        )
    } else {
        (ErrorKind::TlsHandshake, "The TLS connection failed")
    };
    EngineError::new(stage, kind, message).detail(err)
}

/// Any error of an open connection, TLS or not.
pub fn stream_error(stage: Stage, err: &io::Error) -> EngineError {
    match err
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<openssl::ssl::Error>())
    {
        Some(ssl) => classify(stage, ssl),
        None => EngineError::io(stage, err),
    }
}

/// The peer closed TCP without the TLS goodbye. Common with old servers.
pub fn is_rude_close(err: &io::Error) -> bool {
    err.get_ref()
        .and_then(|inner| inner.downcast_ref::<openssl::ssl::Error>())
        .is_some_and(|ssl| classify(Stage::Download, ssl).kind == ErrorKind::Closed)
}

fn describe(ssl: &SslRef) -> TlsInfo {
    let verify = ssl.verify_result();
    let cipher = ssl.current_cipher();
    TlsInfo {
        version: ssl.version_str().to_string(),
        cipher: cipher.map(|c| c.name().to_string()).unwrap_or_default(),
        cipher_bits: cipher.map(|c| c.bits().secret).unwrap_or_default(),
        alpn: ssl
            .selected_alpn_protocol()
            .map(|p| String::from_utf8_lossy(p).into_owned()),
        untrusted: (verify != X509VerifyResult::OK).then(|| verify.error_string().to_string()),
        chain: ssl
            .peer_cert_chain()
            .map(|chain| chain.iter().map(certificate_info).collect())
            .unwrap_or_default(),
    }
}

fn certificate_info(certificate: &X509Ref) -> CertificateInfo {
    let name = |name: &openssl::x509::X509NameRef| {
        let parts: Vec<String> = name
            .entries()
            .map(|entry| {
                let key = entry.object().nid().short_name().unwrap_or("?");
                let value = entry
                    .data()
                    .to_string()
                    .unwrap_or_else(|_| String::from("?"));
                format!("{key}={value}")
            })
            .collect();
        parts.join(", ")
    };
    let sha256 = certificate
        .digest(MessageDigest::sha256())
        .map(|d| {
            d.iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(":")
        })
        .unwrap_or_default();
    CertificateInfo {
        subject: name(certificate.subject_name()),
        issuer: name(certificate.issuer_name()),
        names: certificate
            .subject_alt_names()
            .map(|names| {
                names
                    .iter()
                    .filter_map(|n| {
                        n.dnsname()
                            .map(str::to_string)
                            .or_else(|| match n.ipaddress() {
                                Some(&[a, b, c, d]) => Some(IpAddr::from([a, b, c, d]).to_string()),
                                Some(bytes) => <[u8; 16]>::try_from(bytes)
                                    .ok()
                                    .map(|b| IpAddr::from(b).to_string()),
                                None => None,
                            })
                    })
                    .collect()
            })
            .unwrap_or_default(),
        not_before: certificate.not_before().to_string(),
        not_after: certificate.not_after().to_string(),
        sha256,
    }
}

/// Time limit of one handshake. Without it, a silent server would hold the request forever.
pub const HANDSHAKE_LIMIT: Duration = Duration::from_secs(30);

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    /// The key decides which connections and contexts are shared. A name that moves from one
    /// list to the other is another setting.
    #[test]
    fn the_key_keeps_the_two_lists_apart() {
        let store = TlsStore::default();
        let key = |ciphers: &[&str], disabled: &[&str]| {
            let list = |names: &[&str]| names.iter().map(ToString::to_string).collect();
            let settings = TlsSettings {
                system_roots: false,
                ciphers: list(ciphers),
                disabled_protocols: list(disabled),
                ..TlsSettings::default()
            };
            store.profile(&settings).expect("profile").key
        };
        let cipher = "ECDHE-RSA-AES128-GCM-SHA256";
        assert!(key(&[cipher], &["TLSv1_2"]) != key(&[cipher, "TLSv1_2"], &[]));
        assert!(key(&[cipher], &["TLSv1_2"]) == key(&[cipher], &["TLSv1_2"]));
    }
}
