//! HTTP/2 against the Rust server of the test kit. `interop.rs` has the same checks against
//! Node, for a machine that has it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use api_engine::http::body::Body;
use api_engine::http::tls::TlsSettings;
use api_engine::http::{
    Engine, ErrorKind, Event, HttpVersion, Outcome, Request, ResumeTarget, Stage, Summary, Version,
};
use api_testkit::Server;
use api_testkit::certs::{Certs, accept};
use api_testkit::recorder::{Reply, Script};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::{body, completed, engine, failed, folder, send};

struct Site {
    port: u16,
    certs: Certs,
    _server: Server,
}

impl Site {
    fn certs() -> Certs {
        // Tests run at the same time, so each server has its own certificates.
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        Certs::new(&folder(&format!("h2-{count}")))
    }

    async fn http2() -> Self {
        let certs = Self::certs();
        let server = api_testkit::h2::start(&certs, true).await;
        Self {
            port: server.addr.port(),
            certs,
            _server: server,
        }
    }

    /// A server that only knows HTTP/1.1.
    async fn http1() -> Self {
        let certs = Self::certs();
        let context = certs.server_context(false, |_| {});
        let server = Server::start(move |stream| {
            let context = context.clone();
            async move {
                if let Ok(tls) = accept(&context, stream).await {
                    let script = Script::default();
                    script.replies((0..8).map(|_| Reply::new(200, &[], b"HTTP/1.1")));
                    script.serve(tls).await;
                }
            }
        })
        .await;
        Self {
            port: server.addr.port(),
            certs,
            _server: server,
        }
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

async fn paused(engine: &Engine, request: &Request) -> (Summary, api_engine::http::PausedId) {
    let (out, _events) = mpsc::channel(1000);
    let summary = engine.send(request, &out, &CancellationToken::new()).await;
    let Outcome::TooLarge { paused, .. } = summary.outcome else {
        panic!("{:?}", summary.outcome);
    };
    (summary, paused)
}

#[tokio::test]
async fn http2_requests() {
    let node = Site::http2().await;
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
async fn version_choice() {
    let (both, old) = (Site::http2().await, Site::http1().await);
    let version = async |node: &Site, choice: HttpVersion, path: &str| {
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
async fn http2_through_proxies() {
    use api_engine::http::proxy::{Proxy, ProxyRoute};
    let node = Site::http2().await;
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

/// FR-REQ-01 for HTTP/2: Cancel ends the stream at the server. The connection stays, because
/// other requests use it too.
#[tokio::test]
async fn cancel_resets_the_stream() {
    let site = Site::http2().await;
    let engine = engine();
    completed(&send(&engine, &site.request("GET", "/x")).await.0);
    for (path, stage) in [("/wait", Stage::Wait), ("/big", Stage::Download)] {
        let request = site.request("GET", path);
        let (out, mut events) = mpsc::channel(1);
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let is_wait = stage == Stage::Wait;
        let killer = tokio::spawn(async move {
            // The head has arrived, and the body is far from complete.
            while !is_wait && !matches!(events.recv().await, Some(Event::Head { .. })) {}
            if is_wait {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            stop.cancel();
        });
        let summary = engine.send(&request, &out, &cancel).await;
        killer.await.expect("cancel");
        assert!(
            matches!(summary.outcome, Outcome::Cancelled(at) if at == stage),
            "{path}: {:?}",
            summary.outcome
        );
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let (summary, _) = send(&engine, &site.request("GET", "/resets")).await;
    completed(&summary);
    assert!(summary.exchanges[0].reused);
    assert_eq!(body(&summary), "2");
}
