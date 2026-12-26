use std::sync::Arc;

use engine_http::tls::{ClientCertificate, TlsSettings};
use engine_http::{ErrorKind, Request, Stage, Summary};
use openssl::ssl::{SslContext, SslVersion};
use testkit::Server;
use testkit::certs::{Certs, accept};
use testkit::recorder::Script;

use crate::{body, completed, engine, failed, folder, get, send};

async fn https(context: SslContext) -> Server {
    let script = Script::default();
    Server::start(move |stream| {
        let (context, script) = (context.clone(), script.clone());
        async move {
            if let Ok(tls) = accept(&context, stream).await {
                script.serve(tls).await;
            }
        }
    })
    .await
}

async fn with(server: &Server, tls: TlsSettings) -> Summary {
    let mut request = Request::new("GET", &server.https("/"));
    request.settings.tls = Arc::new(tls);
    send(&engine(), &request).await.0
}

fn trusting(certs: &Certs) -> TlsSettings {
    TlsSettings {
        system_roots: false,
        extra_ca: vec![certs.path("ca.pem")],
        ..TlsSettings::default()
    }
}

#[tokio::test]
async fn trust() {
    let certs = Certs::new(&folder("tls-trust"));
    let server = https(certs.server_context(false, |_| {})).await;

    let summary = with(&server, TlsSettings::default()).await;
    let err = failed(&summary);
    assert_eq!(
        (err.stage, err.kind),
        (Stage::Tls, ErrorKind::Certificate),
        "{err}"
    );

    let summary = with(&server, trusting(&certs)).await;
    completed(&summary);
    let info = summary.exchanges[0].connection.clone().expect("info");
    let tls = info.tls.as_ref().expect("tls");
    assert_eq!(tls.version, "TLSv1.3");
    assert_eq!(tls.untrusted, None);
    assert!(tls.chain[0].names.contains(&"127.0.0.1".to_string()));

    // Without the check the request works, and the reason is still shown.
    let off = TlsSettings {
        verify: false,
        ..TlsSettings::default()
    };
    let summary = with(&server, off).await;
    completed(&summary);
    let info = summary.exchanges[0].connection.clone().expect("info");
    assert!(info.tls.as_ref().expect("tls").untrusted.is_some());

    // A certificate for another name.
    let other = certs.other_server("other.test");
    let context = certs.server_context(false, |b| {
        b.set_certificate(&other.certificate).expect("certificate");
        b.set_private_key(&other.key).expect("key");
    });
    let summary = with(&https(context).await, trusting(&certs)).await;
    let err = failed(&summary);
    assert_eq!(err.kind, ErrorKind::Certificate);
    assert!(err.message.contains("IP address mismatch"), "{err}");

    let mut missing = trusting(&certs);
    missing.extra_ca.push("/does/not/exist.pem".into());
    let summary = with(&server, missing).await;
    let err = failed(&summary);
    assert_eq!(
        (err.stage, err.kind),
        (Stage::Prepare, ErrorKind::TlsMaterial)
    );
}

#[tokio::test]
async fn plain_and_tls_mixed_up() {
    let certs = Certs::new(&folder("tls-mixed"));
    let server = https(certs.server_context(false, |_| {})).await;
    let err = get(&server.url("/")).await;
    println!("http to https: {}", failed(&err));
    let plain = Server::start(|mut io| async move {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let _ = io.read(&mut [0u8; 100]).await;
        let _ = io.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
    })
    .await;
    let summary = get(&plain.https("/")).await;
    println!("https to http: {}", failed(&summary));
    assert_eq!(failed(&summary).stage, Stage::Tls);
    assert!(failed(&summary).message.contains("http://"));
}

#[tokio::test]
async fn legacy_protocol() {
    let certs = Certs::new(&folder("tls-old"));
    for version in [SslVersion::TLS1, SslVersion::TLS1_1] {
        let context = certs.server_context(false, |b| {
            b.set_cipher_list("DEFAULT:@SECLEVEL=0").expect("ciphers");
            b.set_min_proto_version(Some(version)).expect("version");
            b.set_max_proto_version(Some(version)).expect("version");
        });
        let server = https(context).await;
        let summary = with(&server, trusting(&certs)).await;
        let err = failed(&summary);
        println!("{err}");
        assert_eq!(
            (err.stage, err.kind),
            (Stage::Tls, ErrorKind::TlsLegacyProtocol)
        );
        let mut tls = trusting(&certs);
        tls.allow_legacy_protocols = true;
        let summary = with(&server, tls).await;
        completed(&summary);
        let info = summary.exchanges[0].connection.clone().expect("info");
        println!("{:?}", info.tls.as_ref().map(|t| (&t.version, &t.cipher)));
    }
}

/// Nothing in common is not a missing client certificate.
#[tokio::test]
async fn no_common_cipher() {
    let certs = Certs::new(&folder("tls-cipher"));
    let context = certs.server_context(false, |b| {
        b.set_max_proto_version(Some(SslVersion::TLS1_2))
            .expect("version");
        b.set_cipher_list("ECDHE-RSA-AES128-GCM-SHA256")
            .expect("cipher");
    });
    let mut tls = trusting(&certs);
    tls.ciphers = vec!["ECDHE-RSA-AES256-GCM-SHA384".into()];
    let summary = with(&https(context).await, tls).await;
    let err = failed(&summary);
    println!("{err}");
    assert_eq!((err.stage, err.kind), (Stage::Tls, ErrorKind::TlsHandshake));
}

#[tokio::test]
async fn no_secure_renegotiation() {
    let certs = Certs::new(&folder("tls-ri"));
    let server = testkit::old_tls::start(&certs).await;
    let summary = with(&server, trusting(&certs)).await;
    let err = failed(&summary);
    println!("{err}");
    assert_eq!(
        (err.stage, err.kind),
        (Stage::Tls, ErrorKind::TlsLegacyRenegotiation)
    );
    let mut tls = trusting(&certs);
    tls.allow_legacy_renegotiation = true;
    let summary = with(&server, tls).await;
    completed(&summary);
    assert_eq!(body(&summary), "old");
}

#[tokio::test]
async fn client_certificates() {
    let certs = Certs::new(&folder("tls-client"));
    for max in [SslVersion::TLS1_2, SslVersion::TLS1_3] {
        let context = certs.server_context(true, |b| {
            b.set_max_proto_version(Some(max)).expect("version");
        });
        let server = https(context).await;
        let summary = with(&server, trusting(&certs)).await;
        let err = failed(&summary);
        println!("{max:?}: {err}");
        assert_eq!(err.kind, ErrorKind::TlsClientCertificate, "{err}");
        let mut tls = trusting(&certs);
        tls.client = Some(ClientCertificate::Pem {
            certificate: certs.path("client.pem"),
            key: certs.path("client.key"),
            passphrase: None,
        });
        completed(&with(&server, tls).await);
    }
}

/// An encrypted key, a wrong passphrase, and a key of another certificate.
#[tokio::test]
async fn key_files() {
    let certs = Certs::new(&folder("tls-keys"));
    let server = https(certs.server_context(true, |_| {})).await;
    let cipher = openssl::symm::Cipher::aes_256_cbc();
    let locked = certs
        .client
        .key
        .private_key_to_pem_pkcs8_passphrase(cipher, b"pass")
        .expect("pem");
    std::fs::write(certs.path("locked.key"), locked).expect("write");
    for (key, passphrase, ok) in [
        ("locked.key", Some("pass"), true),
        ("locked.key", Some("wrong"), false),
        ("locked.key", None, false),
        ("server.key", None, false),
        ("client.pem", None, false),
    ] {
        let mut tls = trusting(&certs);
        tls.client = Some(ClientCertificate::Pem {
            certificate: certs.path("client.pem"),
            key: certs.path(key),
            passphrase: passphrase.map(str::to_string),
        });
        let summary = with(&server, tls).await;
        if ok {
            completed(&summary);
        } else {
            let err = failed(&summary);
            assert_eq!(
                (err.stage, err.kind),
                (Stage::Prepare, ErrorKind::TlsMaterial),
                "{err}"
            );
        }
    }
}

/// An `openssl.cnf` outside the application must not change the TLS settings. OpenSSL reads it
/// once for each process, so the check runs in a new one.
#[tokio::test]
async fn outside_config_is_ignored() {
    if std::env::var_os("U4_CHILD").is_none() {
        let file = folder("config").join("openssl.cnf");
        let text = "openssl_conf = a\n[a]\nssl_conf = b\n[b]\nsystem_default = c\n[c]\n\
                    MaxProtocol = TLSv1.2\n";
        std::fs::write(&file, text).expect("write");
        let status = std::process::Command::new(std::env::current_exe().expect("exe"))
            .args(["--exact", "tls::outside_config_is_ignored"])
            .env("U4_CHILD", "1")
            .env("OPENSSL_CONF", &file)
            .status()
            .expect("child");
        assert!(status.success());
        return;
    }
    engine_http::tls::init();
    let certs = Certs::new(&folder("config-certs"));
    let server = https(certs.server_context(false, |_| {})).await;
    let summary = with(&server, trusting(&certs)).await;
    completed(&summary);
    let info = summary.exchanges[0].connection.clone().expect("info");
    assert_eq!(info.tls.as_ref().expect("tls").version, "TLSv1.3");
}

/// The server waits a known time in each stage. The second request reuses the connection.
/// `localhost` needs no lookup, so its DNS time is zero.
#[tokio::test]
async fn each_stage_has_its_time() {
    use std::time::Duration;
    use testkit::recorder::read_request;
    use tokio::io::AsyncWriteExt;
    let ms = Duration::from_millis;
    let certs = Certs::new(&folder("tls-timings"));
    let context = certs.server_context(false, |_| {});
    let server = Server::start(move |stream| {
        let context = context.clone();
        async move {
            tokio::time::sleep(ms(150)).await;
            let Ok(mut tls) = accept(&context, stream).await else {
                return;
            };
            let mut buf = Vec::new();
            while read_request(&mut tls, &mut buf).await.is_some() {
                tokio::time::sleep(ms(250)).await;
                let head = b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nab";
                let _ = tls.write_all(head).await;
                let _ = tls.flush().await;
                tokio::time::sleep(ms(350)).await;
                let _ = tls.write_all(b"cd").await;
                let _ = tls.flush().await;
            }
        }
    })
    .await;
    let mut request = Request::new("GET", &server.https("/").replace("127.0.0.1", "localhost"));
    request.settings.tls = Arc::new(trusting(&certs));
    let engine = engine();
    let near = |name: &str, got: Duration, want: Duration| {
        assert!(
            got >= want && got < want + ms(90),
            "{name}: {got:?}, not {want:?}"
        );
    };
    for reused in [false, true] {
        let start = std::time::Instant::now();
        let (summary, _) = send(&engine, &request).await;
        let all = start.elapsed();
        completed(&summary);
        let exchange = &summary.exchanges[0];
        let t = exchange.timings;
        println!("reused {reused}: {t:?}, sum {:?}, clock {all:?}", t.total());
        assert_eq!(exchange.reused, reused);
        if reused {
            assert_eq!(t.dns + t.connect + t.proxy + t.tls, Duration::ZERO);
        } else {
            assert!(t.dns == Duration::ZERO && t.connect > Duration::ZERO);
            near("tls", t.tls, ms(150));
        }
        near("wait", t.wait, ms(250));
        near("download", t.download, ms(350));
        assert!(
            t.total() <= all && all - t.total() < ms(60),
            "{:?} of {all:?}",
            t.total()
        );
    }
}

/// A name of the hosts file of macOS. TCP refuses the broadcast address on this computer
/// already. It took 3 seconds once, so the system may also ask the network for the name.
#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "the system may ask the network for this name"]
async fn lookup_has_its_time() {
    let mut request = Request::new("GET", "http://broadcasthost:9/");
    request.settings.timeout = Some(std::time::Duration::from_secs(5));
    let (summary, _) = send(&engine(), &request).await;
    let err = failed(&summary);
    println!("{err}: {:?}", summary.exchanges[0].timings);
    assert_eq!(err.stage, Stage::Connect, "{err}");
    assert!(summary.exchanges[0].timings.dns > std::time::Duration::ZERO);
}
