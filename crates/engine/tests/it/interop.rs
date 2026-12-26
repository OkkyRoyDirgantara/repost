//! Servers that do not use our TLS library or our HTTP/2 library: Node, and the LibreSSL of
//! macOS. They need `node` and `/usr/bin/python3`, so they are not part of the default run:
//!
//! ```text
//! cargo test -p api-engine --test it -- --ignored interop
//! ```
//!
//! A missing program is a failure here, not a silent pass.

use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use api_engine::http::body::Body;
use api_engine::http::tls::{ClientCertificate, TlsSettings};
use api_engine::http::{
    Engine, ErrorKind, HttpVersion, Outcome, Request, ResumeTarget, Stage, Summary, Version,
};
use api_testkit::certs::Certs;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::{body, completed, engine, failed, folder, send};

struct Node {
    port: u16,
    certs: Certs,
    _child: Child,
}

impl Node {
    async fn start(mode: &str) -> Option<Self> {
        Self::run("node", "server.mjs", mode).await
    }

    async fn run(program: &str, script: &str, mode: &str) -> Option<Self> {
        // Tests run at the same time, so each server has its own certificates.
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let certs = Certs::new(&folder(&format!("node-{count}")));
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/node/");
        let mut child = Command::new(program)
            .arg(format!("{folder}{script}"))
            .args((!mode.is_empty()).then_some(mode))
            .arg(&certs.folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .ok()?;
        let mut lines = BufReader::new(child.stdout.take()?).lines();
        let port = lines.next_line().await.ok()??.parse().ok()?;
        Some(Self {
            port,
            certs,
            _child: child,
        })
    }

    fn request(&self, method: &str, path: &str) -> Request {
        let url = format!("https://localhost:{}{path}", self.port);
        let mut request = Request::new(method, &url);
        request.settings.tls = Arc::new(self.trusting());
        request
    }

    fn trusting(&self) -> TlsSettings {
        TlsSettings {
            system_roots: false,
            extra_ca: vec![self.certs.path("ca.pem")],
            ..TlsSettings::default()
        }
    }
}

fn protocol(summary: &Summary) -> String {
    let info = summary.exchanges[0].connection.clone().expect("info");
    info.tls
        .as_ref()
        .map(|t| t.version.clone())
        .unwrap_or_default()
}

#[tokio::test]
#[ignore = "needs Node or Python on this machine"]
async fn tls10_of_node() {
    let node = Node::start("tls10")
        .await
        .expect("this test needs Node or Python");
    let mut request = node.request("GET", "/");
    let (summary, _) = send(&engine(), &request).await;
    let err = failed(&summary);
    assert_eq!(
        (err.stage, err.kind),
        (Stage::Tls, ErrorKind::TlsLegacyProtocol),
        "{err}"
    );
    let mut tls = node.trusting();
    tls.allow_legacy_protocols = true;
    request.settings.tls = Arc::new(tls);
    let (summary, _) = send(&engine(), &request).await;
    completed(&summary);
    assert_eq!(
        (protocol(&summary).as_str(), body(&summary).as_str()),
        ("TLSv1", "TLSv1 /")
    );
}

/// Python on macOS uses LibreSSL. This server only knows TLS 1.0.
#[tokio::test]
#[ignore = "needs Node or Python on this machine"]
async fn tls10_of_libressl() {
    let node = Node::run("/usr/bin/python3", "tls10.py", "")
        .await
        .expect("this test needs Node or Python");
    let mut request = node.request("GET", "/");
    let (summary, _) = send(&engine(), &request).await;
    println!("{}", failed(&summary));
    assert_eq!(failed(&summary).kind, ErrorKind::TlsLegacyProtocol);
    let mut tls = node.trusting();
    tls.allow_legacy_protocols = true;
    request.settings.tls = Arc::new(tls);
    let (summary, _) = send(&engine(), &request).await;
    completed(&summary);
    println!("{}", body(&summary));
    assert_eq!(protocol(&summary), "TLSv1");
}

/// The server asks for the certificate after it has read the request (TLS 1.2).
#[tokio::test]
#[ignore = "needs Node or Python on this machine"]
async fn client_certificate_through_renegotiation() {
    let node = Node::start("renegotiate")
        .await
        .expect("this test needs Node or Python");
    let mut request = node.request("GET", "/private");
    let mut tls = node.trusting();
    tls.client = Some(ClientCertificate::Pem {
        certificate: node.certs.path("client.pem"),
        key: node.certs.path("client.key"),
        passphrase: None,
    });
    request.settings.tls = Arc::new(tls);
    let (summary, _) = send(&engine(), &request).await;
    completed(&summary);
    assert_eq!(body(&summary), "U4 client /private");
    assert_eq!(protocol(&summary), "TLSv1.2");
    let (summary, _) = send(&engine(), &node.request("GET", "/private")).await;
    completed(&summary);
    assert_eq!(body(&summary), "nobody /private");
}

async fn paused(engine: &Engine, request: &Request) -> (Summary, api_engine::http::PausedId) {
    let (out, _events) = mpsc::channel(1000);
    let summary = engine.send(request, &out, &CancellationToken::new()).await;
    let Outcome::TooLarge { paused, .. } = summary.outcome else {
        panic!("{:?}", summary.outcome);
    };
    (summary, paused)
}

#[tokio::test]
#[ignore = "needs Node or Python on this machine"]
async fn http2_of_node() {
    let node = Node::start("http2")
        .await
        .expect("this test needs Node or Python");
    let engine = engine();
    let mut request = node
        .request("POST", "/a/../b/%2F?q=[1]|{}")
        .header("X-MiXeD", "1")
        .header("x-dup", "1")
        .header("X-Between", "2")
        .header("X-Dup", "3")
        .header("Cookie", "a=1; b=2")
        .body(Body::Bytes(vec![7u8; 3 << 20].into()));
    request.settings.encode_url = false;
    let (summary, _) = send(&engine, &request).await;
    completed(&summary);
    assert_eq!(summary.exchanges[0].version, Version::Http2);
    let echo = body(&summary);
    // Lower case, equal names together, path unchanged, no Connection header.
    for part in [
        r#"":path","/a/../b/%2F?q=[1]|{}""#,
        r#""x-mixed","1","x-dup","1","x-dup","3","x-between","2""#,
        &format!(r#"":authority","localhost:{}""#, node.port),
        "\"size\":3145728",
    ] {
        assert!(echo.contains(part), "{part} in {echo}");
    }
    assert!(!echo.contains("connection"), "{echo}");
    // The Console shows the same names that were sent.
    let sent = &summary.exchanges[0].request_headers;
    assert_eq!(sent.get_text(":method").as_deref(), Some("POST"));
    assert!(sent.iter().all(|f| f.name == f.name.to_lowercase()));

    // One connection for several requests at the same time.
    let request = node.request("GET", "/x");
    let (a, b) = tokio::join!(send(&engine, &request), send(&engine, &request));
    let session = |s: &Summary| body(s).split("session").nth(1).map(str::to_string);
    assert_eq!(session(&a.0), session(&b.0));
    assert!(a.0.exchanges[0].reused && b.0.exchanges[0].reused);

    let (summary, _) = send(&engine, &node.request("GET", "/trailers")).await;
    completed(&summary);
    let trailers = &summary.exchanges[0].trailers;
    assert_eq!(trailers.get_text("x-sum").as_deref(), Some("9"));

    let (summary, _) = send(&engine, &node.request("GET", "/reset")).await;
    println!("reset: {}", failed(&summary));
    assert_eq!(failed(&summary).stage, Stage::Wait);

    // After GOAWAY the next request gets a new connection.
    completed(&send(&engine, &node.request("GET", "/goaway")).await.0);
    let (summary, _) = send(&engine, &node.request("POST", "/x")).await;
    completed(&summary);
    println!("after goaway: {:?}", summary.exchanges[0].warnings);

    // Pause and resume. Other requests do not wait for the paused one.
    let mut big = node.request("GET", "/big");
    big.settings.body_limit = Some(6 << 20);
    let (summary, id) = paused(&engine, &big).await;
    assert_eq!(summary.body.len(), 6 << 20);
    let (other, _) = send(&engine, &node.request("GET", "/x")).await;
    completed(&other);
    assert!(!other.exchanges[0].reused);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (out, _events) = mpsc::channel(1000);
    let target = ResumeTarget::Memory { limit: None };
    let rest = engine
        .resume(id, target, &out, &CancellationToken::new())
        .await;
    let rest = rest.expect("still there");
    completed(&rest);
    assert_eq!(rest.body.len(), 30 << 20);

    // The server ends the connection of a paused download.
    let mut big = node.request("GET", "/big?kill");
    big.settings.body_limit = Some(6 << 20);
    let (out, mut events) = mpsc::channel(1000);
    let summary = engine.send(&big, &out, &CancellationToken::new()).await;
    let Outcome::TooLarge { paused, .. } = summary.outcome else {
        panic!("{:?}", summary.outcome);
    };
    let closed = async {
        while let Some(event) = events.recv().await {
            if matches!(event, api_engine::http::Event::PausedClosed(id) if id == paused) {
                return;
            }
        }
        panic!("no event");
    };
    tokio::time::timeout(Duration::from_secs(5), closed)
        .await
        .expect("in time");
}

#[tokio::test]
#[ignore = "needs Node or Python on this machine"]
async fn version_choice_of_node() {
    let both = Node::start("http2").await.expect("this test needs Node");
    let old = Node::start("http1").await.expect("this test needs Node");
    let version = async |node: &Node, choice: HttpVersion, path: &str| {
        let mut request = node.request("GET", path);
        request.settings.http_version = choice;
        request.settings.encode_url = false;
        send(&engine(), &request).await.0
    };
    let auto = version(&both, HttpVersion::Auto, "/").await;
    completed(&auto);
    assert_eq!(auto.exchanges[0].version, Version::Http2);
    // A raw "<" does not fit HTTP/2, so HTTP/1.1 is used, and the path arrives unchanged.
    let odd = version(&both, HttpVersion::Auto, "/<a>").await;
    completed(&odd);
    assert_eq!(odd.exchanges[0].version, Version::Http1);
    let odd = version(&both, HttpVersion::Http2, "/<a>").await;
    assert_eq!(failed(&odd).stage, Stage::Prepare);
    let one = version(&both, HttpVersion::Http1, "/").await;
    assert_eq!(body(&one), "HTTP/1.1");
    let auto = version(&old, HttpVersion::Auto, "/").await;
    completed(&auto);
    assert_eq!(auto.exchanges[0].version, Version::Http1);
    let two = version(&old, HttpVersion::Http2, "/").await;
    println!("{}", failed(&two));
    assert_eq!(failed(&two).kind, ErrorKind::VersionUnavailable);
}

/// Deliberate difference 3 of architecture 6.3: HTTP/2 also goes through a proxy.
#[tokio::test]
#[ignore = "needs Node or Python on this machine"]
async fn http2_of_node_through_proxies() {
    use api_engine::http::proxy::{Proxy, ProxyRoute};
    let node = Node::start("http2")
        .await
        .expect("this test needs Node or Python");
    let proxy = api_testkit::proxy::TestProxy::start(None, None).await;
    for scheme in ["http", "socks5h"] {
        let address = format!("{scheme}://{}", proxy.server.addr);
        let mut request = node.request("GET", "/x");
        request.settings.proxy = ProxyRoute::via(Proxy::parse(&address).expect("proxy")).into();
        let (summary, _) = send(&engine(), &request).await;
        completed(&summary);
        assert_eq!(summary.exchanges[0].version, Version::Http2);
        assert_eq!(proxy.log.take().len(), 1);
    }
}
