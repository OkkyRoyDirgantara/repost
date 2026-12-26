//! Certificates that are made for each test run.

use std::path::{Path, PathBuf};

use openssl::asn1::Asn1Time;
use openssl::bn::{BigNum, MsbOption};
use openssl::hash::MessageDigest;
use openssl::pkey::{PKey, Private};
use openssl::rsa::Rsa;
use openssl::ssl::{SslContext, SslContextBuilder, SslFiletype, SslMethod, SslVerifyMode};
use openssl::x509::extension::{
    BasicConstraints, ExtendedKeyUsage, SubjectAlternativeName, SubjectKeyIdentifier,
};
use openssl::x509::{X509, X509NameBuilder};

pub struct Pair {
    pub certificate: X509,
    pub key: PKey<Private>,
}

pub struct Certs {
    pub ca: Pair,
    pub server: Pair,
    pub client: Pair,
    /// A folder with ca.pem, server.pem, server.key, client.pem and client.key.
    pub folder: PathBuf,
}

fn make(name: &str, days: u32, issuer: Option<&Pair>, names: &[&str]) -> Pair {
    let key = PKey::from_rsa(Rsa::generate(2048).expect("rsa")).expect("key");
    let mut subject = X509NameBuilder::new().expect("name");
    subject.append_entry_by_text("CN", name).expect("name");
    let subject = subject.build();
    let mut builder = X509::builder().expect("builder");
    builder.set_version(2).expect("version");
    let mut serial = BigNum::new().expect("serial");
    serial
        .rand(120, MsbOption::MAYBE_ZERO, false)
        .expect("rand");
    let serial = serial.to_asn1_integer().expect("serial");
    builder.set_serial_number(&serial).expect("serial");
    builder.set_subject_name(&subject).expect("subject");
    let issuer_name = issuer.map_or(&*subject, |i| i.certificate.subject_name());
    builder.set_issuer_name(issuer_name).expect("issuer");
    let start = Asn1Time::from_unix(1_700_000_000).expect("time");
    let end = Asn1Time::days_from_now(days).expect("time");
    builder.set_not_before(&start).expect("time");
    builder.set_not_after(&end).expect("time");
    builder.set_pubkey(&key).expect("key");
    if issuer.is_none() {
        let ca = BasicConstraints::new().critical().ca().build().expect("ca");
        builder.append_extension(ca).expect("extension");
    } else {
        let usage = ExtendedKeyUsage::new().server_auth().client_auth().build();
        builder
            .append_extension(usage.expect("usage"))
            .expect("extension");
    }
    let context = builder.x509v3_context(issuer.map(|i| &*i.certificate), None);
    let id = SubjectKeyIdentifier::new().build(&context).expect("id");
    let alternative = (!names.is_empty()).then(|| {
        let mut san = SubjectAlternativeName::new();
        for name in names {
            if name.parse::<std::net::IpAddr>().is_ok() {
                san.ip(name);
            } else {
                san.dns(name);
            }
        }
        san.build(&context).expect("san")
    });
    builder.append_extension(id).expect("extension");
    if let Some(alternative) = alternative {
        builder.append_extension(alternative).expect("extension");
    }
    let signer = issuer.map_or(&key, |i| &i.key);
    builder.sign(signer, MessageDigest::sha256()).expect("sign");
    Pair {
        certificate: builder.build(),
        key,
    }
}

impl Certs {
    pub fn new(folder: &Path) -> Self {
        std::fs::create_dir_all(folder).expect("folder");
        let ca = make("U4 Test CA", 30, None, &[]);
        let names = ["127.0.0.1", "::1", "localhost", "*.localhost"];
        let server = make("U4 server", 30, Some(&ca), &names);
        let client = make("U4 client", 30, Some(&ca), &[]);
        let certs = Self {
            ca,
            server,
            client,
            folder: folder.to_path_buf(),
        };
        for (name, pair) in [
            ("ca", &certs.ca),
            ("server", &certs.server),
            ("client", &certs.client),
        ] {
            let pem = pair.certificate.to_pem().expect("pem");
            certs.write(&format!("{name}.pem"), &pem);
            let key = pair.key.private_key_to_pem_pkcs8().expect("pem");
            certs.write(&format!("{name}.key"), &key);
        }
        certs
    }

    fn write(&self, name: &str, data: &[u8]) {
        std::fs::write(self.path(name), data).expect("write");
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    /// A server for modern clients. `change` sets versions and ciphers.
    pub fn server_context(
        &self,
        client_ca: bool,
        change: impl FnOnce(&mut SslContextBuilder),
    ) -> SslContext {
        let mut builder = SslContext::builder(SslMethod::tls_server()).expect("context");
        builder
            .set_certificate(&self.server.certificate)
            .expect("certificate");
        builder.set_private_key(&self.server.key).expect("key");
        if client_ca {
            builder.set_ca_file(self.path("ca.pem")).expect("ca");
            builder.set_verify(SslVerifyMode::PEER | SslVerifyMode::FAIL_IF_NO_PEER_CERT);
        }
        builder
            .set_session_id_context(b"u4")
            .expect("session context");
        change(&mut builder);
        builder.build()
    }

    /// A certificate for another name, or one that has expired.
    pub fn other_server(&self, name: &str) -> Pair {
        make("U4 other", 30, Some(&self.ca), &[name])
    }

    pub const PEM: SslFiletype = SslFiletype::PEM;
}

/// Accepts TLS on a stream. `None` when the handshake fails.
pub async fn accept(
    context: &SslContext,
    stream: tokio::net::TcpStream,
) -> Result<tokio_openssl::SslStream<tokio::net::TcpStream>, openssl::ssl::Error> {
    let ssl = openssl::ssl::Ssl::new(context)?;
    let mut tls = tokio_openssl::SslStream::new(ssl, stream)?;
    std::pin::Pin::new(&mut tls).accept().await?;
    Ok(tls)
}
